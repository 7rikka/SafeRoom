//! 下载队列。
//!
//! 工坊页面只负责「入队」，真正的下载由这里的后台调度线程派出去跑：
//! 排队 → 解析直链 → 下载 → 校验 → 入库，状态变化通过 `downloads://update`
//! 推给前端（只推变化的那一条，不推整表）。
//!
//! 同时在跑的任务数由设置里的「同时下载任务数」决定（1~5，默认 2）：
//! 每条任务自己还会开多路连接，所以任务级并发只是为了让一堆小 MOD 不至于
//! 一个个排队，并不是越多越快。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{AppError, AppResult};
use crate::l4d2::addons::{self, now_millis};
use crate::libraries;
use crate::library_toggle;
use crate::state::AppState;
use crate::workshop::{
    self, CancelFlag, ChunkProgress, DownloadOutcome, PauseFlag, PhaseReporter, ProgressSnapshot,
};

pub const EVENT: &str = "downloads://update";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadTask {
    /// 队列内唯一 key（同一个物品重复下载也各算一条）
    pub key: String,
    pub workshop_id: String,
    pub title: String,
    pub thumb: Option<String>,
    pub library_id: String,
    pub library_name: String,
    /// queued / resolving / downloading / copying / paused / done / error / canceled
    pub status: String,
    pub percent: f32,
    pub message: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// 字节/秒，来自两次进度回调的差分
    pub speed: u64,
    pub threads: u32,
    /// 每个下载线程（Range 分块）的独立进度，非分块下载时为空
    pub chunks: Vec<ChunkProgress>,
    pub source: Option<String>,
    /// 这条任务走 CDN 时实际用的代理地址（`None` = 直连）。
    /// 界面据此在任务名后面挂「代理」标签，让用户知道流量从哪出去的。
    pub proxy: Option<String>,
    /// 这一轮下载钉住的 CDN 节点（`None` = 按系统 DNS 解析）。
    /// 和 `proxy` 互斥；界面在任务卡上挂「节点 x.x.x.x」。
    #[serde(default)]
    pub cdn_ip: Option<String>,
    /// 上面那个节点的归属地（中文国家 / 地区名，`None` = 当时没查到）。
    /// 跟着 `cdn_ip` 一起落进记录：卡片上「节点 美国 · 23.62.100.204」比一串
    /// 数字好认。归属地只在测速缓存里，下载完缓存过期了也还能显示当时那个。
    #[serde(default)]
    pub cdn_geo: Option<String>,
    /// 这一轮是否走「IP 优选」。
    ///
    /// 和 `cdn_ip` 分开：出口切到优选后、池子还没测出节点（或者连接刚好在重建），
    /// `cdn_ip` 是空的但流量确实按优选走。只看 `cdn_ip` 的界面会把这时的卡片写成
    /// 「直连」，用户以为开关没生效——正是这一格存在的理由。
    #[serde(default)]
    pub cdn: bool,
    /// 入队时从工坊详情页带过来的 CDN 直链。
    ///
    /// 详情页本来就已经解析过一次 `file_url`，下载时再调一次接口纯属白等两秒。
    /// 带上它就直接开始探测；链接过期（UGC 换了 CDN 地址）时下载那边会重新解析。
    /// 深链、清单批量、更新下载这些拿不到详情的入口留 `None`，行为不变。
    #[serde(default)]
    pub direct_url: Option<String>,
    pub files: Vec<String>,
    /// 落盘的文件现在还在不在库里。
    ///
    /// 队列记录是账本：下完之后用户去 MOD 库把那个 MOD 删了，记录不会自己消失。
    /// 工坊页拿这条记录当「当前状态」，就会一直挂着「已完成 · 已写入『mod』」，
    /// 看着像文件还在。这里只在列列表时按磁盘重算（只查 `done` 的几条，代价可忽略），
    /// 不参与落盘语义——重启后旧值会被重新算。
    #[serde(default = "present_by_default")]
    pub files_present: bool,
    pub error: Option<String>,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    /// 续传偏移：每个分块已经落盘多少字节。只给后端用，前端不需要
    #[serde(skip)]
    pub resume: Vec<u64>,
    /// 暂停时保留的半成品路径（`<id>.<ext>.part`），取消/移除时据此清理
    #[serde(skip)]
    pub part: Option<PathBuf>,
    /// 合集任务的子项（空 = 普通单物品任务）。
    ///
    /// 合集任务自己**不下载**，也不占下载槽位：它把子项拆成普通任务扔进队列，
    /// 自己只汇总进度。这样分包地图的每一 Part 都复用同一套下载/校验/续传逻辑，
    /// 出问题也能单条重试。
    #[serde(default)]
    pub items: Vec<DownloadItem>,
    /// 合集名（合集任务才有）
    #[serde(default)]
    pub group_name: Option<String>,
    /// 来源工坊合集 id（合集任务才有），下完建合集时记进去
    #[serde(default)]
    pub collection_id: Option<String>,
    /// 父合集任务的 key（子任务才有）。前端靠它把子任务从列表里藏起来
    #[serde(default)]
    pub parent: Option<String>,
    /// 下载新版时保留旧版：落盘前先把已有的 `<id>.vpk` 改名成 `<id>_v1.vpk`
    #[serde(default)]
    pub keep_old: bool,
    /// 落盘文件是压缩包时的格式（`zip` / `7z` / `rar` …）；VPK 为 None。
    /// 界面据此标「压缩包」并弹安全警告，且不提供推送/启用入口。
    #[serde(default)]
    pub archive: Option<String>,
}

/// 合集任务里的一个子项（对应一个工坊物品）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DownloadItem {
    pub workshop_id: String,
    pub title: String,
    /// queued / resolving / downloading / done / error / canceled
    pub status: String,
    pub bytes_total: u64,
    /// 落盘后的相对文件名（完成后才有）
    pub file: Option<String>,
    pub error: Option<String>,
    /// 派出去的子任务 key
    pub task_key: Option<String>,
}

/// `files_present` 的缺省值：老记录里没有这个字段，当成文件还在，
/// 由 `mark_presence` 在列列表时按磁盘改写。
fn present_by_default() -> bool {
    true
}

/// 把这一拍的出口信息写进任务。
///
/// 只有 `downloading` 阶段带真实出口：解析、校验、缓存复制、收尾这几步上报的是
/// `ProgressSnapshot::default()`（出口三格全空）。照着一律覆盖，文件刚下完、
/// 一进校验就会从「节点 x.x.x.x」变回「直连」，合集壳又被镜像成直连——
/// 卡片在「优选 / 直连」之间一秒闪好几下，看着像开关没生效。
///
/// 下载中仍然是**覆盖**而不是只填空：用户可能下到一半把出口从代理切成直连，
/// 旧值留着卡片会一直挂着「代理」。
fn apply_egress(task: &mut DownloadTask, phase: &str, snap: &ProgressSnapshot) {
    if phase != "downloading" {
        return;
    }
    task.proxy = snap.proxy.as_deref().map(crate::workshop::mask_proxy);
    // 出口是不是优选（和有没有钉到节点无关）：切了出口的下一块就会变成新值，
    // 界面据此决定写「IP 优选」还是「直连」。
    task.cdn = snap.cdn;
    // 优选节点：只在开了优选时才有值。本轮没有节点（切了代理 / 直连）就把上一轮
    // 那个清掉，免得写着「节点 x.x.x.x」其实早就没在用了。归属地顺手带上
    // （「节点 比利时 · 88.221.83.25」），只查本地缓存；节点换了才重查，
    // 不必每次回调都翻一遍池子。
    if let Some(ip) = &snap.cdn_ip {
        if task.cdn_ip.as_deref() != Some(ip.as_str()) {
            task.cdn_geo = crate::cdn_ip::geo_of(ip);
        }
        task.cdn_ip = Some(ip.clone());
    } else if task.cdn_ip.is_some() {
        task.cdn_ip = None;
        task.cdn_geo = None;
    }
}

impl DownloadTask {
    pub fn new(workshop_id: &str, library_id: &str, library_name: &str) -> Self {
        let stamp = now_millis();
        Self {
            key: format!("{workshop_id}-{stamp}"),
            workshop_id: workshop_id.to_string(),
            title: format!("工坊物品 {workshop_id}"),
            thumb: None,
            library_id: library_id.to_string(),
            library_name: library_name.to_string(),
            status: "queued".to_string(),
            percent: 0.0,
            message: "排队中…".to_string(),
            bytes_done: 0,
            bytes_total: 0,
            speed: 0,
            threads: 0,
            chunks: Vec::new(),
            source: None,
            proxy: None,
            cdn_ip: None,
            cdn_geo: None,
            cdn: false,
            direct_url: None,
            files: Vec::new(),
            files_present: true,
            error: None,
            created_at: stamp,
            started_at: None,
            finished_at: None,
            resume: Vec::new(),
            part: None,
            items: Vec::new(),
            group_name: None,
            collection_id: None,
            parent: None,
            keep_old: false,
            archive: None,
        }
    }

    /// 合集任务：一个不下载的壳，只为把 N 个子项汇总成一条列表项。
    pub fn new_group(
        name: &str,
        collection_id: Option<&str>,
        library_id: &str,
        library_name: &str,
        items: Vec<DownloadItem>,
    ) -> Self {
        let stamp = now_millis();
        let mut task = Self::new(&format!("group-{stamp}"), library_id, library_name);
        // key 和 workshop_id 都带上时间戳：同一个合集下两次不能互相顶掉
        task.key = format!("group-{stamp}");
        task.title = name.to_string();
        task.group_name = Some(name.to_string());
        task.collection_id = collection_id.map(|s| s.to_string());
        // 合集任务不是「排队中」：take_next 只取 status == queued，
        // 用 queued 会把一个根本不下载的壳派给 worker，白占一个槽位
        task.status = "grouping".to_string();
        task.message = "准备下载…".to_string();
        task.bytes_total = items.iter().map(|i| i.bytes_total).sum();
        task.items = items;
        task
    }

    /// 是不是合集任务（壳）
    pub fn is_group(&self) -> bool {
        !self.items.is_empty() || self.status == "grouping"
    }

    /// 还在队列里（含暂停）。暂停的任务仍占着库里的半成品，不能当历史记录处理。
    pub fn is_active(&self) -> bool {
        matches!(
            self.status.as_str(),
            // grouping：合集任务的壳，子任务没跑完之前它一直在队里
            "queued" | "resolving" | "downloading" | "copying" | "paused" | "grouping"
        )
    }

    /// 正在写盘：这种任务不能从列表里直接删掉，得先取消。
    pub fn is_downloading(&self) -> bool {
        matches!(
            self.status.as_str(),
            "resolving" | "downloading" | "copying"
        )
    }
}

/// 按磁盘现状标一遍「文件还在不在」。
///
/// 只核 `done` 的那几条：其它状态本来就没有落盘文件，暂停的还留着一份半成品，
/// 都不该被当成「文件没了」。库被移除时同样算没有——那条记录已经无处可落。
pub fn mark_presence(settings: &crate::settings::Settings, tasks: &mut [DownloadTask]) {
    for task in tasks.iter_mut().filter(|t| t.status == "done") {
        let Some(lib) = settings.library(&task.library_id) else {
            task.files_present = false;
            continue;
        };
        let root = Path::new(&lib.path);
        // 早一批记录的 `files` 是空的：`done` 是进度回调先写的，收尾那次更新
        // （补文件名 + finished_at）没落盘（应用正好在那一刻被关掉）。这种记录不能
        // 因为「没有文件名可核」就当成文件还在——库里早删了，工坊页却一直显示
        // 「已完成 · 已写入」，正是这个漏判。按下发时的落位规则去盘上找一个。
        if task.files.is_empty() && task.items.is_empty() {
            match find_vpk(root, &task.workshop_id) {
                Some(rel) => {
                    // 顺手把文件名补进记录，卡片上「已写入」那一串才有东西可说
                    task.files = vec![rel];
                    task.files_present = true;
                }
                None => task.files_present = false,
            }
            continue;
        }
        task.files_present = task_files_present(root, task);
    }
}

/// 这条任务落盘的文件现在还在不在。
///
/// 文件名有两个来源：普通任务 / 子任务的 `files`，以及合集任务 `items[].file`。
/// 都核不到（早期记录、子任务已被清掉）时按 `<id>/` 或 `<id>.vpk` 兜底，
/// 一个都认不出来才维持原判——宁可说「还在」，也别把正常记录误标成已删除。
fn task_files_present(root: &Path, task: &DownloadTask) -> bool {
    for rel in &task.files {
        if !root.join(rel).is_file() {
            return false;
        }
    }
    for item in task.items.iter().filter(|i| i.status == "done") {
        match item.file.as_deref() {
            Some(rel) => {
                if !root.join(rel).is_file() {
                    return false;
                }
            }
            None => {
                if !has_vpk(root, &item.workshop_id) {
                    return false;
                }
            }
        }
    }
    // 上面任何一条对不上就已经返回 false 了；走到这里说明核到的都在，
    // 或者压根没有可核的（早期记录），两种情况都算「还在」
    true
}

/// 按物品 id 在库里找它的 vpk，返回相对库根的路径。
///
/// 只用文件名规则（没有 vpk 索引可查），覆盖应用自己会写出来的几种落位：
/// 自建库 `<id>/<id>.vpk`、`<id>/<id>_v1.vpk`、用户改过名的 `<id>/任意.vpk`；
/// 游戏库平铺 `<id>.vpk`、`<id>_v1.vpk`。
fn find_vpk(root: &Path, id: &str) -> Option<String> {
    let id_lower = id.to_ascii_lowercase();
    // 自建库：物品自己的文件夹里有任意 vpk 就算（改过名也认得出）
    if let Ok(entries) = std::fs::read_dir(root.join(id)) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.to_ascii_lowercase().ends_with(".vpk") && entry.path().is_file() {
                return Some(format!("{id}/{name}"));
            }
        }
    }
    // 游戏库是平铺的：`<id>.vpk` / `<id>_v1.vpk` / `<id>_自定义.vpk`
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            let hit = lower.ends_with(".vpk")
                && (lower.starts_with(&format!("{id_lower}."))
                    || lower.starts_with(&format!("{id_lower}_")));
            if hit && entry.path().is_file() {
                return Some(name);
            }
        }
    }
    None
}

/// 库里有没有这件物品：自建库是 `<id>/<id>.vpk`，游戏库是平铺的 `<id>.vpk`。
fn has_vpk(root: &Path, id: &str) -> bool {
    find_vpk(root, id).is_some()
}

/// 入队结果：`created=false` 表示队列里已经有一条同物品（同一个库），返回的是复用的那条。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnqueueResult {
    pub task: DownloadTask,
    pub created: bool,
}

/// 标题还是深链刚入队时的占位（`工坊物品 123`），没拿到真名。
fn is_placeholder_title(title: &str) -> bool {
    let t = title.trim();
    // 「工坊合集 x」是合集的占位名（先入队、子项后台解析），真名到了要顶掉它
    t.starts_with("工坊物品 ") || t.starts_with("工坊合集 ")
}

/// 磁盘上的下载记录：就一张任务表，顺序即入队顺序。
#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    tasks: Vec<DownloadTask>,
}

/// 上次退出时还没收尾的状态。`verifying` 也算：那会儿文件还没改名落位。
fn unfinished(status: &str) -> bool {
    matches!(
        status,
        // grouping：合集任务的壳。重启后它同样收不了尾（子任务早被标成 canceled 了），
        // 所以要跟普通任务一样被清理，否则界面上永远挂着一个「准备下载…」
        "queued" | "resolving" | "downloading" | "copying" | "verifying" | "paused" | "grouping"
    )
}

/// 超出上限时从**最旧的已结束任务**开始丢：正在跑的一条都不能丢。
fn trimmed(tasks: &[DownloadTask]) -> Vec<DownloadTask> {
    if tasks.len() <= MAX_PERSISTED {
        return tasks.to_vec();
    }
    let mut out = tasks.to_vec();
    let mut excess = out.len() - MAX_PERSISTED;
    let mut index = 0;
    while excess > 0 && index < out.len() {
        if unfinished(&out[index].status) {
            index += 1;
        } else {
            out.remove(index);
            excess -= 1;
        }
    }
    out
}

