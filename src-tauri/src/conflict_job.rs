//! 包内路径冲突检测：按加载优先级找出「同一个 VPK 内路径被多个 MOD 各带一份」。
//!
//! 游戏的加载规则很简单：**按加载顺序，先加载的那个先占住路径**，后面再带同一路径
//! 的 MOD 就抢不过它（游戏只会读到先占的那一份）。所以这一轮做的事就是：
//!
//! 1. 把参与检测的 MOD 按 `priority_rank` 排好（清单检测则用清单内的顺序）；
//! 2. 逐个取出包内路径清单（带 CRC32 和字节数）；
//! 3. 从头到尾登记「谁先占了哪条路径」，后来的撞上就记一次冲突；
//! 4. 按「覆盖者 → 被覆盖者」聚合成冲突对，外加目录维度的热力统计。
//!
//! **路径相同 ≠ 有影响**：地图包 / 材质包经常把同一份原版资源再打包一遍
//! （`sound/player/survivor/*`、`models/combine_apc.*`），两边 CRC 一样，
//! 谁生效都没差别。所以比对时先看 CRC：一致就记成「重复」而不是「冲突」。
//! 不这么分，实测 4928 个包的库里会报出「四千多个 MOD 冲突」——全是真的、
//! 也全是噪声，用户根本不知道该动哪个。
//!
//! 索引缓存在库内 `.saferoom/path-index.json`（一个文件，按 vpk 的 size + mtime
//! 失效）。首算要读一遍各包目录树（几千个包约 2 分钟），之后秒开。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::AppResult;
use crate::l4d2::addons::{self, ModEntry};
use crate::libraries;
use crate::logs;
use crate::mods_meta::state_dir;
use crate::state::AppState;

/// 进度事件名。载荷是整份 `ConflictJobState`（前端直接替换，不做增量合并）。
pub const EVENT: &str = "conflict://update";

const INDEX_FILE: &str = "path-index.json";
const INDEX_VERSION: u32 = 1;

/// 冲突对最多列这么多组（按冲突条数降序）。几千组全发给前端光是序列化就要卡一下，
/// 而界面上「冲突最狠的那几十组」才是要动手处理的。
const MAX_PAIRS: usize = 200;
/// 每组冲突对最多带几条路径样例。
const MAX_SAMPLES: usize = 40;
/// 目录热力最多几行。
const MAX_DIRS: usize = 16;
/// 读索引失败/跳过的说明最多留几条。
const MAX_NOTES: usize = 12;
/// 清单里找不到的文件最多记几条。
const MAX_MISSING: usize = 20;

/// 索引里一条路径：`(路径, CRC32, 字节数)`。CRC 为 0 表示上传时没填，只能按路径判断。
type IndexFile = (String, u32, u32);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct IndexEntry {
    /// vpk 字节数（和 mtime 一起判缓存是否失效）
    size: u64,
    /// vpk 修改时间（毫秒）
    mtime: u64,
    files: Vec<IndexFile>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PathIndex {
    version: u32,
    mods: BTreeMap<String, IndexEntry>,
}

impl PathIndex {
    fn path(mods_dir: &Path) -> std::path::PathBuf {
        state_dir(mods_dir).join(INDEX_FILE)
    }

    fn load(mods_dir: &Path) -> Self {
        let path = Self::path(mods_dir);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        let parsed: Self = serde_json::from_str(&text).unwrap_or_default();
        if parsed.version != INDEX_VERSION {
            // 结构改过就整份丢弃：重算比兼容旧格式便宜
            return Self::default();
        }
        parsed
    }

    fn save(&self, mods_dir: &Path) -> AppResult<()> {
        let path = Self::path(mods_dir);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string(self)
            .map_err(|e| crate::error::AppError::other(format!("序列化路径索引失败：{e}")))?;
        std::fs::write(&path, text)?;
        Ok(())
    }
}

/// 参与检测的 MOD（按加载顺序，`rank` 从 1 开始）。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictMod {
    pub file: String,
    pub title: String,
    /// 加载位次（1 = 最先加载 = 优先级最高）
    pub rank: usize,
    /// 包内路径条数（不含 addoninfo 这类每包一份的元数据）
    pub files: usize,
    /// 自己的路径被更早加载的 MOD 占掉多少条（内容不同）
    pub lost: usize,
    /// 自己占住、挡住后来者的路径条数
    pub won: usize,
    /// 自己有多少条路径和上面重复（内容完全相同，谁生效都一样）
    pub dup: usize,
    /// 有没有拿到路径清单（读不到就是 false，不参与判定）
    pub indexed: bool,
    /// 所属合集（`groups.json` 里的 id）。不在合集里就是 None
    pub group_id: Option<String>,
    /// 合集显示名
    pub group_name: Option<String>,
    /// 在合集里的第几个（从 1 起）——合集成员顺序就是加载顺序，界面上写 `3/4`
    pub group_pos: Option<usize>,
    /// 合集成员总数
    pub group_size: Option<usize>,
}

