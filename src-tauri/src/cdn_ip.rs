//! Steam CDN 节点优选。
//!
//! 背景：`cdn.steamusercontent.com` 走的是 Akamai，同一个域名在不同网络上解析到
//! 的节点快慢能差一个数量级，而且运营商 DNS 经常把国内用户指到很远的边缘节点。
//! 这里的做法很土但有效：多问几家 DNS 拿到一堆候选 IP，本机直接测 TCP 握手 +
//! 一次真实 HTTPS 校验，把最快的几个钉下来给下载链路用。
//!
//! 三条原则：
//!
//! 1. **只作用于下载**。解析直链（`steamcommunity.com` / `api.steampowered.com`）
//!    和 CDN 不是同一批机器，优选 IP 对那条链路没有收益，那套仍然走中转。
//! 2. **全程可选、随时可退**。开关默认关；关着时下载链路完全走原来的系统 DNS。
//!    开了之后任何一个节点失败都会换下一个，整池死光就退回系统 DNS。
//! 3. **不碰 TLS 语义**。钉的只是「连哪个地址」，TLS 的 SNI 仍然是 URL 里的域名
//!    （ureq 从 URL 取 ServerName），所以证书校验照旧成立。

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use ureq::config::Config;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

use crate::error::{AppError, AppResult};
use crate::logs;
use crate::settings::Settings;
use crate::state::AppState;

/// 测速任务的事件名。载荷是整份 `CdnJobState`（前端直接替换）。
pub const EVENT: &str = "cdn://update";

/// 下载链路的 CDN 域名。也是 resolver 里唯一会被钉 IP 的主机。
pub const CDN_HOST: &str = "cdn.steamusercontent.com";

const CACHE_FILE: &str = "cdn-ips.json";
const CACHE_VERSION: u32 = 1;

/// 缓存有效期。Steam 的 CDN 节点不会天天全换，一天重新测一次就够了；
/// 过期也不是不能用——只是下次启动会顺手重测一轮。
pub const CACHE_TTL_MS: u64 = 24 * 3600 * 1000;

/// 单次 TCP 握手超时。国内连不到的节点通常直接 SYN 超时，900ms 足够区分快慢。
const TCP_TIMEOUT: Duration = Duration::from_millis(900);
/// 每个节点测几轮取中位数：一轮容易被瞬时抖动带偏。
const TCP_ROUNDS: usize = 3;
/// 做真实 HTTPS 校验的节点数（排除「端口能连但不通 TLS」的）。也就是最终列表长度。
const VERIFY_TOP: usize = 12;
/// 候选上限。要比 [`VERIFY_TOP`] 宽一些：校验会淘汰掉一部分，
/// 24 个候选里挑出 12 个还能用的，命中率比较稳。
const MAX_CANDIDATES: usize = 24;

/// DoH 源，按国内可达性排序：阿里、腾讯、360、Google。
///
/// 都是 JSON API（不是 DNS over HTTPS 的 wire 格式）：回包直接是
/// `{"Status":0,"Answer":[{"type":1,"data":"1.2.3.4"}]}`，不用自己做 DNS 报文解码。
///
/// 为什么要接这么多家：Akamai 一次只回 2~4 条 A 记录，而且不同 anycast 出口
/// 给出的边缘节点并不是同一批。多问几家才凑得出足够多的候选。
pub(crate) const DOH_ENDPOINTS: [(&str, &str); 4] = [
    (
        "alidns",
        "https://dns.alidns.com/resolve?name=cdn.steamusercontent.com&type=A",
    ),
    (
        "doh.pub",
        "https://doh.pub/dns-query?name=cdn.steamusercontent.com&type=A",
    ),
    (
        "360",
        "https://doh.360.cn/resolve?name=cdn.steamusercontent.com&type=A",
    ),
    (
        "google",
        "https://dns.google/resolve?name=cdn.steamusercontent.com&type=A",
    ),
];

/// 同一家 DNS 按「别的地区」再问一遍（EDNS Client Subnet）。
///
/// Akamai 是按来源地域分发边缘节点的：换一个 ECS 子网，回来的就是另一批机器。
/// 这几种取值只是公开 DNS / 骨干网的地址，用来让解析方给出对应片区的答案；
/// 拿到的节点**不保证**离你近——它们和别处一样参与实测，慢的自然排在后面。
///
/// 只挂阿里：实测它对 ECS 的支持最稳，另两家的 JSON 接口会忽略这个参数。
const ECS_ENDPOINTS: [(&str, &str); 3] = [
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

/// 钉住的目标：连 `ip`，但 Host / SNI 仍然是 `host`。
///
/// `host` 存字符串而不是常量，是为了测试能拿 `127.0.0.1` 当域名跑本地服务。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdnTarget {
    pub host: String,
    pub ip: IpAddr,
}

impl CdnTarget {
    fn new(host: &str, ip: IpAddr) -> Self {
        Self {
            host: host.to_string(),
            ip,
        }
    }
}

/// 一个测过的节点。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdnNode {
    pub ip: String,
    /// TCP 握手与 HTTPS 校验的平均值
    pub latency_ms: u64,
    /// 来源：`alidns` / `doh.pub` / `google` / `系统 DNS` / `手动`
    pub source: String,
    /// IP 归属地（中文国家 / 地区名）。
    ///
    /// 纯粹是给人看的：选优只认实测延迟，这一项不参与任何排序。
    /// 查不到（离线、接口挂了、私有地址）就是 `None`，界面不显示。
    #[serde(default)]
    pub geo: Option<String>,
    pub ok: bool,
}

/// 落盘的测速结果。只在「至少一个节点通过校验」时覆盖——测速失败不该把上一份
/// 还能用的结果冲掉。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CdnCache {
    pub version: u32,
    pub host: String,
    pub measured_at: u64,
    /// 最快那个（`nodes[0].ip`），单独存一份方便前端直接读
    pub best: Option<String>,
    /// 已按延迟升序，只含通过校验的节点
    pub nodes: Vec<CdnNode>,
}

impl CdnCache {
    fn path(dir: &Path) -> PathBuf {
        dir.join(CACHE_FILE)
    }

    fn load(dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(Self::path(dir)) else {
            return Self::default();
        };
        let mut cache: Self = serde_json::from_str(&text).unwrap_or_default();
        if cache.version != CACHE_VERSION {
            return Self::default();
        }
        cache.sanitize();
        cache
    }

