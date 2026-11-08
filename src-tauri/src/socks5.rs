//! SOCKS5 `UDP ASSOCIATE`（RFC 1928 / RFC 1929）：让 UDP 也能走代理。
//!
//! 为什么需要单独一套：SOCKS5 只用一个 TCP 连接做握手，签一张「UDP 中继票」，
//! 真正的数据报要自己套一层 SOCKS5 UDP 头（`RSV RSV FRAG ATYP ADDR PORT DATA`）
//! 发给中继地址。TCP 控制连接断开 = 代理撤销关联，所以它必须和 UDP socket 同生命周期。
//!
//! 用在服务器搜索上：A2S（27015）与 master（27011）都是裸 UDP，
//! HTTP 代理完全帮不上忙，只有这条路能把它们送出去。

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use crate::error::{AppError, AppResult};

/// 解析后的代理地址。`user` / `pass` 走 RFC 1929 用户名密码认证。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxySpec {
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub pass: Option<String>,
}

impl ProxySpec {
    /// 接受 `127.0.0.1:7897`、`socks5://127.0.0.1:7897`、
    /// `socks5://user:pass@127.0.0.1:7897`（也允许 `socks5h://`）。
    ///
    /// **必须带端口**：代理几乎不可能在 80 端口，少写端口基本就是漏打，
    /// 早报错比连上去超时强（和 `workshop::check_socks5` 一个约定）。
    pub fn parse(raw: &str) -> AppResult<Self> {
        let trimmed = raw.trim().trim_matches('"').trim();
        if trimmed.is_empty() {
            return Err(AppError::Proxy("地址为空".to_string()));
        }
        let lower = trimmed.to_ascii_lowercase();
        let rest = if let Some(r) = lower
            .strip_prefix("socks5://")
            .map(|_| &trimmed["socks5://".len()..])
        {
            r
        } else if let Some(r) = lower
            .strip_prefix("socks5h://")
            .map(|_| &trimmed["socks5h://".len()..])
        {
            r
        } else if trimmed.contains("://") {
            return Err(AppError::Proxy(format!(
                "UDP 转发只支持 socks5，例如 socks5://127.0.0.1:7897（收到的是 {trimmed}）"
            )));
        } else {
            trimmed
        };
        let rest = rest.trim_end_matches('/');

        // 账号密码只认最后一个 `@`，密码里允许出现 `@`
        let (auth, hostport) = match rest.rsplit_once('@') {
            Some((auth, host)) => (Some(auth), host),
            None => (None, rest),
        };
        let (user, pass) = match auth {
            Some(pair) => {
                let (u, p) = pair.split_once(':').unwrap_or((pair, ""));
                if u.is_empty() {
                    return Err(AppError::Proxy("账号为空".to_string()));
                }
                (Some(u.to_string()), Some(p.to_string()))
            }
            None => (None, None),
        };

        let (host, port) = if let Some(rest) = hostport.strip_prefix('[') {
            // [::1]:7897
            let (host, tail) = rest
                .split_once(']')
                .ok_or_else(|| AppError::Proxy(format!("IPv6 地址缺少右括号：{trimmed}")))?;
            let port = tail
                .strip_prefix(':')
                .ok_or_else(|| AppError::Proxy(format!("要写端口，例如 [::1]:7897（收到的是 {trimmed}）")))?;
            (host.to_string(), port)
        } else {
            let (host, port) = hostport.rsplit_once(':').ok_or_else(|| {
                AppError::Proxy(format!("要写端口，例如 127.0.0.1:7897（收到的是 {trimmed}）"))
            })?;
            (host.to_string(), port)
        };

        if host.is_empty() {
            return Err(AppError::Proxy(format!("缺少主机名：{trimmed}")));
        }
        let port: u16 = port
            .parse()
            .map_err(|_| AppError::Proxy(format!("端口不合法：{port}")))?;
        if port == 0 {
            return Err(AppError::Proxy("端口不能是 0".to_string()));
        }

        Ok(Self {
            host,
            port,
            user,
            pass,
        })
    }