/// 一组冲突：`winner` 先占了路径，`loser` 后来带的同一路径不生效。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictPair {
    /// 覆盖者在本轮 `mods` 里的下标
    pub winner: usize,
    /// 被覆盖者下标
    pub loser: usize,
    /// 共享（被抢）的路径条数
    pub count: usize,
    /// 路径样例（最多 `MAX_SAMPLES` 条）
    pub samples: Vec<String>,
}

/// 目录维度的冲突热度：哪一类资源最容易撞车。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictDir {
    pub dir: String,
    pub count: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictReport {
    pub library_id: String,
    pub library_name: String,
    /// `library`（当前库已启用）/ `list`（某个清单）
    pub scope: String,
    /// 清单检测时的清单名
    pub scope_name: String,
    pub mods: Vec<ConflictMod>,
    pub pairs: Vec<ConflictPair>,
    /// 按冲突条数降序
    pub dirs: Vec<ConflictDir>,
    /// 登记过的路径总数（含重复被抢的）
    pub total_paths: usize,
    /// 去重后的路径总数
    pub unique_paths: usize,
    /// 被覆盖且内容不同（真冲突）的路径条目数（一个路径被 3 个 MOD 抢算 2 次）
    pub conflict_entries: usize,
    /// 被覆盖的路径数（去重）
    pub conflict_paths: usize,
    /// 路径相同但内容一致（CRC 一样）的条目数，不影响使用
    pub duplicate_entries: usize,
    /// 至少有一次真冲突的 MOD 数
    pub conflicted_mods: usize,
    /// 有路径没拿到的 MOD 数
    pub no_index: usize,
    /// 冲突对是否被截断（超过 `MAX_PAIRS`）
    pub pairs_truncated: bool,
    /// 清单里在库中找不到的文件（最多 `MAX_MISSING` 条）
    pub missing_files: Vec<String>,
    pub notes: Vec<String>,
    pub elapsed_ms: u64,
    pub built_at: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictJobState {
    pub id: String,
    pub library_id: String,
    pub library_name: String,
    /// `library` / `list`
    pub scope: String,
    pub scope_name: String,
    /// running / done / canceled
    pub status: String,
    /// indexing（读包内路径）/ comparing（算冲突）/ done
    pub phase: String,
    pub total: usize,
    pub done: usize,
    pub percent: f32,
    pub current: String,
    pub message: String,
    /// 这一轮现算了多少个包的路径（没有缓存）
    pub indexed: usize,
    pub report: Option<ConflictReport>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub cancelling: bool,
}

/// 检测范围。
#[derive(Debug, Clone)]
pub enum Scope {
    /// 整个库里已启用的 MOD（按加载优先级）
    Library,
    /// 一个清单里的 MOD，顺序就是清单内的顺序（它会被原样写进 addonlist.txt）
    List { name: String, files: Vec<String> },
    /// 用户在列表里勾选的几个 MOD。勾选顺序没有意义——加载先后才有，
    /// 所以和「测全库」同一个口径，按 `priority_rank` 排。
    Selection { files: Vec<String> },
}

impl Scope {
    fn kind(&self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::List { .. } => "list",
            Self::Selection { .. } => "selection",
        }
    }

    fn name(&self) -> String {
        match self {
            Self::Library | Self::Selection { .. } => String::new(),
            Self::List { name, .. } => name.clone(),
        }
    }
}

