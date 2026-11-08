//! 服务器搜索器：master server 列表 + A2S_INFO 查询。
//!
//! 全部走 UDP，不需要登录：
//! - master：`hl2master.steampowered.com:27011`（**Valve 已停用**，见 `MASTER_FALLBACK` 注释）；
//! - 状态：源引擎标准 A2S_INFO（`\xFF\xFF\xFF\xFFTSource Engine Query\0`），
//!   返回服务器名、地图、人数、VAC、密码等。
//!
//! 服务器可能先回一个 `0x41` 挑战包（新版反放大），收到后带挑战码重发一次。
//!
//! 配了 SOCKS5 时，所有 UDP 都走 `socks5::UdpRelay`（UDP ASSOCIATE）：
//! HTTP 代理对裸 UDP 无能为力，这条才是「UDP 被运营商拦掉」时的唯一出路。
//! 拿列表另有一条 HTTP 路：`browse_via_api`（Steam Web API，需要免费 key）。

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::socks5::{ProxySpec, UdpRelay};

const APP_ID: u16 = 550;
const MASTER_HOST: &str = "hl2master.steampowered.com:27011";
const A2S_INFO: &[u8] = b"\xFF\xFF\xFF\xFFTSource Engine Query\0";
/// 玩家列表请求：`FF FF FF FF 55` + 4 字节挑战码（第一次先发 FF FF FF FF 拿挑战）
const A2S_PLAYER: [u8; 5] = [0xFF, 0xFF, 0xFF, 0xFF, 0x55];
/// 服务器 cvar 列表请求：`FF FF FF FF 56` + 挑战码
const A2S_RULES: [u8; 5] = [0xFF, 0xFF, 0xFF, 0xFF, 0x56];

/* ---------------- UDP 通道：直连 / SOCKS5 UDP ASSOCIATE ---------------- */

/// 该走的 SOCKS5 代理：读「设置 → 网络代理」里的那份进程级配置（保存即生效）。
///
/// `None` 表示直连。地址解析不出来只留日志、不报错——UDP 直连还有机会通，
/// 不该因为用户手抖写错一个字符就整块功能不可用。
pub fn proxy_spec() -> Option<ProxySpec> {
    crate::workshop::resolve_socks5().and_then(|raw| match ProxySpec::parse(&raw) {
        Ok(spec) => Some(spec),
        Err(err) => {
            crate::logs::warn("servers", format!("SOCKS5 地址不可用，UDP 走直连：{err}"));
            None
        }
    })
}

/// 一次查询用的 UDP 通道：直连 socket，或者 SOCKS5 的中继。
enum Link {
    Direct(UdpSocket),
    Relay(UdpRelay),
}

impl Link {
    /// 配了 SOCKS5 就先试 UDP 关联；关联失败退回直连。
    ///
    /// 退回时一定打日志：用户配代理多半是因为直连不通，
    /// 悄悄换回直连只会让「还是搜不到」变得没法解释。
    fn open(timeout: Duration) -> AppResult<Self> {
        if let Some(spec) = proxy_spec() {
            match UdpRelay::open(&spec, timeout) {
                Ok(relay) => {
                    crate::logs::net(
                        "servers",
                        format!(
                            "UDP 走 SOCKS5 {} · 中继地址 {}",
                            relay.label(),
                            relay.relay_addr()
                        ),
                    );
                    return Ok(Link::Relay(relay));
                }
                Err(err) => {
                    crate::logs::warn(
                        "servers",
                        format!("SOCKS5 UDP 关联失败，这次改走直连 · {err}"),
                    );
                }
            }
        }
        Ok(Link::Direct(UdpSocket::bind("0.0.0.0:0")?))
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> AppResult<()> {
        match self {
            Link::Direct(socket) => {
                socket.set_read_timeout(timeout)?;
                Ok(())
            }
            Link::Relay(relay) => relay.set_read_timeout(timeout),
        }
    }

    fn send_to(&self, data: &[u8], target: SocketAddr) -> AppResult<usize> {
        match self {
            Link::Direct(socket) => Ok(socket.send_to(data, target)?),
            Link::Relay(relay) => relay.send_to(data, target),
        }
    }

    /// 收一个包，来源是剥掉 SOCKS5 头之后还原出来的。
    ///
    /// 返回 `io::Result`：上层靠 `ErrorKind::WouldBlock / TimedOut` 区分「超时」，
    /// 中继那套解析错误统一折成 `InvalidData` 带文案。
    fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        match self {
            Link::Direct(socket) => socket.recv_from(buf),
            Link::Relay(relay) => relay
                .recv_from(buf)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())),
        }
    }
}

/// 收一个包，且只要来自 `target` 的。
///
/// 直连时不再 `connect`（中继模式下没法 connect），所以理论上可能收到别人的包；
/// 这里最多跳过 16 个陌生来源，避免被无关流量拖到超时。
fn recv_from_target(
    link: &Link,
    target: SocketAddr,
    buf: &mut [u8],
) -> std::io::Result<(usize, SocketAddr)> {
    for _ in 0..16 {
        let (n, from) = link.recv_from(buf)?;
        if from == target {
            return Ok((n, from));
        }
        crate::logs::net("servers", format!("跳过非目标来源的 UDP 包 · {from}（目标 {target}）"));
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "收到的都是其他来源的包",
    ))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub addr: String,
    pub name: String,
    pub map: String,
    pub game: String,
    pub players: u32,
    pub max_players: u32,
    pub bots: u32,
    pub ping_ms: u64,
    pub vac: bool,
    pub password: bool,
    pub version: String,
    pub keywords: Option<String>,
    /// master 列表里带过来的信息（A2S 失败时也能显示地址）
    pub online: bool,
}

/// 服务器里的一个玩家（A2S_PLAYER）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerInfo {
    /// 服务器分配的槽位，通常是 0..players-1
    pub index: u8,
    pub name: String,
    /// 击杀数（L4D2 里是击杀，不是分数）
    pub score: i32,
    /// 已在线秒数
    pub duration: f32,
}

/// 一条服务器 cvar（A2S_RULES），例如 `mp_gamemode` = `coop`。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerRule {
    pub key: String,
    pub value: String,
}

