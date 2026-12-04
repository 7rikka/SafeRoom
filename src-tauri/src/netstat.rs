//! 网络流量统计。
//!
//! 目的只有一个：让用户知道「这个程序到底花了多少流量、花在哪」。所有的计数都在
//! 真正读响应体的地方打点，不做估算——估出来的数字比没有更糟。
//!
//! 口径：
//!
//! - **只统计下行**。本程序发出的请求基本都是 GET，请求头几百字节，算了也没有意义；
//!   唯一的上行是更新检查的 POST 表单，同样可以忽略。
//! - **三份账**：`session`（本次运行）、`today`（今天）、`total`（累计）。
//!   前两份在内存里用原子变量累加，`today` / `total` 定期搬到 `netstat.json`。
//! - **按用途分类**：MOD 下载、工坊解析、图片、更新检查、测速探测、服务器列表、其它。
//!   分类由调用方在打点时给出，这里不做主机名推断——同一个域名也会有不同的用途。
//!
//! 为什么不用 `GetProcessIoCounters`：那是整进程的 TCP 总量，既拆不出用途，
//! 也会把本机回环和局域网流量算进来。埋点虽然要改的地方多，但数字能对得上。

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const FILE: &str = "netstat.json";
const VERSION: u32 = 1;
/// 攒够这么多字节就把会话增量搬进「今日 / 累计」，避免每读 128 KB 都去抢锁。
const FLUSH_BYTES: u64 = 4 * 1024 * 1024;
/// 请求数攒够这么多次也搬一次：解析类请求体很小，只看字节可能很久都不落账。
const FLUSH_REQUESTS: u64 = 64;
/// 两次写盘的最小间隔。写的是几十字节的 JSON，但没必要每秒都碰硬盘。
const WRITE_GAP: Duration = Duration::from_secs(20);
/// 单次响应体读取上限，和 ureq `into_string()` 默认的 10 MB 保持同一量级。
const MAX_BODY: u64 = 16 * 1024 * 1024;

/// 流量分类。顺序即前端展示顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetKind {
    /// MOD 本体下载（Steam CDN 分块 / 整文件）
    Download,
    /// 工坊接口：详情、搜索、作者、依赖
    Workshop,
    /// 封面、截图、外链图
    Image,
    /// 版本检查与安装包
    Update,
    /// 节点测速、DoH 查询、连通性探测
    Probe,
    /// 服务器列表
    Servers,
    /// 兜底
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

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Download => "download",
            Self::Workshop => "workshop",
            Self::Image => "image",
            Self::Update => "update",
            Self::Probe => "probe",
            Self::Servers => "servers",
            Self::Other => "other",
        }
    }

    fn index(self) -> usize {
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

/// 给前端的一份分类账。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindStat {
    pub kind: &'static str,
    pub bytes: u64,
    pub requests: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// 本次运行
    pub session: Vec<KindStat>,
    /// 今天（含本次运行）
    pub today: Vec<KindStat>,
    /// 有记录以来
    pub total: Vec<KindStat>,
    /// 今天的日期键，前端不用管，调试时有用
    pub day: String,
    /// 累计从哪天开始记的
    pub since: String,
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
    /// 当前 `today` 对应的日期（本地时间 `YYYY-MM-DD`）
    day: String,
    today: [Bucket; 7],
    total: [Bucket; 7],
    /// 累计的起点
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
    /// 已经搬进 `saved` 的会话量。会话计数是只增不减的，用差量算新增，
    /// 比每次清零会话计数安全——清零那一瞬间可能正好有线程在累加。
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

/// 本地日期键。用 Win32 而不是自己算 UTC 偏移：用户的「今天」是本地时区的今天。
#[cfg(windows)]
fn today_key() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;

    // SAFETY: 只读系统时间，无参数、无所有权
    let st = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}

#[cfg(not(windows))]
fn today_key() -> String {
    // 非 Windows 只是编译期兜底；本项目只发 Windows 版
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
    // 跨天启动：把昨天的今日本滚进累计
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
            Err(err) => {
                crate::logs::warn("net", format!("网络统计序列化失败：{err}"));
                return;
            }
        };
        if let Err(err) = std::fs::write(&path, body) {
            crate::logs::warn("net", format!("网络统计写盘失败：{err}"));
            return;
        }
        self.last_write = Some(Instant::now());
        self.dirty = false;
    }
}

/// 把会话增量搬进今日 / 累计（必要时写盘）。
///
/// 可以在任何线程调用；内部有锁，但只在攒够量或主动取快照时才跑到这里。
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
    session()[kind.index()]
        .bytes
        .fetch_add(bytes, Ordering::Relaxed);
    if PENDING_BYTES.fetch_add(bytes, Ordering::Relaxed) + bytes >= FLUSH_BYTES {
        settle();
    }
}

/// 记一次请求（响应体为空也算）。
pub fn count(kind: NetKind) {
    session()[kind.index()]
        .requests
        .fetch_add(1, Ordering::Relaxed);
    if PENDING_REQUESTS.fetch_add(1, Ordering::Relaxed) + 1 >= FLUSH_REQUESTS {
        settle();
    }
}

/// ureq 3 的响应就是 `http::Response<Body>`，没有自己的包装类型了。
/// 这个别名只为了让各个调用点的签名短一点。
pub type Resp = ureq::http::Response<ureq::Body>;

/// 状态码取数字。ureq 3 返回的是 `StatusCode`，和 `200` 直接比不了。
pub fn status_code(resp: &Resp) -> u16 {
    resp.status().as_u16()
}