/// 加载顺序：`rank` 小的先加载；没登记的排最后（扫描时会补全，这里只是兜底）。
fn sort_by_load_order(list: &mut [ModEntry]) {
    list.sort_by(|a, b| {
        a.priority_rank
            .unwrap_or(usize::MAX)
            .cmp(&b.priority_rank.unwrap_or(usize::MAX))
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
}

/// 按文件名挑出一批 MOD（大小写、`/` 与 `\` 都不计较），返回（挑中的, 库里没有的）。
fn pick_files(mods: Vec<ModEntry>, files: &[String]) -> (Vec<ModEntry>, Vec<String>) {
    let mut by_key: HashMap<String, ModEntry> = HashMap::new();
    for m in mods {
        by_key.insert(m.file_name.replace('\\', "/").to_ascii_lowercase(), m);
    }
    let mut list = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for file in files {
        let key = file.replace('\\', "/").to_ascii_lowercase();
        match by_key.remove(&key) {
            Some(m) => list.push(m),
            None => missing.push(file.clone()),
        }
    }
    (list, missing)
}

#[derive(Default)]
pub struct ConflictJob {
    state: Mutex<Option<ConflictJobState>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    running: AtomicBool,
}

impl ConflictJob {
    /// 拿状态锁。**不理会 poisoning**：锁中毒说明有别的线程在持锁时 panic 了，
    /// 这时若跟着返回 None，之后所有进度更新都会静默失效 —— 界面会永远停在
    /// 「0 / 0 正在清点」的起手画面，点停止又说「没有正在进行的检测」。
    /// 宁可拿到一份可能撕裂的状态，也要让它能继续往前走。
    fn state(&self) -> std::sync::MutexGuard<'_, Option<ConflictJobState>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn cancel_slot(&self) -> std::sync::MutexGuard<'_, Option<Arc<AtomicBool>>> {
        self.cancel.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 最近一次任务的状态（没跑过就是 None）。抽屉打开时先拉一次，
    /// 免得事件订阅晚了两帧、界面一开始是空的。
    ///
    /// 顺手把「旗标说没在跑、状态却还写着 running」的残留收尾掉：这种状态一旦
    /// 存在，界面会一直转圈，而点停止又只会得到「没有正在进行的检测」。
    pub fn snapshot(&self) -> Option<ConflictJobState> {
        self.settle(None);
        self.state().clone()
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// 当前状态属于哪一轮任务（没有状态就是 None）
    fn current_id(&self) -> Option<String> {
        self.state().as_ref().map(|st| st.id.clone())
    }

    /// 取消：只置标志。清点（扫库）那一步停不下来，会等它扫完再停；
    /// 读目录树那一步随时能停；索引只在最后统一落盘一次，半途停掉不会留半份索引。
    ///
    /// 返回 `false` 表示后端确实没在跑，同时会把残留的 running 状态收尾（见 `settle`）。
    pub fn cancel(&self, app: Option<&AppHandle>) -> bool {
        if !self.is_running() {
            self.settle(app);
            return false;
        }
        if let Some(flag) = self.cancel_slot().as_ref() {
            flag.store(true, Ordering::SeqCst);
        }
        let snap = {
            let mut guard = self.state();
            guard.as_mut().map(|st| {
                if !st.cancelling {
                    st.cancelling = true;
                    st.message = format!("正在停止…（已读 {}/{} 个包的路径）", st.done, st.total);
                }
                st.clone()
            })
        };
        // 立刻推一次，别等下一个进度点：清点阶段可能几十秒没有新进度，
        // 界面不刷新就看不出来「停止」已经生效。
        if let (Some(app), Some(snap)) = (app, snap) {
            let _ = app.emit(EVENT, &snap);
        }
        true
    }

    /// 收尾残留状态：旗标已经落下（`running = false`），状态却还是 running。
    /// 正常流程不会走到这里，出现即说明那次任务没能写完终态（读盘出错、任务
    /// 被中断、锁中毒……）。返回是否真的改了状态。
    fn settle(&self, app: Option<&AppHandle>) -> bool {
        if self.is_running() {
            return false;
        }
        let snap = {
            let mut guard = self.state();
            let Some(st) = guard.as_mut() else {
                return false;
            };
            if st.status != "running" {
                return false;
            }
            st.status = "canceled".into();
            st.phase = "done".into();
            st.cancelling = false;
            st.current.clear();
            st.finished_at = Some(libraries::now_millis());
            st.message = "检测已结束（状态已同步）".into();
            st.clone()
        };
        logs::warn("conflict", "任务已结束但状态停在 running，已收尾同步");
        if let Some(app) = app {
            let _ = app.emit(EVENT, &snap);
        }
        true
    }

    fn update<F>(&self, app: &AppHandle, f: F) -> Option<ConflictJobState>
    where
        F: FnOnce(&mut ConflictJobState),
    {
        let mut guard = self.state();
        let st = guard.as_mut()?;
        f(st);
        let snap = st.clone();
        drop(guard);
        let _ = app.emit(EVENT, &snap);
        Some(snap)
    }
}

/// 开始一轮检测。已经有一轮在跑时直接返回它（连点/多窗口看同一份进度更好）。
pub fn start(app: &AppHandle, library_id: Option<&str>, scope: Scope) -> AppResult<ConflictJobState> {
    let state = app.state::<AppState>();
    let job = &state.conflicts;

    if job.is_running() {
        if let Some(snap) = job.snapshot() {
            return Ok(snap);
        }
    }

    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id)?;

    let stamp = libraries::now_millis();
    let initial = ConflictJobState {
        id: format!("conflict-{stamp}"),
        library_id: ctx.entry.id.clone(),
        library_name: ctx.entry.name.clone(),
        scope: scope.kind().into(),
        scope_name: scope.name(),
        status: "running".into(),
        phase: "indexing".into(),
        message: "正在清点参与检测的 MOD…".into(),
        started_at: stamp,
        ..Default::default()
    };
    *job.state() = Some(initial.clone());
    let flag: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    *job.cancel_slot() = Some(Arc::clone(&flag));
    job.running.store(true, Ordering::SeqCst);
    let _ = app.emit(EVENT, &initial);

    let handle = app.clone();
    let lib_id = ctx.entry.id.clone();
    let lib_name = ctx.entry.name.clone();
    logs::info(
        "conflict",
        format!(
            "开始冲突检测：{}（{}）· {}",
            lib_name,
            lib_id,
            match &scope {
                Scope::Library => "当前库已启用".to_string(),
                Scope::List { name, files } => format!("清单《{}》{} 个 MOD", name, files.len()),
                Scope::Selection { files } => format!("列表里选中的 {} 个 MOD", files.len()),
            }
        ),
    );
    let job_id = initial.id.clone();
    tauri::async_runtime::spawn(async move {
        run(handle.clone(), lib_id, lib_name, scope, flag).await;
        // 兜底：`run` 已经返回，旗标却还立着/状态还停在 running（异常分支漏了收尾）。
        // 不兜的话界面会永远转圈，点停止又被告知「没有正在进行的检测」。
        // 先认一下状态是不是本轮任务的：这中间用户可能已经起了新一轮，别误伤。
        let leftover = &handle.state::<AppState>().inner().conflicts;
        if leftover.is_running() && leftover.current_id().as_deref() == Some(job_id.as_str()) {
            leftover.running.store(false, Ordering::SeqCst);
            leftover.settle(Some(&handle));
        }
    });

    Ok(initial)
}

async fn run(
    app: AppHandle,
    library_id: String,
    library_name: String,
    scope: Scope,
    cancel: Arc<AtomicBool>,
) {
    let started = Instant::now();

    // ① 清点：走扫描缓存拿 `enabled` / `priority_rank`，按加载顺序排好
    let listed = {
        let handle = app.clone();
        let lib = library_id.clone();
        let scope = scope.clone();
        tauri::async_runtime::spawn_blocking(
            move || -> AppResult<(Vec<ModEntry>, Vec<String>, std::path::PathBuf)> {
                let state = handle.state::<AppState>();
                let settings = state.settings()?;
                let ctx = libraries::open(&settings, Some(&lib))?;
                let (mods, _warnings) = crate::commands::scan_library(&ctx);

                match scope {
                    Scope::Library => {
                        let mut list: Vec<ModEntry> =
                            mods.into_iter().filter(|m| m.enabled && m.valid).collect();
                        sort_by_load_order(&mut list);
                        Ok((list, Vec::new(), ctx.mods_dir))
                    }
                    Scope::List { files, .. } => {
                        // 清单里的顺序**就是**加载顺序：它会被原样写进 addonlist.txt
                        let (list, missing) = pick_files(mods, &files);
                        Ok((list, missing, ctx.mods_dir))
                    }
                    Scope::Selection { files } => {
                        // 勾选顺序不是加载顺序：这几个 MOD 装进游戏后仍按 priority_rank 排
                        let (mut list, missing) = pick_files(mods, &files);
                        sort_by_load_order(&mut list);
                        Ok((list, missing, ctx.mods_dir))
                    }
                }
            },
        )
        .await
    };

    let (mods, mut missing_files, mods_dir) = match listed {
        Ok(Ok(v)) => v,
        Ok(Err(err)) => return finish_with_error(&app, err.to_string()),
        Err(err) => return finish_with_error(&app, format!("清点库时出错：{err}")),
    };

    // 标题在进入异步循环前定好，后面反复用
    let titles: Vec<String> = mods
        .iter()
        .map(|m| {
            m.custom_title
                .clone()
                .or_else(|| m.workshop_title.clone())
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .or_else(|| Some(m.title.trim().to_string()))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| m.file_name.clone())
        })
        .collect();

    let total = mods.len();
    if total == 0 {
        let message = if missing_files.is_empty() {
            "没有可检测的 MOD".to_string()
        } else if matches!(scope, Scope::Selection { .. }) {
            format!("选中的 {} 个 MOD 在这个库里一个都没找到", missing_files.len())
        } else {
            format!("清单里的 {} 个 MOD 这个库一个都没有", missing_files.len())
        };
        let job = job(&app);
        job.update(&app, |st| {
            st.status = "done".into();
            st.phase = "done".into();
            st.total = 0;
            st.percent = 100.0;
            st.message = message;
            st.finished_at = Some(libraries::now_millis());
            st.report = Some(ConflictReport {
                library_id: library_id.clone(),
                library_name: library_name.clone(),
                scope: scope.kind().into(),
                scope_name: scope.name(),
                missing_files,
                ..Default::default()
            });
        });
        job.running.store(false, Ordering::SeqCst);
        return;
    }

    job(&app).update(&app, |st| {
        st.total = total;
        st.message = format!("共 {total} 个 MOD，正在读取包内路径清单…");
    });

    // 读索引（几十 MB 的 JSON，放阻塞线程里解析）
    let dir_for_load = mods_dir.clone();
    let mut index = match tauri::async_runtime::spawn_blocking(move || {
        PathIndex::load(&dir_for_load)
    })
    .await
    {
        Ok(v) => v,
        Err(_) => PathIndex::default(),
    };

    // ② 逐个取路径清单（带 CRC）：索引保鲜就用索引，否则现读 vpk 目录树
    let mut paths: Vec<Vec<IndexFile>> = Vec::with_capacity(total);
    let mut indexed = 0usize;
    let mut notes: Vec<String> = Vec::new();
    // 勾选里夹着禁用项时要说明白：本报告仍按加载顺序比对（能看出重不重），
    // 但游戏里禁用的那些根本不会加载，实际生效的只有其余几个。
    if matches!(scope, Scope::Selection { .. }) {
        let off = mods.iter().filter(|m| !m.enabled).count();
        if off > 0 {
            notes.push(format!(
                "选中的 MOD 里有 {off} 个当前是禁用的：游戏不会加载它们，实际生效的只有其余 {} 个",
                mods.len() - off
            ));
        }
    }
    let mut last_emit = Instant::now();
    let mut stopped = false;
    let mut seen: HashSet<String> = HashSet::with_capacity(total);

    for (position, entry) in mods.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            stopped = true;
            break;
        }

        let title = titles[position].clone();
        if position % 8 == 0 || last_emit.elapsed().as_millis() > 90 {
            last_emit = Instant::now();
            job(&app).update(&app, |st| {
                st.current = title.clone();
                st.done = position;
                st.percent = position as f32 * 100.0 / total as f32 * 0.9;
                st.message = format!("正在读取包内路径 {}/{}：{}", position + 1, total, title);
            });
        }

        let key = entry.file_name.replace('\\', "/").to_ascii_lowercase();
        seen.insert(key.clone());

        let cached = index
            .mods
            .get(&key)
            .filter(|e| e.size == entry.size_bytes && e.mtime == entry.modified_at)
            .map(|e| e.files.clone());

        if let Some(files) = cached {
            if files.is_empty() && notes.len() < MAX_NOTES {
                notes.push(format!("{}：包内没有文件", titles[position]));
            }
            paths.push(files);
            continue;
        }

        let dir = mods_dir.clone();
        let file = entry.file_name.clone();
        let result = tauri::async_runtime::spawn_blocking(
            move || -> Result<Vec<IndexFile>, String> {
                let path = addons::resolve_inside(&dir, &file).map_err(|e| e.to_string())?;
                read_vpk_index(&path)
            },
        )
        .await;

        match result {
            Ok(Ok(files)) => {
                if files.is_empty() && notes.len() < MAX_NOTES {
                    notes.push(format!("{}：包内没有文件", titles[position]));
                }
                indexed += 1;
                index.mods.insert(
                    key,
                    IndexEntry {
                        size: entry.size_bytes,
                        mtime: entry.modified_at,
                        files: files.clone(),
                    },
                );
                paths.push(files);
            }
            Ok(Err(err)) => {
                if notes.len() < MAX_NOTES {
                    notes.push(format!("{}：{}", titles[position], err));
                }
                paths.push(Vec::new());
            }
            Err(err) => {
                if notes.len() < MAX_NOTES {
                    notes.push(format!("{}：读取任务失败（{err}）", titles[position]));
                }
                paths.push(Vec::new());
            }
        }
    }

    if stopped {
        // 没读全就不出结论：缺几个包，冲突必然少报，这种报告只会误导人
        let job = job(&app);
        job.update(&app, |st| {
            st.status = "canceled".into();
            st.phase = "done".into();
            st.done = st.done.min(st.total);
            st.current.clear();
            st.cancelling = false;
            st.finished_at = Some(libraries::now_millis());
            st.message = format!(
                "已取消 · 读了 {}/{} 个包的路径，没有出结论",
                paths.len(),
                total
            );
        });
        job.running.store(false, Ordering::SeqCst);
        *job.cancel_slot() = None;
        return;
    }

    missing_files.truncate(MAX_MISSING);

    // 索引顺手瘦身：删掉已经不存在的 vpk 条目，再落盘一次（几百毫秒，放阻塞线程）
    if indexed > 0 || index.mods.len() > seen.len() {
        index.mods.retain(|k, _| seen.contains(k));
        index.version = INDEX_VERSION;
        let dir = mods_dir.clone();
        let snapshot = index.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if let Err(err) = snapshot.save(&dir) {
                logs::warn("conflict", format!("写路径索引失败：{err}"));
            }
        })
        .await;
    }

    job(&app).update(&app, |st| {
        st.phase = "comparing".into();
        st.done = total;
        st.percent = 92.0;
        st.indexed = indexed;
        st.current.clear();
        st.message = "路径读完，正在比对冲突…".into();
    });

    // ③ 比对：从前往后登记路径归属，撞上就记一组（内容一致只算重复）
    let metas: Vec<(String, String)> = mods
        .iter()
        .zip(titles.iter())
        .map(|(m, t)| (m.file_name.clone(), t.clone()))
        .collect();

    let report = build_report(
        &metas,
        &paths,
        &library_id,
        &library_name,
        &scope,
        missing_files,
        notes,
        started,
        &cancel,
        &mods_dir,
    );

    let job = job(&app);
    let Some(report) = report else {
        job.update(&app, |st| {
            st.status = "canceled".into();
            st.phase = "done".into();
            st.cancelling = false;
            st.finished_at = Some(libraries::now_millis());
            st.message = "已取消 · 比对中途停止，没有出结论".into();
        });
        job.running.store(false, Ordering::SeqCst);
        *job.cancel_slot() = None;
        return;
    };

    logs::info(
        "conflict",
        format!(
            "冲突检测完成：{} 个 MOD，{} 条路径，{} 条冲突（{} 个 MOD 受影响），{} 条重复，用时 {}ms",
            report.mods.len(),
            report.total_paths,
            report.conflict_entries,
            report.conflicted_mods,
            report.duplicate_entries,
            report.elapsed_ms
        ),
    );

    let summary = if report.conflict_entries == 0 {
        format!(
            "{} 个 MOD、{} 条路径，没有发现冲突{}",
            report.mods.len(),
            report.total_paths,
            if report.duplicate_entries > 0 {
                format!("（{} 条路径内容相同，无影响）", report.duplicate_entries)
            } else {
                String::new()
            }
        )
    } else {
        format!(
            "{} 个 MOD 里有 {} 个撞车，{} 条路径被覆盖",
            report.mods.len(),
            report.conflicted_mods,
            report.conflict_paths
        )
    };

    job.update(&app, |st| {
        st.status = "done".into();
        st.phase = "done".into();
        st.done = total;
        st.percent = 100.0;
        st.indexed = indexed;
        st.message = summary;
        st.finished_at = Some(libraries::now_millis());
        st.report = Some(report);
    });
    job.running.store(false, Ordering::SeqCst);
    *job.cancel_slot() = None;
}

