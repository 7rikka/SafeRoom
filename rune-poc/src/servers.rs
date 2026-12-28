//! 服务器搜索器：列表走中转接口（匿名）或 Steam 官方接口（自带 Key），单台信息走 A2S。
//!
//! - 列表：匿名 `GET https://server.l4d2game.workers.dev/servers?region=`；
//!   自带 Key 直连 `IGameServersService/GetServerList/v1/`。
//! - 状态：A2S_INFO（`\xFF\xFF\xFF\xFFTSource Engine Query\0`），裸 UDP；
//!   服务器可能先回一个 `0x41` 挑战包，收到后带挑战码重发一次。
//! - 玩家：A2S_PLAYER（`\xFF\xFF\xFF\xFF\x55`），同样带挑战流程。

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::data::SettingsFile;

const APP_ID: u16 = 550;
const A2S_INFO: &[u8] = b"\xFF\xFF\xFF\xFFTSource Engine Query\0";
const A2S_PLAYER: [u8; 5] = [0xFF, 0xFF, 0xFF, 0xFF, 0x55];
const RELAY: &str = "https://server.l4d2game.workers.dev/servers";
const API_URL: &str = "https://api.steampowered.com/IGameServersService/GetServerList/v1/";
const FETCH_LIMIT: usize = 10_000;
const PING_BUDGET: usize = 200;

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
#[derive(Clone)]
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
    pub dedicated: String,
    pub os: String,
    pub pinged: bool,
    pub online: bool,
}

pub struct PlayerInfo {
    pub index: u8,
    pub name: String,
    pub score: i32,
    pub time: f32,
}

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

pub fn parse_addr(raw: &str) -> Result<SocketAddr, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("服务器地址为空".to_string());
    }
    if let Ok(addr) = text.parse::<SocketAddr>() {
        return Ok(addr);
    }
    if let Ok(ip) = text.parse::<Ipv4Addr>() {
        return Ok(SocketAddr::V4(SocketAddrV4::new(ip, 27015)));
    }
    if let Ok(mut it) = text.to_socket_addrs() {
        if let Some(a) = it.next() {
            return Ok(a);
        }
    }
    Err(format!(
        "服务器地址格式应为 ip:端口，例如 1.2.3.4:27015（收到 {text}）"
    ))
}

/// 收一个包，且只要来自 `target` 的。
fn recv_from_target(sock: &UdpSocket, target: SocketAddr, buf: &mut [u8]) -> std::io::Result<usize> {
    for _ in 0..16 {
        let (n, from) = sock.recv_from(buf)?;
        if from == target {
            return Ok(n);
        }
    }
    Err(std::io::Error::new(
        ErrorKind::TimedOut,
        "收到的都是其他来源的包",
    ))
}

pub fn query(addr: &str, timeout: Duration) -> Result<ServerInfo, String> {
    let target = parse_addr(addr)?;
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP 绑定失败：{e}"))?;
    sock.set_read_timeout(Some(timeout))
        .map_err(|e| format!("设置超时失败：{e}"))?;
    let started = Instant::now();
    sock.send_to(A2S_INFO, target)
        .map_err(|e| format!("发送失败：{e}"))?;
    let mut buf = [0u8; 4096];
    let n = match recv_from_target(&sock, target, &mut buf) {
        Ok(n) => n,
        Err(err) => {
            let reason = match err.kind() {
                ErrorKind::WouldBlock | ErrorKind::TimedOut => {
                    format!("{}ms 无响应", timeout.as_millis())
                }
                _ => err.to_string(),
            };
            return Err(format!("{target} {reason}"));
        }
    };
    if n >= 9 && buf[4] == 0x41 {
        let challenge = &buf[5..9];
        let mut req = A2S_INFO.to_vec();
        req.extend_from_slice(challenge);
        sock.send_to(&req, target)
            .map_err(|e| format!("重发失败：{e}"))?;
        let n2 = recv_from_target(&sock, target, &mut buf)
            .map_err(|e| format!("{target} 挑战后无响应：{e}"))?;
        return parse_info(&buf[..n2], addr, started.elapsed());
    }
    parse_info(&buf[..n], addr, started.elapsed())
}