    fn save(&self, dir: &Path) -> AppResult<()> {
        if dir.as_os_str().is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(dir)?;
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| AppError::other(format!("序列化 CDN 节点缓存失败：{e}")))?;
        std::fs::write(Self::path(dir), text)?;
        Ok(())
    }

    /// 手改缓存 / 旧版本留下的脏数据在这里收口：认不出的 IP 直接丢，
    /// `best` 不在列表里就退回第一个。
    fn sanitize(&mut self) {
        self.nodes
            .retain(|n| normalize_ip(&n.ip).is_some());
        for node in &mut self.nodes {
            if let Some(ip) = normalize_ip(&node.ip) {
                node.ip = ip;
            }
            node.ok = true;
        }
        self.nodes.sort_by_key(|n| n.latency_ms);
        let best = self
            .best
            .as_deref()
            .and_then(normalize_ip)
            .filter(|ip| self.nodes.iter().any(|n| &n.ip == ip))
            .or_else(|| self.nodes.first().map(|n| n.ip.clone()));
        self.best = best;
        if self.nodes.is_empty() {
            self.measured_at = 0;
        }
    }

    fn stale(&self) -> bool {
        if self.nodes.is_empty() || self.measured_at == 0 {
            return true;
        }
        now_millis().saturating_sub(self.measured_at) > CACHE_TTL_MS
    }
}

/// 设置页首屏用的状态。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CdnStatus {
    /// 用户开关（独立设置 `ip_optimize`）
    pub enabled: bool,
    /// 真的会生效（节点池会被维护）
    pub effective: bool,
    pub custom_ip: Option<String>,
    pub host: String,
    pub best: Option<CdnNode>,
    pub nodes: Vec<CdnNode>,
    pub measured_at: u64,
    /// 缓存为空或超过 TTL
    pub stale: bool,
}

/// 一轮测速的进度。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CdnJobState {
    /// measuring / done / failed / canceled
    pub status: String,
    /// resolving / tcp / verify / done
    pub phase: String,
    pub total: usize,
    pub done: usize,
    pub percent: f32,
    pub message: String,
    pub host: String,
    pub nodes: Vec<CdnNode>,
    pub best: Option<CdnNode>,
    pub measured_at: u64,
    pub elapsed_ms: u64,
    pub cancelling: bool,
    pub error: Option<String>,
}

/// 测速任务的状态机（同一时间只跑一轮），结构照 `conflict_job`。
#[derive(Default)]
pub struct CdnJob {
    state: Mutex<Option<CdnJobState>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    running: AtomicBool,
}

impl CdnJob {
    pub fn snapshot(&self) -> Option<CdnJobState> {
        self.state.lock().ok().and_then(|s| s.clone())
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// 取消：只置标志。网络请求本身没法中途掐断，但每阶段之间会检查。
    pub fn cancel(&self) -> bool {
        if !self.is_running() {
            return false;
        }
        if let Ok(slot) = self.cancel.lock() {
            if let Some(flag) = slot.as_ref() {
                flag.store(true, Ordering::SeqCst);
            }
        }
        if let Ok(mut guard) = self.state.lock() {
            if let Some(st) = guard.as_mut() {
                if !st.cancelling {
                    st.cancelling = true;
                    st.message = "正在停止测速…".to_string();
                }
            }
        }
        true
    }

    fn update<F>(&self, app: &AppHandle, f: F) -> Option<CdnJobState>
    where
        F: FnOnce(&mut CdnJobState),
    {
        let mut guard = self.state.lock().ok()?;
        let st = guard.as_mut()?;
        f(st);
        let snap = st.clone();
        drop(guard);
        let _ = app.emit(EVENT, &snap);
        Some(snap)
    }
}

// ---------------------------------------------------------------------------
// 纯函数（离线可测）
// ---------------------------------------------------------------------------

/// DoH 的 JSON 回包里挑出 A 记录。
///
/// 只认 `type == 1`：同一份回包里可能还夹着 CNAME（`data` 是域名，不是 IP），
/// 那些必须跳过，否则 parse 失败会把整条记录丢成空。
pub fn parse_doh_json(text: &str) -> Vec<Ipv4Addr> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    // 三家的大小写不统一（Google 是 `Status`/`Answer`，doh.pub 两种都出现过），
    // 所以两种都认；缺字段按「成功、没有记录」处理，别把回包结构的变化当故障。
    let status = value
        .get("Status")
        .or_else(|| value.get("status"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    // 非 0 表示 NXDOMAIN / SERVFAIL
    if status != 0 {
        return Vec::new();
    }
    let Some(answer) = value
        .get("Answer")
        .or_else(|| value.get("answer"))
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    answer
        .iter()
        // 只认 A 记录：回包里可能还夹着 CNAME（data 是域名，不是 IP）
        .filter(|a| a.get("type").and_then(serde_json::Value::as_u64) == Some(1))
        .filter_map(|a| a.get("data").and_then(serde_json::Value::as_str))
        .filter_map(|data| data.trim().parse::<Ipv4Addr>().ok())
        .collect()
}

/// 这个 IPv4 能不能当 CDN 节点用。
///
/// 除了标准的私网 / 回环 / 链路本地，还要挡掉两类坑：
/// - `100.64.0.0/10`（CGNAT，运营商大内网）
/// - `198.18.0.0/15`（Clash 等工具的 fake-ip 段，连过去是给代理的假地址）
pub fn is_usable_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    if ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
    {
        return false;
    }
    // 0.0.0.0/8
    if o[0] == 0 {
        return false;
    }
    // 100.64.0.0/10 CGNAT
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return false;
    }
    // 198.18.0.0/15 fake-ip
    if o[0] == 198 && (o[1] == 18 || o[1] == 19) {
        return false;
    }
    // 240.0.0.0/4 保留（含 255.255.255.255，上面 is_broadcast 已覆盖）
    if o[0] >= 240 {
        return false;
    }
    true
}

/// 用户手填的 IP 收口：去掉首尾空白，必须是可用的公网 IPv4。
pub fn normalize_ip(raw: &str) -> Option<String> {
    let ip: Ipv4Addr = raw.trim().parse().ok()?;
    is_usable_ipv4(ip).then(|| ip.to_string())
}

/// 拆 `host:port`。ureq 的 resolver 收到的是 netloc（可能带端口、可能是 `[::1]:443`），
/// 而域名匹配只需要主机名。
pub fn split_netloc(netloc: &str) -> (&str, u16) {
    let raw = netloc.trim();
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some((host, after)) = rest.split_once(']') {
            let port = after
                .strip_prefix(':')
                .and_then(|p| p.trim().parse().ok())
                .unwrap_or(443);
            return (host, port);
        }
    }
    match raw.rsplit_once(':') {
        Some((host, port))
            if !host.is_empty() && !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) =>
        {
            (host, port.parse().unwrap_or(443))
        }
        _ => (raw, 443),
    }
}

/// 命中目标主机就返回钉住的 IP，其余原样走系统解析。
///
/// 注意这里是**同步**调用；`to_socket_addrs` 遇到不认识的域名会阻塞，
/// 所以只被 [`PinnedResolver`] 用在「已经确认是这个主机」的分支上。
pub fn resolve_with(target: &CdnTarget, netloc: &str) -> io::Result<Vec<SocketAddr>> {
    let (host, port) = split_netloc(netloc);
    if host.eq_ignore_ascii_case(&target.host) {
        return Ok(vec![SocketAddr::new(target.ip, port)]);
    }
    (host, port).to_socket_addrs().map(|it| it.collect())
}

