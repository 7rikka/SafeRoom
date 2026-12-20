//! 本地反向代理：在本机 443 终止 TLS，再以「不带真实域名 SNI + 原样 Host」
//! 的方式连到上游。
//!
//! 客户端看到的证书由本地根证书即时签发；上游 TLS 只校验证书链与有效期，
//! 不要求证书 CN/SAN 与目标域名一致——因为发往审查链路的 ClientHello 里
//! 故意不写真实域名，边缘节点返回的往往是默认证书，站点选择靠加密后的 Host。
//! 握手先试「不发 SNI」，失败再退回「带真实 SNI」重试一次（兼容必须 SNI 的边缘）。

use std::collections::HashMap;
use std::convert::Infallible;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::body::Incoming;
use hyper::client::conn::http1 as client_http1;
use hyper::header::{self, HeaderName, HeaderValue};
use hyper::server::conn::http1 as server_http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, RootCertStore, ServerConfig, SignatureScheme};
use rustls_pki_types::{CertificateDer, ServerName, UnixTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, oneshot};
use tokio_rustls::{TlsAcceptor, TlsConnector};

use super::ca::Authority;
use super::rules;

type BoxError = Box<dyn std::error::Error + Send + Sync>;
type ProxyBody = BoxBody<Bytes, BoxError>;

/// 代理运行参数：上游代理（用户在设置里显式填的那份）可为空。
#[derive(Clone, Debug, Default)]
pub struct ProxyConfig {
    /// 完整的上游 HTTP 代理地址，可带 `user:pass@`；空表示直连上游。
    pub upstream_proxy: Option<String>,
}

/// 运行期计数（界面展示与排障用）。
#[derive(Default, Debug)]
pub struct Stats {
    pub requests: AtomicU64,
    pub failures: AtomicU64,
}

/// 已启动的代理句柄。
pub struct RunningProxy {
    pub port: u16,
    pub stop: oneshot::Sender<()>,
    pub join: tokio::task::JoinHandle<()>,
    pub stats: Arc<Stats>,
}

struct AppCtx {
    cfg: ProxyConfig,
    upstream: UpstreamTls,
    stats: Arc<Stats>,
    dns: Mutex<HashMap<String, (Vec<IpAddr>, Instant)>>,
}

struct UpstreamTls {
    /// 上游 ClientHello 不带 SNI（默认策略）。
    blank: Arc<ClientConfig>,
    /// 带真实域名的 SNI（读取失败时的回退）。
    with_sni: Arc<ClientConfig>,
}

/// 只校验证书链与有效期，不校验主机名（主机名由 HTTP Host 头决定）。
#[derive(Debug)]
struct ChainOnlyVerifier {
    roots: Arc<RootCertStore>,
    supported: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for ChainOnlyVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let cert = webpki::EndEntityCert::try_from(end_entity)
            .map_err(|e| rustls::Error::General(format!("上游证书编码非法：{e}")))?;
        cert.verify_for_usage(
            self.supported.all,
            &self.roots.roots,
            intermediates,
            now,
            webpki::KeyUsage::server_auth(),
            None,
            None,
        )
        .map_err(|e| rustls::Error::General(format!("上游证书校验失败：{e}")))?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.supported)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.supported)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported.supported_schemes()
    }
}

/// 按 SNI 从预签发的证书表里挑一张。
struct SniResolver {
    keys: HashMap<String, Arc<CertifiedKey>>,
}

impl fmt::Debug for SniResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SniResolver").field("domains", &self.keys.len()).finish()
    }
}

impl SniResolver {
    fn build(authority: &Authority, provider: &Arc<CryptoProvider>) -> crate::AppResult<Self> {
        let mut keys = HashMap::new();
        for domain in rules::DOMAINS {
            let (chain, key) = authority.issue_leaf(domain)?;
            let certified = CertifiedKey::from_der(chain, key, provider)
                .map_err(|e| crate::AppError::other(format!("装载 {domain} 的证书失败：{e}")))?;
            keys.insert((*domain).to_string(), Arc::new(certified));
        }
        Ok(Self { keys })
    }
}

impl ResolvesServerCert for SniResolver {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let sni = hello.server_name()?.to_ascii_lowercase();
        self.keys.get(&sni).cloned()
    }
}