pub fn parse_info(buf: &[u8], addr: &str, ping: Duration) -> Result<ServerInfo, String> {
    if buf.len() < 6 || buf[0..4] != [0xFF, 0xFF, 0xFF, 0xFF] {
        return Err("服务器响应不是 A2S 格式".into());
    }
    if buf[4] != 0x49 {
        return Err(format!("服务器返回了非 INFO 包（0x{:02X}）", buf[4]));
    }
    let mut cur = Reader::new(&buf[6..]);
    let name = cur.cstr()?;
    let map = cur.cstr()?;
    let _folder = cur.cstr()?;
    let game = cur.cstr()?;
    let app_id = cur.u16()?;
    let players = cur.u8()? as u32;
    let max_players = cur.u8()? as u32;
    let bots = cur.u8()? as u32;
    let dedicated = cur.u8().map(|b| (b as char).to_string()).unwrap_or_default();
    let os = cur.u8().map(|b| (b as char).to_string()).unwrap_or_default();
    let visibility = cur.u8()?;
    let vac = cur.u8()? != 0;
    if app_id == 2400 {
        let _ = cur.u8();
        let _ = cur.u8();
        let _ = cur.u8();
    }
    let version = cur.cstr().unwrap_or_default();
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
            let _ = cur.cstr();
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
        pinged: true,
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
    fn u8(&mut self) -> Result<u8, String> {
        let v = *self.buf.get(self.pos).ok_or("A2S 数据被截断")?;
        self.pos += 1;
        Ok(v)
    }
    fn u16(&mut self) -> Result<u16, String> {
        let s = self
            .buf
            .get(self.pos..self.pos + 2)
            .ok_or("A2S 数据被截断")?;
        self.pos += 2;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        let s = self
            .buf
            .get(self.pos..self.pos + 8)
            .ok_or("A2S 数据被截断")?;
        self.pos += 8;
        Ok(u64::from_le_bytes(s.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u16()? as i32 | ((self.u16()? as i32) << 16))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.i32()? as u32))
    }
    fn cstr(&mut self) -> Result<String, String> {
        let start = self.pos;
        while self.pos < self.buf.len() && self.buf[self.pos] != 0 {
            self.pos += 1;
        }
        if self.pos >= self.buf.len() {
            return Err("A2S 字符串没有结束符".into());
        }
        let text = String::from_utf8_lossy(&self.buf[start..self.pos]).into_owned();
        self.pos += 1;
        Ok(text)
    }
}

/// 收一条完整响应，处理 Source 分片包。
fn recv_message(sock: &UdpSocket, target: SocketAddr) -> Result<Vec<u8>, String> {
    let mut buf = [0u8; 16384];
    let n = recv_from_target(sock, target, &mut buf).map_err(|e| format!("{target} {e}"))?;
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
        let n = recv_from_target(sock, target, &mut buf).map_err(|e| format!("{target} {e}"))?;
        store(&buf[..n], &mut parts, &mut filled);
    }
    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(&part.unwrap_or_default());
    }
    Ok(out)
}

/// 查一台服务器的玩家列表（A2S_PLAYER，先要挑战码）。
pub fn query_players(addr: &str, timeout: Duration) -> Result<Vec<PlayerInfo>, String> {
    let target = parse_addr(addr)?;
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP 绑定失败：{e}"))?;
    sock.set_read_timeout(Some(timeout))
        .map_err(|e| format!("设置超时失败：{e}"))?;
    let mut request = A2S_PLAYER.to_vec();
    request.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    sock.send_to(&request, target)
        .map_err(|e| format!("发送失败：{e}"))?;
    let mut packet = recv_message(&sock, target)?;
    if packet.len() >= 9 && packet[4] == 0x41 {
        let challenge = packet[5..9].to_vec();
        request.truncate(A2S_PLAYER.len());
        request.extend_from_slice(&challenge);
        sock.send_to(&request, target)
            .map_err(|e| format!("重发失败：{e}"))?;
        packet = recv_message(&sock, target)?;
    }
    parse_players(&packet)
}

pub fn parse_players(buf: &[u8]) -> Result<Vec<PlayerInfo>, String> {
    if buf.len() < 6 || buf[0..4] != [0xFF, 0xFF, 0xFF, 0xFF] {
        return Err("玩家列表响应不是 A2S 格式".into());
    }
    if buf[4] != 0x44 {
        return Err(format!("服务器返回了非 PLAYER 包（0x{:02X}）", buf[4]));
    }
    let mut cur = Reader::new(&buf[5..]);
    let count = cur.u8()? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let Ok(index) = cur.u8() else { break };
        let Ok(name) = cur.cstr() else { break };
        let Ok(score) = cur.i32() else { break };
        let Ok(time) = cur.f32() else { break };
        out.push(PlayerInfo {
            index,
            name,
            score,
            time,
        });
    }
    Ok(out)
}

