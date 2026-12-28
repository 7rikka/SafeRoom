//! Steam 浏览加速：本机回环 HTTP 正向代理（对应主线 `accel/` 的简化实现）。
//!
//! 只接本程序自己的 HTTP 请求，不改 hosts / 系统代理、不占 443、不需要管理员权限。
//! 开启后 `net::agent` 把出口指到 `127.0.0.1:<随机端口>`，本代理对白名单 Steam 域名
//! 做 CONNECT 隧道转发（优先经已配置的全局 HTTP 代理，否则直连），并统计请求与失败数。
//!
//! 与主线差异：主线还用自签 CA 终止 TLS 以把白名单域名钉到优选 CDN IP；这里为保持
//! 依赖精简，只做透明隧道，IP 优选仍由 `cdn.rs` 的下载出口承担。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 只接管 Steam 网页、接口、社区、工坊与静态图片这些 HTTPS 域名。
pub const DOMAINS: &[&str] = &[
    "steamcommunity.com",
    "www.steamcommunity.com",
    "store.steampowered.com",
    "api.steampowered.com",
    "login.steampowered.com",
    "help.steampowered.com",
    "checkout.steampowered.com",
    "partner.steampowered.com",
    "media.steampowered.com",
    "community.akamai.steamstatic.com",
    "community.cloudflare.steamstatic.com",
    "store.akamai.steamstatic.com",
    "store.cloudflare.steamstatic.com",
    "cdn.cloudflare.steamstatic.com",
    "clan.cloudflare.steamstatic.com",
    "shared.cloudflare.steamstatic.com",
    "avatars.akamai.steamstatic.com",
    "avatars.steamstatic.com",
    "steamcommunity-a.akamaihd.net",
    "steamcdn-a.akamaihd.net",
    "steamuserimages-a.akamaihd.net",
    "images.steamusercontent.com",
    "cdn.steamusercontent.com",
];

pub fn is_allowed(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let h = h.split(':').next().unwrap_or(&h).trim_end_matches('.');
    DOMAINS.iter().any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
#[derive(Clone, Debug)]
pub struct Status {
    pub running: bool,
    pub port: u16,
    pub started_at: Option<u64>,
    pub requests: u64,
    pub failures: u64,
    pub error: Option<String>,
}

struct Runtime {
    port: u16,
    stop: Arc<AtomicBool>,
    requests: Arc<AtomicU64>,
    failures: Arc<AtomicU64>,
    started_at: u64,
}

static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
static UPSTREAM: Mutex<Option<String>> = Mutex::new(None);

pub fn set_upstream(url: Option<String>) {
    if let Ok(mut g) = UPSTREAM.lock() {
        *g = url;
    }
}

pub fn proxy_url() -> Option<String> {
    RUNTIME
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|r| format!("http://127.0.0.1:{}", r.port)))
}

pub fn status() -> Status {
    let guard = RUNTIME.lock().ok();
    match guard.as_ref().and_then(|g| g.as_ref()) {
        Some(r) if !r.stop.load(Ordering::Relaxed) => Status {
            running: true,
            port: r.port,
            started_at: Some(r.started_at),
            requests: r.requests.load(Ordering::Relaxed),
            failures: r.failures.load(Ordering::Relaxed),
            error: None,
        },
        _ => Status {
            running: false,
            port: 0,
            started_at: None,
            requests: 0,
            failures: 0,
            error: None,
        },
    }
}