/// 区域码：master server 用这个整数筛地理位置。
pub fn region_code(raw: &str) -> u8 {
    match raw.trim().to_ascii_lowercase().as_str() {
        "us-east" | "use" => 0x00,
        "us-west" | "usw" => 0x01,
        "sa" => 0x02,
        "eu" | "europe" => 0x03,
        "asia" => 0x04,
        "au" => 0x05,
        "me" => 0x06,
        "af" => 0x07,
        _ => 0xFF,
    }
}

/// 内置备选 master 地址：域名解析不出来时的兜底。
///
/// **这些 IP 现在也全都不响应了**（2026-11 实测：5 个 + 另外 7 个候选，直连与
/// SOCKS5 UDP 转发各试一遍，全部超时）。Valve 已经停用旧版 master 协议，
/// 列表只能从 Web API 拿。留着这份表是为了不把「万一某个网络里还能通」的可能性彻底焊死。
const MASTER_FALLBACK: &[&str] = &[
    "208.64.200.39:27011",
    "208.64.200.52:27011",
    "162.254.193.6:27011",
    "162.254.193.7:27011",
    "208.64.200.65:27011",
];

/// 向 master server 要一批服务器地址。
///
/// 一次请求最多回一批（通常 ≤ 2000 条），要更多就用最后一条地址当 `start` 继续翻页。
/// 域名解析在国内经常被污染/失效（`hl2master.steampowered.com` 现在 CNAME 到的名字
/// 连 8.8.8.8 都返回 NXDOMAIN），所以逐个候选试，谁先回算谁的。
pub fn master_list(region: u8, limit: usize) -> AppResult<Vec<SocketAddr>> {
    let candidates = master_candidates();
    if candidates.is_empty() {
        return Err(AppError::other("没有可用的 master server 地址"));
    }
    crate::logs::net(
        "servers",
        format!(
            "master 候选 {} 个 · region=0x{region:02X} · limit={limit}",
            candidates.len()
        ),
    );

    // 候选并行试：串行 4 个 × 2s 会让「搜索」先空转 8 秒，
    // 而这几个 master 通常是一起超时，并行只要 2 秒就能给出结论。
    let (tx, rx) = std::sync::mpsc::channel();
    for addr in candidates.iter().copied() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send((addr, master_list_at(region, limit, addr)));
        });
    }
    drop(tx);

    let mut last = String::from("master server 都没有响应");
    let deadline = Instant::now() + Duration::from_millis(2600);
    for _ in 0..candidates.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let Ok((addr, result)) = rx.recv_timeout(left) else {
            break;
        };
        match result {
            Ok(list) if !list.is_empty() => {
                crate::logs::info(
                    "servers",
                    format!("✓ master {addr} 返回 {} 个服务器地址", list.len()),
                );
                return Ok(list);
            }
            Ok(_) => {
                crate::logs::warn("servers", format!("master {addr} 回了空列表"));
                last = "master server 返回了空列表".to_string();
            }
            Err(err) => {
                crate::logs::warn("servers", format!("master {addr} 失败 · {err}"));
                last = err.to_string();
            }
        }
    }
    Err(AppError::other(last))
}

/// 域名解析单独拎出来，`master_list_at` 因此可以直连一个本地假 master 做离线测试。
fn resolve_master() -> AppResult<Vec<SocketAddr>> {
    // MASTER_HOST 是域名（hl2master.steampowered.com），必须先解析成 IP，
    // 直接 parse::<SocketAddr>() 只认字面量 IP，会报「地址无效」。
    crate::logs::net("servers", format!("→ DNS 解析 {MASTER_HOST}"));
    let started = Instant::now();
    let list: Vec<SocketAddr> = MASTER_HOST
        .to_socket_addrs()
        .map_err(|err| {
            crate::logs::error(
                "servers",
                format!("✗ DNS 解析失败 · {}ms · {err}", started.elapsed().as_millis()),
            );
            AppError::other(format!("解析 master server 域名失败: {err}"))
        })?
        .collect();
    if list.is_empty() {
        return Err(AppError::other("master server 域名没有解析到任何地址"));
    }
    crate::logs::net(
        "servers",
        format!(
            "← DNS {} · {}ms",
            list.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(" / "),
            started.elapsed().as_millis()
        ),
    );
    Ok(list)
}

/// 所有可尝试的 master 地址：先 DNS，再内置 IP。
fn master_candidates() -> Vec<SocketAddr> {
    let mut out: Vec<SocketAddr> = Vec::new();
    match resolve_master() {
        Ok(list) => out.extend(list),
        Err(err) => crate::logs::warn("servers", format!("{err}，改用内置 master 地址")),
    }
    for raw in MASTER_FALLBACK {
        if out.len() >= 4 {
            break;
        }
        if let Ok(addr) = raw.parse::<SocketAddr>() {
            if !out.contains(&addr) {
                out.push(addr);
            }
        }
    }
    out
}

/// 抓包预览：UDP 请求头是二进制，日志里同时给可读文本和 hex，方便对照协议。
fn packet_preview(buf: &[u8], max: usize) -> String {
    let shown = &buf[..buf.len().min(max)];
    let text: String = shown
        .iter()
        .map(|b| {
            if b.is_ascii_graphic() || *b == b' ' {
                *b as char
            } else {
                '.'
            }
        })
        .collect();
    let hex: Vec<String> = shown.iter().map(|b| format!("{b:02X}")).collect();
    format!("ascii=\"{text}\" hex=[{}]", hex.join(" "))
}