pub struct DownloadManager {
    tasks: Mutex<Vec<DownloadTask>>,
    cancels: Mutex<HashMap<String, CancelFlag>>,
    pauses: Mutex<HashMap<String, PauseFlag>>,
    running: Mutex<bool>,
    /// 队列级暂停：暂停后 worker 不再取新任务
    queue_paused: AtomicBool,
    /// 正在跑（已经派出去、还没收尾）的任务数
    active: AtomicUsize,
    /// 同时跑几条，跟着设置里的「同时下载任务数」走
    limit: AtomicUsize,
    /// 落盘位置（`%APPDATA%\<标识>\downloads.json`）；没设就只在内存里跑
    store: Mutex<Option<PathBuf>>,
}

/// 最多保留多少条任务记录。下载历史会一直长，封个顶（300 条约 100 KB）。
const MAX_PERSISTED: usize = 300;

impl Default for DownloadManager {
    fn default() -> Self {
        Self {
            tasks: Mutex::new(Vec::new()),
            cancels: Mutex::new(HashMap::new()),
            pauses: Mutex::new(HashMap::new()),
            running: Mutex::new(false),
            queue_paused: AtomicBool::new(false),
            active: AtomicUsize::new(0),
            limit: AtomicUsize::new(crate::settings::DEFAULT_CONCURRENT_DOWNLOADS as usize),
            store: Mutex::new(None),
        }
    }
}

impl DownloadManager {
    /// 指定落盘位置（`AppState::new` 里调用一次）。
    pub fn attach_store(&self, path: PathBuf) {
        if let Ok(mut store) = self.store.lock() {
            *store = Some(path);
        }
    }

    fn store_path(&self) -> Option<PathBuf> {
        self.store.lock().ok().and_then(|s| s.clone())
    }

    /// 启动时把上次的任务读回来。
    ///
    /// - `queued`：还没开始下过，没有半截文件，保持排队（启动后 worker 会自动接着下）；
    /// - `paused`：用户自己暂停的保持暂停，重启不等于替他点「开始」；
    /// - `grouping`：合集任务的壳自己不入队，保持 grouping 等子任务跑完收尾；
    /// - 其他未完成状态（`downloading` / `copying` / `verifying` / `resolving`）：
    ///   续传偏移只存在内存里，进程一退就接不下去，重新排回 `queued` 从头下载——
    ///   启动后自动把没完成的任务接着下完，不用用户手动重试；
    /// - 已结束的（`done` / `error` / `canceled`）原样保留；
    /// - 裁剪口径与落盘一致（[`trimmed`]）：只丢超出上限的**已结束**记录，未结束的一条都不能丢。
    pub fn restore(&self) {
        let Some(path) = self.store_path() else { return };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let file: StoreFile = match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
            Ok(file) => file,
            Err(err) => {
                crate::logs::warn("download", format!("下载历史读不出来，忽略：{err}"));
                return;
            }
        };

        let mut interrupted = 0usize;
        let mut requeued = 0usize;
        let mut tasks: Vec<DownloadTask> = file
            .tasks
            .into_iter()
            .map(|mut task| {
                if task.status == "queued" {
                    // 只是排在队里、还没开始下：没有半截文件要续传，重启后接着排就行。
                    // 不能和「下到一半」一起标成中断，否则批量入队的队列一重启就全废了。
                    requeued += 1;
                    task.speed = 0;
                } else if task.status == "paused" {
                    // 用户主动暂停的保持暂停
                    task.speed = 0;
                } else if task.status == "grouping" {
                    // 合集壳自己不入队，等子任务（下面会被重新排成 queued）跑完再收尾
                    requeued += 1;
                    task.speed = 0;
                } else if unfinished(&task.status) {
                    // 上次退出时还在下：断点续传的偏移只在内存里，接不下去就从头重下，
                    // 状态回到 queued，启动后 worker 会自动把它下完。
                    interrupted += 1;
                    requeued += 1;
                    task.status = "queued".to_string();
                    task.message = "排队中…（上次未下完，启动后自动重下）".to_string();
                    task.percent = 0.0;
                    task.bytes_done = 0;
                    task.speed = 0;
                    task.threads = 0;
                    task.chunks.clear();
                    task.files.clear();
                    task.error = None;
                    task.resume.clear();
                    task.part = None;
                    task.started_at = None;
                    task.finished_at = None;
                }
                task
            })
            .collect();