/// 并发查询一批地址（最多 `threads` 个线程），失败的直接丢掉。
pub fn query_many(addrs: &[SocketAddr], threads: usize) -> Vec<ServerInfo> {
    if addrs.is_empty() {
        return Vec::new();
    }
    let queue = std::sync::Mutex::new(addrs.iter().enumerate());
    let out = std::sync::Mutex::new(Vec::new());
    let n = threads.max(1).min(addrs.len());
    std::thread::scope(|sc| {
        for _ in 0..n {
            sc.spawn(|| loop {
                let next = {
                    let mut q = queue.lock().unwrap();
                    q.next()
                };
                let Some((_, a)) = next else { break };
                let addr = format!("{}:{}", a.ip(), a.port());
                if let Ok(info) = query(&addr, Duration::from_millis(1200)) {
                    out.lock().unwrap().push(info);
                }
            });
        }
    });
    out.into_inner().unwrap()
}

fn info_from_json(item: &Value) -> ServerInfo {
    let text = |key: &str| {
        item.get(key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let num = |key: &str| item.get(key).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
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
        pinged: false,
        online: true,
    }
}

/// 搜服务器：按模式取列表 → A2S 补实时延迟（只测人数最多的前 200 台）→ 按人数排序。
pub fn browse(region: &str, settings: &SettingsFile) -> Result<Vec<ServerInfo>, String> {
    let code = region_code(region);
    let agent = crate::net::agent(settings);
    let key = settings
        .steam_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let own = settings.request_mode.as_deref() == Some("own_key") && key.is_some();

    let text = if own {
        let mut filter = format!("\\appid\\{APP_ID}");
        if code != 255 {
            filter.push_str(&format!("\\region\\{code}"));
        }
        let resp = agent
            .get(API_URL)
            .query("key", key.unwrap())
            .query("filter", &filter)
            .query("limit", FETCH_LIMIT.to_string())
            .call()
            .map_err(|e| format!("服务器列表请求失败：{e}"))?;
        resp.into_body()
            .read_to_string()
            .map_err(|e| format!("读取响应失败：{e}"))?
    } else {
        let url = format!("{RELAY}?region={code}");
        let resp = match agent.get(&url).call() {
            Ok(r) => r,
            Err(_) => agent
                .get(&url)
                .call()
                .map_err(|e| format!("中转请求失败：{e}"))?,
        };
        resp.into_body()
            .read_to_string()
            .map_err(|e| format!("读取响应失败：{e}"))?
    };

    let json: Value =
        serde_json::from_str(&text).map_err(|e| format!("服务器列表返回的不是 JSON：{e}"))?;
    let rows = json
        .pointer("/response/servers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if rows.is_empty() {
        return Err(if own {
            "Steam 直连返回为空，换区域试试；若本机需直连 Steam，请到设置 → 网络设置配置后再试".into()
        } else {
            "中转没有返回服务器。换个区域试试（比如「全部」），或者过一会儿再搜".into()
        });
    }
    let mut items: Vec<ServerInfo> = rows.iter().map(info_from_json).collect();
    items.retain(|s| !s.addr.is_empty());
    if items.is_empty() {
        return Err("接口返回的条目都没有地址，没法查。换个区域再试一次".into());
    }

    let mut ranked: Vec<&ServerInfo> = items.iter().collect();
    ranked.sort_by_key(|s| std::cmp::Reverse(s.players));
    let addrs: Vec<SocketAddr> = ranked
        .iter()
        .take(PING_BUDGET)
        .filter_map(|s| parse_addr(&s.addr).ok())
        .collect();
    let live = query_many(&addrs, 24);
    let mut by_addr: HashMap<String, ServerInfo> = live
        .into_iter()
        .map(|i| (i.addr.clone(), i))
        .collect();
    let probed: HashSet<String> = addrs
        .iter()
        .map(|a| format!("{}:{}", a.ip(), a.port()))
        .collect();
    let mut out = Vec::with_capacity(items.len());
    for info in items {
        let mut merged = by_addr.remove(&info.addr).unwrap_or(info);
        if probed.contains(&merged.addr) {
            merged.pinged = true;
        }
        out.push(merged);
    }
    out.sort_by(|a, b| {
        b.players.cmp(&a.players).then_with(|| {
            let pa = if a.ping_ms == 0 { u64::MAX } else { a.ping_ms };
            let pb = if b.ping_ms == 0 { u64::MAX } else { b.ping_ms };
            pa.cmp(&pb)
        })
    });
    Ok(out)
}

// ============================================================================
// 屏蔽规则 / 筛选条件（对应主线 settings::ServerBlock / ServerFilters）
// ============================================================================

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerBlock {
    pub id: String,
    /// addr / name / map（老配置里可能有 black，界面不显示）
    pub kind: String,
    pub value: String,
    pub enabled: bool,
}

impl ServerBlock {
    pub fn kind(&self) -> &str {
        match self.kind.as_str() {
            "name" | "map" | "black" => self.kind.as_str(),
            _ => "addr",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerFilters {
    pub map: String,
    pub players: String,
    pub ping: String,
    pub vac: String,
}

impl Default for ServerFilters {
    fn default() -> Self {
        Self {
            map: String::new(),
            players: "any".into(),
            ping: "any".into(),
            vac: "any".into(),
        }
    }
}

impl ServerFilters {
    pub fn cleaned(mut self) -> Self {
        self.map = self.map.trim().to_owned();
        if !matches!(self.players.as_str(), "empty" | "has" | "busy" | "vacant" | "full") {
            self.players = "any".into();
        }
        if !matches!(self.ping.as_str(), "50" | "100" | "200") {
            self.ping = "any".into();
        }
        if !matches!(self.vac.as_str(), "on" | "off") {
            self.vac = "any".into();
        }
        self
    }
}

/// 命中哪一类屏蔽：`black`（手动拉黑）/ `addr` / `name` / `map`；None = 未命中。
/// 黑名单优先于规则，规则不分大小写、按「包含」算。
pub fn block_hit(
    server: &ServerInfo,
    blocks: &[ServerBlock],
    blacklist: &[String],
) -> Option<&'static str> {
    let addr = server.addr.trim().to_ascii_lowercase();
    let name = server.name.to_ascii_lowercase();
    let map = server.map.to_ascii_lowercase();
    let hits = |kind: &str, value: &str| -> bool {
        let v = value.trim().to_ascii_lowercase();
        if v.is_empty() {
            return false;
        }
        match kind {
            "name" => name.contains(&v),
            "map" => map.contains(&v),
            _ => {
                if v.contains(':') {
                    addr == v
                } else {
                    addr.rsplit_once(':').map(|(ip, _)| ip == v).unwrap_or(addr == v)
                }
            }
        }
    };
    if blacklist.iter().any(|s| hits("addr", s)) {
        return Some("black");
    }
    for block in blocks.iter().filter(|b| b.enabled && b.kind() != "black") {
        if hits(block.kind(), &block.value) {
            return Some(match block.kind() {
                "name" => "name",
                "map" => "map",
                _ => "addr",
            });
        }
    }
    None
}

// ============================================================================
// A2S_RULES：服务器详情抽屉的服务器 cvars
// ============================================================================

const A2S_RULES: [u8; 5] = [0xFF, 0xFF, 0xFF, 0xFF, 0x56];

pub fn query_rules(addr: &str, timeout: Duration) -> Result<Vec<(String, String)>, String> {
    let target = parse_addr(addr)?;
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP 绑定失败：{e}"))?;
    sock.set_read_timeout(Some(timeout))
        .map_err(|e| format!("设置超时失败：{e}"))?;
    let mut request = A2S_RULES.to_vec();
    request.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    sock.send_to(&request, target)
        .map_err(|e| format!("发送失败：{e}"))?;
    let mut packet = recv_message(&sock, target)?;
    if packet.len() >= 9 && packet[4] == 0x41 {
        let challenge = packet[5..9].to_vec();
        request.truncate(A2S_RULES.len());
        request.extend_from_slice(&challenge);
        sock.send_to(&request, target)
            .map_err(|e| format!("重发失败：{e}"))?;
        packet = recv_message(&sock, target)?;
    }
    parse_rules(&packet)
}

pub fn parse_rules(buf: &[u8]) -> Result<Vec<(String, String)>, String> {
    if buf.len() < 7 || buf[0..4] != [0xFF, 0xFF, 0xFF, 0xFF] {
        return Err("规则列表响应不是 A2S 格式".into());
    }
    if buf[4] != 0x45 {
        return Err(format!("服务器返回了非 RULES 包（0x{:02X}）", buf[4]));
    }
    let mut cur = Reader::new(&buf[5..]);
    let count = cur.u16()? as usize;
    let mut out = Vec::with_capacity(count.min(256));
    for _ in 0..count {
        let Ok(k) = cur.cstr() else { break };
        let Ok(v) = cur.cstr() else { break };
        out.push((k, v));
    }
    Ok(out)
}