/// 读一个包的目录树，返回 `(路径, CRC32, 字节数)`（按路径排序、去重）。
///
/// 只读目录树、不解压内容，几百 MB 的包也就几十毫秒。
fn read_vpk_index(vpk_path: &Path) -> Result<Vec<IndexFile>, String> {
    let vpk =
        crate::l4d2::vpk::VpkArchive::open(vpk_path).map_err(|e| format!("读目录树失败：{e}"))?;
    let mut files: Vec<IndexFile> = vpk
        .entries
        .iter()
        .map(|e| (e.path.clone(), e.crc, e.length))
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0);
    Ok(files)
}

/// 这些文件每个包都各带一份，但游戏**按包各自读取**，不会互相覆盖。
///
/// 最典型的是 `addoninfo.txt`（几乎每个工坊包都有一份，游戏读它来生成 items 条目）
/// 和 `addonimage.*`（包缩略图）。不排掉它们的话，只要两个包都存在就算冲突。
fn is_per_package(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower == "addoninfo.txt" || lower.ends_with("/addoninfo.txt") {
        return true;
    }
    let base = lower.rsplit('/').next().unwrap_or("");
    base.starts_with("addonimage")
}

/// 目录归属：`materials/models/infected/x.vtf` → `materials/models/infected`。
///
/// 粒度取到「能区分」为止：`materials` 下面全是 `models/` 和各种杂项，只取两段
/// 会把「换模型」和「换 UI 材质」混成一格；取太深又会让矩阵碎成上百列。
fn dir_of(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let depth = match parts.first().copied() {
        Some("materials") | Some("models") | Some("sound") | Some("scripts") => 3,
        _ => 2,
    };
    parts
        .iter()
        .take(depth.min(parts.len()))
        .copied()
        .collect::<Vec<_>>()
        .join("/")
}

