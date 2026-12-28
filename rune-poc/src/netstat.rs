//! 网络流量统计（移植自主线 `netstat.rs` 的简化版）。
//!
//! 口径与主线一致：只统计下行字节；三份账 `session`（本次运行）/ `today`（今天）/
//! `total`（累计）；按用途分类（下载 / 工坊接口 / 图片 / 更新 / 探测 / 服务器 / 其它）。
//! `today` 与 `total` 定期搬到 `<配置目录>/netstat.json`，「清零」一次抹掉三档。

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const FILE: &str = "netstat.json";
const VERSION: u32 = 1;
const FLUSH_BYTES: u64 = 4 * 1024 * 1024;
const FLUSH_REQUESTS: u64 = 64;
const WRITE_GAP: Duration = Duration::from_secs(20);
const MAX_BODY: u64 = 16 * 1024 * 1024;

/// 流量分类。顺序即界面展示顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetKind {
    Download,
    Workshop,
    Image,
    Update,
    Probe,
    Servers,
    Other,
}

impl NetKind {
    pub const ALL: [NetKind; 7] = [
        Self::Download,
        Self::Workshop,
        Self::Image,
        Self::Update,
        Self::Probe,
        Self::Servers,
        Self::Other,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Download => 0,
            Self::Workshop => 1,
            Self::Image => 2,
            Self::Update => 3,
            Self::Probe => 4,
            Self::Servers => 5,
            Self::Other => 6,
        }
    }
}

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub struct Bucket {
    pub bytes: u64,
    pub requests: u64,
}

struct Stat {
    bytes: AtomicU64,
    requests: AtomicU64,
}

impl Stat {
    const fn new() -> Self {
        Self {
            bytes: AtomicU64::new(0),
            requests: AtomicU64::new(0),
        }
    }
}

static SESSION: OnceLock<[Stat; 7]> = OnceLock::new();
static PENDING_BYTES: AtomicU64 = AtomicU64::new(0);
static PENDING_REQUESTS: AtomicU64 = AtomicU64::new(0);

fn session() -> &'static [Stat; 7] {
    SESSION.get_or_init(|| std::array::from_fn(|_| Stat::new()))
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    version: u32,
    day: String,
    today: [Bucket; 7],
    total: [Bucket; 7],
    since: String,
}

impl Saved {
    fn rollover(&mut self, today: &str) {
        for i in 0..self.today.len() {
            self.total[i].bytes += self.today[i].bytes;
            self.total[i].requests += self.today[i].requests;
            self.today[i] = Bucket::default();
        }
        self.day = today.to_string();
        if self.since.is_empty() {
            self.since = today.to_string();
        }
    }
}

struct Hub {
    dir: PathBuf,
    saved: Saved,
    flushed: [Bucket; 7],
    last_write: Option<Instant>,
    dirty: bool,
}

static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();

fn hub() -> &'static Mutex<Hub> {
    HUB.get_or_init(|| {
        Mutex::new(Hub {
            dir: PathBuf::new(),
            saved: Saved {
                version: VERSION,
                ..Default::default()
            },
            flushed: [Bucket::default(); 7],
            last_write: None,
            dirty: false,
        })
    })
}

/// 本地日期键（`YYYY-MM-DD`）。用 Win32 本地时间而不是自己算 UTC 偏移。
#[cfg(windows)]
fn today_key() -> String {
    #[repr(C)]
    struct WinSystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        ms: u16,
    }
    extern "system" {
        fn GetLocalTime(lp_system_time: *mut WinSystemTime);
    }
    let mut st = WinSystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        ms: 0,
    };
    // SAFETY: 只读系统时间，无所有权
    unsafe { GetLocalTime(&mut st) };
    format!("{:04}-{:02}-{:02}", st.year, st.month, st.day)
}

#[cfg(not(windows))]
fn today_key() -> String {
    "1970-01-01".to_string()
}

/// 启动时接上配置目录并读一次账。
pub fn init(dir: &Path) {
    let path = dir.join(FILE);
    let mut saved = std::fs::read(&path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<Saved>(&raw).ok())
        .unwrap_or_default();
    if saved.version == 0 {
        saved.version = VERSION;
    }
    let today = today_key();
    if saved.day != today {
        saved.rollover(&today);
    }
    if let Ok(mut h) = hub().lock() {
        h.dir = dir.to_path_buf();
        h.saved = saved;
        h.dirty = true;
    }
}

fn should_write(h: &Hub) -> bool {
    match h.last_write {
        None => true,
        Some(at) => at.elapsed() >= WRITE_GAP,
    }
}

impl Hub {
    fn write(&mut self) {
        if self.dir.as_os_str().is_empty() {
            return;
        }
        self.saved.version = VERSION;
        let path = self.dir.join(FILE);
        let body = match serde_json::to_vec_pretty(&self.saved) {
            Ok(v) => v,
            Err(_) => return,
        };
        if std::fs::write(&path, body).is_ok() {
            self.last_write = Some(Instant::now());
            self.dirty = false;
        }
    }
}