        let total = tasks.len();
        // 和落盘时同一套口径：只丢超出上限的**已结束**记录，排队/进行中的一条都不能丢。
        // 以前这里是无条件 drain 到 300 条，批量入队几千条时一重启就只剩最后 300 条。
        tasks = trimmed(&tasks);
        if let Ok(mut slot) = self.tasks.lock() {
            *slot = tasks;
        }
        if total > 0 {
            crate::logs::info(
                "download",
                format!(
                    "已恢复 {total} 条下载记录（{requeued} 条自动继续，其中 {interrupted} 条上次未下完已重新排队）"
                ),
            );
        }
    }

    /// 落盘。只在「任务增删 / 状态变化」时调用：
    /// 进度回调每秒来上百次，跟着写会把磁盘打满。
    fn persist(&self) {
        let Some(path) = self.store_path() else { return };
        let Ok(tasks) = self.tasks.lock().map(|t| trimmed(&t)) else {
            return;
        };
        let Ok(text) = serde_json::to_string_pretty(&StoreFile { tasks }) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    pub fn list(&self) -> Vec<DownloadTask> {
        self.tasks
            .lock()
            .map(|t| t.clone())
            .unwrap_or_default()
            .into_iter()
            .rev()
            .collect()
    }

    /// 按 key 取一条任务快照。
    ///
    /// 校验单条时用它轮询「新版下完了没有」：校验必须跑在更新后的文件上，
    /// 所以那一步会一直等到这条任务收尾（`done` / `error` / `canceled`）。
    pub fn get(&self, key: &str) -> Option<DownloadTask> {
        self.tasks.lock().ok()?.iter().find(|t| t.key == key).cloned()
    }

    /// 某个库里是否还有正在跑（或排队）的下载。删除 MOD 前用它挡一下，
    /// 避免把正在写入的临时文件一起删了。
    pub fn has_active_in(&self, library_id: &str) -> bool {
        if let Ok(tasks) = self.tasks.lock() {
            tasks
                .iter()
                .any(|t| t.library_id == library_id && t.is_active())
        } else {
            false
        }
    }

    /// 队列里还活着的任务的物品 id。半成品清扫靠它判断「这个 `.part` 还有主」。
    pub fn active_workshop_ids(&self) -> Vec<String> {
        self.tasks
            .lock()
            .map(|tasks| {
                tasks
                    .iter()
                    .filter(|t| t.is_active())
                    .map(|t| t.workshop_id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 暂停中任务保留的半成品精确路径（任务里有记录，直接按路径保护）。
    pub fn kept_part_paths(&self) -> Vec<PathBuf> {
        self.tasks
            .lock()
            .map(|tasks| tasks.iter().filter_map(|t| t.part.clone()).collect())
            .unwrap_or_default()
    }

    /// 入队。同一个库里已经有一条同物品的任务（还在排队/下载/暂停）就不再新建，
    /// 直接复用它——浏览器里连点两下、或者先点物品链接再点合集，都不该出现两条。
    ///
    /// 检查和写入在同一把锁里完成：两个深链几乎同时到达时，后到的那个看到的是
    /// 已经落位的任务，不会双双通过检查。
    pub fn push(&self, task: DownloadTask) -> EnqueueResult {
        if let Ok(mut tasks) = self.tasks.lock() {
            if let Some(existing) = tasks.iter_mut().find(|t| {
                t.workshop_id == task.workshop_id
                    && t.library_id == task.library_id
                    && t.is_active()
            }) {
                // 先到的是深链占位名（「工坊物品 xxx」），后到的带真名/封面：补上，
                // 免得用户盯着一条没有名字的任务。反过来保留已经拿到的真名。
                if is_placeholder_title(&existing.title) && !is_placeholder_title(&task.title) {
                    existing.title = task.title.clone();
                }
                if existing.thumb.is_none() && task.thumb.is_some() {
                    existing.thumb = task.thumb.clone();
                }
                let merged = existing.clone();
                return EnqueueResult {
                    task: merged,
                    created: false,
                };
            }
            tasks.push(task.clone());
        }
        // 磁盘写满会自动暂停整队（queue_paused=true）。用户随后又把新任务加入队列，
        // 就是明确要它开跑：必须解除队列级暂停，否则调度线程一直不取牌，新任务
        // 会卡在「排队中 0%」不动（之前被暂停的旧任务仍保持 paused，不受影响）。
        self.queue_paused.store(false, Ordering::Relaxed);
        // 新任务落位后写一次：下次启动还能看到这条（已完成的历史尤其重要）
        self.persist();
        EnqueueResult {
            task,
            created: true,
        }
    }

    /// 直接把任务塞进表里，不做「同一物品已在队列」的去重。
    ///
    /// 合集任务的子项必须绕过去重：它们共用父任务的时间戳 key，但 workshop_id
    /// 和队列里已有任务相同，走去重会被并成一条、且不带 `parent`，
    /// 那样合集任务永远等不到它完成。
    pub fn push_child(&self, task: DownloadTask) {
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.retain(|t| t.key != task.key);
            tasks.push(task);
        }
        self.persist();
    }

    /// 找一条还在跑的合集任务（同一个库 + 同一个合集），用于「别重复下」。
    pub fn find_active_group(
        &self,
        library_id: &str,
        collection_id: Option<&str>,
        name: &str,
    ) -> Option<DownloadTask> {
        let tasks = self.tasks.lock().ok()?;
        tasks
            .iter()
            .rev()
            .find(|t| {
                t.is_group()
                    && t.library_id == library_id
                    && t.is_active()
                    && match collection_id {
                        Some(id) => t.collection_id.as_deref() == Some(id),
                        // 没有合集 id（手动指定的一批）就按合集名认
                        None => t.group_name.as_deref() == Some(name),
                    }
            })
            .cloned()
    }

    /// 取消任务。合集任务会先级联取消它拆出去的所有子任务——只停壳子不停子任务，
    /// 会出现「列表里已取消、后台还在下载」的错位。
    pub fn cancel(&self, key: &str) -> bool {
        let children: Vec<String> = self
            .tasks
            .lock()
            .map(|tasks| {
                tasks
                    .iter()
                    .filter(|t| t.parent.as_deref() == Some(key))
                    .map(|t| t.key.clone())
                    .collect()
            })
            .unwrap_or_default();
        let mut any = false;
        for child in &children {
            any |= self.cancel_one(child);
        }
        any |= self.cancel_one(key);
        any
    }

    fn cancel_one(&self, key: &str) -> bool {
        if let Ok(cancels) = self.cancels.lock() {
            if let Some(flag) = cancels.get(key) {
                flag.store(true, Ordering::Relaxed);
                return true;
            }
        }
        // 还在排队 / 已暂停 / 合集任务的壳：直接标记取消，worker 会跳过；
        // 暂停的半成品一并清掉
        if let Ok(mut tasks) = self.tasks.lock() {
            if let Some(task) = tasks.iter_mut().find(|t| {
                t.key == key && matches!(t.status.as_str(), "queued" | "paused" | "grouping")
            }) {
                if let Some(part) = task.part.take() {
                    let _ = std::fs::remove_file(part);
                }
                task.status = "canceled".to_string();
                task.message = "已取消".to_string();
                task.speed = 0;
                task.resume.clear();
                task.finished_at = Some(now_millis());
                return true;
            }
        }
        false
    }

    /// 重试一条任务；合集内的子项重试时，顺手把父合集任务从「已落定」拉回「整个合集下载中」。
    ///
    /// 子任务是一条独立任务（有自己的 key、自己的线程），所以重试一个失败的分片不需要
    /// 动整个合集：其它已完成的文件保持 done，父合集只负责重新汇总。但父合集在被 settle_group
    /// 落定过之后 status 已经是 error/done、finished_at 有值，不拉回来它会一直躺在
    /// 「已完成」里，子任务重下的进度也没人汇总。
    pub fn retry(&self, key: &str) -> bool {
        if let Ok(mut tasks) = self.tasks.lock() {
            let Some(index) = tasks.iter().position(|t| t.key == key) else {
                return false;
            };
            let parent_key = {
                let task = &tasks[index];
                if task.is_active() {
                    return false;
                }
                task.parent.clone()
            };
            {
                let task = &mut tasks[index];
                task.status = "queued".to_string();
                task.percent = 0.0;
                task.bytes_done = 0;
                // 合集内子项的体积来自合集清单：清成 0 会让父合集的合计变小、百分比
                // 立刻虚高，进度条还会往回跳。等解析出真实大小再覆盖。
                if task.parent.is_none() {
                    task.bytes_total = 0;
                }
                task.speed = 0;
                task.threads = 0;
                task.chunks.clear();
                task.error = None;
                task.files.clear();
                // 重试时代理 / 优选节点可能已经被改了，等新一轮下载再写回来
                task.proxy = None;
                task.cdn = false;
                task.cdn_ip = None;
                task.cdn_geo = None;
                task.message = "排队中…".to_string();
                task.started_at = None;
                task.finished_at = None;
                task.created_at = now_millis();
                // 重试是从头再来，上一轮的断点作废
                task.resume.clear();
                task.part = None;
            }
            if let Some(parent_key) = parent_key {
                if let Some(parent) = tasks.iter_mut().find(|t| t.key == parent_key) {
                    // 只拉状态，不碰 bytes_done / percent：其它文件已经下完的进度要留着。
                    // paused 的合集壳也要拉回 grouping：子任务已经被用户明确重试、马上要跑，
                    // 壳还挂着「已暂停」会跟实际进度对不上（其余暂停的子项保持 paused）。
                    if !parent.is_active() || parent.status == "paused" {
                        parent.status = "grouping".to_string();
                        parent.finished_at = None;
                        parent.error = None;
                        parent.speed = 0;
                        parent.message = "准备下载…".to_string();
                    }
                }
            }
            // 用户明确点了「重试」就是要这条跑起来：队列若处于「全部暂停」就一并放行，
            // 否则重试出来的任务会卡在「排队中」不动（其它暂停的任务不受影响）。
            self.queue_paused.store(false, Ordering::Relaxed);
            return true;
        }
        false
    }

    /// 全部重试：把所有失败 / 已取消的历史任务重新放回队列。
    ///
    /// 和界面上单条「重试」同一套语义：普通任务整条从头再来；合集任务只重下没成的
    /// 那几个文件，已经完成的子项不动（否则一个 9 文件里只挂 1 个的合集会被整包重下）。
    /// 返回值是**顶层任务**数，和 `pause_all` / `resume_all` 一样按界面上看得到的条数计，
    /// 不把合集拆出来的子任务数进去。
    ///
    /// 另外把队列级暂停一并解除：用户明确点了「全部重试」就是要它们跑起来，
    /// 不解除的话重试出来的任务会卡在「排队中」不动（「全部暂停」之后尤其明显）。
    pub fn retry_all(&self) -> usize {
        let plans: Vec<Vec<String>> = match self.tasks.lock() {
            Ok(tasks) => tasks
                .iter()
                .filter(|t| {
                    t.parent.is_none() && matches!(t.status.as_str(), "error" | "canceled")
                })
                .filter_map(|task| {
                    if task.is_group() {
                        let targets: Vec<String> = tasks
                            .iter()
                            .filter(|c| {
                                c.parent.as_deref() == Some(task.key.as_str())
                                    && matches!(c.status.as_str(), "error" | "canceled")
                            })
                            .map(|c| c.key.clone())
                            .collect();
                        (!targets.is_empty()).then_some(targets)
                    } else {
                        Some(vec![task.key.clone()])
                    }
                })
                .collect(),
            Err(_) => return 0,
        };

        let mut count = 0;
        for targets in plans {
            let mut any = false;
            for key in targets {
                any |= self.retry(&key);
            }
            if any {
                count += 1;
            }
        }
        if count > 0 {
            self.persist();
        }
        count
    }

    /// 合集任务拆出去的子任务 key。
    ///
    /// 合集任务的壳自己不开线程（真正下载的是 `parent == key` 的那些子任务），
    /// 所以对壳做的暂停 / 恢复都必须落到子任务上，否则界面点了没反应。
    fn children_of(&self, key: &str) -> Vec<String> {
        self.tasks
            .lock()
            .map(|tasks| {
                tasks
                    .iter()
                    .filter(|t| t.parent.as_deref() == Some(key))
                    .map(|t| t.key.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 暂停。正在跑的立旗子让线程收手（半成品留着），排队中的直接改状态。
    ///
    /// 合集任务级联到它的每一个子任务：只停壳子不停子任务的话，列表里写着「已暂停」，
    /// 后台还在哗哗下。
    pub fn pause(&self, key: &str) -> bool {
        let children = self.children_of(key);
        let mut any = false;
        for child in &children {
            any |= self.pause_one(child);
        }
        any |= self.pause_one(key);
        any
    }

    fn pause_one(&self, key: &str) -> bool {
        if let Ok(pauses) = self.pauses.lock() {
            if let Some(flag) = pauses.get(key) {
                flag.store(true, Ordering::Relaxed);
                return true;
            }
        }
        if let Ok(mut tasks) = self.tasks.lock() {
            if let Some(task) = tasks.iter_mut().find(|t| {
                t.key == key
                    && matches!(t.status.as_str(), "queued" | "grouping")
            }) {
                task.status = "paused".to_string();
                task.message = "已暂停".to_string();
                task.speed = 0;
                return true;
            }
        }
        false
    }

    /// 恢复：把暂停的任务放回排队，worker 会按断点接着下。
    ///
    /// 顺带解除「队列暂停」——用户明确点了「开始」，队列就得放行；
    /// 其他暂停的任务仍是 paused 状态，不会跟着一起跑。
    ///
    /// 合集任务同样级联：子任务不一起放回排队，壳子会一直停在「已暂停」等一个
    /// 永远不会来的收尾。
    pub fn resume(&self, key: &str) -> bool {
        let children = self.children_of(key);
        let mut any = false;
        for child in &children {
            any |= self.resume_one(child);
        }
        any |= self.resume_one(key);
        if any {
            self.queue_paused.store(false, Ordering::Relaxed);
        }
        any
    }

    fn resume_one(&self, key: &str) -> bool {
        if let Ok(mut tasks) = self.tasks.lock() {
            if let Some(task) = tasks.iter_mut().find(|t| t.key == key) {
                if task.status != "paused" {
                    return false;
                }
                // 合集壳不能回 "queued"：那是「取牌队列」的状态，worker 会把它当普通
                // 物品去解析下载。壳只负责汇总，回到 grouping 等着子任务就行。
                let group = task.is_group();
                task.status = if group { "grouping" } else { "queued" }.to_string();
                task.message = if group {
                    "准备下载…".to_string()
                } else if task.bytes_done > 0 {
                    "排队中…（接着上次进度）".to_string()
                } else {
                    "排队中…".to_string()
                };
                task.speed = 0;
                task.finished_at = None;
                return true;
            }
        }
        false
    }

    /// 全部暂停：连队列一起停，不再取新任务。
    ///
    /// 计的是**顶层任务**：合集拆出来的子任务界面上不显示，把它们数进去，
    /// 一个 8 文件的合集就会提示「已暂停 9 个任务」。
    pub fn pause_all(&self) -> usize {
        self.queue_paused.store(true, Ordering::Relaxed);
        if let Ok(pauses) = self.pauses.lock() {
            for flag in pauses.values() {
                flag.store(true, Ordering::Relaxed);
            }
        }
        let mut paused = 0;
        if let Ok(mut tasks) = self.tasks.lock() {
            for task in tasks.iter_mut() {
                match task.status.as_str() {
                    // 合集壳：子任务被上面那轮旗子拦住之后才真正停下，先把壳标成暂停，
                    // 卡片才不会一直写着「下载中」；子任务收尾时 settle_group 不会再动状态。
                    "grouping" | "queued" => {
                        task.status = "paused".to_string();
                        task.message = "已暂停".to_string();
                        task.speed = 0;
                        if task.parent.is_none() {
                            paused += 1;
                        }
                    }
                    "paused"
                        if task.parent.is_none() => {
                            paused += 1;
                        }
                    // 正在跑的任务由上面那轮旗子收手，自己会落成 paused
                    _ => {}
                }
            }
        }
        paused
    }

    /// 全部开始：放行队列，所有暂停的任务回到排队。
    pub fn resume_all(&self) -> usize {
        self.queue_paused.store(false, Ordering::Relaxed);
        let mut resumed = 0;
        if let Ok(mut tasks) = self.tasks.lock() {
            for task in tasks.iter_mut() {
                if task.status != "paused" {
                    continue;
                }
                let group = task.is_group();
                task.status = if group { "grouping" } else { "queued" }.to_string();
                task.message = if group {
                    "准备下载…".to_string()
                } else if task.bytes_done > 0 {
                    "排队中…（接着上次进度）".to_string()
                } else {
                    "排队中…".to_string()
                };
                task.speed = 0;
                task.finished_at = None;
                if task.parent.is_none() {
                    resumed += 1;
                }
            }
        }
        resumed
    }

    /// 全部取消：排队中/暂停的直接标取消；跑着的立取消旗子，由下载线程收尾。
    /// 暂停任务没人写盘，它的半成品在这里顺手删掉。
    pub fn cancel_all(&self) -> usize {
        self.queue_paused.store(false, Ordering::Relaxed);
        if let Ok(cancels) = self.cancels.lock() {
            for flag in cancels.values() {
                flag.store(true, Ordering::Relaxed);
            }
        }
        let mut count = 0;
        if let Ok(mut tasks) = self.tasks.lock() {
            for task in tasks.iter_mut() {
                match task.status.as_str() {
                    "queued" | "paused" => {
                        if let Some(part) = task.part.take() {
                            let _ = std::fs::remove_file(part);
                        }
                        task.status = "canceled".to_string();
                        task.message = "已取消".to_string();
                        task.speed = 0;
                        task.resume.clear();
                        task.finished_at = Some(now_millis());
                        count += 1;
                    }
                    "resolving" | "downloading" | "copying" => {
                        // 线程会读到取消旗子自己收尾
                        count += 1;
                    }
                    _ => {}
                }
            }
        }
        count
    }

    pub fn queue_paused(&self) -> bool {
        self.queue_paused.load(Ordering::Relaxed)
    }

    /// 同时下载的任务数（1~5）。设置变更时立即生效，正在跑的不打断。
    pub fn set_limit(&self, value: usize) {
        let clamped = value.clamp(1, crate::settings::MAX_CONCURRENT_DOWNLOADS as usize);
        self.limit.store(clamped, Ordering::Relaxed);
    }

    pub fn limit(&self) -> usize {
        self.limit.load(Ordering::Relaxed).max(1)
    }

    pub fn active_count(&self) -> usize {
        self.active.load(Ordering::Relaxed)
    }

    /// 还在跑、且不是用户自己暂停的任务数。
    ///
    /// 「暂停」不算：它在等用户点继续，退出再进来仍是暂停，不会丢进度、也不是
    /// 「正在下载」。退出确认框拿这个数决定要不要拦一下。
    pub fn running_count(&self) -> usize {
        self.tasks
            .lock()
            .map(|tasks| {
                tasks
                    .iter()
                    .filter(|t| t.is_active() && t.status != "paused")
                    .count()
            })
            .unwrap_or(0)
    }

    fn inc_active(&self) {
        self.active.fetch_add(1, Ordering::Relaxed);
    }

    fn dec_active(&self) {
        // 每个任务只收尾一次，正常不会减到 0 以下；万一重复收尾，也别让它下溢成 MAX
        let mut cur = self.active.load(Ordering::Relaxed);
        while cur > 0 {
            match self.active.compare_exchange_weak(
                cur,
                cur - 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }
    pub fn has_queued(&self) -> bool {
        self.tasks
            .lock()
            .map(|t| t.iter().any(|x| x.status == "queued"))
            .unwrap_or(false)
    }

    pub fn remove(&self, key: &str) -> bool {
        if let Ok(mut tasks) = self.tasks.lock() {
            let before = tasks.len();
            // 暂停任务没人在写盘，可以删；正在写盘的那条要留着（先取消）
            if let Some(part) = tasks
                .iter()
                .find(|t| t.key == key && t.status == "paused")
                .and_then(|t| t.part.clone())
            {
                let _ = std::fs::remove_file(part);
            }
            // 删合集任务时把它的子任务一起带走，否则它们会永远留在表里
            // （前端不显示，还占着 300 条的上限）
            tasks.retain(|t| t.parent.as_deref() != Some(key));
            tasks.retain(|t| t.key != key || t.is_downloading());
            let changed = tasks.len() != before;
            if changed {
                drop(tasks);
                self.persist();
            }
            return changed;
        }
        false
    }

    /// 清空所有已结束的任务（排队/进行中的保留）。
    pub fn clear_finished(&self) -> usize {
        if let Ok(mut tasks) = self.tasks.lock() {
            let before = tasks.len();
            tasks.retain(|t| t.is_active());
            let removed = before - tasks.len();
            if removed > 0 {
                drop(tasks);
                self.persist();
            }
            return removed;
        }
        0
    }

    /// 就地改一条任务并返回改完的副本（进度回调、深链补标题都靠它）。
    ///
    /// 只在「值得落盘」的字段变了才写盘：进度回调每 500 ms 一次，每次都写会把
    /// 磁盘搅烂。但**不能只看 status**——收尾那次更新（补 `files` + `finished_at`）
    /// 跑之前，进度回调已经把状态写成 `done` 了，只比 status 的话这次更新会被
    /// 当成「没变化」丢掉，`downloads.json` 里就留下一条「已完成但没有文件名、
    /// 没有完成时间」的残记录（重启后会被当成文件还在）。
    pub fn update<F>(&self, key: &str, f: F) -> Option<DownloadTask>
    where
        F: FnOnce(&mut DownloadTask),
    {
        let mut tasks = self.tasks.lock().ok()?;
        let task = tasks.iter_mut().find(|t| t.key == key)?;
        let before_status = task.status.clone();
        let before_files = task.files.clone();
        let before_finished = task.finished_at;
        f(task);
        let out = task.clone();
        let changed = before_status != out.status
            || before_files != out.files
            || before_finished != out.finished_at;
        // 锁放掉再写盘：persist 自己还要拿一次 tasks
        drop(tasks);
        if changed {
            self.persist();
        }
        Some(out)
    }

    /// 把子任务的出口标记镜像到合集壳上。
    ///
    /// 合集任务自己不联网（`cdn_ip` / `proxy` 永远只有子任务有），不镜像的话卡片
    /// 那枚徽标只能落到 else 分支——明明走的是优选节点，还写着「直连」。
    ///
    /// 以**最近一个在跑的子任务**为准，而不是「只填空值」：用户会在合集下到一半时
    /// 把出口从代理切成直连，只填空的话壳会一直停在第一个子任务的值上，卡片和顶部
    /// 开关长期对不上。子任务自己每次进度回调都带着本轮出口，覆盖过去就是实况。
    pub fn mirror_egress(&self, parent_key: &str, child: &DownloadTask) -> Option<DownloadTask> {
        let mut tasks = self.tasks.lock().ok()?;
        let task = tasks.iter_mut().find(|t| t.key == parent_key)?;
        if task.proxy == child.proxy
            && task.cdn == child.cdn
            && task.cdn_ip == child.cdn_ip
            && task.cdn_geo == child.cdn_geo
        {
            return None;
        }
        task.proxy = child.proxy.clone();
        // 出口（优选 / 直连）按最后一个报上来的子任务对齐：这一格在几个子任务之间
        // 是一致的，切换出口后它们会在同一轮里全部改成新值，卡片不会来回跳。
        task.cdn = child.cdn;
        // 节点只在「这个子项真的钉了」或者「这个子项不走优选了」时才写：
        // 合集里几个文件同时在跑，刚开跑的那个还没钉节点，照着它把节点清掉
        // 会让卡片上的「节点 x.x.x.x」一闪一闪（看起来像在直连和优选之间来回切）。
        if child.cdn_ip.is_some() || !child.cdn {
            task.cdn_ip = child.cdn_ip.clone();
            task.cdn_geo = child.cdn_geo.clone();
        }
        Some(task.clone())
    }

    /// 把「这一轮会走哪条路」写到任务上（`proxy = None` 表示直连）。
    ///
    /// 出口不是入队时定死的：用户可以在排队 / 暂停期间在下拉页切「直连 / 代理」，
    /// 每条任务真正开跑时都要按**当时**的设置重新决定。记录里那份是上一轮的值，
    /// 不覆盖的话卡片会一直挂着旧的「代理」徽标，顶部开关写着直连、卡片写着代理，
    /// 用户根本判断不出流量到底从哪出去。
    ///
    /// 顺手清掉上一轮钉的节点：这轮优选如果还生效，进度回调会把新节点填回来。
    pub fn mark_egress(&self, key: &str, proxy: Option<&str>, cdn: bool) -> Option<DownloadTask> {
        let mut tasks = self.tasks.lock().ok()?;
        let task = tasks.iter_mut().find(|t| t.key == key)?;
        let proxy_changed = task.proxy.as_deref() != proxy;
        // 出口没变就当没这回事：恢复暂停的任务时出口一般不变，别把上一轮钉的节点
        // 也顺手清了，卡片会闪一下「直连」再跳回「节点」。
        if !proxy_changed && task.cdn == cdn {
            return None;
        }
        task.proxy = proxy.map(str::to_string);
        task.cdn = cdn;
        if proxy_changed || !cdn {
            task.cdn_ip = None;
            task.cdn_geo = None;
        }
        Some(task.clone())
    }

    /// 还没连网的任务（排队中 / 已暂停 / 没落定的合集壳）：按当前出口改写标记。
    ///
    /// 下载页切开关时立刻调一次，卡片上的「直连 / 代理」马上跟着变；真正连哪条路
    /// 仍然等到轮到它们时由 `run_task` 再读一次设置，这里只管显示。
    pub fn refresh_pending_egress(&self, proxy: Option<&str>, cdn: bool) -> Vec<DownloadTask> {
        let Ok(mut tasks) = self.tasks.lock() else {
            return Vec::new();
        };
        let mut changed = Vec::new();
        for task in tasks.iter_mut() {
            let pending = matches!(task.status.as_str(), "queued" | "paused")
                || (task.is_group() && task.finished_at.is_none());
            if !pending {
                continue;
            }
            if task.proxy.as_deref() == proxy
                && task.cdn == cdn
                && task.cdn_ip.is_none()
                && task.cdn_geo.is_none()
            {
                continue;
            }
            task.proxy = proxy.map(str::to_string);
            task.cdn = cdn;
            task.cdn_ip = None;
            task.cdn_geo = None;
            changed.push(task.clone());
        }
        changed
    }

    fn take_next(&self) -> Option<DownloadTask> {
        let mut tasks = self.tasks.lock().ok()?;
        let task = tasks.iter_mut().find(|t| t.status == "queued")?;
        task.status = "resolving".to_string();
        task.message = "准备中…".to_string();
        task.started_at = Some(now_millis());
        Some(task.clone())
    }

    fn set_running(&self, value: bool) {
        if let Ok(mut running) = self.running.lock() {
            *running = value;
        }
    }

    fn is_running(&self) -> bool {
        self.running.lock().map(|r| *r).unwrap_or(false)
    }

    fn register_cancel(&self, key: &str, flag: CancelFlag) {
        if let Ok(mut cancels) = self.cancels.lock() {
            cancels.insert(key.to_string(), flag);
        }
    }

    fn drop_cancel(&self, key: &str) {
        if let Ok(mut cancels) = self.cancels.lock() {
            cancels.remove(key);
        }
    }

    fn register_pause(&self, key: &str, flag: PauseFlag) {
        if let Ok(mut pauses) = self.pauses.lock() {
            pauses.insert(key.to_string(), flag);
        }
    }

    fn drop_pause(&self, key: &str) {
        if let Ok(mut pauses) = self.pauses.lock() {
            pauses.remove(key);
        }
    }
}

pub(crate) fn emit_task(app: &AppHandle, task: &DownloadTask) {
    let _ = app.emit(EVENT, task);
    // 顺手判断要不要弹桌面提醒（开始 / 完成 / 失败三种状态变化）
    crate::notify::on_task(app, task);
}

/// 入队并确保 worker 在跑。
/// 从工坊 id 直接入队。
///
/// 命令层和浏览器深链（`saferoom://`）都走这里：只依赖 `AppHandle`，
/// 不需要拿命令的 `State`，所以后台线程也能直接调。
/// 不传 `library_id` 就落到当前激活的库。
/// 下载目标只能是自建库。
///
/// 游戏目录（`addons`）里放的是游戏自己的内容：把下载的 VPK 直接写进去，原版和
/// 下载的会彻底混在一起，也没法整库迁移。界面已经不列游戏库了，这里再挡一道，
/// 免得旧配置或手搓的 `libraryId` 绕过去。
fn ensure_folder(ctx: &libraries::LibraryContext) -> AppResult<()> {
    if ctx.entry.kind == crate::settings::LibraryKind::Game {
        return Err(AppError::InvalidPath(
            "游戏目录不能当 MOD 库：请先新建一个 MOD 库再下载".to_string(),
        ));
    }
    Ok(())
}

pub fn quick_add(
    app: &AppHandle,
    workshop_id: &str,
    library_id: Option<&str>,
    title: Option<String>,
    thumb: Option<String>,
    direct_url: Option<String>,
) -> AppResult<EnqueueResult> {
    let state = app.state::<AppState>();
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id)?;
    ensure_folder(&ctx)?;

    let mut task = DownloadTask::new(workshop_id, &ctx.entry.id, &ctx.entry.name);
    // 手动下载 / 重下也按同一设置保留旧版：同一个 id 已有文件时，落盘前先改名留档。
    task.keep_old = settings.keep_old_version_on_update;
    if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
        task.title = title;
    }
    if let Some(thumb) = thumb.filter(|t| !t.is_empty()) {
        task.thumb = Some(thumb);
    }
    // 详情页已经解析过的直链：这次下载就不必再问一遍 Steam 接口
    if let Some(url) = direct_url.filter(|u| u.starts_with("https://")) {
        task.direct_url = Some(url);
    }

    enqueue(app, task)
}

pub fn enqueue(app: &AppHandle, mut task: DownloadTask) -> AppResult<EnqueueResult> {
    let state = app.state::<AppState>();
    if task.title.trim().is_empty() {
        task.title = format!("工坊物品 {}", task.workshop_id);
    }
    // 入队就把出口标出来：卡片第一眼就该显示「这条会走直连 / 代理」，而不是等
    // worker 取到它才纠正（排队时写着直连、其实设置是代理，最容易被当成 bug）。
    // 真正连哪条路仍以 run_task 开跑时读到的设置为准——排队期间还可能被改。
    if let Ok(settings) = state.settings() {
        task.proxy = crate::egress::of(&settings)
            .proxy
            .map(|p| workshop::mask_proxy(&p));
    }
    let outcome = state.downloads.push(task);
    // 复用的那条也可能刚补上真名/封面，一并推给前端；按 key 合并，不会多出一行
    emit_task(app, &outcome.task);
    if outcome.created {
        ensure_worker(app);
    }
    Ok(outcome)
}

/// 合集下载的一个子项（从工坊合集里挑出来的一件物品）
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupItem {
    pub workshop_id: String,
    pub title: String,
    pub thumb: Option<String>,
    /// 工坊接口给的文件大小，0 = 未知。只用于合集任务的总大小显示
    pub bytes_total: u64,
}

/// 目标库里这个工坊物品是不是已经有一份完整的文件。
///
/// 合集下载经常是「补缺」用的：用户先单独下过其中一个 Part，整个合集再点一次下载时，
/// 不该把已经下好的那几件又下一遍。只看大小——工坊接口给的 `bytes_total` 和本地
/// 文件一样大，就认为内容还是那一版；对不上（MOD 更新了、上次只下了一半）就重下。
///
/// 自建库是 `<id>/<id>.vpk`，游戏库平铺在 addons 根，所以两处都要看。
/// `.part` 是没下完的半成品，不能算数。
/// 库里已有完整的一份时，返回它相对库根的文件名（`<id>/<id>.vpk` 或平铺的
/// `<id>.vpk`），没有就 None。
///
/// 返回文件名而不是 bool：合集下载要把「跳过下载的那些」也算进合集成员，
/// 光知道「有」没法建合集。
fn existing_download_file(
    mods_dir: &std::path::Path,
    id: &str,
    want: u64,
) -> Option<String> {
    if want == 0 {
        return None;
    }
    let prefix = format!("{id}.");
    let matches = |path: &std::path::Path| {
        path.file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.starts_with(&prefix) && !n.ends_with(".part"))
            .unwrap_or(false)
            && std::fs::metadata(path)
                .map(|m| m.is_file() && m.len() == want)
                .unwrap_or(false)
    };
    for dir in [mods_dir.join(id), mods_dir.to_path_buf()] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !matches(&path) {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            // 相对库根：子目录里的写成 `<id>/<文件名>`，合集成员一律用这种写法
            return Some(if dir == mods_dir {
                name.to_string()
            } else {
                format!("{id}/{name}")
            });
        }
    }
    None
}

/// 把一个合集作为「合集」整体入队。
///
/// 队列里只有**一条**合集任务（`items` 里是多件物品），实际下载由它拆出来的子任务
/// 完成——子任务带 `parent`，前端不显示。这样分包的每一 Part 都走同一套下载、
/// 校验、续传逻辑，坏了一个还能单条重试，而不是整个合集重来。
///
/// 同一个合集已经在下载时不重复建合集，返回队列里那条。
pub fn enqueue_group(
    app: &AppHandle,
    name: &str,
    collection_id: Option<&str>,
    library_id: Option<&str>,
    cover: Option<&str>,
    items: Vec<GroupItem>,
) -> AppResult<EnqueueResult> {
    if items.is_empty() {
        return Err(AppError::other("这个合集里没有可下载的物品"));
    }
    let state = app.state::<AppState>();
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id)?;
    ensure_folder(&ctx)?;

    // 同一个合集 / 同一个库已经在跑：直接把那条还给界面
    if let Some(existing) = state.downloads.find_active_group(&ctx.entry.id, collection_id, name) {
        return Ok(EnqueueResult {
            task: existing,
            created: false,
        });
    }

    let mut parent = DownloadTask::new_group(
        name,
        collection_id,
        &ctx.entry.id,
        &ctx.entry.name,
        Vec::new(),
    );
    // 合集封面挂在合集任务上：下载列表里认得出是哪个合集，建合集时也顺手带过去
    parent.thumb = cover
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let proxy = egress_now(&settings);
    Ok(launch_group(
        app,
        parent,
        &ctx.mods_dir,
        proxy,
        settings.keep_old_version_on_update,
        items,
    ))
}

/// 先占位：合集还没解析出来，队列里先躺一条「工坊合集 <id> 正在解析」。
///
/// 浏览器里点「下载合集」时最怕的是「点了没反应」：解析要发两条跨境请求
/// （合集子项 + 一份详情，实测 1–2 秒，冷启动更久），这段时间列表里什么都不长。
/// 单件的 `quick_add` 一直是「先建一条 `工坊物品 <id>` 再去解析」，合集照同一套来：
/// 先把壳放进去，子项和真名由 [`fill_group`] 补。
pub fn enqueue_group_placeholder(
    app: &AppHandle,
    collection_id: &str,
    library_id: Option<&str>,
) -> AppResult<EnqueueResult> {
    let state = app.state::<AppState>();
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id)?;
    ensure_folder(&ctx)?;

    let placeholder = format!("工坊合集 {collection_id}");
    // 同一个合集还在解析 / 还在下：别再放第二个壳。
    // 有 collection_id 时按 id 认，占位名只是给人看的。
    if let Some(existing) =
        state
            .downloads
            .find_active_group(&ctx.entry.id, Some(collection_id), &placeholder)
    {
        return Ok(EnqueueResult {
            task: existing,
            created: false,
        });
    }

    let mut parent = DownloadTask::new_group(
        &placeholder,
        Some(collection_id),
        &ctx.entry.id,
        &ctx.entry.name,
        Vec::new(),
    );
    // 一条请求都还没发，先告诉用户「在解析」——不是卡住
    parent.message = "正在解析合集子项…".to_string();
    parent.proxy = egress_now(&settings);
    state.downloads.push_child(parent.clone());
    emit_task(app, &parent);
    Ok(EnqueueResult {
        task: parent,
        created: true,
    })
}

/// 解析完了：把占位那条壳补成真的（改名 / 封面 / 子项），然后派子任务。
///
/// 返回 `false` 表示这条壳已经不需要填了（用户中途取消、或已经被上一次解析填过），
/// 调用方据此决定要不要再补中文标题。
pub fn fill_group(
    app: &AppHandle,
    key: &str,
    name: &str,
    cover: Option<&str>,
    items: Vec<GroupItem>,
) -> AppResult<bool> {
    let state = app.state::<AppState>();
    let Some(mut parent) = state.downloads.get(key) else {
        return Ok(false);
    };
    // 只填还空着的占位：取消之后壳已经不在「grouping」，再塞子任务会变成
    // 「列表里已取消、后台还在下」那种错位。
    if parent.status != "grouping" || !parent.items.is_empty() {
        return Ok(false);
    }
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, Some(parent.library_id.as_str()))?;
    ensure_folder(&ctx)?;

    parent.title = name.to_string();
    parent.group_name = Some(name.to_string());
    if let Some(url) = cover.map(str::trim).filter(|s| !s.is_empty()) {
        parent.thumb = Some(url.to_string());
    }
    let proxy = egress_now(&settings);
    launch_group(
        app,
        parent,
        &ctx.mods_dir,
        proxy,
        settings.keep_old_version_on_update,
        items,
    );
    Ok(true)
}

/// 占位那条没能变成真合集（不是合集 / 空合集 / 网络挂了）：标成出错，
/// 别让它在队列里永远「正在解析」，也别静默消失——用户会以为哪都没发生。
pub fn fail_group(app: &AppHandle, key: &str, message: &str) {
    let state = app.state::<AppState>();
    let updated = state.downloads.update(key, |task| {
        if task.status != "grouping" {
            return;
        }
        task.status = "error".to_string();
        task.message = message.to_string();
        task.error = Some(message.to_string());
        task.finished_at = Some(crate::l4d2::addons::now_millis());
    });
    if let Some(task) = updated {
        emit_task(app, &task);
    }
}

/// 按当前设置给任务预标一次出口（代理 / 优选 / 直连）。
fn egress_now(settings: &crate::settings::Settings) -> Option<String> {
    crate::egress::of(settings)
        .proxy
        .map(|p| workshop::mask_proxy(&p))
}
/// 把合集壳补上子项、拆出子任务、推进队列。
///
/// `enqueue_group`（解析完了才入队）和 `fill_group`（先占位后补）都走这里，
/// 免得两条路径的子任务命名 / 「库里已有就跳过」的判定各写一遍、慢慢走偏。
fn launch_group(
    app: &AppHandle,
    mut parent: DownloadTask,
    mods_dir: &std::path::Path,
    proxy: Option<String>,
    keep_old: bool,
    items: Vec<GroupItem>,
) -> EnqueueResult {
    let state = app.state::<AppState>();
    let parent_key = parent.key.clone();
    let library_id = parent.library_id.clone();
    let library_name = parent.library_name.clone();

    parent.items = items
        .iter()
        .map(|item| DownloadItem {
            workshop_id: item.workshop_id.clone(),
            title: item.title.clone(),
            status: "queued".to_string(),
            bytes_total: item.bytes_total,
            file: None,
            error: None,
            task_key: None,
        })
        .collect();
    parent.bytes_total = items.iter().map(|i| i.bytes_total).sum();
    parent.status = "grouping".to_string();
    parent.message = "准备下载…".to_string();
    // 合集壳和每个子项入队时都按当前设置标一次出口：展开「看每个文件」时每行
    // 都该跟单件下载一样，一眼看出走的是代理还是直连。开跑后子任务自己会覆盖成
    // 实际用的那条路，壳再跟着最近一个子任务镜像。
    parent.proxy = proxy.clone();

    // 子任务：顺序入队，key 带上父任务前后缀，保证同一个物品在同一组里不撞。
    // 库里已经有完整一份的直接标完成——合集下载是用来补缺的，不是整个合集重下。
    let mut children_tasks = Vec::with_capacity(items.len());
    let mut reused = 0;
    for (index, item) in items.iter().enumerate() {
        if let Some(existing) = existing_download_file(mods_dir, &item.workshop_id, item.bytes_total) {
            if let Some(slot) = parent.items.get_mut(index) {
                slot.status = "done".to_string();
                // 文件名要留下来：合集成员里得包含这些「库里已有」的
                slot.file = Some(existing);
                reused += 1;
            }
            continue;
        }
        let mut child = DownloadTask::new(&item.workshop_id, &library_id, &library_name);
        child.key = format!("{parent_key}-p{index}");
        child.title = item.title.clone();
        child.thumb = item.thumb.clone();
        child.bytes_total = item.bytes_total;
        child.parent = Some(parent_key.clone());
        child.proxy = proxy.clone();
        // 合集里的单件也遵循同一个「保留旧版」设置
        child.keep_old = keep_old;
        children_tasks.push((index, child));
    }
    for (index, child) in &children_tasks {
        if let Some(slot) = parent.items.get_mut(*index) {
            slot.task_key = Some(child.key.clone());
        }
    }
    if reused > 0 {
        crate::logs::info(
            "download",
            format!(
                "合集「{}」里有 {reused} 个文件库里已有，跳过下载",
                parent.title
            ),
        );
    }

    // 一件都不用下：合集任务自己落定，别把壳扔进队列等一个永远不会来的子任务
    if children_tasks.is_empty() {
        parent.status = "done".to_string();
        parent.percent = 100.0;
        parent.bytes_done = parent.bytes_total;
        parent.finished_at = Some(crate::l4d2::addons::now_millis());
        parent.message = format!("{} 个文件库里已有，无需下载", parent.items.len());
        state.downloads.push_child(parent.clone());
        // 一件都没下也得建合集：文件在库里不等于合集已经存在（上一次可能根本没建成），
        // 而用户点「作为合集下载」要的就是这个合集。先写 groups.json 再广播 done，
        // 前端收到 done 就重扫，那一屏才带得上合集。
        create_group_from_download(app, &parent, &[]);
        emit_task(app, &parent);
        return EnqueueResult {
            task: parent,
            created: true,
        };
    }

    // 父任务先进表，前端第一眼看到的就是「一个合集任务」
    state.downloads.push_child(parent.clone());
    for (_, child) in children_tasks {
        state.downloads.push_child(child);
    }
    emit_task(app, &parent);
    ensure_worker(app);
    EnqueueResult {
        task: parent,
        created: true,
    }
}

pub fn ensure_worker(app: &AppHandle) {
    let state = app.state::<AppState>();
    {
        if state.downloads.is_running() {
            return;
        }
        state.downloads.set_running(true);
    }

    // 调度线程：按「同时下载任务数」把排队任务派给独立线程，自己只管发牌。
    let handle = app.clone();
    std::thread::spawn(move || {
        loop {
            let (paused, limit, active, queued) = {
                let state = handle.state::<AppState>();
                (
                    state.downloads.queue_paused(),
                    state.downloads.limit(),
                    state.downloads.active_count(),
                    state.downloads.has_queued(),
                )
            };

            // 队列暂停 / 槽位已满 / 没有排队的：等一等，别空转
            if paused || active >= limit || !queued {
                if active == 0 && !queued {
                    break;
                }
                std::thread::sleep(Duration::from_millis(80));
                continue;
            }

            let next = {
                let state = handle.state::<AppState>();
                state.downloads.take_next()
            };
            let Some(task) = next else {
                if active == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(80));
                continue;
            };
            emit_task(&handle, &task);

            // 槽位先占上再开线程，否则下一轮照样看到 active 没变，会超发
            handle.state::<AppState>().downloads.inc_active();
            let worker = handle.clone();
            std::thread::spawn(move || {
                run_task(&worker, &task);
                let state = worker.state::<AppState>();
                state.downloads.dec_active();
            });
        }

        let state = handle.state::<AppState>();
        state.downloads.set_running(false);
        // 关掉 running 之前可能有人入队（那一刻 ensure_worker 看到 true 直接返回了），
        // 这里补一次，别把任务漏在队列里
        let leftover = state.downloads.has_queued() || state.downloads.active_count() > 0;
        if leftover {
            ensure_worker(&handle);
        }
    });
}

/// 自动启用要串行：`library_toggle` 每次都会把 `addonlist.txt` 整份重写，
/// 两条任务同一下完、各自写一遍时，后写的那次会把前一条刚加的条目冲掉。
static AUTO_ENABLE_LOCK: Mutex<()> = Mutex::new(());

/// 自动启用完成后推给界面：前端据此就地改「已启用」标记，不必重扫整个库。
///
/// 为什么要专门一条事件：下载完成的 `downloads://update` 先到，自动启用是随后
/// 在另一条线程里搬文件的，等前端收到 done 去重扫时，启用很可能还没做完——
/// 那一屏就会显示「未启用」，用户以为开关没生效。
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AutoEnabledEvent<'a> {
    library_id: &'a str,
    files: &'a [String],
}