/// 同 [`master_list`]，但直接指定 master 地址（测试用）。
pub fn master_list_at(region: u8, limit: usize, master: SocketAddr) -> AppResult<Vec<SocketAddr>> {
    let mut out: Vec<SocketAddr> = Vec::new();
    let mut start = "0.0.0.0:0".to_string();
    // 单次 2s：连不上要尽快换下一个候选，5 个候选 × 3s 会让「搜索」转圈 15 秒
    let socket = Link::open(Duration::from_millis(1500))?;
    socket.set_read_timeout(Some(Duration::from_millis(2000)))?;

    for page in 0..8 {
        let mut request: Vec<u8> = Vec::with_capacity(64);
        request.push(0x31); // '1'
        request.push(region);
        request.extend_from_slice(start.as_bytes());
        request.push(0);
        request.extend_from_slice(format!("\\appid\\{APP_ID}").as_bytes());
        request.push(0);

        let sent = Instant::now();
        crate::logs::net(
            "servers",
            format!(
                "→ UDP {master} · 分页 #{} · {} 字节 · {}",
                page + 1,
                request.len(),
                packet_preview(&request, 40)
            ),
        );
        socket.send_to(&request, master)?;

        let mut buf = [0u8; 1400];
        let (n, from) = match recv_from_target(&socket, master, &mut buf) {
            Ok(value) => value,
            Err(err) if err.kind() == ErrorKind::WouldBlock || err.kind() == ErrorKind::TimedOut => {
                crate::logs::warn(
                    "servers",
                    format!("✗ {master} 2000ms 无响应（UDP 27011 被防火墙或运营商拦了）"),
                );
                if out.is_empty() {
                    return Err(AppError::other(format!(
                        "master server {master} 没有响应（UDP 27011 超时）"
                    )));
                }
                break;
            }
            Err(err) => return Err(AppError::other(format!("读取 master 响应失败: {err}"))),
        };
        crate::logs::net(
            "servers",
            format!(
                "← {from} · {n} 字节 · {}ms · 头部 {}",
                sent.elapsed().as_millis(),
                buf[..n.min(6)]
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        );

        let parsed = parse_master_packet(&buf[..n])?;
        if parsed.is_empty() {
            crate::logs::warn("servers", "master 回包解析出 0 个地址，停止翻页");
            break;
        }
        crate::logs::net(
            "servers",
            format!(
                "本页 {} 个地址，累计 {}/{}，首条 {}",
                parsed.len(),
                out.len(),
                limit,
                parsed.first().map(|a| a.to_string()).unwrap_or_default()
            ),
        );

        for addr in parsed {
            // 0.0.0.0:0 是结束标记
            if addr.ip().is_unspecified() && addr.port() == 0 {
                crate::logs::info("servers", format!("master 列表结束，共 {} 个地址", out.len()));
                return Ok(out);
            }
            out.push(addr);
            if out.len() >= limit {
                crate::logs::info("servers", format!("达到 limit={limit}，停止翻页"));
                return Ok(out);
            }
        }

        let last = out.last().copied().unwrap();
        start = format!("{}:{}", last.ip(), last.port());
    }

    Ok(out)
}

/// master 响应：`FF FF FF FF 66 0A` + 若干 6 字节地址（4 字节 IP + 2 字节端口，大端）。
pub fn parse_master_packet(buf: &[u8]) -> AppResult<Vec<SocketAddr>> {
    if buf.len() < 6 {
        return Err(AppError::other("master 响应太短"));
    }
    if buf[0..4] != [0xFF, 0xFF, 0xFF, 0xFF] || buf[4] != 0x66 || buf[5] != 0x0A {
        return Err(AppError::other(format!(
            "master 响应头不符（{:02X?}）",
            &buf[0..6]
        )));
    }
    let mut out = Vec::new();
    let mut pos = 6;
    while pos + 6 <= buf.len() {
        let ip = Ipv4Addr::new(buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]);
        let port = u16::from_be_bytes([buf[pos + 4], buf[pos + 5]]);
        pos += 6;
        out.push(SocketAddr::V4(SocketAddrV4::new(ip, port)));
    }
    Ok(out)
}

/// 查询单个服务器（A2S_INFO，带挑战重试）。
pub fn query(addr: &str, timeout: Duration) -> AppResult<ServerInfo> {
    let target: SocketAddr = parse_addr(addr)?;
    let socket = Link::open(timeout)?;
    socket.set_read_timeout(Some(timeout))?;

    let started = Instant::now();
    socket.send_to(A2S_INFO, target)?;
    let mut buf = [0u8; 4096];
    let n = match recv_from_target(&socket, target, &mut buf) {
        Ok((n, _from)) => n,
        Err(err) => {
            let reason = match err.kind() {
                ErrorKind::WouldBlock | ErrorKind::TimedOut => {
                    format!("{}ms 无响应", timeout.as_millis())
                }
                _ => err.to_string(),
            };
            crate::logs::warn("servers", format!("✗ A2S 探测失败 {target} · {reason}"));
            return Err(AppError::other(format!("{target} {reason}")));
        }
    };
    crate::logs::net(
        "servers",
        format!(
            "← A2S {target} · {n} 字节 · 类型 0x{:02X} · {}ms",
            buf[4],
            started.elapsed().as_millis()
        ),
    );

    // 挑战包：FF FF FF FF 41 + 4 字节挑战码
    if n >= 9 && buf[4] == 0x41 {
        let challenge = &buf[5..9];
        crate::logs::net(
            "servers",
            format!(
                "  {target} 要求挑战码 {}，带挑战码重发",
                challenge
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        );
        let mut request = A2S_INFO.to_vec();
        request.extend_from_slice(challenge);
        socket.send_to(&request, target)?;
        let n2 = recv_from_target(&socket, target, &mut buf)?.0;
        let info = parse_info(&buf[..n2], addr, started.elapsed())?;
        log_info(&info);
        return Ok(info);
    }

    let info = parse_info(&buf[..n], addr, started.elapsed())?;
    log_info(&info);
    Ok(info)
}

/// 收一个完整响应，处理 Source 的分片包。
///
/// 大响应（cvar 列表、满员玩家列表）会被拆成多个 UDP 包，头是 `FE FF FF FF`
/// + id + 总包数 + 序号 + 分片大小。只收第一个包会解析失败，所以这里攒齐再拼。
fn recv_message(socket: &Link, target: SocketAddr, buf: &mut [u8]) -> AppResult<Vec<u8>> {
    // 单包直接返回
    let n = recv_from_target(socket, target, buf)?.0;
    let packet = &buf[..n];
    if !(n >= 10 && packet[0] == 0xFE && packet[1..4] == [0xFF, 0xFF, 0xFF]) {
        return Ok(packet.to_vec());
    }

    let total = packet[8] as usize;
    let mut parts: Vec<Option<Vec<u8>>> = vec![None; total.max(1)];
    let mut filled = 0usize;

    let store = |packet: &[u8], parts: &mut Vec<Option<Vec<u8>>>, filled: &mut usize| {
        if packet.len() < 10 {
            return;
        }
        let number = packet[9] as usize;
        if number >= parts.len() || parts[number].is_some() {
            return;
        }
        // 新版协议在序号后面还有 2 字节「分片大小」，老版没有：用长度是否合理判断
        let header = if packet.len() >= 12 {
            let size = u16::from_le_bytes([packet[10], packet[11]]) as usize;
            if size >= 1024 && size <= 4096 {
                12
            } else {
                10
            }
        } else {
            10
        };
        parts[number] = Some(packet[header..].to_vec());
        *filled += 1;
    };

    store(packet, &mut parts, &mut filled);
    while filled < parts.len() {
        let n = recv_from_target(socket, target, buf)?.0;
        store(&buf[..n], &mut parts, &mut filled);
    }

    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(&part.unwrap_or_default());
    }
    crate::logs::net("servers", format!("分片响应已重组 · {} 片 · {} 字节", total, out.len()));
    Ok(out)
}