/// 把 `cdn.steamusercontent.com` 钉到选出来的那个 IP 上。
///
/// ureq 3 起自定义 resolver 换成了 trait（`unversioned::resolver::Resolver`），
/// 而且要连 connector 一起交给 `Agent::with_parts`——所以这里包一层：非 CDN 的
/// 主机（重定向之类）仍然交给 `DefaultResolver`，别把 DNS 语义弄丢。
#[derive(Debug)]
pub struct PinnedResolver {
    target: CdnTarget,
    fallback: DefaultResolver,
}

impl PinnedResolver {
    pub fn new(target: CdnTarget) -> Self {
        Self {
            target,
            fallback: DefaultResolver::default(),
        }
    }
}

impl Resolver for PinnedResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let Some(authority) = uri.authority() else {
            return Err(ureq::Error::HostNotFound);
        };
        if !authority.host().eq_ignore_ascii_case(&self.target.host) {
            // 不是 CDN：默认解析（带 ip_family 过滤和 DNS 超时）
            return self.fallback.resolve(uri, config, timeout);
        }
        let port = authority.port_u16().unwrap_or(443);
        let netloc = format!("{}:{port}", authority.host());
        let list = resolve_with(&self.target, &netloc).map_err(ureq::Error::Io)?;
        let mut addrs = self.empty();
        for addr in list {
            // 钉住的永远是单个地址；容量满了就丢掉多余的，交给连接阶段报错
            if addrs.try_push(addr).is_err() {
                break;
            }
        }
        Ok(addrs)
    }
}

fn median(values: &mut [Duration]) -> Duration {
    values.sort_unstable();
    values[values.len() / 2]
}

/// 多路来源合并：过滤不可用 IP、按出现顺序去重（保留第一个来源）。
fn merge_sources(sources: Vec<(String, Vec<Ipv4Addr>)>) -> Vec<(Ipv4Addr, String)> {
    let mut seen: HashSet<Ipv4Addr> = HashSet::new();
    let mut out = Vec::new();
    for (source, ips) in sources {
        for ip in ips {
            if is_usable_ipv4(ip) && seen.insert(ip) {
                out.push((ip, source.clone()));
            }
        }
    }
    out
}

fn now_millis() -> u64 {
    crate::libraries::now_millis()
}

// ---------------------------------------------------------------------------
// IP 池
// ---------------------------------------------------------------------------

/// 一轮测速结果构成的节点池，下载线程共享。
///
/// 游标是**粘性**的：`mark_good` 把游标钉在最快那个节点上，之后每条新线程都从
/// 那里开始；`mark_bad` 只给节点打死亡标记，游标顺延到下一个活着的位置。
/// 全部死光 `current()` 返回 `None`，下载自动退回系统 DNS。
pub struct IpPool {
    host: String,
    nodes: Vec<Ipv4Addr>,
    cursor: AtomicUsize,
    dead: Vec<AtomicBool>,
    gen: u64,
}

