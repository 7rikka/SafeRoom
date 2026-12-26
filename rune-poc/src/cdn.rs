//! CDN 节点优选（IP 优选设置卡片的「重新测速」）。
//!
//! 流程与主线一致：向多家 DoH 源（含几组 ECS 片区）查 `cdn.steamusercontent.com`
//! 的候选 A 记录 → 逐个做 TCP 握手测速（多轮取最快值）→ 留下最快的若干个，
//! 结果缓存到 `<配置目录>/cdn-ips.json`（格式与主线 `cdn_ip::CdnStatus` 同构，两边共用）。

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const CDN_HOST: &str = "cdn.steamusercontent.com";
const CACHE_FILE: &str = "cdn-ips.json";
const TCP_TIMEOUT: Duration = Duration::from_millis(900);
const ROUNDS: usize = 2;
const MAX_CANDIDATES: usize = 24;
const KEEP_TOP: usize = 12;

const DOH_ENDPOINTS: [(&str, &str); 7] = [
    ("alidns", "https://dns.alidns.com/resolve?name=cdn.steamusercontent.com&type=A"),
    ("doh.pub", "https://doh.pub/dns-query?name=cdn.steamusercontent.com&type=A"),
    ("360", "https://doh.360.cn/resolve?name=cdn.steamusercontent.com&type=A"),
    ("google", "https://dns.google/resolve?name=cdn.steamusercontent.com&type=A"),
    (
        "alidns·广州",
        "https://dns.alidns.com/resolve?name=cdn.steamusercontent.com&type=A&edns_client_subnet=202.96.128.86/24",
    ),
    (
        "alidns·成都",
        "https://dns.alidns.com/resolve?name=cdn.steamusercontent.com&type=A&edns_client_subnet=61.139.2.69/24",
    ),
    (
        "alidns·北京",
        "https://dns.alidns.com/resolve?name=cdn.steamusercontent.com&type=A&edns_client_subnet=1.2.4.8/24",
    ),
];

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdnNode {
    pub ip: String,
    #[serde(default)]
    pub latency_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geo: Option<String>,
    #[serde(default = "default_true")]
    pub ok: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CdnCache {
    pub version: u32,
    pub host: String,
    pub measured_at: u64,
    pub best: Option<String>,
    pub nodes: Vec<CdnNode>,
}

impl Default for CdnCache {
    fn default() -> Self {
        Self {
            version: 1,
            host: CDN_HOST.to_owned(),
            measured_at: 0,
            best: None,
            nodes: Vec::new(),
        }
    }
}

fn cache_path() -> PathBuf {
    crate::data::config_dir().join(CACHE_FILE)
}

/// 读缓存（与主线共用的 `cdn-ips.json`；主线写过的结果这里直接能显示）。
pub fn load_cache() -> CdnCache {
    std::fs::read(cache_path())
        .ok()
        .and_then(|raw| serde_json::from_slice::<CdnCache>(&raw).ok())
        .unwrap_or_default()
}

fn save_cache(nodes: &[CdnNode]) {
    let cache = CdnCache {
        version: 1,
        host: CDN_HOST.to_owned(),
        measured_at: crate::data::now_millis(),
        best: nodes.first().map(|n| n.ip.clone()),
        nodes: nodes.to_vec(),
    };
    let path = cache_path();
    if let Ok(text) = serde_json::to_string_pretty(&cache) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

pub fn usable(ip: Ipv4Addr) -> bool {
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])))
}

fn parse_doh(text: &str) -> Vec<Ipv4Addr> {
    let Ok(json) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(arr) = json.get("Answer").and_then(|a| a.as_array()) {
        for ans in arr {
            let is_a = ans.get("type").and_then(|t| t.as_u64()).map(|t| t == 1).unwrap_or(true);
            if !is_a {
                continue;
            }
            if let Some(data) = ans.get("data").and_then(|d| d.as_str()) {
                if let Ok(ip) = data.trim().parse::<Ipv4Addr>() {
                    if usable(ip) {
                        out.push(ip);
                    }
                }
            }
        }
    }
    out
}

fn tcp_latency(ip: Ipv4Addr) -> Option<u64> {
    let addr = SocketAddr::from((ip, 443));
    let mut best: Option<u64> = None;
    for _ in 0..ROUNDS {
        let started = Instant::now();
        match TcpStream::connect_timeout(&addr, TCP_TIMEOUT) {
            Ok(_) => {
                let ms = started.elapsed().as_millis() as u64;
                if best.map(|b| ms < b).unwrap_or(true) {
                    best = Some(ms);
                }
            }
            Err(_) => return None,
        }
    }
    best
}