/// 磁盘写满自动暂停时提醒只弹一次：同时跑着的几条任务会几乎同时撞上同一个错。
static LAST_DISK_FULL_NOTICE: Mutex<Option<Instant>> = Mutex::new(None);

/// 磁盘空间不足：把整队暂停，别让后面排队的几千条任务一条条撞上去失败。
///
/// 触发点两处：下载 / 复制 / 校验写盘时报 ENOSPC（os error 112），以及下载完成后
/// 自动启用写游戏目录时空间不足。整队推一遍让前端立刻显示「已暂停」，
/// 同时弹一条提醒告诉用户为什么停了；提醒 30 秒内只弹一次。
pub fn pause_all_on_disk_full(app: &AppHandle, reason: &str) {
    let state = app.state::<AppState>();
    let paused = state.downloads.pause_all();
    crate::logs::warn(
        "download",
        format!("磁盘空间不足，已自动暂停全部任务（{paused} 个）：{reason}"),
    );
    for task in state.downloads.list() {
        let _ = app.emit(EVENT, &task);
    }
    let fresh = {
        let Ok(mut guard) = LAST_DISK_FULL_NOTICE.lock() else {
            return;
        };
        let now = Instant::now();
        let fresh = guard
            .map(|t| now.duration_since(t) >= Duration::from_secs(30))
            .unwrap_or(true);
        if fresh {
            *guard = Some(now);
        }
        fresh
    };
    if !fresh {
        return;
    }
    crate::notify::push(
        app,
        crate::notify::Notice {
            kind: "error".to_string(),
            title: "磁盘空间不足，已自动暂停全部下载".to_string(),
            body: "清理磁盘空间后，在下载页点「全部开始」继续".to_string(),
        },
    );
}