impl IpPool {
    pub(crate) fn new(host: &str, nodes: Vec<Ipv4Addr>, gen: u64) -> Self {
        let dead = nodes.iter().map(|_| AtomicBool::new(false)).collect();
        Self {
            host: host.to_string(),
            nodes,
            cursor: AtomicUsize::new(0),
            dead,
            gen,
        }
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn generation(&self) -> u64 {
        self.gen
    }

    /// 当前该用的节点；全部标死就是 `None`。
    pub fn current(&self) -> Option<(usize, CdnTarget)> {
        let n = self.nodes.len();
        if n == 0 {
            return None;
        }
        let start = self.cursor.load(Ordering::SeqCst) % n;
        for step in 0..n {
            let idx = (start + step) % n;
            if !self.dead[idx].load(Ordering::SeqCst) {
                if step > 0 {
                    self.cursor.store(idx, Ordering::SeqCst);
                }
                return Some((
                    idx,
                    CdnTarget::new(&self.host, IpAddr::V4(self.nodes[idx])),
                ));
            }
        }
        None
    }

    /// 前 n 个还活着的节点（按游标顺序），只看不改游标。
    ///
    /// 给「下载前实测吞吐」用：要在最快的两三个节点之间比一比，
    /// 但不能因为「比较」就把别的节点标死。
    pub fn candidates(&self, n: usize) -> Vec<(usize, CdnTarget)> {
        let total = self.nodes.len();
        let mut out = Vec::new();
        if total == 0 || n == 0 {
            return out;
        }
        let start = self.cursor.load(Ordering::SeqCst) % total;
        for step in 0..total {
            if out.len() >= n {
                break;
            }
            let idx = (start + step) % total;
            if !self.dead[idx].load(Ordering::SeqCst) {
                out.push((
                    idx,
                    CdnTarget::new(&self.host, IpAddr::V4(self.nodes[idx])),
                ));
            }
        }
        out
    }

    /// 标记节点不可用。幂等：多线程同时打到同一个坏节点，游标只顺延一次。
    pub fn mark_bad(&self, idx: usize) {
        if let Some(flag) = self.dead.get(idx) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// 钉住这个节点：探测成功的那个就是之后所有线程的起点。
    pub fn mark_good(&self, idx: usize) {
        if idx < self.nodes.len() {
            self.dead[idx].store(false, Ordering::SeqCst);
            self.cursor.store(idx, Ordering::SeqCst);
        }
    }
}

// ---------------------------------------------------------------------------
// 全局 Hub：缓存 + 池
// ---------------------------------------------------------------------------

struct Hub {
    dir: PathBuf,
    cache: CdnCache,
    pool: Option<Arc<IpPool>>,
    pool_sig: Option<String>,
    gen: u64,
}

static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();

fn hub() -> &'static Mutex<Hub> {
    HUB.get_or_init(|| {
        Mutex::new(Hub {
            dir: PathBuf::new(),
            cache: CdnCache::default(),
            pool: None,
            pool_sig: None,
            gen: 0,
        })
    })
}

/// 启动时接上配置目录并读一次缓存。只读盘，不联网——开关默认关着，
/// 启动不该因为「测速」卡一下。
pub fn init(dir: &Path) {
    let cache = CdnCache::load(dir);
    if let Ok(mut h) = hub().lock() {
        h.dir = dir.to_path_buf();
        if !cache.nodes.is_empty() {
            logs::info(
                "cdn",
                format!(
                    "载入 CDN 节点缓存：{} 个（最快 {}）",
                    cache.nodes.len(),
                    cache.best.clone().unwrap_or_else(|| "-".into())
                ),
            );
        }
        h.cache = cache;
        // 缓存变了，旧池作废
        h.pool = None;
        h.pool_sig = None;
    }
}

/// 当前生效的候选 IP：手填的优先，其次缓存里通过校验的节点。
fn candidate_ips(settings: &Settings, cache: &CdnCache) -> Vec<Ipv4Addr> {
    if let Some(custom) = settings
        .download_cdn_ip
        .as_deref()
        .and_then(normalize_ip)
        .and_then(|s| s.parse::<Ipv4Addr>().ok())
    {
        return vec![custom];
    }
    cache
        .nodes
        .iter()
        .filter_map(|n| n.ip.parse::<Ipv4Addr>().ok())
        .collect()
}

/// 当前配置是否需要维护优选 IP 池：IP 优选独立开关开着，或者 Steam 浏览加速
/// 开着（加速代理的上游优先用优选 IP；正常会同时打开 IP 优选，这里留个兜底）。
pub fn pool_needed(settings: &Settings) -> bool {
    settings.ip_optimize || settings.steam_accel
}

/// 拿本轮要用的池（不判断下载出口，只看是否需要维护）。返回 `None` 表示
/// 「按系统 DNS 走」：当前既没开 IP 优选也没开 Steam 浏览加速，或者池是空的。
pub fn ensure_pool(settings: &Settings) -> Option<Arc<IpPool>> {
    if !pool_needed(settings) {
        return None;
    }
    let mut guard = hub().lock().ok()?;
    let ips = candidate_ips(settings, &guard.cache);
    if ips.is_empty() {
        return None;
    }
    let sig: String = ips
        .iter()
        .map(|ip| ip.to_string())
        .collect::<Vec<_>>()
        .join(",");
    if let (Some(existing), Some(existing_sig)) = (guard.pool.as_ref(), guard.pool_sig.as_ref()) {
        if *existing_sig == sig {
            return Some(Arc::clone(existing));
        }
    }
    guard.gen += 1;
    let gen = guard.gen;
    let pool = Arc::new(IpPool::new(CDN_HOST, ips, gen));
    guard.pool = Some(Arc::clone(&pool));
    guard.pool_sig = Some(sig);
    Some(pool)
}

/// 拿本轮下载要用的池。返回 `None` 表示「按系统 DNS 走」：
/// 下载出口不是「IP 优选」、IP 优选开关没开、或者池是空的。
pub fn pool(settings: &Settings) -> Option<Arc<IpPool>> {
    if !settings.ip_optimize
        || settings.effective_download_egress() != crate::settings::DOWNLOAD_EGRESS_CDN
    {
        return None;
    }
    ensure_pool(settings)
}

/// 关开关 / 重新测速时把池清掉。缓存文件保留——再打开不用重新测。
pub fn drop_pool() {
    if let Ok(mut h) = hub().lock() {
        h.pool = None;
        h.pool_sig = None;
    }
}

/// 当前已建好的池（不判断开关）。
///
/// 给下载线程用：它们手里没有最新的配置快照，但每取一块都要看一眼「现在还是
/// IP 优选吗、池子还在吗」——开关的判断在 [`pool`] 里做过一次，这里只负责取。
pub fn current_pool() -> Option<Arc<IpPool>> {
    hub().lock().ok()?.pool.clone()
}

/// 某个 IP 的归属地（中文名）。只查内存里的测速缓存，**不发请求**。
///
/// 下载卡片要显示「节点 美国 · 23.62.100.204」：任务里只记了 IP，归属地在测速
/// 缓存里，这里顺手带出来。查不到（缓存过期换了池、手动填的 IP）就是 `None`，
/// 界面退回只显示 IP。
pub fn geo_of(ip: &str) -> Option<String> {
    let cache = hub().lock().ok()?.cache.clone();
    cache
        .nodes
        .iter()
        .find(|n| n.ip == ip)
        .and_then(|n| n.geo.clone())
}

pub fn status(settings: &Settings) -> CdnStatus {
    let cache = hub()
        .lock()
        .map(|h| h.cache.clone())
        .unwrap_or_default();
    let custom_ip = settings
        .download_cdn_ip
        .as_deref()
        .and_then(normalize_ip);
    let on = settings.ip_optimize;
    CdnStatus {
        enabled: on,
        effective: on,
        custom_ip,
        host: CDN_HOST.to_string(),
        best: cache
            .best
            .as_ref()
            .and_then(|ip| cache.nodes.iter().find(|n| &n.ip == ip).cloned())
            .or_else(|| cache.nodes.first().cloned()),
        stale: cache.stale(),
        measured_at: cache.measured_at,
        nodes: cache.nodes,
    }
}

/// 整池替换（测速成功后调用）。
fn replace_cache(cache: CdnCache) {
    let dir = match hub().lock() {
        Ok(mut h) => {
            h.cache = cache.clone();
            h.pool = None;
            h.pool_sig = None;
            h.dir.clone()
        }
        Err(_) => return,
    };
    if let Err(err) = cache.save(&dir) {
        logs::warn("cdn", format!("写 CDN 节点缓存失败：{err}"));
    }
}

// ---------------------------------------------------------------------------
// 网络：DoH / TCP 测速 / HTTPS 校验
// ---------------------------------------------------------------------------

fn doh_agent() -> AppResult<ureq::Agent> {
    Ok(ureq::Agent::new_with_config(probe_config()))
}

/// DoH / 归属地这类「打一枪就走」的请求共用的配置：
/// 连接 3s、整体 4s，足够了；再久也只是把等待摊到界面上。
fn probe_config() -> Config {
    let mut builder = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_global(Some(Duration::from_secs(4)))
        .user_agent(crate::ua::USER_AGENT);
    if let Some(a) = crate::accel::ureq_accel() {
        if let Ok(proxy) = ureq::Proxy::new(&a.proxy_url) {
            builder = builder.tls_config(a.tls).proxy(Some(proxy));
        }
    }
    builder.build()
}

fn resolve_via_doh(url: &str) -> Vec<Ipv4Addr> {
    let Ok(agent) = doh_agent() else {
        return Vec::new();
    };
    match agent.get(url).call() {
        Ok(resp) => parse_doh_json(&crate::netstat::read_text(
            resp,
            crate::netstat::NetKind::Probe,
        )),
        // 网络不通只是这一家没结果，还有别家
        Err(_) => Vec::new(),
    }
}

fn resolve_via_system() -> Vec<Ipv4Addr> {
    match (CDN_HOST, 443u16).to_socket_addrs() {
        Ok(addrs) => addrs
            .filter_map(|a| match a.ip() {
                IpAddr::V4(v4) => Some(v4),
                IpAddr::V6(_) => None,
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// 多家 DoH（含几组 ECS 抽样）+ 系统 DNS 并发解析，合并去重。
/// 整体耗时由最慢的那家决定（≤4s）——并发发出去的，不是挨个等。
fn collect_candidates(cancel: &AtomicBool) -> Vec<(Ipv4Addr, String)> {
    let mut sources: Vec<(String, Vec<Ipv4Addr>)> = Vec::new();
    let system = std::thread::scope(|scope| {
        let mut doh = Vec::new();
        for (name, url) in DOH_ENDPOINTS.iter().chain(ECS_ENDPOINTS.iter()) {
            doh.push((*name, scope.spawn(move || resolve_via_doh(url))));
        }
        let sys = scope.spawn(resolve_via_system);
        for (name, handle) in doh {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if let Ok(ips) = handle.join() {
                if !ips.is_empty() {
                    sources.push((name.to_string(), ips));
                }
            }
        }
        sys.join().unwrap_or_default()
    });
    if !system.is_empty() {
        sources.push(("系统 DNS".to_string(), system));
    }

    // 去重后再截断，避免前三家都是同一批 IP 时名额被白白占掉
    let mut merged = merge_sources(sources);
    merged.truncate(MAX_CANDIDATES);
    merged
}

/// 连一次 TCP:443，三次取中位数。
fn tcp_probe(ip: Ipv4Addr) -> Option<Duration> {
    let addr = SocketAddr::new(IpAddr::V4(ip), 443);
    let mut samples = Vec::with_capacity(TCP_ROUNDS);
    for _ in 0..TCP_ROUNDS {
        let started = Instant::now();
        if let Ok(stream) = TcpStream::connect_timeout(&addr, TCP_TIMEOUT) {
            samples.push(started.elapsed());
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
    if samples.is_empty() {
        None
    } else {
        Some(median(&mut samples))
    }
}

/// 真实发一次 HTTPS 请求确认这个 IP 真的能服务 CDN。
///
/// 判定标准是「拿到了任何 HTTP 响应」：根路径 404 很正常，说明 TLS 握手和
/// HTTP 层都通了；只有传输层错误才算不合格。
fn verify_node(ip: Ipv4Addr) -> Option<Duration> {
    let target = CdnTarget::new(CDN_HOST, IpAddr::V4(ip));
    // 测速校验的是本机直连这个候选 IP（不走 Steam 浏览加速 / 代理），否则钉 IP 形同虚设
    let agent = crate::workshop::download_agent_for(None, Some(&target), false).ok()?;
    let started = Instant::now();
    let result = agent
        .get(&format!("https://{CDN_HOST}/"))
        .header("Range", "bytes=0-0")
        .config()
        .timeout_global(Some(Duration::from_secs(4)))
        .build()
        .call();
    // 校验只发请求、不读响应体：RTT 里已经包含握手，这里只记一次请求
    crate::netstat::count(crate::netstat::NetKind::Probe);
    match result {
        Ok(_) => Some(started.elapsed()),
        // 4xx/5xx 也算通：TLS 握手和 HTTP 层都过了，只是这个路径没有内容
        Err(ureq::Error::StatusCode(_)) => Some(started.elapsed()),
        Err(_) => None,
    }
}

// ---------------------------------------------------------------------------
// 归属地：只给界面看，不参与选优
// ---------------------------------------------------------------------------

/// 归属地查询用的 agent。查不到就查不到，不值得为它等太久。
fn geo_agent() -> AppResult<ureq::Agent> {
    Ok(ureq::Agent::new_with_config(probe_config()))
}

/// 单个 IP 的归属地（中文国家 / 地区）。
///
/// 用的是 ipwho.is 的免费接口：请求里只有一个 IP，不带任何本机信息。
/// 这类查询只在测速收尾、节点定下来之后对入榜的每个 IP 各发一次（最多 12 个），
/// 结果跟着节点一起落盘，下次测速同一个 IP 不再问第二遍。
fn lookup_geo(ip: Ipv4Addr) -> Option<String> {
    let agent = geo_agent().ok()?;
    let url = format!("https://ipwho.is/{ip}?fields=country,country_code");
    let text = agent
        .get(&url)
        .call()
        .ok()
        .map(|resp| crate::netstat::read_text(resp, crate::netstat::NetKind::Probe))?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let code = value
        .get("country_code")
        .and_then(|c| c.as_str())
        .unwrap_or_default();
    // 认不出的国家代码就退回接口给的英文名，总比不显示好
    if let Some(name) = country_zh(code) {
        return Some(name.to_string());
    }
    value
        .get("country")
        .and_then(|c| c.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// 常见国家 / 地区的中文名。
///
/// 只列常用的这些，剩下的交给接口返回的英文名——多列几十个不认识的
/// 国家代码，除了让这个函数变长没有任何好处。
fn country_zh(code: &str) -> Option<&'static str> {
    let code = code.to_ascii_uppercase();
    Some(match code.as_str() {
        "CN" => "中国",
        // 港澳台必须按「中国 + 地区」的说法显示
        "HK" => "中国香港",
        "MO" => "中国澳门",
        "TW" => "中国台湾",
        "JP" => "日本",
        "KR" => "韩国",
        "SG" => "新加坡",
        "US" => "美国",
        "CA" => "加拿大",
        "GB" => "英国",
        "DE" => "德国",
        "FR" => "法国",
        "NL" => "荷兰",
        "BE" => "比利时",
        "CH" => "瑞士",
        "AT" => "奥地利",
        "SE" => "瑞典",
        "NO" => "挪威",
        "DK" => "丹麦",
        "FI" => "芬兰",
        "IE" => "爱尔兰",
        "IT" => "意大利",
        "ES" => "西班牙",
        "PT" => "葡萄牙",
        "PL" => "波兰",
        "CZ" => "捷克",
        "SK" => "斯洛伐克",
        "HU" => "匈牙利",
        "RO" => "罗马尼亚",
        "BG" => "保加利亚",
        "GR" => "希腊",
        "HR" => "克罗地亚",
        "RS" => "塞尔维亚",
        "SI" => "斯洛文尼亚",
        "LT" => "立陶宛",
        "LV" => "拉脱维亚",
        "EE" => "爱沙尼亚",
        "UA" => "乌克兰",
        "RU" => "俄罗斯",
        "TR" => "土耳其",
        "AE" => "阿联酋",
        "SA" => "沙特阿拉伯",
        "IL" => "以色列",
        "IN" => "印度",
        "TH" => "泰国",
        "VN" => "越南",
        "MY" => "马来西亚",
        "ID" => "印尼",
        "PH" => "菲律宾",
        "AU" => "澳大利亚",
        "NZ" => "新西兰",
        "BR" => "巴西",
        "AR" => "阿根廷",
        "CL" => "智利",
        "MX" => "墨西哥",
        "ZA" => "南非",
        "EG" => "埃及",
        _ => return None,
    })
}

/// 给这轮选出来的节点补归属地。
///
/// 上一轮缓存里查过的 IP 先复用（归属地不会天天变），只对没见过的 IP 发请求。
/// 全部失败就是没有归属地，界面上不显示——不能因为查不到就让测速失败。
fn fill_geo(nodes: &mut [CdnNode]) {
    if nodes.is_empty() {
        return;
    }
    let known: HashMap<String, String> = hub()
        .lock()
        .map(|h| {
            h.cache
                .nodes
                .iter()
                .filter_map(|n| n.geo.clone().map(|g| (n.ip.clone(), g)))
                .collect()
        })
        .unwrap_or_default();

    let mut pending: Vec<(usize, Ipv4Addr)> = Vec::new();
    for (idx, node) in nodes.iter_mut().enumerate() {
        if let Some(geo) = known.get(&node.ip) {
            node.geo = Some(geo.clone());
            continue;
        }
        if node.geo.is_none() {
            if let Ok(ip) = node.ip.parse::<Ipv4Addr>() {
                pending.push((idx, ip));
            }
        }
    }

    let mut found: Vec<(usize, String)> = Vec::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(pending.len());
        for (idx, ip) in &pending {
            let idx = *idx;
            let ip = *ip;
            handles.push(scope.spawn(move || (idx, lookup_geo(ip))));
        }
        for handle in handles {
            if let Ok((idx, Some(geo))) = handle.join() {
                found.push((idx, geo));
            }
        }
    });
    for (idx, geo) in found {
        nodes[idx].geo = Some(geo);
    }
}

// ---------------------------------------------------------------------------
// 测速任务
// ---------------------------------------------------------------------------

fn failed(job: &CdnJob, app: &AppHandle, started: Instant, message: String) {
    job.update(app, |st| {
        st.status = "failed".into();
        st.phase = "done".into();
        st.message = message.clone();
        st.error = Some(message);
        st.elapsed_ms = started.elapsed().as_millis() as u64;
        st.cancelling = false;
    });
    job.running.store(false, Ordering::SeqCst);
}

fn measure_blocking(app: &AppHandle, cancel: Arc<AtomicBool>, custom: Option<Ipv4Addr>) {
    let state = app.state::<AppState>();
    let job = &state.cdn;
    let started = Instant::now();

    // 手填的 IP 也要照常测满整池：指定只是「下载用哪个」，不是「只看这一个」。
    // 原来这里在手填时直接把候选换成单条，重测一次就只剩那一行，别的节点全被覆盖掉，
    // 想反悔都没有可比的数据了。现在把它并进候选（标成「手动」，能看出为什么它在列表里），
    // 测完仍然按延迟排序、最优可选，界面上的「使用中」由 settings 里那份指定值决定。
    let mut candidates: Vec<(Ipv4Addr, String)> = collect_candidates(&cancel);
    if let Some(ip) = custom {
        match candidates.iter_mut().find(|(c, _)| *c == ip) {
            Some(entry) => entry.1 = "手动".to_string(),
            None => candidates.push((ip, "手动".to_string())),
        }
    }
    if cancel.load(Ordering::Relaxed) {
        job.update(app, |st| {
            st.status = "canceled".into();
            st.phase = "done".into();
            st.message = "已停止测速".into();
            st.elapsed_ms = started.elapsed().as_millis() as u64;
            st.cancelling = false;
        });
        job.running.store(false, Ordering::SeqCst);
        return;
    }
    if candidates.is_empty() {
        failed(
            job,
            app,
            started,
            "解析不到可用节点：DoH 与系统 DNS 都没有返回公网 IP".to_string(),
        );
        return;
    }

    let total = candidates.len();
    job.update(app, |st| {
        st.phase = "tcp".into();
        st.total = total;
        st.done = 0;
        st.percent = 0.0;
        st.message = format!("正在测速 {total} 个候选节点…");
    });

    // 每节点一条线程并发打通：几十个候选一起打，最慢也就三轮 900ms 超时
    let mut probed: Vec<(Ipv4Addr, String, Duration)> = Vec::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(candidates.len());
        for (ip, source) in &candidates {
            let ip = *ip;
            let source = source.clone();
            handles.push(scope.spawn(move || (ip, source, tcp_probe(ip))));
        }
        for handle in handles {
            if let Ok((ip, source, Some(latency))) = handle.join() { probed.push((ip, source, latency)) }
        }
    });

    if cancel.load(Ordering::Relaxed) {
        job.update(app, |st| {
            st.status = "canceled".into();
            st.phase = "done".into();
            st.message = "已停止测速".into();
            st.elapsed_ms = started.elapsed().as_millis() as u64;
            st.cancelling = false;
        });
        job.running.store(false, Ordering::SeqCst);
        return;
    }
    if probed.is_empty() {
        failed(
            job,
            app,
            started,
            format!("{total} 个候选节点全部连不上（TCP 443 超时）"),
        );
        return;
    }

    probed.sort_by_key(|(_, _, d)| *d);
    probed.truncate(VERIFY_TOP);
    let verify_total = probed.len();
    job.update(app, |st| {
        st.phase = "verify".into();
        st.total = verify_total;
        st.done = 0;
        st.percent = 55.0;
        st.message = format!("正在校验前 {verify_total} 个节点的 HTTPS 连通性…");
    });

    let mut nodes: Vec<CdnNode> = Vec::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(probed.len());
        for (ip, source, tcp) in &probed {
            let ip = *ip;
            let source = source.clone();
            let tcp = *tcp;
            handles.push(scope.spawn(move || (ip, source, tcp, verify_node(ip))));
        }
        let mut done = 0usize;
        for handle in handles {
            done += 1;
            if let Ok((ip, source, tcp, Some(verify))) = handle.join() {
                let latency = (tcp.as_millis() as u64 + verify.as_millis() as u64) / 2;
                nodes.push(CdnNode {
                    ip: ip.to_string(),
                    latency_ms: latency.max(1),
                    source,
                    geo: None,
                    ok: true,
                });
            }
            let percent = 55.0 + (done as f32 / verify_total.max(1) as f32) * 45.0;
            job.update(app, |st| {
                st.done = done;
                st.percent = percent.min(99.0);
            });
        }
    });

    nodes.sort_by_key(|n| n.latency_ms);
    // 归属地放在选优之后：它只影响界面上那一行字，查不到也照样能用
    fill_geo(&mut nodes);

    if nodes.is_empty() {
        failed(
            job,
            app,
            started,
            "节点能连上，但没有一个能完成 HTTPS 校验（可能都被中间设备拦了）".to_string(),
        );
        return;
    }

    let measured_at = now_millis();
    let cache = CdnCache {
        version: CACHE_VERSION,
        host: CDN_HOST.to_string(),
        measured_at,
        best: nodes.first().map(|n| n.ip.clone()),
        nodes: nodes.clone(),
    };
    replace_cache(cache);
    // 缓存换新后旧池已作废：只要 IP 优选 / Steam 浏览加速还开着，立刻按新节点重建
    if let Ok(settings) = state.settings() {
        if pool_needed(&settings) {
            ensure_pool(&settings);
        }
    }
    let best = nodes.first().cloned();
    let count = nodes.len();
    logs::info(
        "cdn",
        format!(
            "CDN 节点优选完成：{count} 个可用，最快 {}{}（{} ms）",
            best.as_ref().map(|n| n.ip.as_str()).unwrap_or("-"),
            best
                .as_ref()
                .and_then(|n| n.geo.as_deref())
                .map(|g| format!(" · {g}"))
                .unwrap_or_default(),
            best.as_ref().map(|n| n.latency_ms).unwrap_or(0)
        ),
    );

    job.update(app, |st| {
        st.status = "done".into();
        st.phase = "done".into();
        st.total = count;
        st.done = count;
        st.percent = 100.0;
        st.nodes = nodes.clone();
        st.best = best.clone();
        st.measured_at = measured_at;
        st.message = match &best {
            Some(n) => format!(
                "已选出 {count} 个节点，最快 {}{} · {} ms",
                n.ip,
                n.geo
                    .as_deref()
                    .map(|g| format!("（{g}）"))
                    .unwrap_or_default(),
                n.latency_ms
            ),
            None => "已完成".to_string(),
        };
        st.elapsed_ms = started.elapsed().as_millis() as u64;
        st.cancelling = false;
    });
    job.running.store(false, Ordering::SeqCst);
}

/// 开始一轮测速。已经有一轮在跑就直接返回它（连点两下不该起两个任务）。
pub fn start(app: &AppHandle) -> AppResult<CdnJobState> {
    let state = app.state::<AppState>();
    let job = &state.cdn;

    if job.is_running() {
        if let Some(snap) = job.snapshot() {
            return Ok(snap);
        }
    }

    let settings = state.settings()?;
    let custom = settings
        .download_cdn_ip
        .as_deref()
        .and_then(normalize_ip)
        .and_then(|s| s.parse::<Ipv4Addr>().ok());

    let initial = CdnJobState {
        status: "measuring".into(),
        phase: "resolving".into(),
        message: match custom {
            // 指定的 IP 只是「额外加测一条」，整池照常测，措辞别让人以为只测它
            Some(ip) => format!("正在解析候选节点，并加测手动指定的 {ip}…"),
            None => "正在解析 CDN 候选节点…".to_string(),
        },
        host: CDN_HOST.to_string(),
        ..Default::default()
    };
    if let Ok(mut slot) = job.state.lock() {
        *slot = Some(initial.clone());
    }
    let flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut slot) = job.cancel.lock() {
        *slot = Some(Arc::clone(&flag));
    }
    job.running.store(true, Ordering::SeqCst);
    let _ = app.emit(EVENT, &initial);

    let handle = app.clone();
    std::thread::spawn(move || measure_blocking(&handle, flag, custom));
    Ok(initial)
}

/// 启动时 / 打开开关时的「需要才测」。
///
/// 只有三件事同时成立才发起：开关开着、下载没走代理、缓存为空或过期。
/// 关着开关时完全安静——默认配置下启动不该有任何网络请求。
static GEO_BUSY: AtomicBool = AtomicBool::new(false);

/// 给缓存里缺归属地的节点补一次（老版本存下来的缓存没有这个字段）。
///
/// 只在用户开着节点优选时调用：没开这个功能，就不该为了显示去问第三方。
/// 一次启动最多跑一遍，查不到就保持空着——归属地只是给人看的参考。
pub fn backfill_geo() {
    if GEO_BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let missing: Vec<(String, Ipv4Addr)> = hub()
        .lock()
        .map(|h| {
            h.cache
                .nodes
                .iter()
                .filter(|n| n.geo.is_none())
                .filter_map(|n| n.ip.parse::<Ipv4Addr>().ok().map(|ip| (n.ip.clone(), ip)))
                .collect()
        })
        .unwrap_or_default();
    if missing.is_empty() {
        GEO_BUSY.store(false, Ordering::SeqCst);
        return;
    }

    std::thread::spawn(move || {
        let mut found: Vec<(String, String)> = Vec::new();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(missing.len());
            for (key, ip) in &missing {
                let key = key.clone();
                let ip = *ip;
                handles.push(scope.spawn(move || (key, lookup_geo(ip))));
            }
            for handle in handles {
                if let Ok((key, Some(geo))) = handle.join() {
                    found.push((key, geo));
                }
            }
        });
        if !found.is_empty() {
            if let Ok(mut h) = hub().lock() {
                for node in &mut h.cache.nodes {
                    if node.geo.is_none() {
                        if let Some((_, geo)) = found.iter().find(|(k, _)| *k == node.ip) {
                            node.geo = Some(geo.clone());
                        }
                    }
                }
                let dir = h.dir.clone();
                let snapshot = h.cache.clone();
                drop(h);
                if let Err(err) = snapshot.save(&dir) {
                    logs::warn("cdn", format!("写 CDN 节点缓存失败：{err}"));
                }
            }
        }
        GEO_BUSY.store(false, Ordering::SeqCst);
    });
}