/// 启动本地反向代理；调用方拿到句柄后可通过 `stop` 或 abort 任务停止。
pub async fn start_proxy(
    port: u16,
    authority: Arc<Authority>,
    cfg: ProxyConfig,
) -> crate::AppResult<RunningProxy> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let resolver = SniResolver::build(&authority, &provider)?;
    let mut server_cfg = ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| crate::AppError::other(format!("初始化本地代理 TLS 失败：{e}")))?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(resolver));
    // 只谈 HTTP/1.1：浏览器 / Steam 会自动降级，代理侧逻辑更可控
    server_cfg.alpn_protocols = vec![b"http/1.1".to_vec()];

    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let supported = provider.signature_verification_algorithms;
    let verifier = Arc::new(ChainOnlyVerifier { roots: Arc::new(roots), supported });
    let base = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| crate::AppError::other(format!("初始化上游 TLS 失败：{e}")))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let mut base = base;
    base.alpn_protocols = vec![b"http/1.1".to_vec()];
    let mut blank = base.clone();
    blank.enable_sni = false;

    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => crate::AppError::other(format!(
                "本机 {port} 端口已被占用（常见于 IIS、VMware 或其他加速工具），请先关闭占用程序"
            )),
            std::io::ErrorKind::PermissionDenied => {
                crate::AppError::other(format!("没有权限监听本机 {port} 端口"))
            }
            _ => crate::AppError::other(format!("监听本机 {port} 端口失败：{e}")),
        })?;

    let stats = Arc::new(Stats::default());
    let ctx = Arc::new(AppCtx {
        cfg,
        upstream: UpstreamTls { blank: Arc::new(blank), with_sni: Arc::new(base) },
        stats: stats.clone(),
        dns: Mutex::new(HashMap::new()),
    });
    let acceptor = TlsAcceptor::from(Arc::new(server_cfg));
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();

    let join = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let (stream, _peer) = match accepted {
                        Ok(pair) => pair,
                        Err(_) => {
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        }
                    };
                    let _ = stream.set_nodelay(true);
                    let acceptor = acceptor.clone();
                    let ctx = ctx.clone();
                    tokio::spawn(async move {
                        serve_client(stream, acceptor, ctx).await;
                    });
                }
            }
        }
    });

    Ok(RunningProxy { port, stop: stop_tx, join, stats })
}

async fn serve_client(stream: TcpStream, acceptor: TlsAcceptor, ctx: Arc<AppCtx>) {
    let tls = match tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream)).await {
        Ok(Ok(tls)) => tls,
        _ => return,
    };
    let slot: Arc<AsyncMutex<Option<UpstreamConn>>> = Arc::new(AsyncMutex::new(None));
    let service = service_fn(move |req: Request<Incoming>| {
        let ctx = ctx.clone();
        let slot = slot.clone();
        async move { Ok::<_, Infallible>(handle_request(req, ctx, slot).await) }
    });
    let _ = server_http1::Builder::new()
        .serve_connection(TokioIo::new(tls), service)
        .await;
}

async fn handle_request(
    req: Request<Incoming>,
    ctx: Arc<AppCtx>,
    slot: Arc<AsyncMutex<Option<UpstreamConn>>>,
) -> Response<ProxyBody> {
    ctx.stats.requests.fetch_add(1, Ordering::Relaxed);
    match forward(req, &ctx, &slot).await {
        Ok(resp) => resp,
        Err(err) => {
            ctx.stats.failures.fetch_add(1, Ordering::Relaxed);
            text_response(StatusCode::BAD_GATEWAY, &format!("本地加速转发失败：{err}"))
        }
    }
}