/// 取一个响应头的文本值；没有或不是合法 ASCII 都算没有。
pub fn header_str<'a>(resp: &'a Resp, name: &str) -> Option<&'a str> {
    resp.headers().get(name)?.to_str().ok()
}

/// 读响应体并记账。
///
/// 替代 ureq 的 `into_string()`：错误一律吞掉（原来的调用点也都是
/// `unwrap_or_default()`），但读到的字节要老实记下来。
pub fn read_text(resp: Resp, kind: NetKind) -> String {
    try_read_text(resp, kind).unwrap_or_default()
}

/// 同上，但把读取错误交回调用方（更新检查需要区分「读失败」和「内容不对」）。
pub fn try_read_text(resp: Resp, kind: NetKind) -> io::Result<String> {
    count(kind);
    let mut text = String::new();
    Counting::new(resp.into_body().into_reader().take(MAX_BODY), kind)
        .read_to_string(&mut text)?;
    Ok(text)
}

/// 读响应体到字节数组并记账（图片用）。
pub fn read_bytes(resp: Resp, kind: NetKind, limit: u64) -> io::Result<Vec<u8>> {
    count(kind);
    let mut out = Vec::new();
    Counting::new(resp.into_body().into_reader().take(limit), kind).read_to_end(&mut out)?;
    Ok(out)
}

/// 给任意 reader 套一层计数。下载链路自己按块读，也直接用它。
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

fn kind_stat(k: NetKind, b: Bucket) -> KindStat {
    KindStat {
        kind: k.as_str(),
        bytes: b.bytes,
        requests: b.requests,
    }
}

fn session_bucket(kind: NetKind) -> Bucket {
    let i = kind.index();
    Bucket {
        bytes: session()[i].bytes.load(Ordering::Relaxed),
        requests: session()[i].requests.load(Ordering::Relaxed),
    }
}

pub fn snapshot() -> Snapshot {
    settle();
    let sess = NetKind::ALL.map(|k| kind_stat(k, session_bucket(k))).to_vec();
    let Ok(h) = hub().lock() else {
        return Snapshot {
            session: sess.clone(),
            today: sess.clone(),
            total: sess,
            day: String::new(),
            since: String::new(),
        };
    };
    Snapshot {
        session: sess,
        today: NetKind::ALL
            .map(|k| kind_stat(k, h.saved.today[k.index()]))
            .to_vec(),
        total: NetKind::ALL
            .map(|k| kind_stat(k, h.saved.total[k.index()]))
            .to_vec(),
        day: h.saved.day.clone(),
        since: h.saved.since.clone(),
    }
}

/// 清空全部统计（会话 + 今日 + 累计）。
///
/// 不复位 `since`：它记录的是「这份账从哪天开始记」，重置只清数字。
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

#[cfg(test)]
mod netstat_tests {
    use super::*;

    /// 测试跑在同一个进程里，全局状态是共享的：既不能互相清账，也不能并行累加。
    /// 用一把锁把用例串起来，返回值拿着就一直锁着。
    static LOCK: Mutex<()> = Mutex::new(());

    fn fresh() -> std::sync::MutexGuard<'static, ()> {
        let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        guard
    }

    #[test]
    fn counts_are_split_by_kind() {
        let _guard = fresh();
        add_in(NetKind::Download, 1024);
        add_in(NetKind::Download, 512);
        count(NetKind::Download);
        add_in(NetKind::Image, 64);
        count(NetKind::Image);

        let snap = snapshot();
        let dl = snap.session.iter().find(|s| s.kind == "download").unwrap();
        let img = snap.session.iter().find(|s| s.kind == "image").unwrap();
        assert_eq!(dl.bytes, 1536);
        assert_eq!(dl.requests, 1);
        assert_eq!(img.bytes, 64);
        assert_eq!(img.requests, 1);
    }

    #[test]
    fn today_matches_session_after_settle() {
        let _guard = fresh();
        add_in(NetKind::Workshop, 900);
        let snap = snapshot();
        let today: u64 = snap.today.iter().map(|s| s.bytes).sum();
        assert_eq!(today, 900);
        let total: u64 = snap.total.iter().map(|s| s.bytes).sum();
        assert_eq!(total, 900);
    }

    #[test]
    fn reset_clears_everything() {
        let _guard = fresh();
        add_in(NetKind::Servers, 4096);
        reset();
        let snap = snapshot();
        assert!(snap.session.iter().all(|s| s.bytes == 0));
        assert!(snap.today.iter().all(|s| s.bytes == 0));
        assert!(snap.total.iter().all(|s| s.bytes == 0));
    }

    #[test]
    fn counting_reader_records_bytes() {
        let _guard = fresh();
        let data = vec![7u8; 3000];
        let mut out = Vec::new();
        Counting::new(&data[..], NetKind::Update)
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(out.len(), 3000);
        let snap = snapshot();
        let up = snap.session.iter().find(|s| s.kind == "update").unwrap();
        assert_eq!(up.bytes, 3000);
    }

    #[test]
    fn rollover_moves_today_into_total() {
        let mut saved = Saved {
            version: VERSION,
            day: "2026-01-01".into(),
            since: "2026-01-01".into(),
            ..Default::default()
        };
        saved.today[0] = Bucket {
            bytes: 100,
            requests: 2,
        };
        saved.rollover("2026-01-02");
        assert_eq!(saved.day, "2026-01-02");
        assert_eq!(saved.today[0].bytes, 0);
        assert_eq!(saved.total[0].bytes, 100);
        assert_eq!(saved.total[0].requests, 2);
    }
}