/// 查服内玩家（A2S_PLAYER，同样要过挑战码这一关）。
///
/// 有些服务器（尤其是开了插件/反作弊的）会直接不回应这个包，
/// 所以调用方要把它当成「可能为空」，不能因为拿不到玩家就认为整台服务器查不到。
pub fn query_players(addr: &str, timeout: Duration) -> AppResult<Vec<PlayerInfo>> {
    let target: SocketAddr = parse_addr(addr)?;
    let socket = Link::open(timeout)?;
    socket.set_read_timeout(Some(timeout))?;

    // 先要挑战码
    let mut request = A2S_PLAYER.to_vec();
    request.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    socket.send_to(&request, target)?;

    let mut buf = [0u8; 16384];
    let mut packet = recv_message(&socket, target, &mut buf)?;
    if packet.len() >= 9 && packet[4] == 0x41 {
        let challenge = packet[5..9].to_vec();
        request.truncate(A2S_PLAYER.len());
        request.extend_from_slice(&challenge);
        socket.send_to(&request, target)?;
        packet = recv_message(&socket, target, &mut buf)?;
    }

    let n = packet.len();
    let players = parse_players(&packet)?;
    crate::logs::net(
        "servers",
        format!(
            "← A2S_PLAYER {target} · {n} 字节 · {} 名玩家",
            players.len()
        ),
    );
    Ok(players)
}

/// A2S_PLAYER 响应：`FF FF FF FF 44` + 人数 + 每人（槽位 1B + 名字 + 击杀 4B + 在线秒数 4B）。
pub fn parse_players(buf: &[u8]) -> AppResult<Vec<PlayerInfo>> {
    if buf.len() < 6 || buf[0..4] != [0xFF, 0xFF, 0xFF, 0xFF] {
        return Err(AppError::other("服务器响应不是 A2S 格式"));
    }
    if buf[4] != 0x44 {
        return Err(AppError::other(format!(
            "服务器返回了非 PLAYER 包（0x{:02X}）",
            buf[4]
        )));
    }
    let mut reader = Reader::new(&buf[5..]);
    let count = reader.u8()?;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let index = reader.u8()?;
        let name = reader.cstr()?;
        let score = reader.i32()?;
        let duration = reader.f32()?;
        out.push(PlayerInfo {
            index,
            name,
            score,
            duration,
        });
    }
    Ok(out)
}

/// 查服务器 cvar（A2S_RULES）：游戏模式、难度、作弊开关这些都在这。
pub fn query_rules(addr: &str, timeout: Duration) -> AppResult<Vec<ServerRule>> {
    let target: SocketAddr = parse_addr(addr)?;
    let socket = Link::open(timeout)?;
    socket.set_read_timeout(Some(timeout))?;

    let mut request = A2S_RULES.to_vec();
    request.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    socket.send_to(&request, target)?;

    let mut buf = [0u8; 32768];
    let mut packet = recv_message(&socket, target, &mut buf)?;
    if packet.len() >= 9 && packet[4] == 0x41 {
        let challenge = packet[5..9].to_vec();
        request.truncate(A2S_RULES.len());
        request.extend_from_slice(&challenge);
        socket.send_to(&request, target)?;
        packet = recv_message(&socket, target, &mut buf)?;
    }

    let n = packet.len();
    let rules = parse_rules(&packet)?;
    crate::logs::net(
        "servers",
        format!("← A2S_RULES {target} · {n} 字节 · {} 条 cvar", rules.len()),
    );
    Ok(rules)
}

/// A2S_RULES 响应：`FF FF FF FF 45` + 条数（2 字节） + 若干「键   值  」。
pub fn parse_rules(buf: &[u8]) -> AppResult<Vec<ServerRule>> {
    if buf.len() < 7 || buf[0..4] != [0xFF, 0xFF, 0xFF, 0xFF] {
        return Err(AppError::other("服务器响应不是 A2S 格式"));
    }
    if buf[4] != 0x45 {
        return Err(AppError::other(format!(
            "服务器返回了非 RULES 包（0x{:02X}）",
            buf[4]
        )));
    }
    let mut reader = Reader::new(&buf[5..]);
    let count = reader.u16()?;
    let mut out = Vec::with_capacity(count as usize);
    // 有的服务器 count 撒谎（或者包里被截断），以实际能读出来的为准
    for _ in 0..count {
        let Ok(key) = reader.cstr() else { break };
        let Ok(value) = reader.cstr() else { break };
        out.push(ServerRule { key, value });
    }
    Ok(out)
}

/// 单台服务器的关键字段打一行，服务器搜索的问题基本看这几行就能定位。
fn log_info(info: &ServerInfo) {
    crate::logs::info(
        "servers",
        format!(
            "  {} · {} · {}/{} 人 · {} · {}ms{}",
            info.addr,
            info.map,
            info.players,
            info.max_players,
            info.name,
            info.ping_ms,
            if info.password { " · 有密码" } else { "" }
        ),
    );
}

pub fn parse_addr(raw: &str) -> AppResult<SocketAddr> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(AppError::InvalidPath("服务器地址为空".to_string()));
    }
    if let Ok(addr) = text.parse::<SocketAddr>() {
        return Ok(addr);
    }
    // 只给了 ip：默认 27015
    if let Ok(ip) = text.parse::<Ipv4Addr>() {
        return Ok(SocketAddr::V4(SocketAddrV4::new(ip, 27015)));
    }
    Err(AppError::InvalidPath(format!(
        "服务器地址格式应为 ip:端口，例如 1.2.3.4:27015（收到 {text}）"
    )))
}