async fn forward(
    req: Request<Incoming>,
    ctx: &AppCtx,
    slot: &Arc<AsyncMutex<Option<UpstreamConn>>>,
) -> Result<Response<ProxyBody>, BoxError> {
    let host_raw = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| req.uri().host())
        .unwrap_or("");
    let Some(host) = rules::normalize_host(host_raw) else {
        return Ok(text_response(StatusCode::FORBIDDEN, "本地加速：缺少有效的 Host"));
    };
    if !rules::is_allowed(&host) {
        return Ok(text_response(
            StatusCode::FORBIDDEN,
            &format!("本地加速：{host} 不在加速域名白名单内"),
        ));
    }

    let pq = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    let upstream_uri: Uri = format!("https://{host}{pq}").parse()?;
    let method = req.method().clone();
    let retryable = matches!(method, Method::GET | Method::HEAD);

    let mut headers = clean_headers(req.headers());
    headers.insert(header::HOST, HeaderValue::from_str(&host)?);

    let incoming = req.into_body().map_err(|e| -> BoxError { Box::new(e) }).boxed();
    let make_req = |body: ProxyBody| -> Request<ProxyBody> {
        let mut out = Request::new(body);
        *out.method_mut() = method.clone();
        *out.uri_mut() = upstream_uri.clone();
        *out.version_mut() = hyper::Version::HTTP_11;
        *out.headers_mut() = headers.clone();
        out
    };

    let mut req_opt = Some(make_req(incoming));
    let mut guard = slot.lock().await;

    if let Some(mut conn) = guard.take() {
        if conn.host == host {
            let request = req_opt.take().expect("请求尚未发送");
            match timeout_send(&mut conn.sender, request).await {
                Ok(resp) => {
                    *guard = Some(conn);
                    return Ok(to_client_response(resp));
                }
                Err(err) => {
                    if !retryable {
                        return Err(err);
                    }
                    let empty = empty_body();
                    req_opt = Some(make_req(empty));
                }
            }
        }
    }

    let request = req_opt.expect("请求尚未发送");
    let mut conn = connect_upstream(&host, ctx).await?;
    let resp = timeout_send(&mut conn.sender, request).await?;
    *guard = Some(conn);
    Ok(to_client_response(resp))
}

async fn timeout_send(
    sender: &mut client_http1::SendRequest<ProxyBody>,
    req: Request<ProxyBody>,
) -> Result<Response<Incoming>, BoxError> {
    match tokio::time::timeout(Duration::from_secs(30), sender.send_request(req)).await {
        Ok(Ok(resp)) => Ok(resp),
        Ok(Err(e)) => Err(Box::new(e)),
        Err(_) => Err("等待上游响应超时".into()),
    }
}

fn empty_body() -> ProxyBody {
    Full::new(Bytes::new())
        .map_err(|never| -> BoxError { match never {} })
        .boxed()
}

fn text_response(status: StatusCode, msg: &str) -> Response<ProxyBody> {
    let body = Full::new(Bytes::from(msg.to_string()))
        .map_err(|never| -> BoxError { match never {} })
        .boxed();
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(body)
        .unwrap_or_else(|_| Response::new(empty_body()))
}

/// 过滤 hop-by-hop 头；Connection 里列出的自定义头也一并去掉。
fn clean_headers(src: &hyper::HeaderMap) -> hyper::HeaderMap {
    let mut out = hyper::HeaderMap::with_capacity(src.len());
    let mut extra: Vec<String> = Vec::new();
    for value in src.get_all(header::CONNECTION) {
        if let Ok(text) = value.to_str() {
            for token in text.split(',') {
                let token = token.trim().to_ascii_lowercase();
                if !token.is_empty() {
                    extra.push(token);
                }
            }
        }
    }
    for (name, value) in src.iter() {
        if is_hop_by_hop(name) || extra.iter().any(|token| token == name.as_str()) {
            continue;
        }
        out.append(name.clone(), value.clone());
    }
    out
}

fn is_hop_by_hop(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "proxy-connection"
            | "keep-alive"
            | "transfer-encoding"
            | "te"
            | "trailer"
            | "upgrade"
            | "proxy-authorization"
            | "proxy-authenticate"
    )
}

fn to_client_response(resp: Response<Incoming>) -> Response<ProxyBody> {
    let (parts, body) = resp.into_parts();
    let headers = clean_headers(&parts.headers);
    let mut out = Response::new(body.map_err(|e| -> BoxError { Box::new(e) }).boxed());
    *out.status_mut() = parts.status;
    *out.version_mut() = hyper::Version::HTTP_11;
    *out.headers_mut() = headers;
    out
}

struct UpstreamConn {
    host: String,
    sender: client_http1::SendRequest<ProxyBody>,
}