    /// 日志里用的写法，密码打码
    pub fn label(&self) -> String {
        match self.user {
            Some(_) => format!("{}:***@{}:{}", self.user.as_deref().unwrap_or(""), self.host, self.port),
            None => format!("{}:{}", self.host, self.port),
        }
    }

    fn socket_addr(&self) -> AppResult<SocketAddr> {
        let mut list = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|e| AppError::Proxy(format!("解析代理地址 {} 失败：{e}", self.label())))?;
        list.next()
            .ok_or_else(|| AppError::Proxy(format!("代理地址没有可用 IP：{}", self.label())))
    }
}

/// 一条 UDP 转发通道：TCP 控制连接 + 本地 UDP socket + 中继地址。
pub struct UdpRelay {
    /// 控制连接。**不要**在读线程外关它：断开等于让代理撤销关联
    _ctrl: TcpStream,
    udp: UdpSocket,
    relay: SocketAddr,
    label: String,
}

impl UdpRelay {
    /// 握手并拿到中继地址。`timeout` 同时用于 TCP 连接和握手读超时。
    pub fn open(spec: &ProxySpec, timeout: Duration) -> AppResult<Self> {
        let proxy_addr = spec.socket_addr()?;
        // 先绑 UDP：请求里要告诉代理「我打算从这个地址发包」
        let udp = UdpSocket::bind("0.0.0.0:0")?;
        let local = udp.local_addr()?;

        let mut ctrl = TcpStream::connect_timeout(&proxy_addr, timeout).map_err(|e| {
            AppError::Proxy(format!("连不上 SOCKS5 代理 {}：{e}", spec.label()))
        })?;
        ctrl.set_read_timeout(Some(timeout))?;
        ctrl.set_write_timeout(Some(timeout))?;

        // 1) 打招呼：按有没有账号密码决定支持的方法
        let methods: &[u8] = if spec.user.is_some() {
            &[0x00, 0x02]
        } else {
            &[0x00]
        };
        let mut greeting = vec![0x05u8, methods.len() as u8];
        greeting.extend_from_slice(methods);
        ctrl.write_all(&greeting)?;
        let mut head = [0u8; 2];
        ctrl.read_exact(&mut head)?;
        if head[0] != 0x05 {
            return Err(AppError::Proxy("代理不是 SOCKS5（版本号不对）".to_string()));
        }
        match head[1] {
            0x00 => {}
            0x02 => {
                // RFC 1929：01 | ULEN | UNAME | PLEN | PASSWD
                let user = spec.user.clone().unwrap_or_default();
                let pass = spec.pass.clone().unwrap_or_default();
                let mut auth = vec![0x01u8, user.len() as u8];
                auth.extend_from_slice(user.as_bytes());
                auth.push(pass.len() as u8);
                auth.extend_from_slice(pass.as_bytes());
                ctrl.write_all(&auth)?;
                let mut reply = [0u8; 2];
                ctrl.read_exact(&mut reply)?;
                if reply[0] != 0x01 || reply[1] != 0x00 {
                    return Err(AppError::Proxy("代理拒绝了用户名/密码".to_string()));
                }
            }
            0xFF => {
                return Err(AppError::Proxy(
                    "代理不接受无认证连接（需要账号密码，写进地址：socks5://user:pass@host:port）"
                        .to_string(),
                ))
            }
            other => {
                return Err(AppError::Proxy(format!(
                    "代理要求不支持的认证方式（0x{other:02X}）"
                )))
            }
        }

        // 2) UDP ASSOCIATE：把本地 UDP 地址报给代理
        let mut request = vec![0x05u8, 0x03, 0x00];
        match local.ip() {
            IpAddr::V4(v4) => {
                request.push(0x01);
                request.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                request.push(0x04);
                request.extend_from_slice(&v6.octets());
            }
        }
        request.extend_from_slice(&local.port().to_be_bytes());
        ctrl.write_all(&request)?;

        let mut reply = [0u8; 4];
        ctrl.read_exact(&mut reply)?;
        if reply[0] != 0x05 {
            return Err(AppError::Proxy("代理返回了不认识的数据".to_string()));
        }
        if reply[1] != 0x00 {
            return Err(AppError::Proxy(format!(
                "代理拒绝 UDP 转发（错误码 0x{:02X}，多数是代理没开 UDP 或规则拦了）",
                reply[1]
            )));
        }
        let mut relay = read_addr(&mut ctrl, reply[3])?;
        // 中继常见回 0.0.0.0:port，意思是「就是我，从这个端口收发」
        if relay.ip().is_unspecified() {
            relay.set_ip(proxy_addr.ip());
        }
        udp.set_read_timeout(Some(timeout))?;

        Ok(Self {
            _ctrl: ctrl,
            udp,
            relay,
            label: spec.label(),
        })
    }