#[allow(clippy::too_many_arguments)]
fn build_report(
    metas: &[(String, String)],
    paths: &[Vec<IndexFile>],
    library_id: &str,
    library_name: &str,
    scope: &Scope,
    missing_files: Vec<String>,
    notes: Vec<String>,
    started: Instant,
    cancel: &Arc<AtomicBool>,
    mods_dir: &std::path::Path,
) -> Option<ConflictReport> {
    // 合集归属：关系图里要把「同属一个合集」的行连起来看，所以随报告一起带出去。
    // 合集是虚拟的（只存在 `.saferoom/groups.json`），成员顺序就是加载顺序，
    // 这里顺手算出「第几个 / 共几个」，界面直接写 `3/4`。
    let groups = crate::groups::GroupStore::load(mods_dir).snapshot();
    let group_of = |file: &str| -> (Option<String>, Option<String>, Option<usize>, Option<usize>) {
        let Some(id) = groups.group_of(file) else {
            return (None, None, None, None);
        };
        let Some(g) = groups.groups.iter().find(|g| g.id == id) else {
            return (None, None, None, None);
        };
        let k = file.replace('\\', "/").to_ascii_lowercase();
        let pos = g
            .members
            .iter()
            .position(|m| m.replace('\\', "/").to_ascii_lowercase() == k)
            .map(|i| i + 1);
        (
            Some(g.id.clone()),
            Some(g.name.clone()),
            pos,
            Some(g.members.len()),
        )
    };

    let mut mods: Vec<ConflictMod> = metas
        .iter()
        .enumerate()
        .map(|(i, (file, title))| {
            let (group_id, group_name, group_pos, group_size) = group_of(file);
            ConflictMod {
                file: file.clone(),
                title: title.clone(),
                rank: i + 1,
                files: paths
                    .get(i)
                    .map(|list| list.iter().filter(|(p, _, _)| !is_per_package(p)).count())
                    .unwrap_or(0),
                lost: 0,
                won: 0,
                dup: 0,
                indexed: paths.get(i).map(|p| !p.is_empty()).unwrap_or(false),
                group_id,
                group_name,
                group_pos,
                group_size,
            }
        })
        .collect();

    // 路径（小写）→ 第一个占用者的 (MOD 下标, CRC, 字节数)。
    // Windows 路径不区分大小写，两个 MOD 一个写 `Materials/` 一个写 `materials/` 就是同一条。
    let mut owner: HashMap<String, (usize, u32, u32)> = HashMap::new();
    let mut pair_counts: HashMap<(usize, usize), usize> = HashMap::new();
    let mut dir_counts: HashMap<String, usize> = HashMap::new();
    let mut conflict_keys: HashSet<String> = HashSet::new();
    let mut total_paths = 0usize;
    let mut conflict_entries = 0usize;
    let mut duplicate_entries = 0usize;
    let mut tick = 0usize;

    for (idx, list) in paths.iter().enumerate() {
        for (path, crc, len) in list {
            if is_per_package(path) {
                continue;
            }
            tick += 1;
            if tick % 8192 == 0 && cancel.load(Ordering::SeqCst) {
                return None;
            }
            total_paths += 1;
            let key = path.to_ascii_lowercase();
            match owner.get(&key).copied() {
                Some(first) if first.0 != idx => {
                    let (first_idx, first_crc, first_len) = first;
                    // CRC 一致且长度一致 = 同一份内容，游戏读哪份都一样，不算冲突
                    if first_crc != 0 && first_crc == *crc && first_len == *len {
                        duplicate_entries += 1;
                        mods[idx].dup += 1;
                        continue;
                    }
                    conflict_entries += 1;
                    mods[first_idx].won += 1;
                    mods[idx].lost += 1;
                    pair_counts
                        .entry((first_idx, idx))
                        .and_modify(|c| *c += 1)
                        .or_insert(1);
                    conflict_keys.insert(key);
                    *dir_counts.entry(dir_of(path)).or_insert(0) += 1;
                }
                Some(_) => {}
                None => {
                    owner.insert(key, (idx, *crc, *len));
                }
            }
        }
    }

    let conflict_paths = conflict_keys.len();

    let mut pairs: Vec<ConflictPair> = pair_counts
        .into_iter()
        .map(|((winner, loser), count)| {
            let samples: Vec<String> = paths[loser]
                .iter()
                .filter(|(p, crc, len)| {
                    if is_per_package(p) {
                        return false;
                    }
                    let key = p.to_ascii_lowercase();
                    match owner.get(&key) {
                        // 必须和冲突判定同一口径：内容相同的那批不算
                        Some(&(first, first_crc, first_len)) => {
                            first == winner
                                && !(first_crc != 0 && first_crc == *crc && first_len == *len)
                        }
                        None => false,
                    }
                })
                .take(MAX_SAMPLES)
                .map(|(p, _, _)| p.clone())
                .collect();
            ConflictPair {
                winner,
                loser,
                count,
                samples,
            }
        })
        .collect();

    pairs.sort_by(|a, b| b.count.cmp(&a.count).then(a.winner.cmp(&b.winner)));
    let pairs_truncated = pairs.len() > MAX_PAIRS;
    pairs.truncate(MAX_PAIRS);

    let mut dirs: Vec<ConflictDir> = dir_counts
        .into_iter()
        .map(|(dir, count)| ConflictDir { dir, count })
        .collect();
    dirs.sort_by(|a, b| b.count.cmp(&a.count).then(a.dir.cmp(&b.dir)));
    dirs.truncate(MAX_DIRS);

    let conflicted_mods = mods.iter().filter(|m| m.lost > 0).count();
    let no_index = mods.iter().filter(|m| !m.indexed).count();

    Some(ConflictReport {
        library_id: library_id.to_string(),
        library_name: library_name.to_string(),
        scope: scope.kind().into(),
        scope_name: scope.name(),
        mods,
        pairs,
        dirs,
        total_paths,
        unique_paths: owner.len(),
        conflict_entries,
        conflict_paths,
        duplicate_entries,
        conflicted_mods,
        no_index,
        pairs_truncated,
        missing_files,
        notes,
        elapsed_ms: started.elapsed().as_millis() as u64,
        built_at: libraries::now_millis(),
    })
}