/// 跑一轮测速：DoH 取候选 → TCP 握手 → 排序截断 → 写缓存。
/// 测速进度：后台线程写，界面渲染时读。
#[derive(Clone, Default)]
pub struct CdnProgress {
    pub phase: String,
    pub percent: f32,
    pub done: usize,
    pub total: usize,
}

pub fn measure(settings: &crate::data::SettingsFile) -> Result<Vec<CdnNode>, String> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let progress = std::sync::Mutex::new(CdnProgress::default());
    measure_with(settings, &cancel, &progress)
}

/// 带取消与进度的测速：查 DoH 占前 30%，逐个 TCP 握手占余下 70%。
pub fn measure_with(
    settings: &crate::data::SettingsFile,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &std::sync::Mutex<CdnProgress>,
) -> Result<Vec<CdnNode>, String> {
    use std::sync::atomic::Ordering;
    let set_progress = |phase: &str, percent: f32, done: usize, total: usize| {
        if let Ok(mut g) = progress.lock() {
            g.phase = phase.to_owned();
            g.percent = percent;
            g.done = done;
            g.total = total;
        }
    };
    set_progress("正在通过 DoH 查询候选节点…", 2.0, 0, 0);
    let agent = crate::net::agent(settings);
    let mut candidates: Vec<Ipv4Addr> = Vec::new();
    let mut seen: HashSet<Ipv4Addr> = HashSet::new();
    let mut source_of: HashMap<Ipv4Addr, String> = HashMap::new();
    let mut any_doh = false;
    'outer: for (name, url) in DOH_ENDPOINTS {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消测速".to_owned());
        }
        if let Ok(resp) = agent.get(url).call() {
            let code = resp.status().as_u16();
            let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Probe, 256 * 1024)
                .unwrap_or_default();
            if code < 400 {
                any_doh = true;
                for ip in parse_doh(&text) {
                    if seen.insert(ip) {
                        source_of.insert(ip, name.to_owned());
                        candidates.push(ip);
                        if candidates.len() >= MAX_CANDIDATES {
                            break 'outer;
                        }
                    }
                }
            }
        }
    }
    // DoH 全挂时退回系统 DNS，至少还能测一轮
    if !any_doh || candidates.is_empty() {
        if let Ok(addrs) = (CDN_HOST, 443u16).to_socket_addrs() {
            for a in addrs {
                if let std::net::IpAddr::V4(ip) = a.ip() {
                    if usable(ip) && seen.insert(ip) {
                        source_of.insert(ip, "系统 DNS".to_owned());
                        candidates.push(ip);
                    }
                }
            }
        }
    }
    if candidates.is_empty() {
        return Err("没有拿到任何 cdn.steamusercontent.com 的候选 IP（DoH 与系统 DNS 均失败）".to_owned());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消测速".to_owned());
    }
    let total = candidates.len();
    let done = std::sync::atomic::AtomicUsize::new(0);
    set_progress("正在逐个测速候选节点…", 30.0, 0, total);
    let mut tested: Vec<CdnNode> = std::thread::scope(|scope| {
        let handles: Vec<_> = candidates
            .iter()
            .map(|ip| {
                let src = source_of.get(ip).cloned();
                let cancel = &*cancel;
                let done = &done;
                let progress = &*progress;
                scope.spawn(move || -> Option<CdnNode> {
                    if cancel.load(Ordering::Relaxed) {
                        return None;
                    }
                    let out = tcp_latency(*ip).map(|ms| CdnNode {
                        ip: ip.to_string(),
                        latency_ms: ms,
                        source: src,
                        geo: None,
                        ok: true,
                    });
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Ok(mut g) = progress.lock() {
                        g.done = n;
                        g.total = total;
                        g.percent = 30.0 + 68.0 * (n as f32 / total.max(1) as f32);
                        g.phase = format!("测速中 {n}/{total}…");
                    }
                    out
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    });
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消测速".to_owned());
    }
    if tested.is_empty() {
        return Err("候选 IP 全部连不上（TCP 443 握手超时）".to_owned());
    }
    tested.sort_by_key(|n| n.latency_ms);
    tested.truncate(KEEP_TOP);
    save_cache(&tested);
    set_progress("测速完成", 100.0, total, total);
    Ok(tested)
}