/// 把会话增量搬进今日 / 累计（必要时写盘）。
pub fn settle() {
    PENDING_BYTES.store(0, Ordering::Relaxed);
    PENDING_REQUESTS.store(0, Ordering::Relaxed);
    let sess = session();
    let Ok(mut h) = hub().lock() else { return };
    let today = today_key();
    if h.saved.day != today {
        h.saved.rollover(&today);
        h.dirty = true;
    }
    for kind in NetKind::ALL {
        let i = kind.index();
        let bytes = sess[i].bytes.load(Ordering::Relaxed);
        let requests = sess[i].requests.load(Ordering::Relaxed);
        let db = bytes.saturating_sub(h.flushed[i].bytes);
        let dr = requests.saturating_sub(h.flushed[i].requests);
        if db == 0 && dr == 0 {
            continue;
        }
        h.saved.today[i].bytes += db;
        h.saved.today[i].requests += dr;
        h.saved.total[i].bytes += db;
        h.saved.total[i].requests += dr;
        h.flushed[i] = Bucket { bytes, requests };
        h.dirty = true;
    }
    if h.dirty && should_write(&h) {
        h.write();
    }
}

/// 记一次下行流量。
pub fn add_in(kind: NetKind, bytes: u64) {
    if bytes == 0 {
        return;
    }
    session()[kind.index()].bytes.fetch_add(bytes, Ordering::Relaxed);
    if PENDING_BYTES.fetch_add(bytes, Ordering::Relaxed) + bytes >= FLUSH_BYTES {
        settle();
    }
}

/// 记一次请求（响应体为空也算）。
pub fn count(kind: NetKind) {
    session()[kind.index()].requests.fetch_add(1, Ordering::Relaxed);
    if PENDING_REQUESTS.fetch_add(1, Ordering::Relaxed) + 1 >= FLUSH_REQUESTS {
        settle();
    }
}

/// 给任意 reader 套一层计数。
pub struct Counting<R> {
    inner: R,
    kind: NetKind,
}

impl<R> Counting<R> {
    pub fn new(inner: R, kind: NetKind) -> Self {
        Self { inner, kind }
    }
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            add_in(self.kind, n as u64);
        }
        Ok(n)
    }
}

/// 读文本响应体并记账（替代直接 `take().read_to_string()`）。
pub fn read_text(resp: ureq::http::Response<ureq::Body>, kind: NetKind, limit: u64) -> io::Result<String> {
    count(kind);
    let mut text = String::new();
    Counting::new(
        resp.into_body().into_reader().take(limit.min(MAX_BODY)),
        kind,
    )
    .read_to_string(&mut text)?;
    Ok(text)
}

/// 读字节响应体并记账。
pub fn read_bytes(resp: ureq::http::Response<ureq::Body>, kind: NetKind, limit: u64) -> io::Result<Vec<u8>> {
    count(kind);
    let mut out = Vec::new();
    Counting::new(resp.into_body().into_reader().take(limit.min(MAX_BODY)), kind)
        .read_to_end(&mut out)?;
    Ok(out)
}

fn session_bucket(kind: NetKind) -> Bucket {
    let i = kind.index();
    Bucket {
        bytes: session()[i].bytes.load(Ordering::Relaxed),
        requests: session()[i].requests.load(Ordering::Relaxed),
    }
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct Snapshot {
    pub session: [Bucket; 7],
    pub today: [Bucket; 7],
    pub total: [Bucket; 7],
    pub since: String,
}

pub fn snapshot() -> Snapshot {
    settle();
    let sess = std::array::from_fn(|i| session_bucket(NetKind::ALL[i]));
    let Ok(h) = hub().lock() else {
        return Snapshot {
            session: sess,
            today: [Bucket::default(); 7],
            total: [Bucket::default(); 7],
            since: String::new(),
        };
    };
    Snapshot {
        session: sess,
        today: h.saved.today,
        total: h.saved.total,
        since: h.saved.since.clone(),
    }
}

/// 清空全部统计（会话 + 今日 + 累计）。
pub fn reset() {
    for stat in session() {
        stat.bytes.store(0, Ordering::Relaxed);
        stat.requests.store(0, Ordering::Relaxed);
    }
    PENDING_BYTES.store(0, Ordering::Relaxed);
    PENDING_REQUESTS.store(0, Ordering::Relaxed);
    if let Ok(mut h) = hub().lock() {
        h.saved.today = [Bucket::default(); 7];
        h.saved.total = [Bucket::default(); 7];
        h.flushed = [Bucket::default(); 7];
        h.dirty = true;
        h.write();
    }
}

// ---------------------------------------------------------------------------
// 计费网络判定（Rune 原型简化：只保留界面需要的字段；Windows 上系统未提供时按不计费处理）
// ---------------------------------------------------------------------------

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
#[derive(Clone, Debug)]
pub struct NetCost {
    /// 计费（按流量收费 / 系统标记了按流量计费）
    pub metered: bool,
    /// `unrestricted` / `fixed` / `variable` / `unknown`
    pub cost: String,
    /// 网络名：Wi-Fi 是 SSID，有线是连接名
    pub network: String,
    /// 蜂窝网络
    pub wwan: bool,
    /// 有网
    pub connected: bool,
    /// 判定失败时的原因；此时 `metered` 一律为 false
    pub error: Option<String>,
}

/// 查当前网络的计费状态（结果进程内缓存；Rune 原型不做 WinRT 查询，按「已连接 · 不计费」展示）。
pub fn net_cost() -> NetCost {
    static COST: OnceLock<NetCost> = OnceLock::new();
    COST.get_or_init(|| NetCost {
        metered: false,
        cost: "unrestricted".to_owned(),
        network: String::new(),
        wwan: false,
        connected: true,
        error: None,
    })
    .clone()
}