    pub fn relay_addr(&self) -> SocketAddr {
        self.relay
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> AppResult<()> {
        self.udp
            .set_read_timeout(timeout)
            .map_err(|e| AppError::other(format!("设置 UDP 超时失败：{e}")))
    }

    /// 把业务数据套上 SOCKS5 UDP 头发给中继
    pub fn send_to(&self, payload: &[u8], target: SocketAddr) -> AppResult<usize> {
        let mut packet = Vec::with_capacity(payload.len() + 22);
        packet.extend_from_slice(&[0x00, 0x00, 0x00]); // RSV ×2 + FRAG=0（不分片）
        match target.ip() {
            IpAddr::V4(ip) => {
                packet.push(0x01);
                packet.extend_from_slice(&ip.octets());
            }
            IpAddr::V6(ip) => {
                packet.push(0x04);
                packet.extend_from_slice(&ip.octets());
            }
        }
        packet.extend_from_slice(&target.port().to_be_bytes());
        packet.extend_from_slice(payload);
        self.udp.send_to(&packet, self.relay)?;
        Ok(payload.len())
    }

    /// 收一个包：剥掉 SOCKS5 UDP 头，返回（载荷长度, 来源地址）
    pub fn recv_from(&self, buf: &mut [u8]) -> AppResult<(usize, SocketAddr)> {
        let (n, _) = self.udp.recv_from(buf)?;
        let (header, from) = split_header(&buf[..n])?;
        let len = n - header;
        buf.copy_within(header..n, 0);
        Ok((len, from))
    }
}

/// 读一个 SOCKS5 地址（ATYP 已在外面读掉）
fn read_addr(stream: &mut TcpStream, atyp: u8) -> AppResult<SocketAddr> {
    match atyp {
        0x01 => {
            let mut raw = [0u8; 6];
            stream.read_exact(&mut raw)?;
            let ip = Ipv4Addr::new(raw[0], raw[1], raw[2], raw[3]);
            Ok(SocketAddr::new(
                IpAddr::V4(ip),
                u16::from_be_bytes([raw[4], raw[5]]),
            ))
        }
        0x04 => {
            let mut raw = [0u8; 18];
            stream.read_exact(&mut raw)?;
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&raw[..16]);
            let ip = Ipv6Addr::from(octets);
            Ok(SocketAddr::new(
                IpAddr::V6(ip),
                u16::from_be_bytes([raw[16], raw[17]]),
            ))
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len)?;
            let mut name = vec![0u8; len[0] as usize];
            stream.read_exact(&mut name)?;
            let mut port = [0u8; 2];
            stream.read_exact(&mut port)?;
            let host = String::from_utf8_lossy(&name).to_string();
            let mut list = (host.as_str(), u16::from_be_bytes(port))
                .to_socket_addrs()
                .map_err(|e| AppError::Proxy(format!("中继地址 {host} 解析失败：{e}")))?;
            list.next()
                .ok_or_else(|| AppError::Proxy(format!("中继地址 {host} 没有可用 IP")))
        }
        other => Err(AppError::Proxy(format!(
            "代理返回了不支持的地址类型（0x{other:02X}）"
        ))),
    }
}