/// 下载落盘之后，把这条任务自己的文件启用起来（设置里开了才做）。
///
/// 只碰本次下载的文件，库里其它禁用的 MOD 不动。走的是和手动勾「启用」同一条路：
/// 自建库按落盘方式把文件放进 addons 再写 `addonlist.txt`，游戏库只改后者。
///
/// 扔到独立线程里跑：复制模式下这是几百 MB 的搬运，压在下游下载线程上会一直占着
/// 一个并发槽位，后面排队的任务全跟着等。
fn auto_enable_downloaded(app: &AppHandle, library_id: String, files: Vec<String>) {
    if files.is_empty() {
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        let settings = {
            let state = handle.state::<AppState>();
            match state.settings() {
                Ok(settings) => settings,
                Err(_) => return,
            }
        };
        if !settings.auto_enable_after_download {
            return;
        }
        let Ok(_guard) = AUTO_ENABLE_LOCK.lock() else {
            return;
        };

        let outcome = (|| -> AppResult<usize> {
            let mut ctx = libraries::open(&settings, Some(&library_id))?;
            let ops: Vec<(String, bool)> = files.iter().map(|f| (f.clone(), true)).collect();
            let report = if ctx.is_game() {
                crate::library_toggle::toggle_in_game(&mut ctx, &files, true)?
            } else {
                library_toggle::apply(&settings, &mut ctx, &ops, &mut |_| {})?
            };
            if let Some(first) = report.failed.first() {
                return Err(AppError::other(format!(
                    "{}（{} 条没启用）",
                    first.message,
                    report.failed.len()
                )));
            }
            Ok(report.enabled.len())
        })();

        match outcome {
            Ok(count) => {
                crate::logs::info(
                    "download",
                    format!("下载完成，已自动启用 {count} 个 MOD"),
                );
                let _ = handle.emit(
                    "library://auto-enabled",
                    AutoEnabledEvent {
                        library_id: &library_id,
                        files: &files,
                    },
                );
            }
            Err(err) => {
                let text = err.to_string();
                crate::logs::warn("download", format!("自动启用失败：{text}"));
                if err.is_disk_full() {
                    // 启用要写游戏目录（常在 C 盘）：盘满时停整队，别让每条下完的
                    // MOD 都来撞一次「自动启用失败」，日志刷屏还占着下载槽位
                    pause_all_on_disk_full(&handle, &text);
                } else {
                    // 提醒窗口只有一行多的高度，长原因截一下；完整那句在日志里
                    let brief: String = text.chars().take(60).collect();
                    crate::notify::push(
                        &handle,
                        crate::notify::Notice {
                            kind: "error".to_string(),
                            title: "自动启用失败".to_string(),
                            body: brief,
                        },
                    );
                }
            }
        }
    });
}

fn run_task(app: &AppHandle, task: &DownloadTask) {
    let state = app.state::<AppState>();
    let cancel: CancelFlag = Arc::new(AtomicBool::new(false));
    let pause: PauseFlag = Arc::new(AtomicBool::new(false));
    state.downloads.register_cancel(&task.key, Arc::clone(&cancel));
    state.downloads.register_pause(&task.key, Arc::clone(&pause));
    crate::logs::info(
        "download",
        format!(
            "开始下载 #{} 《{}》→ {}",
            task.workshop_id, task.title, task.library_name
        ),
    );

    let mut downloaded_archive: Option<crate::archive::ArchiveKind> = None;
    let result = (|| -> AppResult<DownloadOutcome> {
        let settings = state.settings()?;
        // 真正开跑这一刻才定的出口：用户可能在排队期间把「直连 / 代理」拨过了，
        // 记录里那份是上一轮的，先按当前设置改写，卡片才不会挂着旧徽标。
        let egress = crate::egress::get_or(&settings);
        if let Some(fresh) = state
            .downloads
            .mark_egress(&task.key, egress.proxy.as_deref(), egress.cdn)
        {
            emit_task(app, &fresh);
        }
        let ctx = libraries::open(&settings, Some(&task.library_id))?;

        // 进度回调：更新任务 + 算速度，只在整数百分比变化时触发
        let app_ref = app.clone();
        let key = task.key.clone();
        // 合集子任务：出口标记（节点 / 代理）得顺手镜像到父任务上，否则合集卡片
        // 永远显示「直连」——真正连网的是子任务，壳子自己没这些字段。
        let parent_key = task.parent.clone();
        let mark = Arc::new(Mutex::new((0u64, Instant::now())));
        let report: PhaseReporter = Arc::new(
            move |phase: &str, percent: Option<f32>, msg: &str, snap: &ProgressSnapshot| {
                let app = app_ref.clone();
                let key = key.clone();
                let mark = Arc::clone(&mark);
                let phase = phase.to_string();
                let msg = msg.to_string();
                let snap = snap.clone();
                let state = app.state::<AppState>();
                let updated = state.downloads.update(&key, |task| {
                    task.status = match phase.as_str() {
                        "done" => "done".to_string(),
                        other => other.to_string(),
                    };
                    task.message = msg;
                    if let Some(p) = percent {
                        task.percent = p;
                    }
                    // 下载中把并发数立刻透出（旧实现要等完成才知道几条线程），
                    // 并逐次刷新每个分块的独立进度。
                    if snap.threads > 0 {
                        task.threads = snap.threads;
                    }
                    if !snap.chunks.is_empty() {
                        task.chunks = snap.chunks.clone();
                    }
                    // 出口字段只认「下载中」那一拍：`resolving` / `verifying` / `copying`
                    // / `done` 上报的是 `ProgressSnapshot::default()`（出口全空），照着
                    // 覆盖会把刚下完的文件从「节点 x.x.x.x」打回「直连」，合集壳又被
                    // 镜像成直连——校验一跑卡片就一秒闪好几下，看着像开关没生效。
                    apply_egress(task, &phase, &snap);
                    // 校验读的是本地盘：这时的「已校验字节」不能盖掉「已下载字节」，
                    // 否则合集任务按字节算的进度会从 100% 倒退回 0；速度也要清零，
                    // 否则卡片会一直挂着刚才那 35 MB/s，好像还在下载。
                    if phase == "verifying" {
                        task.speed = 0;
                    }
                    let numbers = if phase == "verifying" {
                        None
                    } else if snap.bytes_total > 0 {
                        Some((snap.bytes_done, snap.bytes_total))
                    } else {
                        // 非下载阶段（或老路径）再从 "下载中 1.2 MB / 9.0 MB" 里解析
                        parse_progress(&task.message)
                    };
                    if let Some((done, total)) = numbers {
                        let mut guard = match mark.lock() {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        let elapsed = guard.1.elapsed().as_millis() as u64;
                        if elapsed >= 500 {
                            let delta = done.saturating_sub(guard.0);
                            task.speed = delta * 1000 / elapsed.max(1);
                            *guard = (done, Instant::now());
                        }
                        task.bytes_done = done;
                        task.bytes_total = total;
                    }
                });
                if let Some(updated) = updated {
                    emit_task(&app, &updated);
                    if let Some(parent) = parent_key.as_deref() {
                        if let Some(parent_task) = state.downloads.mirror_egress(parent, &updated) {
                            emit_task(&app, &parent_task);
                        }
                    }
                }
            },
        );

        // 自建库按 MOD 建文件夹（`<库>/<id>/`：vpk + 封面 + meta.json）；
        // 游戏库保持平铺——L4D2 只认 addons 根和 addons/workshop 这两层。
        let sub_dir = if ctx.is_game() {
            None
        } else {
            Some(task.workshop_id.as_str())
        };
        // 封面落在 MOD 旁边：游戏库放 `<id>.jpg`（和游戏官方下载的命名一致），
        // 自建库放进那个 ID 文件夹里
        let cover_dir = match sub_dir {
            Some(name) => ctx.mods_dir.join(name),
            None => ctx.mods_dir.clone(),
        };

        // 保留旧版：这个位置已经有一份同 id 的 vpk 就先改名挪开。
        // 必须赶在 download() 下笔之前——它是直接覆盖 `<id>.vpk` 的。
        if task.keep_old {
            match move_aside_old(&ctx.mods_dir, sub_dir, &task.workshop_id) {
                Ok(Some(path)) => crate::logs::info(
                    "download",
                    format!("旧版已留档：{}", path.file_name().unwrap_or_default().to_string_lossy()),
                ),
                Ok(None) => {}
                Err(err) => crate::logs::warn(
                    "download",
                    format!("旧版改名失败，新版照样下（旧内容会被覆盖）：{err}"),
                ),
            }
        }

        let outcome = workshop::download(
            &settings,
            &task.workshop_id,
            Some(&ctx.entry.id),
            &ctx.mods_dir,
            &report,
            &cancel,
            Some(&pause),
            &task.resume,
            sub_dir,
            // 详情页解析过一次的直链：有就直接用，省掉一次接口往返
            task.direct_url.as_deref(),
        )?;

        // 暂停：文件还是半成品，元数据/入库都留到真正下完再做
        let DownloadOutcome::Done(ref report_result) = outcome else {
            return Ok(outcome);
        };
        // 按落盘文件的魔数记下压缩包格式（接口给的 filename 可能是 .vpk，不能信）
        if let Some(rel) = report_result.files.first() {
            downloaded_archive = crate::archive::detect(&ctx.mods_dir.join(rel));
        }

        // 封面：vpk 里没有图（老 MOD 很常见），把工坊缩略图存一份到 MOD 旁边。
        // 文件名就用工坊 id（扩展名按图片二进制定），和游戏自己下的工坊物品一致。
        // 记住真正落盘的文件名——下面写 meta.json 时用它，不能靠猜。
        //
        // 任务没带 thumb（老队列 / deeplink / 第三方入队）时，用只打接口的 item_api
        // 兜底取一次 preview_url，别让库里多一张只有字母占位图的条目。
        let mut cover_url = task
            .thumb
            .as_deref()
            .filter(|url| !url.trim().is_empty())
            .map(str::to_string);
        if cover_url.is_none() {
            match workshop::item_api(&task.workshop_id, &settings) {
                Ok(item) => cover_url = item.preview_url.filter(|url| !url.trim().is_empty()),
                Err(err) => crate::logs::warn(
                    "download",
                    format!("补取封面失败（#{}）：{err}", task.workshop_id),
                ),
            }
        }
        // 老任务也要把补到的地址写回队列：历史记录卡片才能从占位块换成真封面。
        // 这里只改内存，完成那次 update 会连着 files / finished_at 一起落盘。
        if let Some(url) = cover_url.clone() {
            if task
                .thumb
                .as_deref()
                .map_or(true, |old| old.trim().is_empty())
            {
                state.downloads.update(&task.key, |t| t.thumb = Some(url));
            }
        }
        let saved_cover = match cover_url.as_deref() {
            Some(thumb) => {
                match workshop::save_cover(&settings, thumb, &cover_dir, &task.workshop_id, true) {
                    Ok(name) => name,
                    Err(err) => {
                        crate::logs::warn("download", format!("封面保存失败：{err}"));
                        None
                    }
                }
            }
            None => None,
        };

        // 元数据只写进 MOD 自己的 `meta.json`：整个文件夹搬走也不丢来源。
        // 只有按文件夹存放时才能写——游戏库是平铺的，写进去会让所有 MOD 共用一个文件。
        if sub_dir.is_some() {
            // 工坊元数据一次拿全：作者 / 发布时间 / 标签都在这份里。
            // 标签只能从接口来——addoninfo 基本不填 addonTags，不存下来列表里永远是「—」。
            // 拉不到不影响下载结果，退回任务里已知的标题。
            let info = match workshop::item_meta(&task.workshop_id, &settings) {
                Ok(item) => Some(item),
                Err(err) => {
                    crate::logs::warn("download", format!("工坊信息补全失败：{err}"));
                    None
                }
            };
            for file in &report_result.files {
                let path = ctx.mods_dir.join(file);
                let mut folder = addons::FolderMeta {
                    workshop_id: Some(task.workshop_id.clone()),
                    // 这里存**原文**标题（接口语言）；中文标题由下面 `fill_workshop`
                    // 写进 `cnTitle`。两份都留着，界面按设置挑一套显示。
                    title: Some(
                        info.as_ref()
                            .map(|i| i.title.trim().to_string())
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| task.title.clone()),
                    ),
                    // 封面文件名：用真正落盘的那个；这次没存成也认目录里已有的
                    // （游戏库里 Steam 自己放的 `<id>.jpg` 就属于这种）
                    cover: saved_cover.clone().or_else(|| {
                        addons::cover_path(&path)
                            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    }),
                    added_at: Some(now_millis()),
                    source_url: Some(format!(
                        "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
                        task.workshop_id
                    )),
                    ..Default::default()
                };
                // 作者（存 SteamID64）、发布时间、简介、标签，以及接口当时给的
                // filename / file_size / file_url / preview_url / 订阅收藏浏览数、
                // 下载这一刻的 `time_updated`（检查更新的基线）一次补齐
                if let Some(item) = info.as_ref() {
                    folder.fill_workshop(item);
                }
                // sha1 记进 meta.json：合集详情里要显示这一列，算过的值存下来，
                // 展开合集时直接读缓存——否则「下载时算过一遍、展开又读一遍整个 vpk」，
                // 大整合包能再等好几秒。
                // 校验那趟如果比过直链指纹，这里直接用它的结果；
                // 只有从游戏缓存复制的（没指纹，走 CRC）才需要再读一遍盘。
                if settings.verify_downloads {
                    let known = report_result.sha1.get(file).cloned();
                    let computed = match known {
                        Some(hash) => Ok(hash),
                        None => addons::file_sha1(&path),
                    };
                    match computed {
                        Ok(sha1) => {
                            let (size, mtime) = addons::file_stamp(&path);
                            folder.sha1 = Some(sha1);
                            folder.sha1_size = Some(size);
                            folder.sha1_mtime = Some(mtime);
                        }
                        Err(err) => crate::logs::warn("download", format!("算 sha1 失败：{err}")),
                    }
                }
                if let Err(err) = addons::write_folder_meta(&path, &folder) {
                    crate::logs::warn("download", format!("写 meta.json 失败：{err}"));
                }
            }

            // 按 sha1 去重：上面的 meta 写入用的是新建 Default，会把旧版记录盖掉。
            // 所以这里在写完后再读盘清理（函数内部自己读带 old_versions 的 meta）。
            // 新版 sha1 优先取校验阶段算好的，省一次整包读取。
            let fresh_sha1 = report_result.files.first().and_then(|f| {
                report_result
                    .sha1
                    .get(f)
                    .map(String::as_str)
                    .filter(|s| !s.trim().is_empty())
            });
            dedupe_identical_old_versions(
                &ctx.mods_dir,
                sub_dir,
                &task.workshop_id,
                fresh_sha1,
            );
        }

        Ok(outcome)
    })();

    state.downloads.drop_cancel(&task.key);
    state.downloads.drop_pause(&task.key);

    match result {
        Ok(DownloadOutcome::Paused { offsets, part }) => {
            crate::logs::info(
                "download",
                format!(
                    "已暂停 #{}：{}／{} 字节已落盘，等恢复",
                    task.workshop_id,
                    offsets.iter().sum::<u64>(),
                    task.bytes_total
                ),
            );
            let updated = state.downloads.update(&task.key, |t| {
                t.status = "paused".to_string();
                t.message = "已暂停，进度已保留".to_string();
                t.speed = 0;
                for c in &mut t.chunks {
                    c.speed = 0;
                    if c.status == "running" || c.status == "retrying" {
                        c.status = "waiting".to_string();
                    }
                }
                t.resume = offsets;
                t.part = Some(part);
            });
            if let Some(task) = updated {
                emit_task(app, &task);
            }
        }
        Ok(DownloadOutcome::Done(report)) => {
            crate::logs::info(
                "download",
                format!(
                    "下载完成 #{}：{} 个文件，{} 线程，来源 {}，{}ms",
                    task.workshop_id,
                    report.files.len(),
                    report.threads,
                    report.source,
                    report.elapsed_ms
                ),
            );
            let updated = state.downloads.update(&task.key, |t| {
                t.status = "done".to_string();
                t.percent = 100.0;
                // 用时 / 平均速度交给界面统一展示（它还能把秒数写成「6 分 53 秒」），
                // 这里只留「做完了没有、校验过没有」
                t.message = match downloaded_archive {
                    Some(kind) => kind.warning(),
                    None => format!(
                        "已完成{}",
                        if report.verified { " · 校验通过" } else { "" }
                    ),
                };
                t.archive = downloaded_archive.map(|kind| kind.ext().to_string());
                t.speed = 0;
                t.threads = report.threads;
                t.resume.clear();
                t.part = None;
                if report.threads == 0 {
                    // 走游戏缓存复制，没有分块概念
                    t.chunks.clear();
                } else {
                    for c in &mut t.chunks {
                        c.done = c.end.saturating_sub(c.start) + 1;
                        c.speed = 0;
                        c.status = "done".to_string();
                    }
                }
                t.source = Some(report.source.clone());
                t.files = report.files.clone();
                t.bytes_total = t.bytes_total.max(t.bytes_done);
                t.bytes_done = t.bytes_total;
                t.finished_at = Some(now_millis());
            });
            if let Some(task) = updated {
                emit_task(app, &task);
            }
            // 入库成功 → 按设置自动启用这一条任务的文件。压缩包不能推送进游戏，跳过。
            // 只传本次落盘的名字，不碰库里其它 MOD；开关与线程都在那函数里处理。
            if downloaded_archive.is_none() {
                auto_enable_downloaded(app, task.library_id.clone(), report.files.clone());
            }
        }
        Err(AppError::Canceled) => {
            crate::logs::warn("download", format!("已取消 #{}", task.workshop_id));
            let updated = state.downloads.update(&task.key, |t| {
                t.status = "canceled".to_string();
                t.message = "已取消".to_string();
                t.speed = 0;
                t.resume.clear();
                t.part = None;
                t.finished_at = Some(now_millis());
            });
            if let Some(task) = updated {
                emit_task(app, &task);
            }
        }
        Err(err) => {
            // 取消和「解析直链失败」撞在一起时，按用户意图算取消，别报成失败
            if cancel.load(Ordering::Relaxed) {
                crate::logs::warn("download", format!("已取消 #{}", task.workshop_id));
                let updated = state.downloads.update(&task.key, |t| {
                    t.status = "canceled".to_string();
                    t.message = "已取消".to_string();
                    t.speed = 0;
                    t.resume.clear();
                    t.part = None;
                    t.finished_at = Some(now_millis());
                });
                if let Some(task) = updated {
                    emit_task(app, &task);
                }
            } else {
                let text = err.to_string();
                crate::logs::error("download", format!("下载失败 #{}：{text}", task.workshop_id));
                let updated = state.downloads.update(&task.key, |t| {
                    t.status = "error".to_string();
                    t.message = "下载失败".to_string();
                    t.error = Some(text.clone());
                    t.speed = 0;
                    // 半成品已被 download() 删掉，断点作废
                    t.resume.clear();
                    t.part = None;
                    t.finished_at = Some(now_millis());
                });
                if let Some(task) = updated {
                    emit_task(app, &task);
                }
                // 磁盘写满：这一条失败就够了，别让队列继续把后面几千条挨个撞一遍
                if err.is_disk_full() {
                    pause_all_on_disk_full(app, &text);
                }
            }
        }
    }

    // 子任务收尾：回头汇总父合集任务（全部结束才落定，中途失败也如实反映）
    if let Some(parent) = task.parent.clone() {
        settle_group(app, &parent);
    }
}

