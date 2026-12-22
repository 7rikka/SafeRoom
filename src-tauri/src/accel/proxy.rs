//! 本机加速代理（HTTP 正向代理，只供本程序自己的 ureq 客户端使用）。
//!
//! 客户端把本机代理设为 `http://127.0.0.1:<端口>` 后发来 `CONNECT host:443`：
//! - 白名单内的 Steam 域名：本地用自签根证书即时签发叶子证书并终止 TLS，
//!   读完 HTTP 请求再转发到上游。上游优先用优选 IP 池里的 Akamai 边缘节点
//!   （统一以 `steamstore-a.akamaihd.net` 作 SNI，站点由 Host 头选择），池子
//!   不可用再走 DoH / 系统 DNS 直连（先空 SNI、失败换真实域名 SNI），仍失败
//!   且配置了全局 HTTP 代理时经代理兜底。证书链只校验有效性不校验主机名。
//! - 白名单外的域名：只做普通 TCP 隧道转发（更新检查、服务器列表中转、网络探针等），
//!   配置了全局 HTTP 代理就经它出去，否则直连；不终止 TLS、不看内容。
//!
//! 不改 hosts、不占 443、不安装系统根证书，因此对浏览器 / Steam 客户端 / 其他应用零影响。

use std::collections::HashMap;
use std::convert::Infallible;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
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

/// 代理运行参数：上游出口（全局 HTTP 代理地址）可为空，为空就直连上游。
///
/// 用共享槽位而不是启动时定死的值：全局代理和 Steam 浏览加速是两项独立设置，
/// 加速运行期间用户仍可切换全局代理，下一次建连就按新值走。
#[derive(Clone, Debug, Default)]
pub struct ProxyConfig {
    /// 完整的上游 HTTP 代理地址，可带 `user:pass@`；空表示直连上游。
    pub upstream_proxy: Arc<RwLock<Option<String>>>,
}

impl ProxyConfig {
    /// 当前生效的上游 HTTP 代理地址。
    pub fn upstream(&self) -> Option<String> {
        self.upstream_proxy.read().ok().and_then(|guard| guard.clone())
    }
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

/// 按 SNI 从预签发的证书表里挑一张（只签白名单域名）。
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

/// 启动本机正向代理；`port` 传 0 由系统分配空闲端口，实际端口见返回值。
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
        .map_err(|e| crate::AppError::other(format!("监听本机加速端口失败：{e}")))?;
    let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);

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
                        serve_forward_client(stream, acceptor, ctx).await;
                    });
                }
            }
        }
    });

    Ok(RunningProxy { port: actual_port, stop: stop_tx, join, stats })
}

/// 读一个 HTTP 请求头（到 `\r\n\r\n` 为止）；逐字节读避免把后续 TLS/隧道数据吞掉。
async fn read_request_head(stream: &mut TcpStream) -> Option<String> {
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    loop {
        match tokio::time::timeout(Duration::from_secs(10), stream.read(&mut byte)).await {
            Ok(Ok(1)) => {
                buf.push(byte[0]);
                if buf.len() >= 4 && &buf[buf.len() - 4..] == b"\r\n\r\n" {
                    break;
                }
                if buf.len() > 16 * 1024 {
                    return None;
                }
            }
            _ => return None,
        }
    }
    String::from_utf8(buf).ok()
}

async fn write_connect_established(stream: &mut TcpStream) -> std::io::Result<()> {
    stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await?;
    stream.flush().await
}

async fn write_http_error(stream: &mut TcpStream, status: u16, msg: &str) {
    let reason = match status {
        400 => "Bad Request",
        403 => "Forbidden",
        405 => "Method Not Allowed",
        502 => "Bad Gateway",
        _ => "Error",
    };
    let body = msg.as_bytes();
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.flush().await;
}