async fn connect_upstream(host: &str, ctx: &AppCtx) -> Result<UpstreamConn, BoxError> {
    let tcp = tcp_connect(host, ctx).await?;
    let server_name = ServerName::try_from(host.to_string())?;

    let connector = TlsConnector::from(ctx.upstream.blank.clone());
    let tls = match tokio::time::timeout(Duration::from_secs(8), connector.connect(server_name.clone(), tcp)).await
    {
        Ok(Ok(stream)) => stream,
        _ => {
            // 有些边缘节点不接受空 SNI：换一条连接，带真实域名再试一次
            let tcp2 = tcp_connect(host, ctx).await?;
            let connector = TlsConnector::from(ctx.upstream.with_sni.clone());
            match tokio::time::timeout(Duration::from_secs(8), connector.connect(server_name, tcp2)).await {
                Ok(Ok(stream)) => stream,
                Ok(Err(e)) => return Err(format!("连接上游 TLS 失败：{e}").into()),
                Err(_) => return Err("连接上游 TLS 超时".into()),
            }
        }
    };

    let (sender, connection) = client_http1::handshake(TokioIo::new(tls)).await?;
    tokio::spawn(async move {
        // 连接任务只负责驱动读写；连接断了对端请求会从 send_request 报错回来
        let _ = connection.await;
    });
    Ok(UpstreamConn { host: host.to_string(), sender })
}

async fn tcp_connect(host: &str, ctx: &AppCtx) -> Result<TcpStream, BoxError> {
    if let Some(proxy) = &ctx.cfg.upstream_proxy {
        return connect_via_proxy(proxy, host).await;
    }

    let ips = resolve_host(host, ctx).await;
    if ips.is_empty() {
        return Err(format!("解析 {host} 的上游地址失败").into());
    }
    let mut last_err: Option<BoxError> = None;
    for ip in ips.into_iter().take(6) {
        let addr = SocketAddr::new(ip, 443);
        match tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last_err = Some(Box::new(e)),
            Err(_) => last_err = Some("连接上游超时".into()),
        }
    }
    Err(last_err.unwrap_or_else(|| format!("连接 {host} 失败").into()))
}

async fn resolve_host(host: &str, ctx: &AppCtx) -> Vec<IpAddr> {
    const TTL: Duration = Duration::from_secs(300);
    if let Ok(cache) = ctx.dns.lock() {
        if let Some((ips, at)) = cache.get(host) {
            if at.elapsed() < TTL {
                return ips.clone();
            }
        }
    }

    let doh_host = host.to_string();
    let proxy = ctx.cfg.upstream_proxy.clone();
    let resolved = tokio::task::spawn_blocking(move || doh_resolve_blocking(&doh_host, proxy.as_deref()))
        .await
        .unwrap_or_default();

    let ips = if resolved.is_empty() {
        // DoH 不通时退回系统 DNS；只取公网地址，避免命中自己改写的 hosts（127.0.0.1 回环）
        match tokio::net::lookup_host((host, 443u16)).await {
            Ok(addrs) => {
                let mut v: Vec<IpAddr> = Vec::new();
                for addr in addrs {
                    let ip = addr.ip();
                    if !ip.is_loopback() && !ip.is_unspecified() && !v.contains(&ip) {
                        v.push(ip);
                    }
                }
                v
            }
            Err(_) => Vec::new(),
        }
    } else {
        resolved
    };

    if let Ok(mut cache) = ctx.dns.lock() {
        cache.insert(host.to_string(), (ips.clone(), Instant::now()));
    }
    ips
}

fn doh_resolve_blocking(host: &str, proxy: Option<&str>) -> Vec<IpAddr> {
    let agent = match crate::workshop::http_agent(proxy) {
        Ok(agent) => agent,
        Err(_) => return Vec::new(),
    };
    // 国内优先：DNSPod、阿里 DoH；海外兜底用 Cloudflare
    const ENDPOINTS: &[&str] = &[
        "https://doh.pub/dns-query",
        "https://dns.alidns.com/resolve",
        "https://cloudflare-dns.com/dns-query",
    ];
    for endpoint in ENDPOINTS {
        let url = format!("{endpoint}?name={host}&type=A");
        let Ok(resp) = agent.get(&url).header("Accept", "application/dns-json").call() else {
            continue;
        };
        let mut text = String::new();
        if std::io::Read::read_to_string(&mut resp.into_body().into_reader(), &mut text).is_err() {
            continue;
        }
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let mut ips: Vec<IpAddr> = Vec::new();
        if let Some(answers) = json.get("Answer").and_then(|a| a.as_array()) {
            for answer in answers {
                if answer.get("type").and_then(|t| t.as_u64()) != Some(1) {
                    continue;
                }
                if let Some(data) = answer.get("data").and_then(|d| d.as_str()) {
                    if let Ok(ip) = data.trim().parse::<IpAddr>() {
                        if !ip.is_loopback() && !ip.is_unspecified() && !ips.contains(&ip) {
                            ips.push(ip);
                        }
                    }
                }
            }
        }
        if !ips.is_empty() {
            return ips;
        }
    }
    Vec::new()
}