/// 把库里已有的 `<id>.vpk` 改名成 `<id>_v1.vpk`（已存在就 `_v2`、`_v3`…）。
///
/// 更新 MOD 时旧版不能直接删：新版可能是坏的、也可能玩家就是想回退到上一版。
/// 改名后续传/覆盖都不受影响（新文件名不同），列表里两条会同时出现，
/// 靠 `versions > 1` 标出「多」。
fn move_aside_old(
    mods_dir: &Path,
    sub_dir: Option<&str>,
    id: &str,
) -> AppResult<Option<PathBuf>> {
    let dir = match sub_dir {
        Some(name) => mods_dir.join(name),
        None => mods_dir.to_path_buf(),
    };
    // 旧版可能是 vpk，也可能是上次下回来的压缩包（同一 id 换了格式），按扩展名找
    let mut current: Option<(PathBuf, String)> = None;
    let candidates = std::iter::once("vpk").chain(crate::archive::ArchiveKind::EXTS.iter().copied());
    for ext in candidates {
        let path = dir.join(format!("{id}.{ext}"));
        if path.is_file() {
            current = Some((path, ext.to_string()));
            break;
        }
    }
    let Some((current, ext)) = current else {
        return Ok(None);
    };
    for n in 1..=99 {
        let target = dir.join(format!("{id}_v{n}.{ext}"));
        if !target.exists() {
            std::fs::rename(&current, &target)
                .map_err(|e| AppError::other(format!("给旧版改名失败：{e}")))?;
            // 内容一字没动，只是换了个名字：把当前版本已经算过的事实交给它。
            // 不交的话，用户下次打开这份旧版的详情，几 GB 的包要重新读一遍。
            // 平铺目录（游戏库 / 库根）没有自己的 meta.json，跳过。
            if !addons::is_shared_addons_dir(&dir, mods_dir) {
                let name = target
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                let (size, mtime) = addons::file_stamp(&target);
                if let Some(mut meta) = addons::read_folder_meta(&target) {
                    meta.hand_off_current_to(name, size, mtime);
                    if let Err(err) = addons::write_folder_meta(&target, &meta) {
                        crate::logs::warn("download", format!("交接旧版 meta 失败：{err}"));
                    }
                }
            }
            return Ok(Some(target));
        }
    }
    Err(AppError::other("旧版已经存了 99 份，先清理一些再更新"))
}

/// 下载完成后按 sha1 清掉「内容完全相同」的旧版副本。
///
/// 保留旧版是为了回退到**内容不同**的旧版本。同一个工坊文件没变过却被反复下载时，
/// `move_aside_old` 每次都会留下一份字节一模一样的 `<id>_vN.vpk`：纯占空间，还让
/// 详情里的版本列表出现五六个 sha1 相同的「版本」。这里只删 sha1 相同的，内容真
/// 不一样的旧版照常留着。
///
/// 判据优先取校验阶段算好的 sha1（零成本）；走游戏缓存复制那条路没有指纹，才现场
/// 读一遍当前版本。旧版从磁盘扫 `<id>_v数字.vpk`（不能只信 meta 的记录——收尾写
/// meta 时用的是新建对象，`old_versions` 可能已被冲掉）；sha1 先看 meta 里带
/// size+mtime 基线的缓存，基线对得上就直接信，对不上说明文件可能被人换过，现场算
/// 一遍再决定——宁可多读一次盘也不误删。
fn dedupe_identical_old_versions(
    mods_dir: &Path,
    sub_dir: Option<&str>,
    id: &str,
    current_sha1: Option<&str>,
) {
    let dir = match sub_dir {
        Some(name) => mods_dir.join(name),
        None => mods_dir.to_path_buf(),
    };
    let current = dir.join(format!("{id}.vpk"));
    if !current.is_file() {
        return;
    }
    // 平铺目录（游戏库 / 库根）没有自己的 meta.json，old_versions 也无从谈起。
    if addons::is_shared_addons_dir(&dir, mods_dir) {
        return;
    }

    let new_sha1 = match current_sha1 {
        Some(hash) if !hash.trim().is_empty() => hash.trim().to_ascii_lowercase(),
        _ => match addons::file_sha1(&current) {
            Ok(hash) => hash.to_ascii_lowercase(),
            Err(err) => {
                crate::logs::warn("download", format!("去重时算当前版本 sha1 失败：{err}"));
                return;
            }
        },
    };

    let mut meta = addons::read_folder_meta(&current).unwrap_or_default();
    let prefix = format!("{id}_v");
    let mut identical: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // 只认程序自己留档的 `<id>_v数字.vpk`，别碰用户手动放的其它文件
            let lower = name.to_ascii_lowercase();
            if !lower.starts_with(&prefix.to_ascii_lowercase()) || !lower.ends_with(".vpk") {
                continue;
            }
            let digits = &lower[prefix.len()..lower.len() - 4];
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let (size, mtime) = addons::file_stamp(&path);
            let recorded = meta
                .cached_sha1(&name, size, mtime)
                .or_else(|| addons::file_sha1(&path).ok());
            if let Some(hash) = recorded {
                if hash.eq_ignore_ascii_case(&new_sha1) {
                    identical.push(name);
                }
            }
        }
    }
    if identical.is_empty() {
        return;
    }

    let mut removed = Vec::new();
    for name in &identical {
        let path = dir.join(name);
        match std::fs::remove_file(&path) {
            Ok(()) => {
                meta.forget_file(name);
                removed.push(name.clone());
            }
            Err(err) => crate::logs::warn(
                "download",
                format!("删除重复旧版 {} 失败：{err}", path.display()),
            ),
        }
    }
    if removed.is_empty() {
        return;
    }
    if let Err(err) = addons::write_folder_meta(&current, &meta) {
        crate::logs::warn(
            "download",
            format!("去重后写 meta.json 失败：{err}"),
        );
    }
    crate::logs::info(
        "download",
        format!(
            "#{id} 下载完成：按 sha1 清掉 {} 份内容相同的旧版（{}）",
            removed.len(),
            removed.join(", ")
        ),
    );
}

/// 汇总一个合集任务：所有子任务都落了定，父任务才落定；全成功时顺手在库里建合集。
///
/// 合集任务的进度不能靠单条回调——子任务是独立的线程，谁先完谁后完没定数。
/// 所以每次有子任务收尾都来这里重算一遍整个合集，取的永远是「此刻的真实合并状态」。
fn settle_group(app: &AppHandle, parent_key: &str) {
    let state = app.state::<AppState>();
    let all = state.downloads.list();
    let Some(parent) = all.iter().find(|t| t.key == parent_key).cloned() else {
        return;
    };
    if !parent.is_group() {
        return;
    }
    let children: Vec<DownloadTask> = all
        .iter()
        .filter(|t| t.parent.as_deref() == Some(parent_key))
        .cloned()
        .collect();
    if children.is_empty() {
        return;
    }

    // 入队时就因为「库里已有」被标完成的子项没有对应子任务，统计时要一起算上，
    // 否则 4 个文件里已有 1 个时会显示成 0/3，进度也从 0 起。
    let reused: Vec<&DownloadItem> = parent
        .items
        .iter()
        .filter(|i| i.task_key.is_none() && i.status == "done")
        .collect();
    let reused_bytes: u64 = reused.iter().map(|i| i.bytes_total).sum();

    let total: u64 = children.iter().map(|c| c.bytes_total).sum::<u64>() + reused_bytes;
    let done: u64 = children.iter().map(|c| c.bytes_done).sum::<u64>() + reused_bytes;
    let finished = children.iter().filter(|c| c.status == "done").count() + reused.len();
    let failed = children
        .iter()
        .filter(|c| matches!(c.status.as_str(), "error" | "canceled"))
        .count();
    let settled = children.iter().all(|c| !c.is_active());
    // 合集任务自己没有「开始」那一刻（它不进取牌队列，是子任务在跑），
    // 起算时间取子任务里最早那个，界面才能算「这一整趟花了多久」
    let earliest = children.iter().filter_map(|c| c.started_at).min();
    let percent = if total > 0 {
        (done as f32 / total as f32 * 100.0).min(99.9)
    } else {
        0.0
    };

    let updated = state.downloads.update(parent_key, |task| {
        task.bytes_total = total;
        task.bytes_done = done;
        if task.started_at.is_none() {
            task.started_at = earliest;
        }
        if !settled {
            task.percent = percent;
        }
        // 子项状态同步一份到父任务上：界面展开合集任务就能看到哪个 Part 卡住了
        for item in task.items.iter_mut() {
            let Some(child) = children
                .iter()
                .find(|c| Some(c.key.as_str()) == item.task_key.as_deref())
            else {
                continue;
            };
            item.status = child.status.clone();
            item.bytes_total = child.bytes_total.max(item.bytes_total);
            item.file = child.files.first().cloned();
            item.error = child.error.clone();
        }
        task.message = format!("{finished}/{} 个文件完成", children.len() + reused.len());
        if settled {
            task.speed = 0;
            task.finished_at = Some(now_millis());
            if failed == 0 {
                task.status = "done".to_string();
                task.percent = 100.0;
                task.message = format!("{} 个文件全部完成", children.len());
            } else if finished == 0 {
                task.status = "canceled".to_string();
                task.message = "已取消".to_string();
            } else {
                task.status = "error".to_string();
                task.error = Some(format!("{failed} 个文件下载失败"));
                task.message = format!("{finished}/{} 完成", children.len());
            }
        }
    });
    // 建合集要赶在广播「done」之前：前端一收到 done 就重扫当前库，扫描时会顺带读
    // groups.json。合集晚一步落盘，那一屏就是「合集没成立、几个文件散在库里」，
    // 得切页再回来才好 —— 看起来就像建合集压根没跑。
    //
    // 比对的是「子任务 + 库里已有」的总数：合集里本来就有一半在库时（补缺下载），
    // 只跟 children.len() 比会永远相等不了，合集照样建不出来。
    if settled && failed == 0 && finished == children.len() + reused.len() && finished > 0 {
        // 用刚回写的那份快照：`items[].file` 是上面那个闭包才填的，
        // 函数开头拿到的 `parent` 里还全是 None（库里已有、没子任务的成员要靠它）
        let latest = updated.clone().unwrap_or_else(|| parent.clone());
        create_group_from_download(app, &latest, &children);
    }
    if let Some(task) = updated {
        emit_task(app, &task);
    }
}