/// 解析 A2S_INFO 响应。
pub fn parse_info(buf: &[u8], addr: &str, ping: Duration) -> AppResult<ServerInfo> {
    if buf.len() < 6 || buf[0..4] != [0xFF, 0xFF, 0xFF, 0xFF] {
        return Err(AppError::other("服务器响应不是 A2S 格式"));
    }
    if buf[4] != 0x49 {
        return Err(AppError::other(format!(
            "服务器返回了非 INFO 包（0x{:02X}）",
            buf[4]
        )));
    }

    let mut cur = Reader::new(&buf[6..]); // 跳过协议字节
    let name = cur.cstr()?;
    let map = cur.cstr()?;
    let _folder = cur.cstr()?;
    let game = cur.cstr()?;
    let app_id = cur.u16()?;
    let players = cur.u8()? as u32;
    let max_players = cur.u8()? as u32;
    let bots = cur.u8()? as u32;
    let _server_type = cur.u8()?;
    let _environment = cur.u8()?;
    let visibility = cur.u8()?;
    let vac = cur.u8()? != 0;

    // The Ship 单独多了 3 个字节
    if app_id == 2400 {
        let _ = cur.u8();
        let _ = cur.u8();
        let _ = cur.u8();
    }

    let version = cur.cstr().unwrap_or_default();
    let mut keywords = None;
    if let Ok(edf) = cur.u8() {
        if edf & 0x80 != 0 {
            let _ = cur.u16();
        }
        if edf & 0x10 != 0 {
            let _ = cur.u64();
        }
        if edf & 0x40 != 0 {
            let _ = cur.u16();
            let _ = cur.cstr();
        }
        if edf & 0x20 != 0 {
            keywords = cur.cstr().ok().filter(|s| !s.is_empty());
        }
    }

    Ok(ServerInfo {
        addr: addr.to_string(),
        name,
        map,
        game,
        players,
        max_players,
        bots,
        ping_ms: ping.as_millis() as u64,
        vac,
        password: visibility != 0,
        version,
        keywords,
        online: true,
    })
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn u8(&mut self) -> AppResult<u8> {
        let v = *self
            .buf
            .get(self.pos)
            .ok_or_else(|| AppError::other("A2S 数据被截断"))?;
        self.pos += 1;
        Ok(v)
    }

    fn u16(&mut self) -> AppResult<u16> {
        let slice = self
            .buf
            .get(self.pos..self.pos + 2)
            .ok_or_else(|| AppError::other("A2S 数据被截断"))?;
        self.pos += 2;
        Ok(u16::from_le_bytes([slice[0], slice[1]]))
    }

    fn u64(&mut self) -> AppResult<u64> {
        let mut bytes = [0u8; 8];
        for (i, slot) in bytes.iter_mut().enumerate() {
            *slot = *self
                .buf
                .get(self.pos + i)
                .ok_or_else(|| AppError::other("A2S 数据被截断"))?;
        }
        self.pos += 8;
        Ok(u64::from_le_bytes(bytes))
    }

    fn i32(&mut self) -> AppResult<i32> {
        Ok(self.u16()? as i32 | ((self.u16()? as i32) << 16))
    }

    fn f32(&mut self) -> AppResult<f32> {
        Ok(f32::from_bits(self.i32()? as u32))
    }

    fn cstr(&mut self) -> AppResult<String> {
        let start = self.pos;
        while self.pos < self.buf.len() && self.buf[self.pos] != 0 {
            self.pos += 1;
        }
        if self.pos >= self.buf.len() {
            return Err(AppError::other("A2S 字符串没有结束符"));
        }
        let text = String::from_utf8_lossy(&self.buf[start..self.pos]).into_owned();
        self.pos += 1;
        Ok(text)
    }
}

/// 并发查询一批地址（最多 `threads` 个线程），失败的直接丢掉。
pub fn query_many(addrs: &[SocketAddr], threads: usize) -> Vec<ServerInfo> {
    if addrs.is_empty() {
        return Vec::new();
    }
    let list: Arc<Vec<SocketAddr>> = Arc::new(addrs.to_vec());
    let out = Arc::new(Mutex::new(Vec::new()));
    let cursor = Arc::new(AtomicUsize::new(0));
    let failed = Arc::new(AtomicUsize::new(0));
    let workers = threads.clamp(1, 32).min(addrs.len());
    crate::logs::net(
        "servers",
        format!(
            "并发查询 {} 台服务器 · {} 线程 · 超时 1200ms",
            addrs.len(),
            workers
        ),
    );

    let mut handles = Vec::new();
    for _ in 0..workers {
        let list = Arc::clone(&list);
        let out = Arc::clone(&out);
        let cursor = Arc::clone(&cursor);
        let failed = Arc::clone(&failed);
        handles.push(std::thread::spawn(move || loop {
            let index = cursor.fetch_add(1, Ordering::Relaxed);
            let Some(addr) = list.get(index).copied() else {
                return;
            };
            let text = format!("{}:{}", addr.ip(), addr.port());
            if let Ok(info) = query(&text, Duration::from_millis(1200)) {
                if let Ok(mut items) = out.lock() {
                    items.push(info);
                }
            } else {
                failed.fetch_add(1, Ordering::Relaxed);
            }
        }));
    }
    for handle in handles {
        let _ = handle.join();
    }

    let mut result = match Arc::try_unwrap(out) {
        Ok(mutex) => mutex.into_inner().unwrap_or_default(),
        Err(shared) => shared.lock().map(|g| g.clone()).unwrap_or_default(),
    };
    result.sort_by(|a, b| {
        b.players
            .cmp(&a.players)
            .then_with(|| a.ping_ms.cmp(&b.ping_ms))
    });
    crate::logs::info(
        "servers",
        format!(
            "查询完成：{} 台在线 / {} 台无响应",
            result.len(),
            failed.load(Ordering::Relaxed)
        ),
    );
    result
}