fn finish_with_error(app: &AppHandle, message: String) {
    let job = job(app);
    job.update(app, |st| {
        st.status = "done".into();
        st.phase = "done".into();
        st.message = message;
        st.finished_at = Some(libraries::now_millis());
    });
    job.running.store(false, Ordering::SeqCst);
    *job.cancel_slot() = None;
}

fn job<'a>(app: &'a AppHandle) -> &'a ConflictJob {
    &app.state::<AppState>().inner().conflicts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stuck_job() -> ConflictJob {
        let job = ConflictJob::default();
        *job.state() = Some(ConflictJobState {
            id: "conflict-1".into(),
            status: "running".into(),
            phase: "indexing".into(),
            message: "正在清点参与检测的 MOD…".into(),
            ..Default::default()
        });
        // 旗标没立起来：模拟「任务已经没了、状态却还写着 running」的残留
        job
    }

    #[test]
    fn snapshot_settles_leftover_running_state() {
        let job = stuck_job();
        let snap = job.snapshot().expect("有状态");
        assert_eq!(snap.status, "canceled");
        assert_eq!(snap.phase, "done");
        assert!(!snap.cancelling);
        assert!(snap.message.contains("已结束"));
    }

    #[test]
    fn cancel_reports_false_and_settles_when_idle() {
        let job = stuck_job();
        assert!(!job.cancel(None));
        assert_eq!(job.snapshot().expect("有状态").status, "canceled");
    }

    #[test]
    fn cancel_marks_cancelling_while_running() {
        let job = ConflictJob::default();
        *job.state() = Some(ConflictJobState {
            id: "conflict-2".into(),
            status: "running".into(),
            total: 10,
            done: 3,
            ..Default::default()
        });
        job.running.store(true, Ordering::SeqCst);
        *job.cancel_slot() = Some(Arc::new(AtomicBool::new(false)));

        assert!(job.cancel(None));
        let snap = job.snapshot().expect("有状态");
        assert_eq!(snap.status, "running");
        assert!(snap.cancelling);
        assert!(snap.message.contains("3/10"));
        assert!(job
            .cancel_slot()
            .as_ref()
            .map(|f| f.load(Ordering::SeqCst))
            .unwrap_or(false));
    }
}