pub fn start() -> Result<Status, String> {
    if status().running {
        return Ok(status());
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("启动本机加速代理失败：{e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("设置代理监听失败：{e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let requests = Arc::new(AtomicU64::new(0));
    let failures = Arc::new(AtomicU64::new(0));
    let started_at = crate::data::now_millis();
    let (stop_t, req_t, fail_t) = (stop.clone(), requests.clone(), failures.clone());
    std::thread::spawn(move || {
        while !stop_t.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((client, _)) => {
                    let _ = client.set_nonblocking(false);
                    req_t.fetch_add(1, Ordering::Relaxed);
                    let f = fail_t.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = handle(client) {
                            let _ = e;
                            f.fetch_add(1, Ordering::Relaxed);
                        }
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break,
            }
        }
    });
    if let Ok(mut g) = RUNTIME.lock() {
        *g = Some(Runtime {
            port,
            stop,
            requests,
            failures,
            started_at,
        });
    }
    Ok(status())
}

pub fn stop() {
    if let Ok(mut g) = RUNTIME.lock() {
        if let Some(r) = g.take() {
            r.stop.store(true, Ordering::Relaxed);
        }
    }
}

/// 读一行 CRLF 请求头，返回首行与其余头（含 Proxy-Authorization）。
fn read_head(stream: &mut TcpStream) -> std::io::Result<(String, String)> {
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while buf.len() < 16 * 1024 {
        let n = stream.read(&mut byte)?;
        if n == 0 {
            break;
        }
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("").to_owned();
    Ok((first, text))
}

fn upstream_addr(url: &str) -> Option<(String, String)> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let (authority, _) = rest.split_once('/').unwrap_or((rest, ""));
    let (hostport, auth) = match authority.rsplit_once('@') {
        Some((a, hp)) => (hp, Some(a)),
        None => (authority, None),
    };
    let hostport = if hostport.contains(':') {
        hostport.to_owned()
    } else {
        format!("{hostport}:80")
    };
    let proxy_auth = auth.map(|a| {
        format!(
            "Proxy-Authorization: Basic {}\r\n",
            base64_encode(a.as_bytes())
        )
    });
    Some((hostport, proxy_auth.unwrap_or_default()))
}

fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn pump(a: &mut TcpStream, b: &mut TcpStream) -> std::io::Result<()> {
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = a.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        b.write_all(&buf[..n])?;
    }
}

fn handle(mut client: TcpStream) -> std::io::Result<()> {
    let (first, head) = read_head(&mut client)?;
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let target = parts.next().unwrap_or("");
    let hostport = if method == "CONNECT" {
        target.to_owned()
    } else if let Some(rest) = target.strip_prefix("http://") {
        rest.split('/').next().unwrap_or("").to_owned()
    } else {
        return Err(std::io::Error::other("不支持的请求格式"));
    };
    let host = hostport.split(':').next().unwrap_or("").to_owned();
    if host.is_empty() || !is_allowed(&host) || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
        return Err(std::io::Error::other("域名不在加速白名单里"));
    }
    let upstream = UPSTREAM.lock().ok().and_then(|g| g.clone());
    let mut server = if let Some((addr, auth)) = upstream.as_deref().and_then(upstream_addr) {
        let mut s = TcpStream::connect(&addr)?;
        let connect = format!("CONNECT {hostport} HTTP/1.1\r\nHost: {hostport}\r\n{auth}\r\n");
        s.write_all(connect.as_bytes())?;
        let (line, _) = read_head(&mut s)?;
        if !line.contains(" 200") {
            return Err(std::io::Error::other("上游代理拒绝连接"));
        }
        s
    } else {
        let addr = (host.as_str(), hostport.rsplit_once(':').map(|(_, p)| p.parse::<u16>().unwrap_or(443)).unwrap_or(443))
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| std::io::Error::other("解析 Steam 域名失败"))?;
        TcpStream::connect_timeout(&addr, Duration::from_secs(12))?
    };
    let _ = server.set_read_timeout(None);
    if method == "CONNECT" {
        client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    } else {
        let mut plain = head.clone();
        if let Some(pos) = plain.find("\r\n\r\n") {
            plain.truncate(pos + 4);
        }
        server.write_all(plain.as_bytes())?;
    }
    let mut c2 = client.try_clone()?;
    let mut s2 = server.try_clone()?;
    let t1 = std::thread::spawn(move || pump(&mut client, &mut server));
    let t2 = std::thread::spawn(move || pump(&mut s2, &mut c2));
    let _ = t1.join();
    let _ = t2.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist() {
        assert!(is_allowed("steamcommunity.com"));
        assert!(is_allowed("images.steamusercontent.com"));
        assert!(!is_allowed("example.com"));
        assert!(!is_allowed("127.0.0.1"));
    }
}
