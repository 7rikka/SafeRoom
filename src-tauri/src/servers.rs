//! 服务器搜索器：列表按请求模式取，单台信息走 A2S。
//!
//! - 列表：匿名模式 `GET https://server.l4d2game.workers.dev/servers?region=`
//!   （自建 Worker，见 `server-api/worker.js`；Steam 的 key 在它那边，客户端不带）；
//!   自带 Key 模式直连 `IGameServersService/GetServerList/v1/`，带上用户的 Key。
//!   两条路共用后面的屏蔽规则与 A2S 处理。旧的 master 协议（`hl2master:27011`）
//!   Valve 已经停用，只在下面留了实现与单测。
//! - 状态：源引擎标准 A2S_INFO（`\xFF\xFF\xFF\xFFTSource Engine Query\0`），走裸 UDP，
//!   返回服务器名、地图、人数、VAC、密码等。
//!
//! 服务器可能先回一个 `0x41` 挑战包（新版反放大），收到后带挑战码重发一次。

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::settings::ServerBlock;

const APP_ID: u16 = 550;
const MASTER_HOST: &str = "hl2master.steampowered.com:27011";
const A2S_INFO: &[u8] = b"\xFF\xFF\xFF\xFFTSource Engine Query\0";
/// 玩家列表请求：`FF FF FF FF 55` + 4 字节挑战码（第一次先发 FF FF FF FF 拿挑战）
const A2S_PLAYER: [u8; 5] = [0xFF, 0xFF, 0xFF, 0xFF, 0x55];
/// 服务器 cvar 列表请求：`FF FF FF FF 56` + 挑战码
const A2S_RULES: [u8; 5] = [0xFF, 0xFF, 0xFF, 0xFF, 0x56];

/* ---------------- UDP 通道 ---------------- */

/// A2S 查询用的 UDP 通道。
///
/// 以前这里会在配了 SOCKS5 时换成 UDP ASSOCIATE 中继；那条配置项已经删掉了
/// （搜列表改走中转接口，不再需要客户端自己想办法出网），所以只剩直连。
/// 包一层是让上层调用点保持 `link.send_to / recv_from` 的形状，改动面小。
struct Link(UdpSocket);