/// 搜索：优先用 master server，拿不到（域名失效/UDP 被拦）时用 Steam Web API。
pub fn browse(region: &str, limit: usize, api_key: Option<&str>) -> AppResult<Vec<ServerInfo>> {
    let cap = limit.clamp(1, 400);
    crate::logs::info(
        "servers",
        format!("开始搜索 · region={region} · limit={cap}"),
    );
    // 有 key 就先走 API：master 那套（27011）Valve 已经下线了
    // （域名 NXDOMAIN、十几个老 IP 全部无响应，直连和经代理都一样），
    // 先试 master 只会白等 2 秒。
    let key = api_key.map(str::trim).filter(|k| !k.is_empty());
    if let Some(key) = key {
        match browse_via_api(key, region, cap) {
            Ok(list) if !list.is_empty() => return Ok(list),
            Ok(_) => crate::logs::warn("servers", "Web API 返回了空列表，退回 master 路径"),
            Err(err) => crate::logs::warn("servers", format!("Web API 失败，退回 master 路径：{err}")),
        }
    }
    let master = master_list(region_code(region), cap);
    let addrs = match master {
        Ok(addrs) => addrs,
        Err(err) => {
            crate::logs::warn("servers", format!("master 路径失败：{err}"));
            let via = if proxy_spec().is_some() {
                "这次已经经 SOCKS5（UDP ASSOCIATE）转出去了，也还是没响应"
            } else {
                "这次是直连；填了 SOCKS5 代理会改走 UDP 转发"
            };
            return Err(AppError::other(format!(
                "{err}\n\nValve 的旧版 master 协议（hl2master:27011）已经停用：\
                 域名不再解析，公开的 master IP 也全部不响应，{via}。\n\
                 现在能拿到列表的路子只有一条：到「设置 → 服务器」填一个免费的 \
                 Steam Web API key（HTTPS，可走代理）。\
                 单台服务器仍然可以直接查：在下面的输入框填 ip:port。"
            )));
        }
    };
    if addrs.is_empty() {
        return Err(AppError::other("master server 没有返回任何 L4D2 服务器"));
    }
    let list = query_many(&addrs, 16);
    if list.is_empty() {
        return Err(AppError::other(
            "拿到了服务器地址，但一个都没回应（UDP 27015 可能被防火墙拦了）",
        ));
    }
    Ok(list)
}

/* ---------------- Steam Web API 路径（HTTP 代理可用） ---------------- */

const SERVER_LIST_API: &str =
    "https://api.steampowered.com/IGameServersService/GetServerList/v1/";

/// 用 `IGameServersService/GetServerList` 拿服务器：走 HTTPS，能被 HTTP 代理转发，
/// 适合 UDP 端口被运营商拦掉的网络。需要免费申请的 Web API key。
pub fn browse_via_api(key: &str, region: &str, limit: usize) -> AppResult<Vec<ServerInfo>> {
    // 过滤串：只要 L4D2；区域用 master 的区域码（255 = 全部）
    let code = region_code(region);
    let mut filter = format!("\\appid\\{APP_ID}");
    if code != 0xFF {
        filter.push_str(&format!("\\region\\{code}"));
    }
    let url = format!(
        "{SERVER_LIST_API}?key={key}&filter={}&limit={}",
        urlencode(&filter),
        limit.clamp(1, 5000)
    );

    let agent = api_agent()?;
    crate::logs::net("servers", "→ 请求服务器列表（HTTPS 接口）");
    crate::logs::net("servers", format!("  入参 · filter={filter} · limit={limit}"));
    let started = Instant::now();
    let resp = agent.get(&url).call().map_err(|err| {
        crate::logs::warn("servers", format!("✗ GetServerList 失败 · {err}"));
        match err {
            ureq::Error::Status(403, _) => AppError::other(
                "Steam 拒绝了这个 API key（403）。确认 key 是从 steamcommunity.com/dev/apikey 申请的",
            ),
            other => AppError::other(format!("请求 Steam 接口失败: {other}")),
        }
    })?;
    let status = resp.status();
    let text = resp.into_string().unwrap_or_default();
    crate::logs::net(
        "servers",
        format!(
            "← {status} · {}ms · {} 字节",
            started.elapsed().as_millis(),
            text.len()
        ),
    );

    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| AppError::other(format!("Steam 返回格式异常: {e}")))?;
    let servers = json
        .pointer("/response/servers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    crate::logs::info("servers", format!("接口返回 {} 台服务器", servers.len()));
    if servers.is_empty() {
        return Err(AppError::other(
            "Steam 接口没有返回服务器。可能是这个 key 还没生效，或区域筛选太窄（试试「全部」）",
        ));
    }

    // API 不给延迟，靠 A2S 补：能通就用 A2S 的实时数据，不通就用接口数据（延迟显示为 —）
    let mut addrs: Vec<SocketAddr> = Vec::new();
    for item in &servers {
        if let Some(addr) = item.get("addr").and_then(|v| v.as_str()) {
            if let Ok(parsed) = parse_addr(addr) {
                addrs.push(parsed);
            }
        }
    }
    let live = query_many(&addrs, 24);
    let mut by_addr: std::collections::HashMap<String, ServerInfo> = live
        .into_iter()
        .map(|info| (info.addr.clone(), info))
        .collect();

    let mut out: Vec<ServerInfo> = Vec::new();
    for item in &servers {
        let addr = item
            .get("addr")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if addr.is_empty() {
            continue;
        }
        if let Some(info) = by_addr.remove(&addr) {
            out.push(info);
            continue;
        }
        out.push(ServerInfo {
            addr: addr.clone(),
            name: item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("(未知服务器)")
                .to_string(),
            map: item
                .get("map")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            game: item
                .get("gamedir")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            players: item.get("players").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
            max_players: item
                .get("max_players")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32,
            bots: item.get("bots").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
            ping_ms: 0,
            vac: item.get("secure").and_then(|v| v.as_bool()).unwrap_or(false),
            password: false,
            version: item
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            keywords: item
                .get("gametype")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            online: true,
        });
    }
    out.sort_by(|a, b| {
        b.players
            .cmp(&a.players)
            .then_with(|| {
                let pa = if a.ping_ms == 0 { u64::MAX } else { a.ping_ms };
                let pb = if b.ping_ms == 0 { u64::MAX } else { b.ping_ms };
                pa.cmp(&pb)
            })
    });
    crate::logs::info(
        "servers",
        format!(
            "最终 {} 台（{} 台拿到实时延迟）",
            out.len(),
            out.iter().filter(|s| s.ping_ms > 0).count()
        ),
    );
    Ok(out)
}