pub fn start_if_stale(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Ok(settings) = state.settings() else {
        return;
    };
    if !pool_needed(&settings) {
        return;
    }
    // 手填了 IP 就不需要自动测速：用户已经指定了
    if settings.download_cdn_ip.is_some() {
        return;
    }
    let stale = hub().lock().map(|h| h.cache.stale()).unwrap_or(true);
    if !stale {
        return;
    }
    if state.cdn.is_running() {
        return;
    }
    logs::info("cdn", "CDN 节点缓存为空或已过期，开始自动测速");
    if let Err(err) = start(app) {
        logs::warn("cdn", format!("自动测速启动失败：{err}"));
    }
}

#[cfg(test)]
mod cdn_ip_tests {
    use super::*;

    #[test]
    fn parse_doh_json_takes_a_records_only() {
        let text = r#"{
            "Status": 0,
            "Answer": [
                {"name": "cdn.steamusercontent.com", "type": 5, "data": "cdn.akamai.example"},
                {"name": "cdn.steamusercontent.com", "type": 1, "data": "1.2.3.4"},
                {"name": "cdn.steamusercontent.com", "type": 1, "data": " 5.6.7.8 "},
                {"name": "cdn.steamusercontent.com", "type": 1, "data": "not-an-ip"}
            ]
        }"#;
        assert_eq!(
            parse_doh_json(text),
            vec![
                "1.2.3.4".parse::<Ipv4Addr>().unwrap(),
                "5.6.7.8".parse::<Ipv4Addr>().unwrap()
            ],
            "CNAME 和脏数据都要跳过"
        );