impl Link {
    fn open() -> AppResult<Self> {
        Ok(Link(UdpSocket::bind("0.0.0.0:0")?))
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> AppResult<()> {
        self.0.set_read_timeout(timeout)?;
        Ok(())
    }

    fn send_to(&self, data: &[u8], target: SocketAddr) -> AppResult<usize> {
        Ok(self.0.send_to(data, target)?)
    }

    fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        self.0.recv_from(buf)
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
    /// 服务器类型（A2S 原始字符）：`d` 专用 / `l` 监听 / `p` SourceTV
    pub dedicated: String,
    /// 服务器系统（A2S 原始字符）：`l` Linux / `w` Windows / `m` Mac
    pub os: String,
    pub keywords: Option<String>,
    /// 本次是否真的用 A2S 问过这台服。
    ///
    /// 列表有几千台，不可能每台都等 UDP 回应，所以只探其中一部分。`ping_ms == 0`
    /// 分两种情况：`pinged == false` 是**没问**（界面显示「—」），`pinged == true`
    /// 是**问了没人应**（界面显示「无响应」）。不分开的话，没探测的服务器会被
    /// 当成死服，用户会以为列表全是死的。
    pub pinged: bool,
    /// master 列表里带过来的信息（A2S 失败时也能显示地址）
    pub online: bool,
    /// 命中的屏蔽规则（`None` = 正常显示）。
    ///
    /// 被挡的服务器**仍然返回**给前端，只是带着这条规则：直接在后端丢掉的话，
    /// 「黑名单」页签就没东西可看，用户也说不清自己为什么搜不到某台服。
    pub blocked_by: Option<ServerBlock>,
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
#[allow(dead_code)]
const MASTER_FALLBACK: &[&str] = &[
    "208.64.200.39:27011",
    "208.64.200.52:27011",
    "162.254.193.6:27011",
    "162.254.193.7:27011",
    "208.64.200.65:27011",
];

/// 向 master server 要一批服务器地址。
///
/// **搜索已经不走这里了**（列表改从中转接口取，见 `SERVER_RELAY`），但实现和单测
/// 留着：`master_list_at` 是本机起假 master 测 UDP 报文格式的锚点，删掉就只剩
/// A2S 那半边有协议级测试。下同——带 `#[allow(dead_code)]` 的几个都是这个原因。
///
/// 一次请求最多回一批（通常 ≤ 2000 条），要更多就用最后一条地址当 `start` 继续翻页。
/// 域名解析在国内经常被污染/失效（`hl2master.steampowered.com` 现在 CNAME 到的名字
/// 连 8.8.8.8 都返回 NXDOMAIN），所以逐个候选试，谁先回算谁的。
#[allow(dead_code)]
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
#[allow(dead_code)]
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
#[allow(dead_code)]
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
#[allow(dead_code)]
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
#[allow(dead_code)]
pub fn master_list_at(region: u8, limit: usize, master: SocketAddr) -> AppResult<Vec<SocketAddr>> {
    let mut out: Vec<SocketAddr> = Vec::new();
    let mut start = "0.0.0.0:0".to_string();
    // 单次 2s：连不上要尽快换下一个候选，5 个候选 × 3s 会让「搜索」转圈 15 秒
    let socket = Link::open()?;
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
#[allow(dead_code)]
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
    let socket = Link::open()?;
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
            if (1024..=4096).contains(&size) {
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
    let socket = Link::open()?;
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
    let socket = Link::open()?;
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

/// A2S_RULES 响应：`FF FF FF FF 45` + 条数（2 字节） + 若干「键 \0 值 \0」。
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
    // 这两个字段是原始字符，直接留着，界面上再翻成人话（d/l/p、l/w/m）
    let dedicated = cur.u8().map(|b| (b as char).to_string()).unwrap_or_default();
    let os = cur.u8().map(|b| (b as char).to_string()).unwrap_or_default();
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
        dedicated,
        os,
        keywords,
        pinged: true,
        online: true,
        // A2S 只回服务器自身的信息，屏蔽规则由 browse 在合并后统一判
        blocked_by: None,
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

/* ---------------- 服务器列表（中转接口） ---------------- */

/// 列表来自自建的 Cloudflare Worker（源码在 `server-api/worker.js`）。
///
/// 为什么不在客户端直连 Steam：`IGameServersService/GetServerList` 必须带 key，
/// key 放客户端等于每台设备都得自己申请、还会明文躺在 settings.json 里。中转只在
/// Secret 里存一份，客户端连 key 都不用知道；它的 UA 白名单只放行本程序。
///
/// 旧的 master 协议（`hl2master:27011`）Valve 已经停用（域名不解析、老 IP 全部
/// 无响应），所以这里没有「master 兜底」这条路：中转打不通就直接报错，报错里
/// 说清楚该动哪个开关，别让人对着「搜不到」自己猜。
pub(crate) const SERVER_RELAY: &str = "https://server.l4d2game.workers.dev/servers";

/// 自带 Key 模式的直连接口。Key 只作为 query 参数传，**绝不打印拼好的 URL**。
pub(crate) const SERVER_API_URL: &str =
    "https://api.steampowered.com/IGameServersService/GetServerList/v1/";

/// Worker 一次给多少条：**不由客户端决定**，它固定向 Steam 要满 10000 条。
///
/// Steam `GetServerList` 单次响应上限是 **10000** 条（再多只能像 smsq 那样按
/// filter 拆多次请求）。既然拿满是免费的，客户端就没有「只要 200 条」的理由——
/// 少一个参数，也少一种「怎么才这么点服」的误判。
pub const FETCH_LIMIT: usize = 10_000;

/// 拿实时数据（A2S）的预算：只测在线人数最多的前 N 台。
///
/// 为什么不全测：一次全量有 8000 台，24 线程 + 1200ms 超时也要 400 秒，
/// 而列表里一大半是不响应的死服，全测等于把「搜索」按十分钟转一次圈。
/// 排序本身已经按人数降序，所以先测头部就等于「先测你会点进去的那些」。
const PING_BUDGET: usize = 200;

/// 搜服务器：按模式取列表 → 剔掉被屏蔽的 → A2S 补实时延迟。
///
/// 没有 `limit` 参数：两条路都固定返回最多 10000 条（Steam 的单次硬上限），
/// 客户端只告诉它「哪个区域」。`api_key` 有值就是自带 Key 模式。
pub fn browse(
    region: &str,
    via_proxy: bool,
    proxy: Option<&str>,
    blocks: &[ServerBlock],
    api_key: Option<&str>,
) -> AppResult<Vec<ServerInfo>> {
    let code = region_code(region);
    crate::logs::info(
        "servers",
        format!(
            "开始搜索 · region={region}({code}) · 走代理={} · 启用规则 {} 条",
            if via_proxy { "是" } else { "否" },
            blocks.iter().filter(|b| b.enabled).count()
        ),
    );

    if let Some(key) = api_key {
        return browse_direct(code, via_proxy, proxy, blocks, key);
    }

    let url = format!("{SERVER_RELAY}?region={code}");
    let agent = relay_agent(via_proxy, proxy)?;
    crate::logs::net("servers", format!("→ {url}"));
    let started = Instant::now();
    let send = || agent.get(&url).call();
    // 代理链路（尤其 Clash 这类）偶尔会在 TLS 握手阶段直接断，重试一次基本就过了；
    // 真失败时这是一次额外等待，但比让用户自己再点一次「搜索」划算。
    let resp = match send() {
        Ok(resp) => resp,
        Err(first) => {
            crate::logs::warn(
                "servers",
                format!("中转请求失败，重试一次 · {}", net_cause(&first)),
            );
            send().map_err(|err| {
                crate::logs::warn("servers", format!("✗ 中转请求失败 · {err}"));
                AppError::other(relay_error_text(&err, via_proxy))
            })?
        }
    };
    let status = crate::netstat::status_code(&resp);
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Servers);
    crate::logs::net(
        "servers",
        format!(
            "← {status} · {}ms · {} 字节",
            started.elapsed().as_millis(),
            text.len()
        ),
    );

    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        let preview: String = text.chars().take(120).collect();
        AppError::other(format!("中转返回的不是 JSON（{e}）：{preview}"))
    })?;
    let rows = json
        .pointer("/response/servers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    crate::logs::info("servers", format!("中转返回 {} 台服务器", rows.len()));
    if rows.len() >= FETCH_LIMIT {
        // 顶到 10000 ＝ Steam 单次响应的硬上限，说明「还有更多」但这一轮拿不到了
        crate::logs::warn(
            "servers",
            format!(
                "返回 {} 条，已顶到 Steam 单次上限 {}，结果可能被截断",
                rows.len(),
                FETCH_LIMIT
            ),
        );
    }
    if rows.is_empty() {
        return Err(AppError::other(
            "中转没有返回服务器。换个区域试试（比如「全部」），或者过一会儿再搜",
        ));
    }

    process_rows(rows, blocks)
}

/// 自带 Key 模式：直连官方 `GetServerList`。
///
/// filter 与 Worker 保持一致（`/server-api/worker.js`）：只取 L4D2，区域码 255
/// 表示「全部」，不带 region 参数。错误统一走 `steam_http_error`，Key 不进日志。
fn browse_direct(
    code: u8,
    via_proxy: bool,
    proxy: Option<&str>,
    blocks: &[ServerBlock],
    key: &str,
) -> AppResult<Vec<ServerInfo>> {
    let mut filter = format!("\\appid\\{APP_ID}");
    if code != 255 {
        filter.push_str(&format!("\\region\\{code}"));
    }
    let agent = relay_agent(via_proxy, proxy)?;
    crate::logs::net(
        "servers",
        format!("→ 服务器列表（直连，Key 已隐藏）· region={code}"),
    );
    let started = Instant::now();
    let resp = agent
        .get(SERVER_API_URL)
        .query("key", key)
        .query("filter", &filter)
        .query("limit", FETCH_LIMIT.to_string())
        .call()
        .map_err(|err| crate::workshop::steam_http_error(err, key, "服务器列表请求失败"))?;
    let status = crate::netstat::status_code(&resp);
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Servers);
    crate::logs::net(
        "servers",
        format!(
            "← 直连 {status} · {}ms · {} 字节（Key 已隐藏）",
            started.elapsed().as_millis(),
            text.len()
        ),
    );
    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| AppError::other(format!("Steam 返回的不是 JSON（{e}）")))?;
    let rows = json
        .pointer("/response/servers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    crate::logs::info("servers", format!("Steam 直连返回 {} 台服务器", rows.len()));
    if rows.len() >= FETCH_LIMIT {
        crate::logs::warn(
            "servers",
            format!(
                "返回 {} 条，已顶到 Steam 单次上限 {}，结果可能被截断",
                rows.len(),
                FETCH_LIMIT
            ),
        );
    }
    if rows.is_empty() {
        return Err(AppError::other(
            "Steam 直连返回为空，换区域试试；若本机需直连 Steam，请到设置 → 网络代理配置后再试",
        ));
    }
    process_rows(rows, blocks)
}

/// 两条链路共用的尾巴：屏蔽规则 + A2S 实时查询 + 排序。
fn process_rows(rows: Vec<serde_json::Value>, blocks: &[ServerBlock]) -> AppResult<Vec<ServerInfo>> {
    // 命中规则的**不丢掉**：打上标记一起返回，前端「黑名单」页签要用它。
    // 但 A2S 预算只花在没被挡的服上——挡掉的没必要再花一次 UDP 去问。
    let mut items: Vec<ServerInfo> = Vec::new();
    let mut blocked = 0usize;
    for row in &rows {
        let mut info = info_from_json(row);
        if info.addr.is_empty() {
            continue;
        }
        if let Some(rule) = block_hit(&info, blocks) {
            blocked += 1;
            info.blocked_by = Some(rule.clone());
        }
        items.push(info);
    }
    if blocked > 0 {
        crate::logs::info(
            "servers",
            format!("屏蔽规则命中 {blocked} 台，归入黑名单（仍返回给界面）"),
        );
    }
    if items.is_empty() {
        return Err(AppError::other(
            "接口返回的条目都没有地址，没法查。换个区域再试一次",
        ));
    }

    // 接口不给延迟，靠 A2S 补：能通就用实时数据，不通就留接口数据（延迟显示为 —）。
    // 只探人数最多的前 PING_BUDGET 台（理由见常量注释），其余保持「没测到」。
    // 黑名单里的服不占预算：既然不看它们，就别让它们把名额吃掉。
    let mut ranked: Vec<&ServerInfo> = items.iter().filter(|s| s.blocked_by.is_none()).collect();
    ranked.sort_by_key(|server| std::cmp::Reverse(server.players));
    let addrs: Vec<SocketAddr> = ranked
        .iter()
        .take(PING_BUDGET)
        .filter_map(|s| parse_addr(&s.addr).ok())
        .collect();
    crate::logs::info(
        "servers",
        format!(
            "A2S 只测人数最多的 {} 台（列表共 {} 台，其中黑名单 {} 台不参与）",
            addrs.len(),
            items.len(),
            items.iter().filter(|s| s.blocked_by.is_some()).count()
        ),
    );
    let live = query_many(&addrs, 24);
    let mut by_addr: std::collections::HashMap<String, ServerInfo> = live
        .into_iter()
        .map(|info| (info.addr.clone(), info))
        .collect();

    // A2S 没回来的服务器只会从 `live` 里消失（拿不到数据就没东西可合并），
    // 但它们**确实被问过**。这里单独记一份地址集合，把 pinged 补成 true，
    // 界面才能区分「没探测」（显示 —）和「问了没人应」（显示 无响应）。
    let probed: std::collections::HashSet<String> = addrs
        .iter()
        .map(|a| format!("{}:{}", a.ip(), a.port()))
        .collect();

    let mut out: Vec<ServerInfo> = Vec::new();
    let mut live_blocked = 0usize;
    for info in items {
        let mut merged = by_addr.remove(&info.addr).unwrap_or(info);
        if probed.contains(&merged.addr) {
            merged.pinged = true;
        }
        // 实时数据里名字/地图可能变了，规则得再判一次（例如按名字屏蔽的服改了名，
        // 或者探测后才发现新名字命中规则），这一判同时决定它归「全部」还是「黑名单」
        let was_blocked = merged.blocked_by.is_some();
        merged.blocked_by = block_hit(&merged, blocks).cloned();
        if merged.blocked_by.is_some() && !was_blocked {
            live_blocked += 1;
        }
        out.push(merged);
    }
    if live_blocked > 0 {
        crate::logs::info(
            "servers",
            format!("实时数据里又有 {live_blocked} 台命中屏蔽规则，已归入黑名单"),
        );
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

/// 中转返回的一行（Steam `GetServerList` 的字段名）→ `ServerInfo`。
///
/// 此时还没有延迟、也没有真实人数之外的实时数据，`online` 先按「接口说它在」
/// 算；拿不到 A2S 的时候界面就靠这份数据撑住。
fn info_from_json(item: &serde_json::Value) -> ServerInfo {
    let text = |key: &str| {
        item.get(key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let num = |key: &str| item.get(key).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    // 接口里 `dedicated` 是 1/0，`os` 是 l/w/m，和 A2S 的原始字符对得上，直接归一
    let dedicated = match item.get("dedicated").and_then(|v| v.as_u64()) {
        Some(1) => "d".to_string(),
        Some(0) => "l".to_string(),
        _ => String::new(),
    };
    ServerInfo {
        addr: text("addr"),
        name: text("name"),
        map: text("map"),
        game: text("gamedir"),
        players: num("players"),
        max_players: num("max_players"),
        bots: num("bots"),
        ping_ms: 0,
        vac: item.get("secure").and_then(|v| v.as_bool()).unwrap_or(false),
        password: false,
        version: text("version"),
        dedicated,
        os: text("os"),
        keywords: item
            .get("gametype")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        pinged: false,
        online: true,
        blocked_by: None,
    }
}

/// 命中任意一条**启用**的屏蔽规则就算屏蔽，返回命中的那条规则。
///
/// 返回整条规则而不只是 bool：界面上的「已屏蔽 / 黑名单」页签要告诉用户是被哪条规则
/// 挡的，「移出」也得知道该删哪一条。
///
/// - `black`：人工拉黑的单台服务器，匹配方式和 `addr` 一样，但**优先级最高**——
///   同一台服既命中自动规则又被拉黑时，返回 black 那条，界面才会把它算进「黑名单」。
/// - `addr`：写全 `1.2.3.4:27015` 就精确比较；只写 `1.2.3.4`（不带冒号）时按 IP
///   比较，这个 IP 上所有端口一起挡。
/// - `name` / `map`：不区分大小写的「包含」匹配。
/// - 值是空串的规则直接跳过：一条空规则会把整张列表挡光，属于最容易犯的手误。
pub fn block_hit<'a>(server: &ServerInfo, blocks: &'a [ServerBlock]) -> Option<&'a ServerBlock> {
    let addr = server.addr.trim().to_ascii_lowercase();
    let name = server.name.to_ascii_lowercase();
    let map = server.map.to_ascii_lowercase();
    let hits = |rule: &ServerBlock| -> bool {
        let value = rule.value.trim().to_ascii_lowercase();
        if value.is_empty() {
            return false;
        }
        match rule.kind() {
            "name" => name.contains(&value),
            "map" => map.contains(&value),
            _ => {
                if value.contains(':') {
                    addr == value
                } else {
                    match addr.rsplit_once(':') {
                        Some((ip, _)) => ip == value,
                        None => addr == value,
                    }
                }
            }
        }
    };
    blocks
        .iter()
        .filter(|b| b.enabled && b.kind() == "black")
        .find(|b| hits(b))
        .or_else(|| {
            blocks
                .iter()
                .filter(|b| b.enabled && b.kind() != "black")
                .find(|b| hits(b))
        })
}

/// 打中转用的 agent。
///
/// UA 必须是 `crate::ua::USER_AGENT`：Worker 按它做白名单，写错就是 403。
/// `via_proxy` 打开时用传入的 HTTP 代理地址（来自设置里的 HTTP 代理模式）；没给就直连。
fn relay_agent(via_proxy: bool, explicit: Option<&str>) -> AppResult<ureq::Agent> {
    let mut builder = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(6)))
        // 全量 10000 条是 ~3MB，冷缓存实测要 15 秒上下（Steam 那边现凑列表）。
        // 给 45 秒是留足余量：宁可转一会儿，也别在最后一秒把已经拉了一半的请求掐掉。
        .timeout_global(Some(Duration::from_secs(45)))
        .user_agent(crate::ua::USER_AGENT);
    // 本地加速开启：请求交给本机加速代理（Steam 域名解密转发，其余域名透明隧道）
    if let Some(a) = crate::accel::ureq_accel() {
        let parsed = ureq::Proxy::new(&a.proxy_url)
            .map_err(|e| AppError::Proxy(format!("本地加速代理地址无效（{}）：{e}", a.proxy_url)))?;
        let config = builder.tls_config(a.tls).proxy(Some(parsed)).build();
        return Ok(ureq::Agent::new_with_config(config));
    }
    if via_proxy {
        // 只认设置里 HTTP 代理模式给出的地址；没给就直连，不再偷读系统代理
        let raw = match explicit.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(raw.to_string()),
            None => None,
        };
        match raw {
            Some(raw) => match ureq::Proxy::new(&raw) {
                Ok(proxy) => {
                    crate::logs::net(
                        "servers",
                        format!("列表请求走代理：{}", crate::workshop::mask_proxy(&raw)),
                    );
                    builder = builder.proxy(Some(proxy));
                }
                Err(err) => crate::logs::warn(
                    "servers",
                    format!(
                        "代理地址用不了（{}）：{err}，这次按直连发",
                        crate::workshop::mask_proxy(&raw)
                    ),
                ),
            },
            None => crate::logs::warn(
                "servers",
                "打开了「搜服务器走代理」，但设置里没配代理、也没有系统代理，这次按直连发",
            ),
        }
    }
    Ok(ureq::Agent::new_with_config(builder.build()))
}