/// 一条客户端连接：读首个请求行，CONNECT 白名单域名走 TLS 终止 + 转发，
/// 其余域名只做透明隧道。
async fn serve_forward_client(mut stream: TcpStream, acceptor: TlsAcceptor, ctx: Arc<AppCtx>) {
    let Some(head) = read_request_head(&mut stream).await else {
        return;
    };
    let first = head.split("\r\n").next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if !method.eq_ignore_ascii_case("CONNECT") {
        let _ = write_http_error(&mut stream, 405, "Steam 浏览加速只转发 HTTPS 请求").await;
        return;
    }
    let Some((raw_host, port)) = split_authority(target) else {
        let _ = write_http_error(&mut stream, 400, "CONNECT 目标格式无效").await;
        return;
    };
    let Some(host) = rules::normalize_host(&raw_host) else {
        let _ = write_http_error(&mut stream, 400, "CONNECT 目标域名无效").await;
        return;
    };
    if port == 443 && rules::is_allowed(&host) {
        if write_connect_established(&mut stream).await.is_err() {
            return;
        }
        let tls = match tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream)).await
        {
            Ok(Ok(tls)) => tls,
            Ok(Err(err)) => {
                ctx.stats.failures.fetch_add(1, Ordering::Relaxed);
                crate::logs::warn("accel", format!("本地 TLS 握手失败（{host}）：{err}"));
                return;
            }
            Err(_) => {
                ctx.stats.failures.fetch_add(1, Ordering::Relaxed);
                return;
            }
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
        return;
    }

    // 白名单外的域名：不解密、不改写，普通 TCP 隧道直达（经设置里的上游代理或直连）
    ctx.stats.requests.fetch_add(1, Ordering::Relaxed);
    let upstream = match tunnel_connect(&host, port, &ctx).await {
        Ok(conn) => conn,
        Err(err) => {
            ctx.stats.failures.fetch_add(1, Ordering::Relaxed);
            let msg = format!("Steam 浏览加速转发 {host}:{port} 失败：{err}");
            crate::logs::warn("accel", msg.clone());
            write_http_error(&mut stream, 502, &msg).await;
            return;
        }
    };
    if write_connect_established(&mut stream).await.is_err() {
        return;
    }
    let mut upstream = upstream;
    let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
}