/// 拆 SOCKS5 UDP 头，返回（头长度, 来源地址）
fn split_header(packet: &[u8]) -> AppResult<(usize, SocketAddr)> {
    if packet.len() < 4 {
        return Err(AppError::other("UDP 回包太短，不像 SOCKS5 封装"));
    }
    if packet[0] != 0x00 || packet[1] != 0x00 {
        return Err(AppError::other("UDP 回包的 RSV 不是 0，不是 SOCKS5 封装"));
    }
    if packet[2] != 0x00 {
        // FRAG 非 0 表示分片，我们从不主动分片，也就不拼
        return Err(AppError::other("UDP 回包被分片了（FRAG≠0），忽略"));
    }
    match packet[3] {
        0x01 => {
            if packet.len() < 10 {
                return Err(AppError::other("UDP 回包太短（IPv4 头不完整）"));
            }
            let ip = Ipv4Addr::new(packet[4], packet[5], packet[6], packet[7]);
            let port = u16::from_be_bytes([packet[8], packet[9]]);
            Ok((10, SocketAddr::new(IpAddr::V4(ip), port)))
        }
        0x04 => {
            if packet.len() < 22 {
                return Err(AppError::other("UDP 回包太短（IPv6 头不完整）"));
            }
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&packet[4..20]);
            let port = u16::from_be_bytes([packet[20], packet[21]]);
            Ok((22, SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port)))
        }
        0x03 => {
            let len = packet[4] as usize;
            let header = 5 + len + 2;
            if packet.len() < header {
                return Err(AppError::other("UDP 回包太短（域名头不完整）"));
            }
            // 来源是域名时拿不到 IP，只能给个 0.0.0.0 占位（A2S 只关心是不是目标地址）
            let port = u16::from_be_bytes([packet[header - 2], packet[header - 1]]);
            Ok((header, SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port)))
        }
        other => Err(AppError::other(format!(
            "UDP 回包的地址类型不认识（0x{other:02X}）"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_schemed() {
        let a = ProxySpec::parse("127.0.0.1:7897").unwrap();
        assert_eq!((a.host.as_str(), a.port), ("127.0.0.1", 7897));
        assert!(a.user.is_none());

        // `socks5h://` 是 curl 的叫法（主机名交给代理解析），顺手认一下
        let b = ProxySpec::parse("socks5h://proxy.example:1080").unwrap();
        assert_eq!((b.host.as_str(), b.port), ("proxy.example", 1080));
    }

    #[test]
    fn parses_credentials() {
        let p = ProxySpec::parse("socks5://me:p@ss@127.0.0.1:1080").unwrap();
        assert_eq!(p.user.as_deref(), Some("me"));
        // 密码里允许出现 @，只按最后一个 @ 切
        assert_eq!(p.pass.as_deref(), Some("p@ss"));
        assert_eq!(p.label(), "me:***@127.0.0.1:1080");
    }

    #[test]
    fn rejects_bad_input() {
        // 少端口：早报错，别等到连接超时
        assert!(ProxySpec::parse("127.0.0.1").is_err());
        // UDP 转发做不了 http 代理
        assert!(ProxySpec::parse("http://127.0.0.1:7890").is_err());
        assert!(ProxySpec::parse("127.0.0.1:0").is_err());
        assert!(ProxySpec::parse("  ").is_err());
    }

    #[test]
    fn strips_udp_header() {
        // 00 00 00 01 + 1.2.3.4:5678 + payload
        let mut packet = vec![0x00, 0x00, 0x00, 0x01, 1, 2, 3, 4, 0x16, 0x2E];
        packet.extend_from_slice(b"hello");
        let (header, from) = split_header(&packet).unwrap();
        assert_eq!(header, 10);
        assert_eq!(from.to_string(), "1.2.3.4:5678");
        assert_eq!(&packet[header..], b"hello");
    }

    #[test]
    fn rejects_fragments() {
        let packet = vec![0x00, 0x00, 0x01, 0x01, 1, 2, 3, 4, 0x00, 0x50];
        assert!(split_header(&packet).is_err());
    }
}