        // 小写 status / answer 也要认（doh.pub 两种都出现过）
        let lower = r#"{"status":0,"answer":[{"type":1,"data":"9.9.9.9"}]}"#;
        assert_eq!(parse_doh_json(lower).len(), 1);

        // NXDOMAIN / 脏 JSON 一律空，不 panic
        assert!(parse_doh_json(r#"{"Status":3,"Answer":[]}"#).is_empty());
        assert!(parse_doh_json("<html>502</html>").is_empty());
        assert!(parse_doh_json("").is_empty());
    }

    /// 这里故意用私网 / 保留地址当输入：测的就是「这些不能拿去钉 IP」。
    /// 每行带 `privacy-scan: ignore`，否则提交前钩子会把测试夹具当成泄露。
    #[test]
    fn unusable_addresses_are_rejected() {
        for ip in [
            "10.0.0.1", // privacy-scan: ignore private-ip
            "192.168.1.1", // privacy-scan: ignore private-ip
            "172.20.0.1", // privacy-scan: ignore private-ip
            "127.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "224.0.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "198.18.0.5",
            "198.19.255.1",
            "240.0.0.1",
            "203.0.113.9",
        ] {
            let ip: Ipv4Addr = ip.parse().unwrap();
            assert!(!is_usable_ipv4(ip), "{ip} 不该被当成 CDN 节点");
        }
        for ip in ["1.2.3.4", "23.45.67.89", "198.17.0.1"] {
            let ip: Ipv4Addr = ip.parse().unwrap();
            assert!(is_usable_ipv4(ip), "{ip} 应该可用");
        }
    }

    #[test]
    fn normalize_ip_trims_and_filters() {
        assert_eq!(normalize_ip("  1.2.3.4 "), Some("1.2.3.4".to_string()));
        assert_eq!(normalize_ip("1.2.3"), None);
        assert_eq!(normalize_ip("::1"), None);
        assert_eq!(normalize_ip("10.0.0.1"), None); // privacy-scan: ignore private-ip
        assert_eq!(normalize_ip(""), None);
    }

    #[test]
    fn split_netloc_handles_ports_and_ipv6() {
        assert_eq!(split_netloc("cdn.steamusercontent.com:443"), ("cdn.steamusercontent.com", 443));
        assert_eq!(split_netloc("cdn.steamusercontent.com"), ("cdn.steamusercontent.com", 443));
        assert_eq!(split_netloc("[::1]:8080"), ("::1", 8080));
        assert_eq!(split_netloc("[::1]"), ("::1", 443));
        assert_eq!(split_netloc("127.0.0.1:55123"), ("127.0.0.1", 55123));
    }

    #[test]
    fn resolve_with_pins_only_the_target_host() {
        let target = CdnTarget::new("cdn.steamusercontent.com", "1.2.3.4".parse().unwrap());
        let pinned = resolve_with(&target, "cdn.steamusercontent.com:443").unwrap();
        assert_eq!(pinned, vec!["1.2.3.4:443".parse::<SocketAddr>().unwrap()]);
        // 大小写不影响命中
        let upper = resolve_with(&target, "CDN.SteamUserContent.com:8443").unwrap();
        assert_eq!(upper[0].port(), 8443);

        // 其它主机照常走系统解析
        let local = resolve_with(&target, "localhost:9").unwrap();
        assert!(local.iter().all(|a| a.ip().is_loopback()));
        assert!(!local.is_empty());
    }

    #[test]
    fn pool_cursor_skips_dead_nodes() {
        let ips: Vec<Ipv4Addr> = ["1.1.1.1", "2.2.2.2", "3.3.3.3"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        let pool = IpPool::new("cdn.steamusercontent.com", ips, 1);
        assert_eq!(pool.len(), 3);

        let (idx, target) = pool.current().unwrap();
        assert_eq!((idx, target.ip.to_string()), (0, "1.1.1.1".to_string()));

        pool.mark_bad(0);
        let (idx, _) = pool.current().unwrap();
        assert_eq!(idx, 1, "游标要顺延到下一个活节点");

        // 重复标死同一个节点不该让游标继续往前跳
        pool.mark_bad(0);
        assert_eq!(pool.current().unwrap().0, 1);

        pool.mark_good(0);
        assert_eq!(pool.current().unwrap().0, 0, "探测成功要钉回这个节点");

        pool.mark_bad(0);
        pool.mark_bad(1);
        pool.mark_bad(2);
        assert!(pool.current().is_none(), "全死就该退回系统 DNS");
    }

    #[test]
    fn cache_roundtrip_and_sanitize() {
        let dir = std::env::temp_dir().join(format!("saferoom-cdn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(CdnCache::path(&dir));

        let cache = CdnCache {
            version: CACHE_VERSION,
            host: CDN_HOST.to_string(),
            measured_at: now_millis(),
            best: Some("9.9.9.9".to_string()),
            nodes: vec![
                CdnNode {
                    ip: "1.2.3.4".into(),
                    latency_ms: 40,
                    source: "alidns".into(),
                    geo: None,
                    ok: true,
                },
                CdnNode {
                    ip: "10.0.0.1".into(), // privacy-scan: ignore private-ip
                    latency_ms: 1,
                    source: "系统 DNS".into(),
                    geo: None,
                    ok: true,
                },
            ],
        };
        cache.save(&dir).unwrap();
        let loaded = CdnCache::load(&dir);
        assert_eq!(loaded.nodes.len(), 1, "私网 IP 读回来要剔掉");
        assert_eq!(loaded.nodes[0].ip, "1.2.3.4");
        assert_eq!(loaded.best.as_deref(), Some("1.2.3.4"), "best 无效时退回第一个");
        assert!(!loaded.stale());

        // 版本不对整份丢弃
        let mut text = std::fs::read_to_string(CdnCache::path(&dir)).unwrap();
        text = text.replace("\"version\": 1", "\"version\": 99");
        std::fs::write(CdnCache::path(&dir), text).unwrap();
        assert!(CdnCache::load(&dir).nodes.is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 手动跑一次真实链路（`cargo test --lib live_measure -- --ignored --nocapture`）。
    /// 验证最难离线验证的那件事：钉 IP 之后 TLS 握手仍然用域名做 SNI，证书校验能过。
    #[test]
    #[ignore]
    fn live_measure_smoke() {
        let cancel = AtomicBool::new(false);
        let cands = collect_candidates(&cancel);
        println!("候选：{cands:?}");
        assert!(!cands.is_empty(), "DoH 与系统 DNS 都没返回结果");
        let mut ok = 0;
        for (ip, _) in cands.iter().take(4) {
            if let Some(lat) = tcp_probe(*ip) {
                println!("{ip} tcp {lat:?}");
            }
            if let Some(lat) = verify_node(*ip) {
                println!("{ip} verify {lat:?} 归属地={:?}", lookup_geo(*ip));
                ok += 1;
            }
        }
        assert!(ok > 0, "前 4 个节点没有一个能完成 HTTPS 校验");
    }

    /// 港澳台按「中国 + 地区」显示；认不出的代码不硬猜。
    #[test]
    fn country_names_use_china_region_wording() {
        assert_eq!(country_zh("HK"), Some("中国香港"));
        assert_eq!(country_zh("tw"), Some("中国台湾"));
        assert_eq!(country_zh("MO"), Some("中国澳门"));
        assert_eq!(country_zh("CN"), Some("中国"));
        assert_eq!(country_zh("ZZ"), None);
    }

    #[test]
    fn empty_cache_is_stale() {
        assert!(CdnCache::default().stale());
        let fresh = CdnCache {
            version: CACHE_VERSION,
            measured_at: now_millis(),
            best: Some("1.2.3.4".into()),
            nodes: vec![CdnNode {
                ip: "1.2.3.4".into(),
                latency_ms: 30,
                source: "manual".into(),
                geo: None,
                ok: true,
            }],
            ..Default::default()
        };
        assert!(!fresh.stale());
    }
}