/// 只用来打 HTTPS 的 agent：连接超时短，整体宽松一点（接口偶尔慢）。
///
/// 代理优先级：设置里显式填的 SOCKS5 → HTTP 代理 / 系统代理。
/// SOCKS5 更"底层"，很多机场只开 SOCKS5 而不给 HTTP 端口。
fn api_agent() -> AppResult<ureq::Agent> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .user_agent("SafeRoom/0.1 (L4D2 mod manager)");
    if let Some(raw) = crate::workshop::resolve_socks5() {
        crate::logs::net("servers", format!("使用 SOCKS5 代理：{}", mask_credentials(&raw)));
        let proxy = ureq::Proxy::new(&raw)
            .map_err(|e| AppError::Proxy(format!("SOCKS5 地址无法解析（{raw}）：{e}")))?;
        builder = builder.proxy(proxy);
    } else if let Some(raw) = crate::workshop::resolve_proxy(None)? {
        crate::logs::net("servers", format!("使用 HTTP 代理：{raw}"));
        if let Ok(proxy) = ureq::Proxy::new(&raw) {
            builder = builder.proxy(proxy);
        }
    }
    Ok(builder.build())
}

/// 日志里别把 `socks5://user:pass@host` 的密码打出来。
fn mask_credentials(raw: &str) -> String {
    match (raw.find("://"), raw.rfind('@')) {
        (Some(scheme_end), Some(at)) if at > scheme_end => {
            format!("{}://***@{}", &raw[..scheme_end], &raw[at + 1..])
        }
        _ => raw.to_string(),
    }
}