/// 组件下载完 → 在库里建一个组，成员就是刚下下来的这些文件。
///
/// 这一步做的是「让界面上出现一个合集」，文件本身早就落在库里了；即使这里失败
/// （比如写盘权限），MOD 也都在，用户手动圈一遍即可，所以只告警不报错。
fn create_group_from_download(app: &AppHandle, parent: &DownloadTask, children: &[DownloadTask]) {
    let state = app.state::<AppState>();
    let Ok(settings) = state.settings() else { return };
    let Ok(ctx) = libraries::open(&settings, Some(&parent.library_id)) else {
        return;
    };
    // 成员顺序 = 合集里的原始顺序，也就是 `parent.items` 的顺序。
    // **不能**直接拿 `children` 的先后：`Downloads::list()` 是倒序（任务列表新在上），
    // 照它建组，Ch1 会排到最后、封面那件跑到第一个，界面上整个合集反着加载。
    // 顺便也修好了「库里已有」那几个：它们以前被追加到末尾，现在待在原来的位次上。
    let mut files: Vec<String> = Vec::with_capacity(parent.items.len());
    for item in parent.items.iter() {
        if item.status != "done" {
            continue;
        }
        let child_files: Vec<String> = item
            .task_key
            .as_deref()
            .and_then(|key| children.iter().find(|c| c.key == key))
            .map(|c| c.files.clone())
            .unwrap_or_default();
        if !child_files.is_empty() {
            files.extend(child_files);
        } else if let Some(file) = item.file.as_deref().filter(|f| !f.trim().is_empty()) {
            // 入库时就因为「库里已有」被标完成的子项没有子任务，文件名只记在 items 上
            files.push(file.to_string());
        }
    }
    // 兜底：老记录里 items 可能没记全，剩下的文件补在末尾 —— 顺序不完美，
    // 总比合集少几个成员强。重复的会由 `GroupStore::create` 去重。
    for child in children {
        for file in &child.files {
            if !files.iter().any(|have| have == file) {
                files.push(file.clone());
            }
        }
    }
    if files.is_empty() {
        return;
    }
    let name = parent
        .group_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| parent.title.clone());
    // 合集标题来自 Steam，长度没有上限；超了要截断而不是让整个建合集失败，
    // 否则文件都下来了、合集却没成立，界面上只能看到几个散着的 MOD。
    let name = crate::groups::clip_name(&name, &parent.title);

    // 闸口罩住整个 load→建→save：这段时间用户可能在界面上同时拖合集
    let _write = crate::groups::write_guard();
    let mut store = crate::groups::GroupStore::load(&ctx.mods_dir);
    match store.create(&name, &files, Some("workshop"), parent.collection_id.as_deref()) {
        Ok(group) => {
            if parent.thumb.is_some() {
                let _ = store.set_cover(&group.id, parent.thumb.as_deref());
            }
            if let Err(err) = store.save() {
                crate::logs::warn("download", format!("合集已建好但写盘失败：{err}"));
                return;
            }
            crate::logs::info(
                "download",
                format!("合集下载完成，建合集《{}》· {} 个文件", group.name, group.members.len()),
            );
            // 合集的归属存在库内另一份文件里：前端在下载任务变 done 时会重扫当前库，
            // 那一次刷新里就带上 loadGroups，不用再单独发事件
        }
        Err(err) => {
            crate::logs::warn("download", format!("下载完成但没能建合集（{name}）：{err}"));
        }
    }
}

/// 一个库里清掉的半成品。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartCleanup {
    pub library_id: String,
    /// 删掉的文件（相对库目录）
    pub removed: Vec<String>,
    /// 有主留在那儿没动的（正在下载/暂停续传）
    pub kept: Vec<String>,
    pub freed_bytes: u64,
}

/// 刚写过不到这么久的不动：任务刚起来、任务表还没登记时，文件已经在写了。
const SWEEP_GRACE: Duration = Duration::from_secs(60);

/// 清掉库里残留的半成品（`*.part`）。
///
/// 写这些文件的只有本程序的下载线程，所以「能不能删」只看下载队列：
/// 1. 暂停任务里精确记录的 `part` 路径 —— 绝不删（那就是续传的进度）；
/// 2. 队列里还活着（queued/resolving/downloading/copying/paused）的物品 id ——
///    同名 `.part` 一律不删。运行中的任务不会把路径存进任务表，
///    只能靠 id 认出来；
/// 3. `SWEEP_GRACE` 内刚写过的 —— 不删，躲开上面那条的漏网窗口。
///
/// 剩下的才是「上次崩溃/强退留下的孤儿」，删掉并记日志。
pub fn sweep_parts(state: &AppState, mods_dir: &std::path::Path, library_id: &str) -> PartCleanup {
    let mut report = PartCleanup {
        library_id: library_id.to_string(),
        ..Default::default()
    };
    let protected_ids = state.downloads.active_workshop_ids();
    let protected_paths = state.downloads.kept_part_paths();

    for path in list_part_files(mods_dir) {
        let rel = path
            .strip_prefix(mods_dir)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| path.to_string_lossy().to_string());
        // 1) 暂停任务记着的那个文件
        if protected_paths
            .iter()
            .any(|kept| libraries::path_eq(&kept.to_string_lossy(), &path.to_string_lossy()))
        {
            report.kept.push(rel);
            continue;
        }
        // 2) 队列里还活着的物品（文件名形如 `<id>.vpk.part`）
        let stem = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if protected_ids.iter().any(|id| stem.starts_with(id.as_str())) {
            report.kept.push(rel);
            continue;
        }
        // 3) 刚落盘没几秒的
        let fresh = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|age| age < SWEEP_GRACE)
            .unwrap_or(false);
        if fresh {
            report.kept.push(rel);
            continue;
        }
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        match std::fs::remove_file(&path) {
            Ok(()) => {
                report.freed_bytes += bytes;
                report.removed.push(rel);
            }
            Err(err) => crate::logs::warn(
                "download",
                format!("清理半成品失败：{}（{err}）", path.display()),
            ),
        }
    }

    if !report.removed.is_empty() {
        crate::logs::info(
            "download",
            format!(
                "清理未完成文件：{} 个 / {}（{}）",
                report.removed.len(),
                crate::workshop::human_bytes(report.freed_bytes),
                report.removed.join("、")
            ),
        );
    }
    // 半成品删掉之后，目录往往就空了：这些 `<id>/` 是入队时先建好的，
    // 任务在第一条字节落地之前被取消 / 失败，就只剩一个空文件夹留在库里。
    let empty_dirs = sweep_empty_dirs(state, mods_dir);
    if !empty_dirs.is_empty() {
        crate::logs::info(
            "download",
            format!(
                "清理空 MOD 目录 {} 个：{}",
                empty_dirs.len(),
                empty_dirs.join("、")
            ),
        );
    }
    report
}

/// 收掉库里「一个文件都没有」的工坊 id 目录，返回删掉的目录名。
///
/// 下载一开始就给每个 MOD 建好 `<mods>/<id>/`（封面、meta.json、vpk 随后陆续写进去）。
/// 任务在写第一个字节之前被取消（网页上点了「下载合集」又反悔、排队时点了全部取消），
/// 这个目录就空着留在库里：MOD 列表里当然看不到它，资源管理器里却是一堆
/// 「122690674」这样的空文件夹，看着像程序在乱拉屎。
///
/// 三条界限，宁可不删也不误删：
/// - 只认**纯数字**目录名（工坊 id）。用户自己建的 `MyMod` 之类一个都不碰；
/// - 只删**真·空**目录。有 meta.json / 封面 jpg 的说明这活儿干过一半，留着；
/// - 队列里还活着的 id 一律跳过（刚建完目录、还没开始写的那几百毫秒）。
pub fn sweep_empty_dirs(state: &AppState, mods_dir: &std::path::Path) -> Vec<String> {
    sweep_empty_dirs_in(mods_dir, &state.downloads.active_workshop_ids())
}

fn sweep_empty_dirs_in(mods_dir: &std::path::Path, protected: &[String]) -> Vec<String> {
    let mut removed = Vec::new();
    let Ok(entries) = std::fs::read_dir(mods_dir) else {
        return removed;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if protected.iter().any(|id| id == &name) {
            continue;
        }
        let empty = std::fs::read_dir(&path)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false);
        if !empty {
            continue;
        }
        match std::fs::remove_dir(&path) {
            Ok(()) => removed.push(name),
            Err(err) => crate::logs::warn(
                "download",
                format!("清理空 MOD 目录失败：{}（{err}）", path.display()),
            ),
        }
    }
    removed
}

/// 库里所有 `*.part`，最多下两层：游戏库是平铺的，自建库是 `<id>/xxx.vpk.part`。
fn list_part_files(mods_dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(mods_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Ok(children) = std::fs::read_dir(&path) {
                for child in children.flatten() {
                    let p = child.path();
                    if p.is_file() && is_part(&p) {
                        out.push(p);
                    }
                }
            }
        } else if is_part(&path) {
            out.push(path);
        }
    }
    out
}

fn is_part(path: &std::path::Path) -> bool {
    path.extension()
        .map(|e| e.eq_ignore_ascii_case("part"))
        .unwrap_or(false)
}

/// 从 `下载中 1.2 MB / 9.0 MB` 里解析出字节数。
fn parse_progress(message: &str) -> Option<(u64, u64)> {
    let rest = message.strip_prefix("下载中 ")?;
    let (done, total) = rest.split_once(" / ")?;
    Some((parse_size(done)?, parse_size(total)?))
}