/// 把中转的各种失败翻译成「为什么 + 下一步」，别只丢一个 ureq 的英文错误。
fn relay_error_text(err: &ureq::Error, via_proxy: bool) -> String {
    let hint = if via_proxy {
        "这次是按「走代理」发出的：确认「设置 → 网络代理」里的地址可用，或者先把开关关掉试直连"
    } else {
        "这次是直连：如果本地打不开中转所在的域名，去「设置 → 服务器」把「搜服务器走代理」打开"
    };
    match err {
        ureq::Error::StatusCode(403) => format!(
            "中转拒绝了请求（403）：UA 不对，或者 Worker 上的 STEAM_KEY 没配好。\n{hint}"
        ),
        ureq::Error::StatusCode(404) => {
            "中转说没有这个路径（404）：地址里的路径或 Worker 名字不对".to_string()
        }
        ureq::Error::StatusCode(code) => format!("中转返回 HTTP {code}。\n{hint}"),
        other => format!("连不上中转接口（{}）。\n{hint}", net_cause(other)),
    }
}

/// 把 ureq 的错误压成一句人话，**不带上请求地址**。
///
/// `ureq::Error` 的 Display 长这样：`https://host/path?x=1: Connection Failed: ...`
/// ——整条中转地址（连同 region/limit 参数）会被原样抄进界面。中转地址是这个项目
/// 的私货（Worker 名字换了就等于换了后端），没必要摆在用户眼前，日志里留着就够了。
///
/// ureq 3 去掉了 `Transport`/`ErrorKind` 这层包装，传输类失败直接就是枚举里的
/// 具体变体，所以这里逐个给个中文说法；真正的原因（含地址）仍然只进调试日志。
fn net_cause(err: &ureq::Error) -> String {
    match err {
        ureq::Error::Io(e) => match e.kind() {
            std::io::ErrorKind::ConnectionRefused => "连接被拒绝".to_string(),
            std::io::ErrorKind::ConnectionReset => "连接被重置".to_string(),
            std::io::ErrorKind::TimedOut => "连接超时".to_string(),
            other => format!("网络错误（{other:?}）"),
        },
        ureq::Error::Timeout(t) => format!("超时（{t}）"),
        ureq::Error::HostNotFound => "域名解析失败".to_string(),
        ureq::Error::ConnectionFailed => "连接失败".to_string(),
        ureq::Error::TooManyRedirects => "重定向太多次".to_string(),
        ureq::Error::Tls(msg) => format!("TLS 握手失败（{msg}）"),
        ureq::Error::Protocol(_) => "响应格式不对".to_string(),
        ureq::Error::StatusCode(code) => format!("HTTP {code}"),
        other => other
            .to_string()
            .split(':')
            .next()
            .unwrap_or("")
            .trim()
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_by_addr_name_and_map() {
        let rules = vec![
            ServerBlock {
                id: "1".into(),
                kind: "addr".into(),
                value: "1.2.3.4".into(),
                enabled: true,
            },
            ServerBlock {
                id: "2".into(),
                kind: "name".into(),
                value: "满级".into(),
                enabled: true,
            },
            ServerBlock {
                id: "3".into(),
                kind: "map".into(),
                value: "c8m".into(),
                enabled: false,
            },
            // 空值规则是最容易犯的手误：漏一条就会把整张列表挡光
            ServerBlock {
                id: "4".into(),
                kind: "name".into(),
                value: "  ".into(),
                enabled: true,
            },
        ];
        let mut server = ServerInfo {
            addr: "1.2.3.4:27015".into(),
            name: "普通服".into(),
            map: "c1m1_hotel".into(),
            game: "left4dead2".into(),
            players: 0,
            max_players: 0,
            bots: 0,
            ping_ms: 0,
            vac: false,
            password: false,
            version: "2.2.3.4".into(),
            dedicated: "d".into(),
            os: "l".into(),
            keywords: None,
            pinged: false,
            online: true,
            blocked_by: None,
        };

        assert!(block_hit(&server, &rules).is_some(), "只写 IP 应挡住这个 IP 的所有端口");

        server.addr = "1.2.3.40:27015".into();
        assert!(block_hit(&server, &rules).is_none(), "1.2.3.40 不该被 1.2.3.4 误伤");

        server.addr = "5.6.7.8:27015".into();
        server.name = "【满级】娱乐服".into();
        assert!(block_hit(&server, &rules).is_some(), "名字包含关键词应命中");

        server.name = "普通服".into();
        server.map = "c8m1_apartment".into();
        assert!(block_hit(&server, &rules).is_none(), "规则被禁用就不该生效");

        server.map = "c1m1_hotel".into();
        assert!(block_hit(&server, &[]).is_none(), "没有规则就不屏蔽");
    }

    /// 「已屏蔽」和「黑名单」是同一份规则里两种 kind，命中时人工拉黑优先。
    #[test]
    fn black_beats_generic_rules() {
        let server = ServerInfo {
            addr: "5.6.7.8:27015".into(),
            name: "【满级】娱乐服".into(),
            map: "c1m1_hotel".into(),
            game: "left4dead2".into(),
            players: 0,
            max_players: 0,
            bots: 0,
            ping_ms: 0,
            vac: false,
            password: false,
            version: "2.2.3.4".into(),
            dedicated: "d".into(),
            os: "l".into(),
            keywords: None,
            pinged: false,
            online: true,
            blocked_by: None,
        };
        let rules = vec![
            ServerBlock {
                id: "auto".into(),
                kind: "name".into(),
                value: "满级".into(),
                enabled: true,
            },
            ServerBlock {
                id: "manual".into(),
                kind: "black".into(),
                value: "5.6.7.8:27015".into(),
                enabled: true,
            },
        ];

        let hit = block_hit(&server, &rules).expect("两条规则都该命中");
        assert_eq!(hit.id, "manual", "同时命中时应该归到人工拉黑那条");

        let only_auto: Vec<ServerBlock> = rules.into_iter().filter(|r| r.kind != "black").collect();
        let hit = block_hit(&server, &only_auto).expect("名字规则仍应命中");
        assert_eq!(hit.kind, "name");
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
        payload.extend_from_slice(b"dl"); // server type, environment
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
            // 玩家 1：名字里有中文，验证按字节读到 \0 为止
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
            info.extend_from_slice(b"dl"); // type, environment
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