fn split_authority(target: &str) -> Option<(String, u16)> {
    let (host, port) = target.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    if host.is_empty() || port == 0 || host.contains(['[', ']']) {
        return None;
    }
    Some((host.trim_end_matches('.').to_string(), port))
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
            text_response(StatusCode::BAD_GATEWAY, &format!("Steam 浏览加速转发失败：{err}"))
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
        return Ok(text_response(StatusCode::FORBIDDEN, "Steam 浏览加速：缺少有效的 Host"));
    };
    if !rules::is_allowed(&host) {
        return Ok(text_response(
            StatusCode::FORBIDDEN,
            &format!("Steam 浏览加速：{host} 不在加速域名白名单内"),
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

/// Akamai 边缘入口的伪装 SNI。
///
/// 优选 IP 池里的节点都是 Akamai 边缘；实测用这个 SNI 能把白名单里的全部
/// Steam 域名（商店 / 社区 / API / 图片等）路由到正确站点，站点由加密后的
/// Host 头决定，上游证书只校验链不校验主机名（[`ChainOnlyVerifier`]）。
const AKAMAI_SNI: &str = "steamstore-a.akamaihd.net";

struct UpstreamConn {
    host: String,
    sender: client_http1::SendRequest<ProxyBody>,
}

/// 连到上游：白名单 Steam 域名优先走优选 IP 池（Akamai 边缘 + 伪装 SNI），
/// 池子不可用就按 DoH / 系统 DNS 直连，再不行且配置了全局 HTTP 代理就走代理兜底。
async fn connect_upstream(host: &str, ctx: &AppCtx) -> Result<UpstreamConn, BoxError> {
    let mut last_err: Option<BoxError> = None;

    // 1) 优选 IP 池：Steam 浏览加速开启后由 cdn_ip 模块自动拉取并测速维护
    if let Some(pool) = crate::cdn_ip::current_pool() {
        for (idx, target) in pool.candidates(4) {
            let addr = SocketAddr::new(target.ip, 443);
            let tcp = match tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(addr)).await {
                Ok(Ok(stream)) => stream,
                Ok(Err(e)) => {
                    pool.mark_bad(idx);
                    last_err = Some(Box::new(e));
                    continue;
                }
                Err(_) => {
                    pool.mark_bad(idx);
                    last_err = Some("连接优选节点超时".into());
                    continue;
                }
            };
            let tls = match tls_handshake(tcp, AKAMAI_SNI, ctx.upstream.with_sni.clone()).await {
                Ok(stream) => stream,
                Err(err) => {
                    last_err = Some(err);
                    continue;
                }
            };
            match http_handshake(tls, host).await {
                Ok(conn) => {
                    pool.mark_good(idx);
                    return Ok(conn);
                }
                Err(err) => last_err = Some(err),
            }
        }
    }

    // 2) 直连：DoH / 系统 DNS 解析，先不带 SNI 握手、失败再带真实域名 SNI 重试
    match connect_direct(host, ctx).await {
        Ok(conn) => return Ok(conn),
        Err(err) => {
            if last_err.is_none() {
                last_err = Some(err);
            }
        }
    }

    // 3) 兜底：全局 HTTP 代理开启时经它建立隧道
    if let Some(proxy) = ctx.cfg.upstream() {
        match connect_via_proxy(&proxy, host, 443).await {
            Ok(tcp) => match tls_handshake(tcp, host, ctx.upstream.blank.clone()).await {
                Ok(tls) => {
                    if let Ok(conn) = http_handshake(tls, host).await {
                        return Ok(conn);
                    }
                }
                Err(_) => {
                    // 有些代理 / 边缘不接受空 SNI：重新建隧道带真实 SNI 再试一次
                    if let Ok(tcp2) = connect_via_proxy(&proxy, host, 443).await {
                        if let Ok(tls2) = tls_handshake(tcp2, host, ctx.upstream.with_sni.clone()).await {
                            if let Ok(conn) = http_handshake(tls2, host).await {
                                return Ok(conn);
                            }
                        }
                    }
                }
            },
            Err(err) => {
                if last_err.is_none() {
                    last_err = Some(err);
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| format!("连接 {host} 上游失败").into()))
}

/// 直接连上游（不经过全局 HTTP 代理）：先空白 SNI，失败再带真实域名 SNI 重试。
async fn connect_direct(host: &str, ctx: &AppCtx) -> Result<UpstreamConn, BoxError> {
    let tcp = tcp_direct(host, 443, ctx).await?;
    let tls = match tls_handshake(tcp, host, ctx.upstream.blank.clone()).await {
        Ok(stream) => stream,
        Err(_) => {
            // 有些边缘节点不接受空 SNI：换一条连接，带真实域名再试一次
            let tcp2 = tcp_direct(host, 443, ctx).await?;
            tls_handshake(tcp2, host, ctx.upstream.with_sni.clone()).await?
        }
    };
    http_handshake(tls, host).await
}

type UpstreamTlsStream = tokio_rustls::client::TlsStream<TcpStream>;

async fn tls_handshake(
    tcp: TcpStream,
    sni: &str,
    config: Arc<ClientConfig>,
) -> Result<UpstreamTlsStream, BoxError> {
    let server_name = ServerName::try_from(sni.to_string())?;
    let connector = TlsConnector::from(config);
    match tokio::time::timeout(Duration::from_secs(8), connector.connect(server_name, tcp)).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(e)) => Err(format!("连接上游 TLS 失败：{e}").into()),
        Err(_) => Err("连接上游 TLS 超时".into()),
    }
}

async fn http_handshake(tls: UpstreamTlsStream, host: &str) -> Result<UpstreamConn, BoxError> {
    let (sender, connection) = client_http1::handshake(TokioIo::new(tls)).await?;
    tokio::spawn(async move {
        // 连接任务只负责驱动读写；连接断了对端请求会从 send_request 报错回来
        let _ = connection.await;
    });
    Ok(UpstreamConn { host: host.to_string(), sender })
}

/// 连到目标主机的指定端口：配置了全局代理就经代理 CONNECT，否则直连（DoH 解析优先）。
async fn tunnel_connect(host: &str, port: u16, ctx: &AppCtx) -> Result<TcpStream, BoxError> {
    if let Some(proxy) = ctx.cfg.upstream() {
        return connect_via_proxy(&proxy, host, port).await;
    }
    tcp_direct(host, port, ctx).await
}

/// 不走代理，直接解析并连接目标主机（逐个尝试解析出的 IP）。
async fn tcp_direct(host: &str, port: u16, ctx: &AppCtx) -> Result<TcpStream, BoxError> {
    let ips = resolve_host(host, ctx).await;
    if ips.is_empty() {
        return Err(format!("解析 {host} 的地址失败").into());
    }
    let mut last_err: Option<BoxError> = None;
    for ip in ips.into_iter().take(6) {
        let addr = SocketAddr::new(ip, port);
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
    let proxy = ctx.cfg.upstream();
    let resolved = tokio::task::spawn_blocking(move || doh_resolve_blocking(&doh_host, proxy.as_deref()))
        .await
        .unwrap_or_default();

    let ips = if resolved.is_empty() {
        // DoH 不通时退回系统 DNS；只取公网地址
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
    // 走不经 Steam 浏览加速的直通 agent，避免解析自己的上游时绕回本机代理
    let agent = match crate::workshop::direct_http_agent(proxy) {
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

async fn connect_via_proxy(proxy_url: &str, host: &str, port: u16) -> Result<TcpStream, BoxError> {
    let parsed = parse_http_proxy(proxy_url)?;
    let mut stream = tokio::time::timeout(
        Duration::from_secs(8),
        TcpStream::connect((parsed.host.as_str(), parsed.port)),
    )
    .await
    .map_err(|_| "连接上游代理超时")?
    .map_err(|e| format!("连接上游代理失败：{e}"))?;

    let mut req = format!(
        "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\nProxy-Connection: Keep-Alive\r\n"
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

    #[test]
    fn parses_connect_authority() {
        assert_eq!(
            split_authority("steamcommunity.com:443"),
            Some(("steamcommunity.com".to_string(), 443))
        );
        assert_eq!(
            split_authority("api.steampowered.com.:8443"),
            Some(("api.steampowered.com".to_string(), 8443))
        );
        assert!(split_authority("steamcommunity.com").is_none());
        assert!(split_authority("host:abc").is_none());
        assert!(split_authority("[::1]:443").is_none());
    }

    /// 真机冒烟（默认忽略）：用 curl 经本地正向代理访问 Steam。
    ///
    /// 运行：设置 SAFEROOM_TEST_PROXY=http://127.0.0.1:<端口>（本机已配的上游代理，可空），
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
        let running = start_proxy(
            0,
            authority.clone(),
            ProxyConfig { upstream_proxy: Arc::new(RwLock::new(upstream)) },
        )
            .await
            .unwrap();
        let port = running.port;
        tokio::time::sleep(Duration::from_millis(150)).await;

        let run_curl = |url: &str, extra: Vec<String>| {
            let pem = pem.clone();
            let url = url.to_string();
            tokio::task::spawn_blocking(move || {
                let mut cmd = Command::new("curl");
                for key in [
                    "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy",
                ] {
                    cmd.env_remove(key);
                }
                cmd.args([
                    "--proxy",
                    &format!("http://127.0.0.1:{port}"),
                    "--ssl-no-revoke",
                    "--cacert",
                    &pem.to_string_lossy(),
                    "-sS",
                    "--max-time",
                    "25",
                ]);
                cmd.args(&extra);
                cmd.arg(&url);
                let out = cmd.output().expect("run curl");
                (
                    out.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&out.stdout).into_owned(),
                    String::from_utf8_lossy(&out.stderr).into_owned(),
                )
            })
        };

        // 1) 社区工坊页（HTML）
        let (code, body, err) = run_curl(
            "https://steamcommunity.com/sharedfiles/filedetails/?id=3482847628",
            vec!["-o".into(), "NUL".into(), "-w".into(), "%{http_code} %{size_download}".into()],
        )
        .await
        .unwrap();
        println!("community: code={code} out={body} err={err}");
        assert_eq!(code, 0, "curl 失败：{err}");
        assert!(body.starts_with("200 "), "社区页状态异常：{body} / {err}");

        // 2) Steam Web API（POST 表单）
        let (code, body, err) = run_curl(
            "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
            vec!["-X".into(), "POST".into(), "--data".into(), "itemcount=1&publishedfileids[0]=3482847628".into()],
        )
        .await
        .unwrap();
        println!("api: code={code} out={} err={err}", &body.chars().take(160).collect::<String>());
        assert_eq!(code, 0, "curl 失败：{err}");
        assert!(body.contains("Miside"), "接口返回不含目标标题：{}", &body[..body.len().min(200)]);

        // 3) 图片 CDN（GET 根路径，只看转发链是否通）
        let (code, body, err) = run_curl(
            "https://images.steamusercontent.com/",
            vec!["-o".into(), "NUL".into(), "-w".into(), "%{http_code}".into()],
        )
        .await
        .unwrap();
        println!("images: code={code} out={body} err={err}");
        assert_eq!(code, 0, "curl 失败：{err}");
        assert!(!body.is_empty() && body != "000", "图片 CDN 无响应：{body}");

        // 4) 非白名单域名只走隧道：不信任本地 CA 就会证书校验失败（不会看到本地签发的证书）
        let (code, _body, err) = run_curl(
            "https://example.com/",
            vec!["-o".into(), "NUL".into(), "-w".into(), "%{http_code}".into()],
        )
        .await
        .unwrap();
        println!("tunnel: code={code} err={}", err.lines().last().unwrap_or(""));
        assert_ne!(code, 0, "非白名单域名不应被本地 CA 解密");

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