fn parse_size(raw: &str) -> Option<u64> {
    let text = raw.trim();
    let (number, unit) = text.split_at(text.find(|c: char| !c.is_ascii_digit() && c != '.')?);
    let value: f64 = number.trim().parse().ok()?;
    let factor = match unit.trim() {
        "B" => 1.0,
        "KB" => 1024.0,
        "MB" => 1024.0 * 1024.0,
        "GB" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((value * factor) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 空目录清扫只动「纯数字 + 真·空 + 不在队列里」的那种。
    ///
    /// 别的地方踩过：一次取消留下了十来个 `122690674/` 这样的空文件夹，
    /// 库里看不见、资源管理器里一堆。清扫宁可少删，也不能碰到还在下载的、
    /// 干过一半（有 meta.json）的、以及用户自己起名的目录。
    #[test]
    fn empty_mod_dirs_are_swept_but_only_the_junk() {
        let dir = std::env::temp_dir().join(format!("sr_emptydirs_{}", now_millis()));
        std::fs::create_dir_all(dir.join("111")).unwrap();
        // 有文件：留着
        std::fs::create_dir_all(dir.join("222")).unwrap();
        std::fs::write(dir.join("222").join("222.vpk"), b"vpk").unwrap();
        // 队列里还在跑：留着
        std::fs::create_dir_all(dir.join("333")).unwrap();
        // 用户自己起的名字：一个都不碰
        std::fs::create_dir_all(dir.join("MyMod")).unwrap();
        // 干过一半（写过 meta.json）：留着
        std::fs::create_dir_all(dir.join("444")).unwrap();
        std::fs::write(dir.join("444").join("meta.json"), b"{}").unwrap();

        let gone = sweep_empty_dirs_in(&dir, &["333".to_string()]);

        assert_eq!(gone, vec!["111".to_string()]);
        assert!(!dir.join("111").exists(), "真空目录应该被删掉");
        assert!(dir.join("222").exists());
        assert!(dir.join("333").exists());
        assert!(dir.join("444").exists());
        assert!(dir.join("MyMod").exists());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// `files` 为空的 done 记录（进度回调先写了 done、收尾更新没落盘）不能一律
    /// 当成「文件还在」——库里删掉之后工坊页会一直挂着「已完成 · 已写入」。
    #[test]
    fn early_done_record_is_judged_by_the_disk() {
        let dir = std::env::temp_dir().join(format!("sr_present_{}", crate::l4d2::addons::now_millis()));
        std::fs::create_dir_all(dir.join("111")).unwrap();
        std::fs::write(dir.join("111").join("111.vpk"), vec![0u8; 16]).unwrap();
        std::fs::write(dir.join("222.vpk"), vec![0u8; 16]).unwrap();
        std::fs::write(dir.join("333_改过名.vpk"), vec![0u8; 16]).unwrap();

        // 自建库：<id>/<id>.vpk
        assert_eq!(find_vpk(&dir, "111").as_deref(), Some("111/111.vpk"));
        // 游戏库平铺
        assert_eq!(find_vpk(&dir, "222").as_deref(), Some("222.vpk"));
        // 用户改过名（平铺布局）也还认得出来
        assert_eq!(find_vpk(&dir, "333").as_deref(), Some("333_改过名.vpk"));
        // 删掉了就是删掉了
        assert_eq!(find_vpk(&dir, "444"), None);
        // 前缀撞车不能误认：111 不能匹配到 1110.vpk
        std::fs::write(dir.join("1110.vpk"), vec![0u8; 16]).unwrap();
        assert_eq!(find_vpk(&dir, "111").as_deref(), Some("111/111.vpk"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parses_progress_line() {
        assert_eq!(parse_progress("下载中 1.2 MB / 9.0 MB"), Some((1258291, 9437184)));
        assert_eq!(parse_progress("下载中 512 B / 1.0 KB"), Some((512, 1024)));
        assert_eq!(parse_progress("正在获取直链…"), None);
    }

    /// 合集下载要拿「库里已有」那几份的文件名去建成员，光判有无不够。
    #[test]
    fn existing_download_reports_the_file_name() {
        let dir = std::env::temp_dir().join(format!("sr_existing_{}", crate::l4d2::addons::now_millis()));
        std::fs::create_dir_all(dir.join("111")).unwrap();
        // 自建库：<id>/<id>.vpk
        std::fs::write(dir.join("111").join("111.vpk"), vec![0u8; 16]).unwrap();
        assert_eq!(
            existing_download_file(&dir, "111", 16).as_deref(),
            Some("111/111.vpk")
        );
        // 体积对不上（MOD 更新过）不算
        assert_eq!(existing_download_file(&dir, "111", 17), None);
        // 平铺在库根的则只回文件名
        std::fs::write(dir.join("222.vpk"), vec![0u8; 8]).unwrap();
        assert_eq!(existing_download_file(&dir, "222", 8).as_deref(), Some("222.vpk"));
        // 半成品不算
        std::fs::write(dir.join("333.vpk.part"), vec![0u8; 4]).unwrap();
        assert_eq!(existing_download_file(&dir, "333", 4), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn queue_lifecycle_without_worker() {
        let manager = DownloadManager::default();
        let task = manager.push(DownloadTask::new("123", "lib", "演示库")).task;
        assert_eq!(manager.list().len(), 1);
        assert!(!manager.retry("nope"));

        // 排队中的任务可以直接取消
        assert!(manager.cancel(&task.key));
        assert_eq!(manager.list()[0].status, "canceled");

        // 重试后回到排队状态
        assert!(manager.retry(&task.key));
        assert_eq!(manager.list()[0].status, "queued");

        assert_eq!(manager.clear_finished(), 0);
        assert!(manager.remove(&task.key));
        assert!(manager.list().is_empty());
    }

    /// 同一个库里同一个物品已经在排队/下载/暂停，就不再建第二条。
    #[test]
    fn same_item_in_same_library_is_not_queued_twice() {
        let manager = DownloadManager::default();
        let first = manager.push(DownloadTask::new("123", "lib", "演示库"));
        assert!(first.created);

        // 浏览器里连点两下：第二次复用第一条，占位标题被真名补上
        let mut again = DownloadTask::new("123", "lib", "演示库");
        again.title = "寂静岭 (1/4)".to_string();
        let dup = manager.push(again);
        assert!(!dup.created);
        assert_eq!(dup.task.key, first.task.key);
        assert_eq!(manager.list().len(), 1);
        assert_eq!(dup.task.title, "寂静岭 (1/4)");

        // 换一个库就是另一条任务：游戏库和自建库各自独立
        let other = manager.push(DownloadTask::new("123", "game", "游戏库"));
        assert!(other.created);
        assert_eq!(manager.list().len(), 2);

        // 已结束（取消/失败/完成）的不挡路，重新下载要能建新任务
        assert!(manager.cancel(&first.task.key));
        assert!(manager.push(DownloadTask::new("123", "lib", "演示库")).created);
    }

    /// 磁盘空间不足自动暂停整队后，新入队一条必须放行队列，否则它会卡「排队中」不动；
    /// 之前已经暂停的旧任务仍保持 paused，不会偷偷跟着开跑。
    #[test]
    fn enqueue_after_disk_full_unpauses_queue() {
        let manager = DownloadManager::default();
        let old = manager.push(DownloadTask::new("111", "lib", "演示库")).task;
        assert_eq!(manager.pause_all(), 1);
        assert!(manager.queue_paused());
        assert_eq!(status_of(&manager, &old.key), "paused");

        let fresh = manager.push(DownloadTask::new("222", "lib", "演示库")).task;
        assert!(!manager.queue_paused());
        assert_eq!(status_of(&manager, &fresh.key), "queued");
        assert_eq!(status_of(&manager, &old.key), "paused");
    }

    fn status_of(manager: &DownloadManager, key: &str) -> String {
        manager
            .list()
            .into_iter()
            .find(|t| t.key == key)
            .map(|t| t.status)
            .unwrap_or_default()
    }

    #[test]
    fn pause_keeps_task_in_queue_and_resume_puts_it_back() {
        let manager = DownloadManager::default();
        let task = manager.push(DownloadTask::new("1", "lib", "演示库")).task;

        assert!(manager.pause(&task.key));
        assert_eq!(status_of(&manager, &task.key), "paused");
        // 暂停不是结束：清空已完成不能把它清掉，否则断点就丢了
        assert_eq!(manager.clear_finished(), 0);
        assert!(manager.has_active_in("lib"));

        assert!(manager.resume(&task.key));
        assert_eq!(status_of(&manager, &task.key), "queued");
        // 已经是排队状态，再暂停/恢复都不该报成功
        assert!(!manager.resume(&task.key));
    }

    #[test]
    fn pause_all_also_stops_the_queue() {
        let manager = DownloadManager::default();
        let a = manager.push(DownloadTask::new("1", "lib", "演示库")).task;
        let b = manager.push(DownloadTask::new("2", "lib", "演示库")).task;

        assert_eq!(manager.pause_all(), 2);
        assert!(manager.queue_paused());
        assert_eq!(status_of(&manager, &a.key), "paused");
        assert_eq!(status_of(&manager, &b.key), "paused");

        // 单独点「开始」必须能把队列放行（否则点了没反应，任务永远卡在排队）
        assert!(manager.resume(&a.key));
        assert!(!manager.queue_paused());
        assert_eq!(status_of(&manager, &a.key), "queued");
        // 另一条仍然是暂停的，不会跟着跑
        assert_eq!(status_of(&manager, &b.key), "paused");

        assert_eq!(manager.resume_all(), 1);
        assert!(!manager.queue_paused());
        assert_eq!(status_of(&manager, &b.key), "queued");
    }

    /// 合集任务是个「壳」，点它的暂停 / 开始必须级联到子任务。
    ///
    /// 之前 pause 只认 `pauses` 里的旗子和 `queued` 状态，而壳从头到尾都是
    /// `grouping`、自己也从没注册过旗子 —— 界面上点「暂停」没有任何反应。
    #[test]
    fn pausing_a_group_pauses_its_children() {
        let manager = DownloadManager::default();
        let items = ["1", "2"]
            .iter()
            .enumerate()
            .map(|(i, id)| DownloadItem {
                workshop_id: id.to_string(),
                title: format!("Part {}", i + 1),
                status: "queued".to_string(),
                bytes_total: 10,
                file: None,
                error: None,
                task_key: Some(format!("k{i}")),
            })
            .collect();
        let parent = DownloadTask::new_group("合集", None, "lib", "演示库", items);
        manager.push_child(parent.clone());
        for (i, id) in ["1", "2"].iter().enumerate() {
            let mut child = DownloadTask::new(id, "lib", "演示库");
            child.key = format!("k{i}");
            child.parent = Some(parent.key.clone());
            manager.push_child(child);
        }

        assert!(manager.pause(&parent.key));
        assert_eq!(status_of(&manager, &parent.key), "paused");
        assert_eq!(status_of(&manager, "k0"), "paused");
        assert_eq!(status_of(&manager, "k1"), "paused");

        // 全部开始：壳回到 grouping（不能回 queued，否则会被 worker 当普通物品取走），
        // 计数只算顶层任务，不能报成 3 个
        assert_eq!(manager.resume_all(), 1);
        assert_eq!(status_of(&manager, &parent.key), "grouping");
        assert_eq!(status_of(&manager, "k0"), "queued");
        assert_eq!(status_of(&manager, "k1"), "queued");

        // 单条「开始」同样级联
        assert!(manager.pause(&parent.key));
        assert!(manager.resume(&parent.key));
        assert_eq!(status_of(&manager, &parent.key), "grouping");
        assert_eq!(status_of(&manager, "k0"), "queued");
    }

    #[test]
    fn cancel_all_clears_queue_and_pause() {
        let manager = DownloadManager::default();
        let a = manager.push(DownloadTask::new("1", "lib", "演示库")).task;
        let b = manager.push(DownloadTask::new("2", "lib", "演示库")).task;
        manager.pause_all();

        assert_eq!(manager.cancel_all(), 2);
        assert!(!manager.queue_paused());
        assert_eq!(status_of(&manager, &a.key), "canceled");
        assert_eq!(status_of(&manager, &b.key), "canceled");
        // 新任务还能正常入队，不会被上一步的队列暂停卡住
        manager.push(DownloadTask::new("3", "lib", "演示库"));
        assert!(!manager.queue_paused());
    }

    /// 「全部重试」：失败 / 已取消的回到队列，已完成的与正在排队的都不动；
    /// 合集只重下没成的子项，并解除「全部暂停」让重试出来的任务真的能跑。
    #[test]
    fn retry_all_requeues_failed_and_canceled_tasks() {
        let manager = DownloadManager::default();
        let failed = manager.push(DownloadTask::new("1", "lib", "演示库")).task;
        let canceled = manager.push(DownloadTask::new("2", "lib", "演示库")).task;
        let done = manager.push(DownloadTask::new("3", "lib", "演示库")).task;
        let running = manager.push(DownloadTask::new("4", "lib", "演示库")).task;
        manager.update(&failed.key, |t| t.status = "error".to_string());
        assert!(manager.cancel(&canceled.key));
        manager.update(&done.key, |t| {
            t.status = "done".to_string();
            t.percent = 100.0;
        });

        // 合集：g0 已下完、g1 失败、g2 被取消；壳是 error（部分失败）
        let items = ["1", "2", "3"]
            .iter()
            .enumerate()
            .map(|(i, id)| DownloadItem {
                workshop_id: id.to_string(),
                title: format!("Part {}", i + 1),
                status: "queued".to_string(),
                bytes_total: 10,
                file: None,
                error: None,
                task_key: Some(format!("g{i}")),
            })
            .collect();
        let mut parent = DownloadTask::new_group("合集", None, "lib", "演示库", items);
        parent.status = "error".to_string();
        manager.push_child(parent.clone());
        for (i, status) in ["done", "error", "canceled"].iter().enumerate() {
            let mut child = DownloadTask::new(&format!("{}", i + 1), "lib", "演示库");
            child.key = format!("g{i}");
            child.parent = Some(parent.key.clone());
            child.status = status.to_string();
            manager.push_child(child);
        }

        // 先「全部暂停」：队列级暂停打开，running 被标成 paused
        manager.pause_all();
        assert!(manager.queue_paused());

        // 顶层：failed、canceled、合集 → 3；done 与 running 不算
        assert_eq!(manager.retry_all(), 3);
        assert!(!manager.queue_paused());
        assert_eq!(status_of(&manager, &failed.key), "queued");
        assert_eq!(status_of(&manager, &canceled.key), "queued");
        assert_eq!(status_of(&manager, &done.key), "done");
        // 被暂停的不是失败/取消，不该被「全部重试」顺手放行
        assert_eq!(status_of(&manager, &running.key), "paused");
        // 合集只重下没成的两个文件，已完成的 g0 不动，壳回到 grouping
        assert_eq!(status_of(&manager, &parent.key), "grouping");
        assert_eq!(status_of(&manager, "g0"), "done");
        assert_eq!(status_of(&manager, "g1"), "queued");
        assert_eq!(status_of(&manager, "g2"), "queued");

        // 再点一次：没有可重试的了
        assert_eq!(manager.retry_all(), 0);
    }

    /// 收尾那次更新只补 `files` / `finished_at`、状态本来就是 `done`（进度回调先写的），
    /// 这种更新也必须落盘，否则重启后记录里没有文件名，会被当成「文件还在」。
    #[test]
    fn finishing_update_persists_even_if_status_already_done() {
        let dir = std::env::temp_dir().join(format!("saferoom_dl_fin_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("downloads.json");

        let manager = DownloadManager::default();
        manager.attach_store(path.clone());
        let mut task = DownloadTask::new("141632373", "mod", "mod");
        task.status = "done".to_string();
        task.message = "已完成".to_string();
        manager.push(task.clone());

        // 进度回调那一步：状态已经是 done，只改了字节数 → 不必落盘
        manager.update(&task.key, |t| t.bytes_done = t.bytes_total);

        // 收尾：状态还是 done，但补上了文件名和完成时间
        manager.update(&task.key, |t| {
            t.files = vec!["141632373/141632373.vpk".to_string()];
            t.finished_at = Some(now_millis());
        });

        let again = DownloadManager::default();
        again.attach_store(path);
        again.restore();
        let saved = again.list().into_iter().find(|t| t.key == task.key).unwrap();
        assert_eq!(saved.files, vec!["141632373/141632373.vpk".to_string()]);
        assert!(saved.finished_at.is_some(), "完成时间也要落盘");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn history_survives_restart() {
        let dir = std::env::temp_dir().join(format!("saferoom_dl_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("downloads.json");

        let manager = DownloadManager::default();
        manager.attach_store(path.clone());
        let mut done = DownloadTask::new("2927231410", "game", "Left 4 Dead 2");
        done.status = "done".to_string();
        done.title = "Silent Hill 1 (1/4)".to_string();
        manager.push(done);
        let mut running = DownloadTask::new("2927233120", "game", "Left 4 Dead 2");
        running.status = "downloading".to_string();
        manager.push(running);
        let queued = DownloadTask::new("2927233130", "game", "Left 4 Dead 2");
        manager.push(queued);
        let mut paused = DownloadTask::new("2927233140", "game", "Left 4 Dead 2");
        paused.status = "paused".to_string();
        manager.push(paused);
        assert!(path.exists(), "入队后应该已经落盘");

        // 新实例 = 重启
        let again = DownloadManager::default();
        again.attach_store(path);
        again.restore();
        let list = again.list();
        assert_eq!(list.len(), 4);

        let finished = list.iter().find(|t| t.workshop_id == "2927231410").unwrap();
        assert_eq!(finished.status, "done");
        assert_eq!(finished.title, "Silent Hill 1 (1/4)", "标题要一起存下来");

        // 上次没下完的：续传偏移没了，重新排队从头下，启动后自动接着跑
        let broken = list.iter().find(|t| t.workshop_id == "2927233120").unwrap();
        assert_eq!(broken.status, "queued");
        assert!(broken.message.contains("未下完"));
        assert_eq!(broken.bytes_done, 0);

        // 只是排在队里、还没开始下的：重启后保持排队，等 worker 接着下
        let pending = list.iter().find(|t| t.workshop_id == "2927233130").unwrap();
        assert_eq!(pending.status, "queued");

        // 用户主动暂停的保持暂停，重启不能替他点「开始」
        let held = list.iter().find(|t| t.workshop_id == "2927233140").unwrap();
        assert_eq!(held.status, "paused");

        std::fs::remove_dir_all(dir).ok();
    }

    /// 批量入队几千条后重启：历史记录的 300 条上限只能裁「已结束」的，
    /// 排队中的一条都不能丢（以前 restore 无条件 drain 到 300，一重启就只剩最后 300 条）。
    #[test]
    fn restore_keeps_queued_beyond_history_cap() {
        let dir = std::env::temp_dir().join(format!("saferoom_dl_mass_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("downloads.json");

        let total = MAX_PERSISTED + 50;
        let manager = DownloadManager::default();
        manager.attach_store(path.clone());
        for i in 0..total {
            let task = DownloadTask::new(&format!("{}", 100000 + i), "mod", "mod");
            manager.push(task);
        }

        let again = DownloadManager::default();
        again.attach_store(path);
        again.restore();
        let list = again.list();
        assert_eq!(list.len(), total, "排队任务不能因历史上限被裁掉");
        assert!(list.iter().all(|t| t.status == "queued"));
        assert!(again.has_queued());

        std::fs::remove_dir_all(dir).ok();
    }

    /// 切出口时只动「还没连网」的任务：排队 / 暂停 / 没落定的合集壳。
    /// 正在下载的和已结束的一律不碰——前者的徽标由进度回调跟着本轮出口刷新，
    /// 后者是历史，按当时留下的痕迹说。
    #[test]
    fn egress_hint_only_touches_pending_tasks() {
        let mgr = DownloadManager::default();
        let mut queued = DownloadTask::new("111", "lib", "库");
        queued.key = "q".to_string();
        let mut running = DownloadTask::new("222", "lib", "库");
        running.key = "r".to_string();
        running.status = "downloading".to_string();
        let mut done = DownloadTask::new("333", "lib", "库");
        done.key = "d".to_string();
        done.status = "done".to_string();
        done.proxy = Some("http://old:1".to_string());
        mgr.push(queued);
        mgr.push(running);
        mgr.push(done);

        let changed = mgr.refresh_pending_egress(Some("http://new:2"), false);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].key, "q");
        assert_eq!(changed[0].proxy.as_deref(), Some("http://new:2"));

        let list = mgr.list();
        let r = list.iter().find(|t| t.key == "r").unwrap();
        assert_eq!(r.proxy, None, "正在下载的那条不该被直接改写");
        let d = list.iter().find(|t| t.key == "d").unwrap();
        assert_eq!(d.proxy.as_deref(), Some("http://old:1"), "历史按当时的口径");
    }

    /// 开跑前把出口写到任务上：要覆盖上一轮的「代理」，并把旧节点清掉；
    /// 出口没变就不推更新（免得恢复暂停任务时卡片闪一下）。
    #[test]
    fn mark_egress_overwrites_previous_outlet() {
        let mgr = DownloadManager::default();
        let mut task = DownloadTask::new("444", "lib", "库");
        task.key = "t".to_string();
        task.proxy = Some("http://old:1".to_string());
        task.cdn_ip = Some("1.1.1.1".to_string());
        task.cdn_geo = Some("美国".to_string());
        mgr.push(task);

        let fresh = mgr
            .mark_egress("t", None, false)
            .expect("出口变了应该有更新");
        assert_eq!(fresh.proxy, None);
        assert!(!fresh.cdn);
        assert_eq!(fresh.cdn_ip, None);
        assert_eq!(fresh.cdn_geo, None);
        assert!(
            mgr.mark_egress("t", None, false).is_none(),
            "出口没变不该再推"
        );
        // 切成优选：cdn 标记要跟上去，界面才不会仍然写「直连」
        let cdn = mgr
            .mark_egress("t", None, true)
            .expect("出口切成优选应该推更新");
        assert!(cdn.cdn);
        assert_eq!(cdn.cdn_ip, None, "节点等下一块真钉上了再填");
    }

    /// 校验 / 收尾上报的是默认快照（出口全空）。照着覆盖会把刚下完的文件从
    /// 「节点 x.x.x.x」打回「直连」，合集壳再被镜像成直连——校验一跑整排标签
    /// 一起变灰、卡片来回闪。出口是这轮下载的历史事实，不该随阶段回落。
    #[test]
    fn verify_and_done_keep_the_egress_of_this_round() {
        let mut task = DownloadTask::new("555", "lib", "库");
        task.cdn = true;
        task.cdn_ip = Some("23.77.217.131".to_string());
        task.cdn_geo = Some("日本".to_string());

        for phase in ["verifying", "copying", "done", "resolving"] {
            apply_egress(&mut task, phase, &ProgressSnapshot::default());
            assert!(task.cdn, "{phase} 之后不该写成直连");
            assert_eq!(
                task.cdn_ip.as_deref(),
                Some("23.77.217.131"),
                "{phase} 之后节点不该被清掉"
            );
        }

        // 下载中才认快照：中途切回直连要如实覆盖
        apply_egress(
            &mut task,
            "downloading",
            &ProgressSnapshot {
                cdn: false,
                ..Default::default()
            },
        );
        assert!(!task.cdn);
        assert_eq!(task.cdn_ip, None);
        assert_eq!(task.cdn_geo, None);
    }

    #[test]
    fn trimming_drops_old_finished_but_keeps_running() {
        let mut tasks = Vec::new();
        for i in 0..(MAX_PERSISTED + 5) {
            let mut task = DownloadTask::new(&format!("{i}"), "game", "Left 4 Dead 2");
            task.status = "done".to_string();
            tasks.push(task);
        }
        let mut running = DownloadTask::new("running", "game", "Left 4 Dead 2");
        running.status = "downloading".to_string();
        tasks.push(running);

        let kept = trimmed(&tasks);
        assert_eq!(kept.len(), MAX_PERSISTED);
        // 正在跑的那条一定还在，被丢的是最旧的几个已结束任务
        assert!(kept.iter().any(|t| t.workshop_id == "running"));
        assert!(!kept.iter().any(|t| t.workshop_id == "0"));
    }
}