async fn connect_via_proxy(proxy_url: &str, host: &str) -> Result<TcpStream, BoxError> {
    let parsed = parse_http_proxy(proxy_url)?;
    let mut stream = tokio::time::timeout(
        Duration::from_secs(8),
        TcpStream::connect((parsed.host.as_str(), parsed.port)),
    )
    .await
    .map_err(|_| "连接上游代理超时")?
    .map_err(|e| format!("连接上游代理失败：{e}"))?;

    let mut req = format!(
        "CONNECT {host}:443 HTTP/1.1\r\nHost: {host}:443\r\nProxy-Connection: Keep-Alive\r\n"
    );
    if let Some(auth) = &parsed.auth {
        req.push_str(&format!("Proxy-Authorization: Basic {auth}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await?;

    let mut buf: Vec<u8> = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut chunk))
            .await
            .map_err(|_| "上游代理响应超时")??;
        if n == 0 {
            return Err("上游代理提前断开连接".into());
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 16 * 1024 {
            return Err("上游代理响应头过长".into());
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let first = head.lines().next().unwrap_or("");
    let status = first.split_whitespace().nth(1).unwrap_or("");
    if status != "200" {
        let msg = if status == "407" {
            "上游代理要求认证（407），请检查设置里的代理账号密码"
        } else {
            "上游代理拒绝建立隧道"
        };
        return Err(format!("{msg}（{first}）").into());
    }
    Ok(stream)
}

struct ParsedProxy {
    host: String,
    port: u16,
    auth: Option<String>,
}

fn parse_http_proxy(raw: &str) -> Result<ParsedProxy, BoxError> {
    let raw = raw.trim();
    let (scheme, rest) = match raw.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("http".to_string(), raw),
    };
    if scheme != "http" {
        return Err(format!("上游代理暂只支持 http://（收到 {scheme}://）").into());
    }
    let rest = rest.trim_end_matches('/');
    let (auth, hostport) = match rest.rsplit_once('@') {
        Some((userinfo, hostport)) => {
            use base64::Engine;
            let encoded = base64::engine::general_purpose::STANDARD.encode(userinfo.as_bytes());
            (Some(encoded), hostport)
        }
        None => (None, rest),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((host, port)) => {
            let port: u16 = port.parse().map_err(|_| "上游代理端口无效")?;
            (host.to_string(), port)
        }
        None => (hostport.to_string(), 80),
    };
    if host.is_empty() {
        return Err("上游代理地址缺少主机名".into());
    }
    Ok(ParsedProxy { host, port, auth })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proxy_with_auth() {
        let p = parse_http_proxy("http://user:pass@127.0.0.1:7897").unwrap();
        assert_eq!(p.host, "127.0.0.1");
        assert_eq!(p.port, 7897);
        assert!(p.auth.is_some());
        let p = parse_http_proxy("127.0.0.1:8080").unwrap();
        assert!(p.auth.is_none());
        assert_eq!(p.port, 8080);
        assert!(parse_http_proxy("socks5://127.0.0.1:1080").is_err());
    }

    /// 真机冒烟（默认忽略）：用 curl 经本地代理访问 Steam。
    ///
    /// 运行：设置 SAFEROOM_TEST_PROXY=http://127.0.0.1:<端口>（本机已配的代理，可空），
    /// `cargo test accel::proxy::tests::live_forward_smoke -- --ignored --nocapture`。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore]
    async fn live_forward_smoke() {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("saferoom-accel-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let authority = Arc::new(Authority::load_or_create(&dir).unwrap());
        let pem = dir.join("ca.pem");
        let upstream = std::env::var("SAFEROOM_TEST_PROXY")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(|s| if s.contains("://") { s } else { format!("http://{s}") });
        let port = 18443u16;
        let running = start_proxy(port, authority.clone(), ProxyConfig { upstream_proxy: upstream })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;

        let run_curl = |host: &str, url: &str, extra: Vec<String>| {
            let pem = pem.clone();
            let host = host.to_string();
            let url = url.to_string();
            tokio::task::spawn_blocking(move || {
                let mut cmd = Command::new("curl");
                cmd.env_remove("HTTP_PROXY").env_remove("HTTPS_PROXY").env_remove("http_proxy").env_remove("https_proxy");
                cmd.args(["--noproxy", "*", "--ssl-no-revoke", "--resolve", &format!("{host}:{port}:127.0.0.1"), "--cacert", &pem.to_string_lossy(), "-sS", "--max-time", "25"]);
                cmd.args(&extra);
                cmd.arg(&url);
                let out = cmd.output().expect("run curl");
                (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
            })
        };

        // 1) 社区工坊页（HTML）
        let (code, body, err) = run_curl(
            "steamcommunity.com",
            &format!("https://steamcommunity.com:{port}/sharedfiles/filedetails/?id=3482847628"),
            vec!["-o".into(), "NUL".into(), "-w".into(), "%{http_code} %{size_download}".into()],
        )
        .await
        .unwrap();
        println!("community: code={code} out={body} err={err}");
        assert_eq!(code, 0, "curl 失败：{err}");
        assert!(body.starts_with("200 "), "社区页状态异常：{body} / {err}");

        // 2) Steam Web API（POST 表单）
        let (code, body, err) = run_curl(
            "api.steampowered.com",
            &format!("https://api.steampowered.com:{port}/ISteamRemoteStorage/GetPublishedFileDetails/v1/"),
            vec!["-X".into(), "POST".into(), "--data".into(), "itemcount=1&publishedfileids[0]=3482847628".into()],
        )
        .await
        .unwrap();
        println!("api: code={code} out={} err={err}", &body.chars().take(160).collect::<String>());
        assert_eq!(code, 0, "curl 失败：{err}");
        assert!(body.contains("Miside"), "接口返回不含目标标题：{}", &body[..body.len().min(200)]);

        // 3) 图片 CDN（HEAD 根路径，只看转发链是否通）
        let (code, body, err) = run_curl(
            "images.steamusercontent.com",
            &format!("https://images.steamusercontent.com:{port}/"),
            vec!["-o".into(), "NUL".into(), "-w".into(), "%{http_code}".into()],
        )
        .await
        .unwrap();
        println!("images: code={code} out={body} err={err}");
        assert_eq!(code, 0, "curl 失败：{err}");
        assert!(!body.is_empty() && body != "000", "图片 CDN 无响应：{body}");

        // 4) 非白名单域名连 TLS 都握不上手
        let (code, _body, err) = run_curl(
            "example.com",
            &format!("https://example.com:{port}/"),
            vec!["-o".into(), "NUL".into(), "-w".into(), "%{http_code}".into()],
        )
        .await
        .unwrap();
        println!("denied: code={code} err={}", err.lines().last().unwrap_or(""));
        assert_ne!(code, 0, "非白名单域名不应握手成功");

        let stats = running.stats.clone();
        println!(
            "stats: requests={} failures={}",
            stats.requests.load(Ordering::Relaxed),
            stats.failures.load(Ordering::Relaxed)
        );
        let _ = running.stop.send(());
        running.join.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strips_hop_by_hop_headers() {
        let mut headers = hyper::HeaderMap::new();
        headers.insert("connection", "keep-alive, x-custom-hop".parse().unwrap());
        headers.insert("keep-alive", "timeout=5".parse().unwrap());
        headers.insert("x-custom-hop", "1".parse().unwrap());
        headers.insert("host", "steamcommunity.com".parse().unwrap());
        headers.insert("user-agent", "test".parse().unwrap());
        let cleaned = clean_headers(&headers);
        assert!(cleaned.get("connection").is_none());
        assert!(cleaned.get("keep-alive").is_none());
        assert!(cleaned.get("x-custom-hop").is_none());
        assert_eq!(cleaned.get("host").unwrap(), "steamcommunity.com");
        assert_eq!(cleaned.get("user-agent").unwrap(), "test");
    }
}