/// 极简百分号编码：过滤串里有反斜杠和空格，不编码会被服务器当参数截断。
fn urlencode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 3);
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_filter_for_query_string() {
        // 反斜杠必须编码，否则服务器会把 \appid\550 当成两个参数
        assert_eq!(urlencode("\\appid\\550"), "%5Cappid%5C550");
        assert_eq!(urlencode("a b"), "a%20b");
        assert_eq!(urlencode("AZaz09-_.~"), "AZaz09-_.~");
    }

    #[test]
    fn parses_master_packet() {
        let mut packet = vec![0xFF, 0xFF, 0xFF, 0xFF, 0x66, 0x0A];
        packet.extend_from_slice(&[1, 2, 3, 4, 0x69, 0x87]); // 1.2.3.4:27015
        packet.extend_from_slice(&[0, 0, 0, 0, 0, 0]); // 结束标记
        let addrs = parse_master_packet(&packet).unwrap();
        assert_eq!(addrs.len(), 2);
        assert_eq!(addrs[0].to_string(), "1.2.3.4:27015");
        assert!(addrs[1].ip().is_unspecified());
    }

    #[test]
    fn parses_a2s_info() {
        let mut payload: Vec<u8> = vec![0xFF, 0xFF, 0xFF, 0xFF, 0x49, 0x11];
        for s in ["我的服务器", "c1m1_hotel", "left4dead2", "Left 4 Dead 2"] {
            payload.extend_from_slice(s.as_bytes());
            payload.push(0);
        }
        payload.extend_from_slice(&550u16.to_le_bytes());
        payload.extend_from_slice(&[8, 16, 2]); // players, max, bots
        payload.extend_from_slice(&[b'd', b'l']); // server type, environment
        payload.extend_from_slice(&[0, 1]); // visibility, vac
        payload.extend_from_slice(b"2.2.3.4\0");
        payload.push(0x20); // EDF: keywords
        payload.extend_from_slice(b"hard,coop\0");

        let info = parse_info(&payload, "1.2.3.4:27015", Duration::from_millis(42)).unwrap();
        assert_eq!(info.name, "我的服务器");
        assert_eq!(info.map, "c1m1_hotel");
        assert_eq!(info.players, 8);
        assert_eq!(info.max_players, 16);
        assert_eq!(info.bots, 2);
        assert!(!info.password);
        assert!(info.vac);
        assert_eq!(info.keywords.as_deref(), Some("hard,coop"));
        assert_eq!(info.ping_ms, 42);
    }

    #[test]
    fn rejects_bad_addresses() {
        assert!(parse_addr("").is_err());
        assert!(parse_addr("nope").is_err());
        assert_eq!(
            parse_addr("1.2.3.4").unwrap().to_string(),
            "1.2.3.4:27015"
        );
        assert_eq!(
            parse_addr("1.2.3.4:27016").unwrap().to_string(),
            "1.2.3.4:27016"
        );
    }

    /// 走真实 UDP 的 master 查询：本机起一个假 master，校验请求格式和响应解析。
    /// 外网 master 经常连不上（DNS 被拦、UDP 被墙），只测解析函数等于没测协议。
    #[test]
    fn master_query_over_udp() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let master = server.local_addr().unwrap();

        let fake = std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let (n, from) = server.recv_from(&mut buf).unwrap();
            let request = &buf[..n];
            assert_eq!(request[0], 0x31, "首字节应该是 '1'");
            assert_eq!(request[1], 0x04, "区域码应该原样带上");
            assert_eq!(request[2], b'0', "start 地址紧跟区域码");
            let text = String::from_utf8_lossy(request);
            assert!(text.contains("\\appid\\550"), "必须过滤 L4D2：{text}");

            let mut reply = vec![0xFF, 0xFF, 0xFF, 0xFF, 0x66, 0x0A];
            reply.extend_from_slice(&[1, 2, 3, 4, 0x69, 0x87]); // 1.2.3.4:27015
            reply.extend_from_slice(&[5, 6, 7, 8, 0x1F, 0x90]); // 5.6.7.8:8080
            reply.extend_from_slice(&[0, 0, 0, 0, 0, 0]); // 结束标记
            server.send_to(&reply, from).unwrap();
        });

        let list = master_list_at(0x04, 10, master).unwrap();
        fake.join().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].to_string(), "1.2.3.4:27015");
        assert_eq!(list[1].to_string(), "5.6.7.8:8080");
    }

    /// A2S_INFO 的挑战重试：先回 0x41，客户端带挑战码重发，第二包才是 INFO。
    #[test]
    fn reassembles_split_rules_over_udp() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();

        let fake = std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let (_, from) = server.recv_from(&mut buf).unwrap();
            server
                .send_to(&[0xFF, 0xFF, 0xFF, 0xFF, 0x41, 0x01, 0x02, 0x03, 0x04], from)
                .unwrap();
            let (n2, from2) = server.recv_from(&mut buf).unwrap();
            assert_eq!(&buf[n2 - 4..n2], &[0x01, 0x02, 0x03, 0x04]);

            // 造一个 6 条 cvar 的完整响应，再拆成 3 个分片包
            let mut payload: Vec<u8> = vec![0xFF, 0xFF, 0xFF, 0xFF, 0x45];
            payload.extend_from_slice(&6u16.to_le_bytes());
            for i in 0..6 {
                payload.extend_from_slice(format!("cvar_{i}").as_bytes());
                payload.push(0);
                payload.extend_from_slice(format!("val_{i}").as_bytes());
                payload.push(0);
            }
            let chunk = payload.len().div_ceil(3);
            let chunks: Vec<&[u8]> = payload.chunks(chunk).collect();
            for (index, part) in chunks.iter().enumerate() {
                let mut packet: Vec<u8> = vec![0xFE, 0xFF, 0xFF, 0xFF];
                packet.extend_from_slice(&7i32.to_le_bytes()); // 分片 id
                packet.push(chunks.len() as u8); // 总片数
                packet.push(index as u8); // 当前序号
                packet.extend_from_slice(&1248u16.to_le_bytes()); // 分片大小
                packet.extend_from_slice(part);
                server.send_to(&packet, from2).unwrap();
            }
        });

        let rules = query_rules(&addr.to_string(), Duration::from_secs(3)).unwrap();
        fake.join().unwrap();
        assert_eq!(rules.len(), 6, "分片应该被拼回完整的 6 条");
        assert_eq!(rules[5].key, "cvar_5");
        assert_eq!(rules[5].value, "val_5");
    }

    #[test]
    fn parses_rules_packet() {
        let mut packet: Vec<u8> = vec![0xFF, 0xFF, 0xFF, 0xFF, 0x45];
        packet.extend_from_slice(&3u16.to_le_bytes());
        for (k, v) in [
            ("mp_gamemode", "coop"),
            ("sv_cheats", "0"),
            ("hostname", "安全屋"),
        ] {
            packet.extend_from_slice(k.as_bytes());
            packet.push(0);
            packet.extend_from_slice(v.as_bytes());
            packet.push(0);
        }
        let rules = parse_rules(&packet).unwrap();
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].key, "mp_gamemode");
        assert_eq!(rules[0].value, "coop");
        assert_eq!(rules[2].value, "安全屋");

        // 条数撒谎时不能 panic
        let mut broken: Vec<u8> = vec![0xFF, 0xFF, 0xFF, 0xFF, 0x45];
        broken.extend_from_slice(&9u16.to_le_bytes());
        broken.extend_from_slice(b"only\0one\0");
        assert_eq!(parse_rules(&broken).unwrap().len(), 1);
    }

    #[test]
    fn a2s_player_list_over_udp() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();

        let fake = std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let (n, from) = server.recv_from(&mut buf).unwrap();
            assert_eq!(buf[4], 0x55, "第一次应该发 A2S_PLAYER（0x55）");
            assert_eq!(n, 9);
            server
                .send_to(&[0xFF, 0xFF, 0xFF, 0xFF, 0x41, 0xAA, 0xBB, 0xCC, 0xDD], from)
                .unwrap();

            let (n2, from2) = server.recv_from(&mut buf).unwrap();
            assert_eq!(&buf[n2 - 4..n2], &[0xAA, 0xBB, 0xCC, 0xDD], "应带挑战码重发");

            let mut packet: Vec<u8> = vec![0xFF, 0xFF, 0xFF, 0xFF, 0x44, 2];
            // 玩家 1：名字里有中文，验证按字节读到   为止
            packet.push(0);
            packet.extend_from_slice("橙子".as_bytes());
            packet.push(0);
            packet.extend_from_slice(&42i32.to_le_bytes());
            packet.extend_from_slice(&12.5f32.to_le_bytes());
            // 玩家 2
            packet.push(1);
            packet.extend_from_slice(b"Bill\0");
            packet.extend_from_slice(&7i32.to_le_bytes());
            packet.extend_from_slice(&3.0f32.to_le_bytes());
            server.send_to(&packet, from2).unwrap();
        });

        let players = query_players(&addr.to_string(), Duration::from_secs(3)).unwrap();
        fake.join().unwrap();
        assert_eq!(players.len(), 2);
        assert_eq!(players[0].name, "橙子");
        assert_eq!(players[0].score, 42);
        assert!((players[0].duration - 12.5).abs() < 0.01);
        assert_eq!(players[1].name, "Bill");
        assert_eq!(players[1].index, 1);
    }

    #[test]
    fn a2s_challenge_then_info_over_udp() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();

        let fake = std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let (n, from) = server.recv_from(&mut buf).unwrap();
            assert!(n > 6, "第一次应该是 A2S_INFO 请求");
            server
                .send_to(&[0xFF, 0xFF, 0xFF, 0xFF, 0x41, 0x11, 0x22, 0x33, 0x44], from)
                .unwrap();

            let (n2, from2) = server.recv_from(&mut buf).unwrap();
            let retry = &buf[..n2];
            assert_eq!(&retry[n2 - 4..], &[0x11, 0x22, 0x33, 0x44], "应带上挑战码重发");

            let mut info: Vec<u8> = vec![0xFF, 0xFF, 0xFF, 0xFF, 0x49, 0x11];
            for s in ["SafeRoom Test", "c2m1_highway", "left4dead2", "Left 4 Dead 2"] {
                info.extend_from_slice(s.as_bytes());
                info.push(0);
            }
            info.extend_from_slice(&550u16.to_le_bytes());
            info.extend_from_slice(&[6, 8, 0]); // players, max, bots
            info.extend_from_slice(&[b'd', b'l']); // type, environment
            info.extend_from_slice(&[0, 1]); // visibility, vac
            info.extend_from_slice(b"2.2.3.4\0");
            info.push(0x00); // 没有 EDF
            server.send_to(&info, from2).unwrap();
        });

        let info = query(&addr.to_string(), Duration::from_secs(3)).unwrap();
        fake.join().unwrap();
        assert_eq!(info.name, "SafeRoom Test");
        assert_eq!(info.map, "c2m1_highway");
        assert_eq!((info.players, info.max_players), (6, 8));
        assert!(!info.password);
        assert!(info.vac);
        assert_eq!(info.addr, addr.to_string());
    }
}
