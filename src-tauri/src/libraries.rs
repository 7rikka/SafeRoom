//! MOD 库（Library）管理。
//!
//! 一个「库」就是一个装着 .vpk 的目录。两种来源：
//! - 游戏库：`<game>/left4dead2/addons`，启用状态就是游戏的 `addonlist.txt`
//! - 自建库：用户指定的任意目录。**启用状态看游戏 addons 里有没有这份文件**
//!   （见 `InstalledAddons`）：列表里写「启用」，addons 里就得有它、`addonlist.txt`
//!   里就得有那条 `"1"`；禁用则两样都不存在。没配游戏目录时退回库内
//!   `.saferoom/state.json` 的记录，只当一份念想。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::l4d2::addonlist::{AddonList, EnabledSource};
use crate::l4d2::locator;
use crate::mods_meta::{state_dir, OrderStore};
use crate::settings::{InstallMode, LibraryEntry, LibraryKind, Settings};

const STATE_FILE: &str = "state.json";

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 自建库的启用状态（库内清单）。
#[derive(Debug, Clone)]
pub struct FolderState {
    path: PathBuf,
    map: BTreeMap<String, bool>,
    /// 目录不可写时就只在内存里生效，不阻塞使用
    writable: bool,
}

impl FolderState {
    pub fn load(mods_dir: &Path) -> Self {
        let path = state_dir(mods_dir).join(STATE_FILE);
        let mut map = BTreeMap::new();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(obj) = value.get("enabled").and_then(|v| v.as_object()) {
                    for (k, v) in obj {
                        if let Some(b) = v.as_bool() {
                            map.insert(normalize(k), b);
                        }
                    }
                }
            }
        }
        Self {
            path,
            map,
            writable: true,
        }
    }

    pub fn set(&mut self, name: &str, enabled: bool) -> bool {
        let key = normalize(name);
        if self.map.get(&key) == Some(&enabled) {
            return false;
        }
        self.map.insert(key, enabled);
        true
    }

    /// 删掉某个条目的启停记忆，返回是否命中。
    pub fn remove(&mut self, name: &str) -> bool {
        self.map.remove(&normalize(name)).is_some()
    }

    pub fn save(&self) -> AppResult<()> {
        if !self.writable {
            return Ok(());
        }
        if let Some(parent) = self.path.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                return Ok(());
            }
        }
        let payload = serde_json::json!({ "enabled": self.map });
        let text = serde_json::to_string_pretty(&payload)
            .map_err(|e| AppError::other(format!("状态序列化失败: {e}")))?;
        // 写不进去只是丢失「启停」记忆，不影响 addon 本身
        let _ = std::fs::write(&self.path, text);
        Ok(())
    }
}

impl EnabledSource for FolderState {
    fn is_enabled(&self, rel_name: &str, default: bool) -> bool {
        self.map.get(&normalize(rel_name)).copied().unwrap_or(default)
    }
}

fn normalize(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

/// 相对名里最后一段（addons 里是平铺的，比对只能按文件名）。
fn base_name(rel: &str) -> String {
    rel.rsplit(['/', '\\']).next().unwrap_or(rel).to_string()
}

/// 自建库的「装进游戏了吗」——直接看游戏 `addons` 里有没有这份文件。
///
/// 启用状态不再以库内 `.saferoom/state.json` 为准：那份记录会和磁盘脱节
/// （在资源管理器里删掉 addons 里的文件、游戏自己重写 addonlist、复制到一半失败），
/// 界面还照样写着「已启用」。自建库的原件都在库目录里，addons 里那一份才是
/// 「游戏会加载它」的唯一证据，所以每次开库时按 addons 的实际内容算一遍。
///
/// 判定要求**名字和字节数都对得上**：同名但体积不同是旧版本或别人的文件，
/// 按「没装」算 —— 与推送前体检（`sweep_game_addons`）、落点计算
/// （`prepare_install` 的 `same_file` / `same_size`）用的是同一把尺子。
pub struct InstalledAddons {
    mods_dir: PathBuf,
    /// addons 顶层：小写文件名 → 字节数
    files: BTreeMap<String, u64>,
    /// `addonlist.txt` 里明确写着 "0" 的：文件在、但游戏不加载它
    off: std::collections::HashSet<String>,
}

impl InstalledAddons {
    /// addons 里有没有这份文件（名字和字节数都对得上）。
    ///
    /// 只看文件本身，不管 `addonlist.txt` 里写的是 0 还是 1 —— 重写 addonlist 时
    /// 要的正是这个口径（旧文件里残留的 "0" 马上就要被覆盖掉）。
    pub fn has_file(&self, rel_name: &str) -> bool {
        let name = base_name(rel_name).to_ascii_lowercase();
        let Some(size) = self.files.get(&name) else {
            return false;
        };
        match std::fs::metadata(self.mods_dir.join(rel_name)) {
            Ok(meta) => meta.len() == *size,
            // 库里的原件读不到（刚被删、权限不足）：addons 里那份还在就算装着
            Err(_) => true,
        }
    }
}

impl EnabledSource for InstalledAddons {
    fn is_enabled(&self, rel_name: &str, _default: bool) -> bool {
        let name = base_name(rel_name).to_ascii_lowercase();
        !self.off.contains(&name) && self.has_file(rel_name)
    }
}

/// 算一遍「游戏 addons 里现在装着什么」。
///
/// 没配游戏目录时返回 `None`：这种情况下没有「装进游戏」可言，调用方回落到库内
/// 那份启停记录（`.saferoom/state.json`），至少还能浏览、还能先攒着。
pub fn installed_addons(settings: &Settings, mods_dir: &Path) -> Option<InstalledAddons> {
    let game_dir = settings.game_dir.as_deref()?;
    let loc = locator::validate(Path::new(game_dir))?;
    let addons_dir = PathBuf::from(&loc.addons_dir);

    let mut files = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir(&addons_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path
                .extension()
                .and_then(|s| s.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("vpk"))
                .unwrap_or(false)
            {
                continue;
            }
            // 符号链接要读到目标的大小（`metadata` 会跟随），和库内原件比得了
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            files.insert(name.to_ascii_lowercase(), meta.len());
        }
    }

    let off = addons_dir
        .parent()
        .and_then(|dir| AddonList::load(dir).ok())
        .map(|list| list.disabled_names())
        .unwrap_or_default();

    Some(InstalledAddons {
        mods_dir: mods_dir.to_path_buf(),
        files,
        off,
    })
}

/// 统一「启用状态来源」，扫描与切换都不用关心是哪种库。
pub enum EnabledSet {
    Game(AddonList),
    Folder(FolderState),
}

impl EnabledSet {
    pub fn set(&mut self, name: &str, enabled: bool) -> bool {
        match self {
            Self::Game(list) => list.set(name, enabled),
            Self::Folder(state) => state.set(name, enabled),
        }
    }

    /// 让某个 MOD 从「启停状态表」里消失（删除 MOD 时调用）。
    pub fn remove(&mut self, name: &str) -> bool {
        match self {
            Self::Game(list) => list.remove(name),
            Self::Folder(state) => state.remove(name),
        }
    }

    pub fn save(&self) -> AppResult<()> {
        match self {
            Self::Game(list) => list.save(),
            Self::Folder(state) => state.save(),
        }
    }

    /// 重排加载优先级。游戏库要落到 `addonlist.txt` 的条目顺序上；
    /// 自建库的顺序只存在 `order.json` 里，这里不用动。
    pub fn reorder(&mut self, order: &[String]) -> AppResult<()> {
        match self {
            Self::Game(list) => {
                list.reorder(order);
                list.save()
            }
            Self::Folder(_) => Ok(()),
        }
    }

    /// 把一份清单整份应用下去：`order` 里的启用且排在前面，`all` 里其余的都关掉。
    ///
    /// 游戏库落 `addonlist.txt`（游戏按这个顺序加载），自建库落 `.saferoom/state.json`。
    pub fn apply_preset(&mut self, order: &[String], all: &[String]) -> AppResult<PresetOutcome> {
        let wanted: std::collections::HashSet<String> = order
            .iter()
            .map(|name| name.replace('\\', "/").to_ascii_lowercase())
            .collect();

        // 先把文件已经不在 addons 里的死条目清掉：它们永远不会生效，留着只会让
        // 「启用 N 个」和文件里那串数字对不上（回读校验更会因为「总条数够多」误判成功）。
        let pruned = match self {
            Self::Game(list) => list.prune_missing(all).len(),
            Self::Folder(_) => 0,
        };

        let mut enabled = 0usize;
        for name in order {
            self.set(name, true);
            enabled += 1;
        }
        let mut disabled = 0usize;
        for name in all {
            if wanted.contains(&name.replace('\\', "/").to_ascii_lowercase()) {
                continue;
            }
            if self.set(name, false) {
                disabled += 1;
            }
        }

        match self {
            Self::Game(list) => list.reorder(order),
            Self::Folder(_) => {}
        }
        self.save()?;
        Ok(PresetOutcome {
            enabled,
            disabled,
            pruned,
        })
    }

    /// 整库顺序写进游戏库的 addonlist.txt（缺的条目补上）。自建库没有这个文件。
    /// 返回写进文件的条目数。
    pub fn sync_order(&mut self, order: &[String]) -> AppResult<usize> {
        match self {
            Self::Game(list) => {
                let count = list.sync_order(order);
                list.save()?;
                Ok(count)
            }
            Self::Folder(_) => Ok(order.len()),
        }
    }

    /// 游戏库才有 addonlist.txt：把文件设成只读 / 解除只读。
    pub fn lock_addonlist(&self, on: bool) -> AppResult<()> {        match self {
            Self::Game(list) => list.lock(on),
            Self::Folder(_) => Ok(()),
        }
    }

    /// 当前 addonlist.txt 是否只读（自建库恒为 false）。
    pub fn addonlist_locked(&self) -> bool {
        match self {
            Self::Game(list) => list.is_locked(),
            Self::Folder(_) => false,
        }
    }

    /// 回读 addonlist.txt，拿到「现在文件里到底有几条、几条启用」。
    ///
    /// 自建库没有这个文件，返回 `None`——界面上据此区分「写进 addonlist」
    /// 和「只写了库内状态」两种情况，而不是把 0 条当成写入失败。
    pub fn verify_addonlist(&self) -> AppResult<Option<AddonListReceipt>> {
        match self {
            Self::Game(list) => {
                let (entries, enabled) = list.verify()?;
                Ok(Some(AddonListReceipt { entries, enabled }))
            }
            Self::Folder(_) => Ok(None),
        }
    }
}

/// 把游戏那份 `addonlist.txt` 写成「正好等于这批启用的文件」，顺序也按这批来。
///
/// 三条规则：
/// 1. **只留启用的**：禁用的文件已经从 addons 里撤走了，它们的条目是死条目，
///    顺手清掉（`prune_missing`）。文件都不在了，留着条目只会让「装了几个」对不上。
/// 2. **显式写 `"1"`**：以前只有 `enable_in_game()` 的单条 append，条目第一次出现
///    时就钉在文件末尾，之后再怎么调顺序都不会动它（值没变就不写盘）。现在按这批
///    的顺序整份排，并且把值强行写成 `1` —— 文件里残留的 `"0"`（用户在游戏内菜单
///    里关过、或旧版本写下的）也一并纠正，否则「列表里已启用、游戏里关着」。
/// 3. **别人家的条目原样留着**：addons 里不属于本库的文件（手动丢进去的、Steam
///    自己下的）不在这一批里，它们的条目和值一个字节都不动。
///
/// 返回（文件里的条目总数, 清掉的失效条目数）。
pub fn sync_game_addonlist(game_dir: &Path, order: &[String]) -> AppResult<(usize, usize)> {
    let addons_dir = game_dir.join("left4dead2").join("addons");
    let l4d2_dir = addons_dir
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| AppError::other("游戏目录结构异常，找不到 left4dead2"))?;
    let mut list = AddonList::load(&l4d2_dir)?;

    // 以磁盘上真实存在的 vpk 为准（含 workshop/ 子目录），不认别的来源
    let existing: Vec<String> = crate::l4d2::addons::list_vpks(&addons_dir)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let pruned = list.prune_missing(&existing).len();
    for name in order {
        list.set(name, true);
    }
    list.sync_order(order);
    list.save()?;
    Ok((list.entries().len(), pruned))
}

/// 游戏 `addonlist.txt` 的当前只读状态（不管当前打开的是哪个库）。
///
/// 设置里的「锁定 addonlist」是给游戏看的：游戏退出时会整份重写这个文件，
/// 不锁的话辛苦调的顺序下次进游戏就散了。自建库也要能查，所以单独留一条。
pub fn game_addonlist_locked(game_dir: &Path) -> bool {
    let path = game_dir
        .join("left4dead2")
        .join(crate::l4d2::addonlist::ADDONLIST_FILE);
    std::fs::metadata(&path)
        .map(|meta| meta.permissions().readonly())
        .unwrap_or(false)
}

/// 直接给游戏那份 `addonlist.txt` 上 / 解只读。
///
/// 以前只有游戏库能锁（`EnabledSet::lock_addonlist` 对自建库直接返回 Ok），
/// 于是「设置里开着锁、文件却是可写的」——自建库用户永远等不到那层保护。
pub fn set_game_addonlist_lock(game_dir: &Path, on: bool) -> AppResult<()> {
    let l4d2_dir = game_dir.join("left4dead2");
    if !l4d2_dir
        .join(crate::l4d2::addonlist::ADDONLIST_FILE)
        .exists()
    {
        // 还没生成：等游戏启动过一次再说，别为此把设置页的开关报成错误
        return Ok(());
    }
    AddonList::load(&l4d2_dir)?.lock(on)
}

/// `addonlist.txt` 的回读结果。
#[derive(Debug, Clone, Copy)]
pub struct AddonListReceipt {
    /// 文件里的条目总数
    pub entries: usize,
    /// 其中启用（标记为 "1"）的条数
    pub enabled: usize,
}

/// 应用一份清单之后的结果。
#[derive(Debug, Clone, Copy, Default)]
pub struct PresetOutcome {
    /// 清单里真正启用上的条数
    pub enabled: usize,
    /// 为了让清单成为「独立的一份」而关掉的库内其它 MOD 数
    pub disabled: usize,
    /// 顺手清掉的失效条目数（文件已经不在 addons 里）
    pub pruned: usize,
}

impl EnabledSource for EnabledSet {
    fn is_enabled(&self, rel_name: &str, default: bool) -> bool {
        match self {
            Self::Game(list) => list.is_enabled(rel_name, default),
            Self::Folder(state) => state.is_enabled(rel_name, default),
        }
    }
}

/// 解析后的库：目录 + 启用状态。
pub struct LibraryContext {
    pub entry: LibraryEntry,
    pub mods_dir: PathBuf,
    pub enabled: EnabledSet,
    /// 自建库「游戏 addons 里现在装着什么」的快照（游戏库 / 没配游戏目录时为 None）。
    installed: Option<InstalledAddons>,
}

impl LibraryContext {
    pub fn is_game(&self) -> bool {
        self.entry.kind == LibraryKind::Game
    }

    /// 扫描时用哪份「启用状态」。
    ///
    /// 自建库以 addons 里的实际文件为准（`InstalledAddons`）；没配游戏目录时退回
    /// 库内记录。游戏库本身就是 addons，直接读 `addonlist.txt`。
    pub fn source(&self) -> &dyn EnabledSource {
        match &self.installed {
            Some(installed) => installed,
            None => &self.enabled,
        }
    }

    /// 游戏库才有 `addonlist.txt`（自建库返回 None）。
    pub fn addonlist_path(&self) -> Option<PathBuf> {
        match &self.enabled {
            EnabledSet::Game(list) => Some(list.path().to_path_buf()),
            EnabledSet::Folder(_) => None,
        }
    }

    /// 这个库的加载顺序（`<库>/.saferoom/order.json`）。
    ///
    /// 库级**只存加载顺序**：每个 MOD 的标题、工坊信息、拆包统计都在它自己的
    /// `meta.json` 里，跟着文件夹走。顺序不是某个 MOD 的属性，只能记在库旁边。
    ///
    /// **游戏库拿到的是空壳**：`addons` 的加载顺序由 `addonlist.txt` 说了算
    /// （游戏只认那个文件），库级再存一份只会两边打架。
    pub fn order_store(&self) -> OrderStore {
        if self.is_game() {
            OrderStore::disabled()
        } else {
            OrderStore::load(&self.mods_dir)
        }
    }
}

/// 已下线功能遗留在库内 `.saferoom/` 的状态文件，见到就删。
///
/// 「文件夹分类」整块移除了，`folders.json` 现在没有任何代码读它；留着只会在状态目录里
/// 冒充有效配置（用户以为是当前分组，其实早就不生效）。这里只在打开库时清一次，
/// 删掉之后就不再出现，删失败也只记一条 warn，不影响开库。
fn purge_stale_state(state: &Path) {
    const STALE: [&str; 1] = ["folders.json"];
    for name in STALE {
        let path = state.join(name);
        if !path.exists() {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => crate::logs::info("library", format!("已清理废弃状态文件：{name}")),
            Err(e) => crate::logs::warn("library", format!("清理废弃状态文件 {name} 失败：{e}")),
        }
    }
}

/// 打开指定库（`id` 为空时用当前库）。
pub fn open(settings: &Settings, id: Option<&str>) -> AppResult<LibraryContext> {
    let entry = match id {
        Some(id) => settings
            .library(id)
            .cloned()
            .ok_or_else(|| AppError::InvalidPath(format!("库不存在: {id}")))?,
        None => settings
            .active_library()
            .cloned()
            .ok_or_else(|| AppError::other("还没有任何 MOD 库，请先在首页创建一个"))?,
    };

    let mods_dir = PathBuf::from(&entry.path);
    if !mods_dir.is_dir() {
        std::fs::create_dir_all(&mods_dir).map_err(|e| {
            AppError::InvalidPath(format!("库目录不可用: {} ({e})", entry.path))
        })?;
    }

    let enabled = match entry.kind {
        LibraryKind::Game => {
            // addonlist.txt 在 addons 的父目录（left4dead2）里
            let l4d2_dir = mods_dir
                .parent()
                .map(|p| p.to_path_buf())
                .ok_or_else(|| AppError::other("游戏库目录结构异常"))?;
            EnabledSet::Game(AddonList::load(&l4d2_dir)?)
        }
        LibraryKind::Folder => EnabledSet::Folder(FolderState::load(&mods_dir)),
    };

    // 自建库的启用状态看 addons 里的实际文件（见 `InstalledAddons`）；
    // 游戏库本身就是 addons，不需要这份快照
    let installed = match entry.kind {
        LibraryKind::Game => None,
        LibraryKind::Folder => installed_addons(settings, &mods_dir),
    };

    // 作者缓存跟着库走：打开哪个库就把缓存指到它的 `.saferoom`。
    // 扫库、下载、解析工坊都会走这里，所以不用每个命令各自记一遍。
    let state = crate::mods_meta::state_dir(&mods_dir);
    purge_stale_state(&state);
    crate::authors::bind(&state);

    Ok(LibraryContext {
        entry,
        mods_dir,
        enabled,
        installed,
    })
}

/// 确保游戏库已注册（游戏目录变化时同步更新路径）。
pub fn ensure_game_library(settings: &mut Settings, loc: &locator::GameLocation) -> LibraryEntry {
    let addons = loc.addons_dir.clone();

    if let Some(existing) = settings
        .libraries
        .iter_mut()
        .find(|l| l.kind == LibraryKind::Game && path_eq(&l.path, &addons))
    {
        // 游戏重装/换盘后 gameDir 可能变化，顺手更新
        existing.game_dir = Some(loc.game_dir.clone());
        return existing.clone();
    }

    // 同一台机器上只保留一个"游戏库"：换目录时把旧的那条改指向新目录
    if let Some(existing) = settings
        .libraries
        .iter_mut()
        .find(|l| l.kind == LibraryKind::Game)
    {
        existing.path = addons;
        existing.game_dir = Some(loc.game_dir.clone());
        existing.name = "Left 4 Dead 2".to_string();
        return existing.clone();
    }

    let entry = LibraryEntry {
        id: "game".to_string(),
        name: "Left 4 Dead 2".to_string(),
        path: addons,
        kind: LibraryKind::Game,
        game_dir: Some(loc.game_dir.clone()),
        created_at: now_millis(),
    };
    settings.libraries.push(entry.clone());
    // 不接管「当前库」：游戏库只用来读 addons、写 addonlist.txt、给自建库的 MOD
    // 建链接。让 MOD 直接躺在 addons 里，原版和下载的就分不开了，也没法整库迁移。
    // 当前库必须是自建库，没有就让 `active_library()` 返回 None，前端弹新建引导。
    entry
}

/// 创建自建库，成功时设为当前库。
///
/// 目前限制为**只能有一个自建库**（游戏库由探测自动注册，不占这个名额）。
pub fn create(settings: &mut Settings, name: &str, path: &str) -> AppResult<LibraryEntry> {
    if let Some(existing) = settings
        .libraries
        .iter()
        .find(|l| l.kind == LibraryKind::Folder)
    {
        return Err(AppError::Other(format!(
            "目前只支持一个自建库，已经有「{}」了。请先移除它再新建。",
            existing.name
        )));
    }

    let trimmed = path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err(AppError::InvalidPath("路径为空".to_string()));
    }

    let dir = PathBuf::from(trimmed);
    if !dir.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| {
            AppError::InvalidPath(format!("无法创建目录 {trimmed}: {e}"))
        })?;
    }
    if !dir.is_dir() {
        return Err(AppError::InvalidPath(format!("不是目录: {trimmed}")));
    }

    let abs = dir
        .canonicalize()
        .map(|p| display(&p))
        .unwrap_or_else(|_| trimmed.to_string());

    if settings.libraries.iter().any(|l| path_eq(&l.path, &abs)) {
        return Err(AppError::Other(format!("该目录已经是库了: {abs}")));
    }

    let fallback = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("新建库")
        .to_string();
    let final_name = match name.trim() {
        "" => fallback,
        n => n.trim().to_string(),
    };

    let entry = LibraryEntry {
        id: next_id(settings),
        name: final_name,
        path: abs,
        kind: LibraryKind::Folder,
        game_dir: None,
        created_at: now_millis(),
    };
    settings.libraries.push(entry.clone());
    settings.active_library_id = Some(entry.id.clone());
    Ok(entry)
}

pub fn remove(settings: &mut Settings, id: &str) -> AppResult<()> {
    let before = settings.libraries.len();
    settings.libraries.retain(|l| l.id != id);
    if settings.libraries.len() == before {
        return Err(AppError::InvalidPath(format!("库不存在: {id}")));
    }
    if settings.active_library_id.as_deref() == Some(id) {
        let fallback = settings.folder_libraries().next().map(|l| l.id.clone());
        settings.active_library_id = fallback;
    }
    Ok(())
}

/// 改库的显示名（只动名字，不碰目录与启用状态）。
///
/// 游戏库也允许改名：有人同时装了两份 L4D2（正式版 + 测试版），
/// 名字全叫「Left 4 Dead 2」在侧栏里根本分不出来。
pub fn rename(settings: &mut Settings, id: &str, name: &str) -> AppResult<LibraryEntry> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::Other("库名称不能为空".to_string()));
    }
    let entry = settings
        .libraries
        .iter_mut()
        .find(|l| l.id == id)
        .ok_or_else(|| AppError::InvalidPath(format!("库不存在: {id}")))?;
    entry.name = trimmed.to_string();
    Ok(entry.clone())
}

/// 切到某个自建库。游戏库进不来 —— 它不是工作库。
pub fn activate(settings: &mut Settings, id: &str) -> AppResult<()> {
    let entry = settings
        .library(id)
        .ok_or_else(|| AppError::InvalidPath(format!("库不存在: {id}")))?;
    if entry.kind != LibraryKind::Folder {
        return Err(AppError::Other(
            "游戏目录不能当 MOD 库用：它只负责游戏自己的 addons。请先新建一个自建库。"
                .to_string(),
        ));
    }
    settings.active_library_id = Some(id.to_string());
    Ok(())
}

/// 推送方式探测结果：当前环境里每种「安装到游戏」的方式能不能用。
///
/// 前端在应用清单推送前调一次，用来在真正动手之前告诉用户「设置里选的硬链接
/// 跨卷用不了，建议改成复制」，而不是等几百个文件逐个回退完再甩一屏警告。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProbe {
    /// 设置里当前选的方式（copy / hardlink / symlink）
    pub configured: String,
    /// 硬链接能不能用（源库与目标 addons 同卷）
    pub hardlink_ok: bool,
    /// 本进程**直接就能**建符号链接（有权限：管理员运行，或已开启「开发者模式」）
    pub symlink_ok: bool,
    /// 本进程没权限，但子程序会自己弹 UAC 提权去建。
    ///
    /// 这种情况方式**是可用的**，代价是推送时多一次管理员授权；预检不弹 UAC
    /// （只在弹窗之前点一下的话太吓人），所以把结论留到这个字段里。
    pub symlink_needs_elevation: bool,
    /// 复制永远可用，留这个字段是为了让前端别写死三种
    pub copy_ok: bool,
    /// 每种方式不可用的原因（能用的方式没有这一项）
    pub reasons: std::collections::BTreeMap<String, String>,
    /// 推荐改用哪种方式：设置里选的可用就按它；不可用则在软连接、硬链接里挑一个
    /// 真能用的（软连接优先——能跨盘且不占额外空间）；都不行才退到复制
    pub recommended: String,
}

/// 探测三种安装方式在当前「库 → 游戏 addons」之间能不能真的用。
///
/// 不做盘符字符串比较那样的小聪明：硬链接能不能建只有真去 `hard_link` 一次才知道
/// （挂载点、网络盘、大小写都可能是坑）。做法是建一个隐藏的临时源文件，
/// 分别试着硬链/软链到游戏 addons，成功就当场删掉，全程不留垃圾。
///
/// 两种都实测：硬链接建一次再删（跨卷只有真建一次才知道），软链接也建一次再删。
/// 软链接报 1314 时**不是「不可用」**：子程序会弹一次 UAC 自己提权去建，所以只记进
/// `symlink_needs_elevation`，把「到底行不行」留到推送那一步。
/// 预检本身必须安静：不拉起外部程序、不求授权——只为探个路就弹 UAC，太吓人。
///
/// 游戏库（本身就是 addons）或没配游戏目录时不需要推送，直接标记三种都可用，
/// 免得前端为一次不存在的推送弹确认框。
pub fn probe_install_modes(settings: &Settings, ctx: &LibraryContext) -> InstallProbe {
    let configured = settings.install_mode().as_str().to_string();
    let mut reasons = std::collections::BTreeMap::new();
    let mut hardlink_ok = false;
    let mut symlink_ok = false;
    let mut symlink_needs_elevation = false;

    let game_dir = match settings.game_dir.as_deref() {
        Some(dir) if !ctx.is_game() => PathBuf::from(dir),
        _ => {
            return InstallProbe {
                recommended: configured.clone(),
                configured,
                hardlink_ok: true,
                symlink_ok: true,
                symlink_needs_elevation: false,
                copy_ok: true,
                reasons,
            }
        }
    };

    let loc = locator::validate(&game_dir);
    let addons = match loc {
        Some(loc) => PathBuf::from(&loc.addons_dir),
        None => {
            reasons.insert("game".to_string(), "游戏目录已失效，请重新设置".to_string());
            return InstallProbe {
                configured,
                hardlink_ok: false,
                symlink_ok: false,
                symlink_needs_elevation: false,
                copy_ok: false,
                reasons,
                recommended: "copy".to_string(),
            };
        }
    };

    if let Err(err) = std::fs::create_dir_all(&addons) {
        reasons.insert("game".to_string(), format!("游戏 addons 目录不可用：{err}"));
        return InstallProbe {
            configured,
            hardlink_ok: false,
            symlink_ok: false,
            symlink_needs_elevation: false,
            copy_ok: false,
            reasons,
            recommended: "copy".to_string(),
        };
    }

    // 隐藏文件开头带点：扫描和清单都会跳过，探测中途被扫到也不会被当成 MOD
    let stamp = now_millis();
    let pid = std::process::id();

    // 硬链接：先比卷号，**跨盘连试都不试**。
    //
    // 真去建一次当然最权威，但代价是往游戏 addons 里写文件——那目录在
    // `Program Files` 底下，实时扫描一开工，一次建/删要一两秒（实测整条预检
    // 从 30ms 变成 5～8 秒，用户看到的就是「点应用等好几秒才弹窗」）。
    // 跨盘这种情况本来也只有一个结论，用 `metadata` 带的卷序列号比一下就够了。
    if !same_volume(&ctx.mods_dir, &addons) {
        reasons.insert("hardlink".to_string(), HARDLINK_CROSS_VOLUME.to_string());
    } else {
        // 同卷才真建一次：挂载点、网络盘、大小写都可能藏坑，只有真建了才知道
        let src = ctx.mods_dir.join(format!(".saferoom_probe_src_{pid}_{stamp}"));
        let hard_dst = addons.join(format!(".saferoom_probe_hard_{pid}_{stamp}"));
        match std::fs::write(&src, b"saferoom install probe") {
            Ok(()) => match std::fs::hard_link(&src, &hard_dst) {
                Ok(()) => {
                    hardlink_ok = true;
                    let _ = std::fs::remove_file(&hard_dst);
                }
                Err(err) => {
                    reasons.insert("hardlink".to_string(), hardlink_reason(&err));
                }
            },
            Err(err) => {
                reasons.insert("hardlink".to_string(), format!("库目录不可写：{err}"));
            }
        }
        let _ = std::fs::remove_file(&src);
    }

    // 软链接：能不能建只看**进程权限**（管理员运行 / 开了「开发者模式」），
    // 跟目标目录无关。所以就在临时目录里试建一次，不必碰游戏 addons——
    // 那条路径同样受实时扫描拖累，而这里要的只是「1314 还是不是 1314」。
    let sym_dst = std::env::temp_dir().join(format!(".saferoom_probe_sym_{pid}_{stamp}"));
    if crate::link_helper::helper_path().is_none() {
        reasons.insert(
            "symlink".to_string(),
            "软链接子程序缺失（程序目录里没有 SafeRoomLink），请重新安装".to_string(),
        );
    } else {
        // 目标用库目录本身（一定存在）：指向不存在的路径时，Windows 可能回报
        // 「拒绝访问」而不是「缺少特权」，那就看不出到底是哪种原因了
        match symlink_probe(&ctx.mods_dir, &sym_dst) {
            Ok(()) => {
                symlink_ok = true;
                let _ = std::fs::remove_file(&sym_dst);
            }
            // 1314 不算「不能用」：子程序会弹一次 UAC 自己提权去建。
            // 这里**故意不试建提权**——只为探个路就弹授权框太吓人，
            // 结论留给推送那一步，界面按「可用，但会请求授权」呈现。
            Err(err) if err.raw_os_error() == Some(1314) => {
                symlink_needs_elevation = true;
            }
            Err(err) => {
                reasons.insert("symlink".to_string(), symlink_reason(&err));
            }
        }
    }

    // 「需要提权」也是可用：软链接最终建得出来，只是多一次 UAC
    let symlink_usable = symlink_ok || symlink_needs_elevation;
    let configured_ok = match configured.as_str() {
        "hardlink" => hardlink_ok,
        "symlink" => symlink_usable,
        _ => true, // copy 永远可用
    };
    let recommended = pick_recommended(&configured, configured_ok, hardlink_ok, symlink_usable);

    InstallProbe {
        configured,
        hardlink_ok,
        symlink_ok,
        symlink_needs_elevation,
        copy_ok: true,
        reasons,
        recommended,
    }
}

/// 预检结果的缓存键：库路径 + 安装方式 + 游戏目录。
///
/// 三者任一变了键就变，缓存自然失效，不用谁去主动清。剩下的「环境变了」
/// （比如用户中途开了「开发者模式」）交给调用方的 TTL 兜底。
pub fn probe_key(settings: &Settings, id: Option<&str>) -> String {
    let lib = id
        .and_then(|i| settings.library(i))
        .or_else(|| settings.active_library())
        .map(|l| l.path.as_str())
        .unwrap_or("");
    format!(
        "{lib}|{}|{}",
        settings.install_mode().as_str(),
        settings.game_dir.as_deref().unwrap_or("")
    )
}

/// 设置的方式不可用时推荐哪一种。
///
/// 软连接排在硬链接前面：硬链接跨卷天生失败，而软连接既能跨盘、又不占额外空间，
/// 正是「同盘才行的硬链接用不了」时最该给的替代。两个都不行才退到复制。
///
/// 这里的 `symlink_usable` 含「要提权才建得出来」那种：它确实能用，代价是一次 UAC，
/// 比复制占双份空间强。
fn pick_recommended(
    configured: &str,
    configured_ok: bool,
    hardlink_ok: bool,
    symlink_usable: bool,
) -> String {
    if configured_ok {
        return configured.to_string();
    }
    if symlink_usable {
        return "symlink".to_string();
    }
    if hardlink_ok {
        return "hardlink".to_string();
    }
    "copy".to_string()
}

/// 硬链接跨卷时给用户的那句话。
///
/// 「真建一次失败」（os error 17）和「卷号不同直接判否」两条路都走它：结论一样，
/// 措辞就不该因为判断方式不同而变。
const HARDLINK_CROSS_VOLUME: &str = "跨盘（库和游戏 addons 不在同一个磁盘），硬链接天生跨不过去";

/// 两个目录在不在同一个卷上。
///
/// 这里只是个**廉价的预判**，用来决定「值不值得真建一次」：盘符不同就必然是不同
/// 的卷（同一个卷拿不到两个盘符），直接认定跨盘；盘符相同则仍走真实试探——
/// `C:\mnt\D盘` 这种把别的卷挂在 C: 下面的情况，靠前缀看不出来，真建一次才会报
/// os error 17。反过来 `subst` 出来的虚拟盘会被误判成跨盘，代价只是弹窗里少给
/// 一个「硬链接」选项，不影响推送本身。
fn same_volume(a: &Path, b: &Path) -> bool {
    crate::library_migrate::volume_of(a) == crate::library_migrate::volume_of(b)
}

/// 试建一条符号链接（探测用，调用方负责删掉）。
fn symlink_probe(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(src, dst)
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(src, dst)
    }
}

/// 符号链接建不起来的人话原因。
///
/// `ERROR_PRIVILEGE_NOT_HELD (1314)` 是绝对主力：普通账号没有「创建符号链接」权限。
/// 系统原文「客户端没有所需的特权」连是什么特权都没说，更别说怎么解决。
fn symlink_reason(err: &std::io::Error) -> String {
    #[cfg(windows)]
    {
        if err.raw_os_error() == Some(1314) {
            return "当前账号没有创建符号链接的权限（要用管理员身份运行，或在 Windows 设置里开启「开发者模式」）".to_string();
        }
    }
    format!("建不出符号链接（{err}）")
}

/// 子程序回报的失败原文 → 人话。
///
/// 子程序已经把它能翻的翻好了；这里再兜一层，是因为老版本的子程序（用户升级了
/// 主程序、`SafeRoomLink.exe` 还是旧的）会把「… 失败：客户端没有所需的特权。
/// (os error 1314)」连同两个完整路径一起塞回来。
fn symlink_reason_text(raw: &str) -> String {
    if raw.contains("1314") || raw.contains("所需的特权") {
        return "当前账号没有创建符号链接的权限（要用管理员身份运行，或在 Windows 设置里开启「开发者模式」）".to_string();
    }
    // 老版本的原文形如「<src> → <dst> 失败：<原因>」：路径对用户没意义，只留原因
    match raw.split_once("失败：") {
        Some((_, tail)) => tail.trim().to_string(),
        None => raw.to_string(),
    }
}

/// 硬链接失败的人话原因。
///
/// `ERROR_NOT_SAME_DEVICE (17)` 是最常见的：库在 D 盘、游戏在 C 盘，硬链接天生
/// 跨不过去。直接把系统原文「系统无法将文件移动到不同的磁盘驱动器」摆给用户，
/// 看着像程序出了故障；其实它只是「这种链接方式做不到」。
fn hardlink_reason(err: &std::io::Error) -> String {
    #[cfg(windows)]
    {
        if err.raw_os_error() == Some(17) {
            return HARDLINK_CROSS_VOLUME.to_string();
        }
    }
    format!("权限不足或文件系统不支持（{err}）")
}

/// 安装结果：实际用了哪种方式，有没有因为不支持而回退。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    /// 装进 addons 后的文件名（可能因为重名加了 `_1` 后缀）
    pub file_name: String,
    /// 实际生效的方式：copy / hardlink / symlink
    pub mode: String,
    /// 配置里要求的方式
    pub requested: String,
    /// 回退原因（例如「硬链接失败：跨卷」），没回退是 null
    pub fallback: Option<String>,
}

/// 复制进度的回调：每写一块就报一次累计字节数。
///
/// 只有真正「复制」时才会被调用（链接是瞬间完成的，没有进度可言）。
pub type CopyProgress<'a> = &'a mut dyn FnMut(u64);

/// 把 `src` 放到 `target`，按 `wanted` 选方式；链接建不起来就回退复制。
///
/// 回退是必要的：硬链接不能跨卷，符号链接在 Windows 上要管理员或开发者模式，
/// 直接报错会让用户觉得「装不进去」，而复制永远能成。
///
/// 复制模式下手动分块搬运而不是 `fs::copy`：一个 200MB 的包一次阻塞到底，
/// 界面上只能干等，看不出是在动还是卡住了。
pub fn place_file_with(
    src: &Path,
    target: &Path,
    wanted: InstallMode,
    on_bytes: CopyProgress<'_>,
) -> AppResult<(InstallMode, Option<String>)> {
    match wanted {
        InstallMode::Copy => {
            copy_stream(src, target, on_bytes)?;
            Ok((InstallMode::Copy, None))
        }
        InstallMode::Hardlink => match std::fs::hard_link(src, target) {
            Ok(()) => Ok((InstallMode::Hardlink, None)),
            Err(err) => {
                copy_stream(src, target, on_bytes)?;
                Ok((InstallMode::Copy, Some(hardlink_reason(&err))))
            }
        },
        // 符号链接走子程序来建：它只认「建软链接」这一件事，越界路径一律拒绝，
        // 也能在需要提权时单独提，不必把整个主程序拉高权限
        InstallMode::Symlink => {
            let addons = target.parent().unwrap_or_else(|| Path::new("."));
            let pair = [(src.to_path_buf(), target.to_path_buf())];
            match crate::link_helper::symlink_batch(addons, &pair, &mut |_, _| {}) {
                // 建成了
                Ok(outcome) if outcome.failed.is_empty() => Ok((InstallMode::Symlink, None)),
                // 这一条没建出来：回退复制
                Ok(outcome) => {
                    let reason = outcome
                        .failed
                        .first()
                        .map(|(_, message)| symlink_reason_text(message))
                        .unwrap_or_else(|| "符号链接失败".to_string());
                    copy_stream(src, target, on_bytes)?;
                    Ok((InstallMode::Copy, Some(reason)))
                }
                Err(err) => {
                    copy_stream(src, target, on_bytes)?;
                    Ok((InstallMode::Copy, Some(err.to_string())))
                }
            }
        }
    }
}

/// 分块复制（每块 1MB，够细也够快），每块结束回调一次累计字节。
fn copy_stream(src: &Path, target: &Path, on_bytes: CopyProgress<'_>) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut reader = std::fs::File::open(src)?;
    let mut writer = std::fs::File::create(target)?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        total += n as u64;
        on_bytes(total);
    }
    writer.flush()?;
    Ok(())
}

/// 把自建库里的某个 vpk 装进游戏的 addons 并启用。
/// 一次安装前的落点计算结果。
///
/// 把「算装到哪」和「真的装」拆开，批量安装才能先把整批的落点算出来，
/// 再一次性交给子程序。
pub struct InstallPlan {
    /// 库里的相对名（日志、报错用）
    pub rel_name: String,
    /// 源文件绝对路径
    pub src: PathBuf,
    /// 目标绝对路径（addons 目录下一层）
    pub target: PathBuf,
    /// addons 目录
    pub addons_dir: PathBuf,
    /// 目标文件名
    pub file_name: String,
    /// 已经在 addons 里、体积一致 —— 不用再装，直接按已安装返回
    pub already: Option<InstallResult>,
}

/// 算出一个文件该装到哪：源、目标、可能的 `_1` 后缀，以及「已经装过了」的情况。
pub fn prepare_install(
    settings: &Settings,
    source: &LibraryContext,
    rel_name: &str,
) -> AppResult<InstallPlan> {
    if source.is_game() {
        return Err(AppError::Other("这个库本身就是游戏库".to_string()));
    }

    let game_dir = settings.game_dir.clone().ok_or(AppError::GameDirMissing)?;
    let loc = locator::validate(&game_dir)
        .ok_or_else(|| AppError::InvalidPath("游戏目录已失效，请重新设置".to_string()))?;

    let src = crate::l4d2::addons::resolve_inside(&source.mods_dir, rel_name)?;
    let addons_dir = PathBuf::from(&loc.addons_dir);
    std::fs::create_dir_all(&addons_dir)?;

    let file_name = src
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| AppError::InvalidPath(rel_name.to_string()))?
        .to_string();

    let wanted = settings.install_mode();

    // 重名时加后缀，避免覆盖玩家已有的 mod
    let mut target = addons_dir.join(&file_name);
    let stem = Path::new(&file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("mod")
        .to_string();
    let mut index = 1;
    let mut already = None;
    while target.exists() && !same_file(&src, &target) {
        // 重复推送很常见（应用同一份清单、连点「安装到游戏」），
        // 同名同体积的直接认作已装过，别再生成 `_1` 副本——复制模式下
        // 一个 300MB 的包每点一次就多占一份，几次就把盘塞满了
        if same_size(&src, &target) {
            let name = target
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&file_name)
                .to_string();
            enable_in_game(&addons_dir, &name)?;
            crate::logs::info(
                "library",
                format!("{name} 已在 addons 里且体积一致，按已安装处理"),
            );
            already = Some(InstallResult {
                file_name: name,
                mode: wanted.as_str().to_string(),
                requested: wanted.as_str().to_string(),
                fallback: None,
            });
            break;
        }
        target = addons_dir.join(format!("{stem}_{index}.vpk"));
        index += 1;
        if index > 99 {
            return Err(AppError::Other("同名文件过多，请先清理 addons 目录".to_string()));
        }
    }

    Ok(InstallPlan {
        rel_name: rel_name.to_string(),
        src,
        target,
        addons_dir,
        file_name,
        already,
    })
}

/// 照着算好的落点真正落地（建链接 / 复制 / 硬链接），装完在 addons 里启用。
fn finish_install(
    settings: &Settings,
    plan: &InstallPlan,
    on_bytes: CopyProgress<'_>,
) -> AppResult<InstallResult> {
    let wanted = settings.install_mode();

    let mut used = wanted;
    let mut fallback = None;
    if !same_file(&plan.src, &plan.target) {
        let (placed, reason) = place_file_with(&plan.src, &plan.target, wanted, on_bytes)?;
        if let Some(reason) = &reason {
            crate::logs::warn(
                "library",
                format!("安装 {} 时改用复制：{reason}", plan.file_name),
            );
        }
        used = placed;
        fallback = reason;
    }

    let installed_name = plan
        .target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&plan.file_name)
        .to_string();

    enable_in_game(&plan.addons_dir, &installed_name)?;

    Ok(InstallResult {
        file_name: installed_name,
        mode: used.as_str().to_string(),
        requested: wanted.as_str().to_string(),
        fallback,
    })
}

/// 推送前对游戏 addons 目录的体检结果。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonsSweep {
    /// 与库里的 MOD 同名（或带 `_1` 后缀）、已经移进回收站的旧副本
    pub removed: Vec<String>,
    /// 想清却清不掉的（多半被游戏或安全软件占着）
    pub failed: Vec<String>,
    /// 库里没有收录、挡在 addons 里的文件：有它在就整个中止推送
    pub foreign: Vec<String>,
    /// 清单里的、**addons 里已经就位**的文件（同一个文件或体积一致）。
    ///
    /// 这些不用再推一遍：复制模式下重推一整个 300 MB 的包纯属白搬，链接模式下
    /// 也只会重建一条已经正确的链接。但 addonlist 还得照样写它们，否则清单
    /// 里「本来就在」的那几个会在游戏里失效。
    pub reused: Vec<String>,
}

impl AddonsSweep {
    /// 有外来文件就什么都不该做（连删都不删，中止要中止得干净）
    pub fn blocked(&self) -> bool {
        !self.foreign.is_empty()
    }
}

/// 判断 addons 里这个文件名是不是「我们自己装的」，返回对应的库内相对路径。
///
/// 除了原名，还要认 `_1`、`_2` 这种后缀 —— 那是 `prepare_install` 遇到重名时
/// 留的副本，同样是历史推送的残留。不认的话第一次出现 `_1` 之后，addons 就
/// 永远有一个「外来文件」，推送再也走不下去。
///
/// 返回值第二项表示是不是 `_N` 副本：副本一律清掉（它不会被复用，只会在游戏里
/// 和正本一起被加载），正本则要再比一下内容才决定。
fn match_library_vpk<'a>(
    name_lower: &str,
    known: &'a std::collections::HashMap<String, String>,
) -> Option<(&'a String, bool)> {
    if let Some(rel) = known.get(name_lower) {
        return Some((rel, false));
    }
    let stem = name_lower.strip_suffix(".vpk")?;
    let cut = stem.rfind('_')?;
    let suffix = &stem[cut + 1..];
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let base = format!("{}.vpk", &stem[..cut]);
    known.get(&base).map(|rel| (rel, true))
}

/// 推送前体检游戏 addons 目录，必要时把库里收录过的旧副本清进回收站。
///
/// 两件事：
/// 1. 库里收录过、但跟库里那份**对不上**的 vpk 是以前推送留下的旧版本，先清掉
///    再装。不清的话 `prepare_install` 会把新的装成 `xxx_1.vpk`，游戏把两份都
///    加载（同一个 MOD 加载多份，材质/脚本互相打架）。`_1`、`_2` 这种副本本身
///    不会被复用，也一并清掉。
/// 2. 库里没有的文件是别人的东西（手动丢进 addons 的、从别处拷来的）。清单一旦
///    应用，它会被 `apply_preset` 关掉；悄悄删掉又是在删用户的东西。所以只报告，
///    由调用方中止整次推送。
/// 3. 传了 `keep`（应用清单时就是清单本身）：本库收录、但**不在这份清单里**的
///    vpk 是以前推送留下的，同样清掉——否则应用一份 6 条的清单，addons 里还是
///    躺着 7 个文件，第 7 个连 addonlist 都没它的条目，静默加载。
///
/// **同名同体积的不动**：那是「已经装好了」的状态，`prepare_install` 会直接认下
/// （硬链接 / 软连接下甚至是同一个文件）。无脑全删的话，复制模式每应用一次清单
/// 就要把整个库重新搬一遍。
///
/// **先扫完再动手**：确认没有外来文件才真的删，中止时不留任何改动。
pub fn sweep_game_addons(
    settings: &Settings,
    source: &LibraryContext,
    known: &[String],
    keep: Option<&[String]>,
) -> AppResult<AddonsSweep> {
    let game_dir = settings.game_dir.clone().ok_or(AppError::GameDirMissing)?;
    let loc = locator::validate(&game_dir)
        .ok_or_else(|| AppError::InvalidPath("游戏目录已失效，请重新设置".to_string()))?;
    let addons_dir = PathBuf::from(&loc.addons_dir);

    // 自建库如果指到游戏 addons 本身（配置串了），那份「旧副本」就是库里的原件，
    // 一个都不能删
    if path_eq(&display(&addons_dir), &display(&source.mods_dir)) {
        return Ok(AddonsSweep::default());
    }
    if !addons_dir.is_dir() {
        return Ok(AddonsSweep::default());
    }

    // 库里的名字可能带子目录前缀（`xxx/mod.vpk`），而装进 addons 是平铺的，
    // 所以按文件名比，别拿整条相对路径去撞
    let known_names: std::collections::HashMap<String, String> = known
        .iter()
        .filter_map(|rel| {
            let name = Path::new(rel).file_name()?.to_str()?.to_ascii_lowercase();
            Some((name, rel.clone()))
        })
        .collect();

    // 这次要留下来的文件名（addons 里是平铺的，只比 basename）
    let keep_names: Option<std::collections::HashSet<String>> = keep.map(|items| {
        items
            .iter()
            .filter_map(|rel| {
                let name = Path::new(rel).file_name()?.to_str()?.to_ascii_lowercase();
                Some(name)
            })
            .collect()
    });

    let mut victims: Vec<PathBuf> = Vec::new();
    let mut foreign: Vec<String> = Vec::new();
    let mut reused: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(&addons_dir)?.flatten() {
        let path = entry.path();
        // 只看顶层：`workshop/` 是 Steam 自己管的，`_1` 副本也都在顶层
        let is_vpk = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("vpk"))
            .unwrap_or(false);
        if !is_vpk {
            continue;
        }
        // 用 symlink_metadata：链接也要算进来（它才能被安全地删掉）
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some((rel, is_copy)) = match_library_vpk(&name.to_ascii_lowercase(), &known_names)
        else {
            foreign.push(name.to_string());
            continue;
        };
        if is_copy {
            // `_1` 副本：永远清掉
            victims.push(path);
            continue;
        }
        // 本库收录、但不在这份清单里：上次推送留下的，清掉再装
        if let Some(keep) = &keep_names {
            if !keep.contains(&name.to_ascii_lowercase()) {
                victims.push(path);
                continue;
            }
        }
        let src = source.mods_dir.join(rel);
        // 同一个文件（硬链接 / 软连接）或体积一致 → 已经是这个文件了，留着复用，
        // 顺便记进 `reused`：调用方据此跳过这一次的实际安装
        if same_file(&src, &path) || same_size(&src, &path) {
            reused.push(name.to_string());
            continue;
        }
        victims.push(path);
    }
    foreign.sort_by_key(|name| name.to_ascii_lowercase());

    let mut sweep = AddonsSweep {
        foreign,
        reused,
        ..Default::default()
    };
    if sweep.blocked() {
        return Ok(sweep);
    }

    for path in victims {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let is_link = std::fs::symlink_metadata(&path)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false);
        // 符号链接只删链接本身：回收站对它的处理各版本不一致，而且链接背后是
        // 库里的原件，绝不能跟着走（直接 remove_file 只会摘掉这个目录项）
        let done = if is_link {
            std::fs::remove_file(&path).map_err(|err| err.to_string())
        } else {
            trash::delete(&path).map_err(|err| err.to_string())
        };
        match done {
            Ok(()) => sweep.removed.push(name),
            Err(err) => {
                crate::logs::warn(
                    "library",
                    format!("清理 addons 里的旧副本 {name} 失败：{err}"),
                );
                sweep.failed.push(name);
            }
        }
    }

    Ok(sweep)
}

pub fn install_to_game(
    settings: &Settings,
    source: &LibraryContext,
    rel_name: &str,
) -> AppResult<InstallResult> {
    install_to_game_with(settings, source, rel_name, &mut |_| {})
}

/// 带复制进度的 `install_to_game`（批量推送清单时用来画进度条）。
pub fn install_to_game_with(
    settings: &Settings,
    source: &LibraryContext,
    rel_name: &str,
    on_bytes: CopyProgress<'_>,
) -> AppResult<InstallResult> {
    let plan = prepare_install(settings, source, rel_name)?;
    if let Some(done) = plan.already {
        return Ok(done);
    }
    finish_install(settings, &plan, on_bytes)
}

/// 批量安装：符号链接模式下整批交给子程序，只启动一次进程。
///
/// 复制 / 硬链接还是逐个来（复制要流式传字节，没法合并）；
/// 只有符号链接能批 —— 以前每个文件都拉起一次 SafeRoomLink，
/// 装一份几十个 MOD 的清单就要启动几十次进程，光进程开销就比建链接本身还贵。
///
/// 返回值和输入一一对应（顺序不变），每项是这次安装的结果。
pub fn install_many_to_game_with(
    settings: &Settings,
    source: &LibraryContext,
    rel_names: &[String],
    on_bytes: CopyProgress<'_>,
) -> Vec<(String, AppResult<InstallResult>)> {
    // 结果按输入顺序返回，所以先记下标，最后再排序
    let mut results: Vec<(usize, String, AppResult<InstallResult>)> = Vec::new();
    let mut todo: Vec<(usize, InstallPlan)> = Vec::new();

    for (index, rel) in rel_names.iter().enumerate() {
        match prepare_install(settings, source, rel) {
            // 已经在 addons 里、体积一致：算装过了，不用再落地
            Ok(plan) => match plan.already {
                Some(done) => results.push((index, plan.rel_name.clone(), Ok(done))),
                None => todo.push((index, plan)),
            },
            Err(err) => results.push((index, rel.clone(), Err(err))),
        }
    }

    if todo.is_empty() {
        results.sort_by_key(|(index, _, _)| *index);
        return results
            .into_iter()
            .map(|(_, rel, outcome)| (rel, outcome))
            .collect();
    }

    let wanted = settings.install_mode();

    if wanted != InstallMode::Symlink {
        // 复制 / 硬链接：逐个来
        for (index, plan) in todo {
            let outcome = finish_install(settings, &plan, on_bytes);
            results.push((index, plan.rel_name.clone(), outcome));
        }
        results.sort_by_key(|(index, _, _)| *index);
        return results
            .into_iter()
            .map(|(_, rel, outcome)| (rel, outcome))
            .collect();
    }

    // 符号链接：整批一次性交给子程序
    let addons_dir = todo[0].1.addons_dir.clone();
    let pairs: Vec<(PathBuf, PathBuf)> = todo
        .iter()
        .map(|(_, plan)| (plan.src.clone(), plan.target.clone()))
        .collect();

    match crate::link_helper::symlink_batch(&addons_dir, &pairs, &mut |_, _| {}) {
        Ok(outcome) => {
            let failed: std::collections::HashMap<usize, String> =
                outcome.failed.into_iter().collect();
            for (position, (index, plan)) in todo.iter().enumerate() {
                let name = plan
                    .target
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&plan.file_name)
                    .to_string();
                if let Some(reason) = failed.get(&position) {
                    let reason = symlink_reason_text(reason);
                    // 这一条建不出来：回退复制（和单个安装时的行为一样）
                    match copy_stream(&plan.src, &plan.target, on_bytes) {
                        Ok(()) => {
                            if let Err(err) = enable_in_game(&addons_dir, &name) {
                                results.push((*index, plan.rel_name.clone(), Err(err)));
                                continue;
                            }
                            crate::logs::warn(
                                "library",
                                format!("安装 {} 时改用复制：{reason}", name),
                            );
                            results.push((
                                *index,
                                plan.rel_name.clone(),
                                Ok(InstallResult {
                                    file_name: name,
                                    mode: "copy".to_string(),
                                    requested: "symlink".to_string(),
                                    fallback: Some(reason),
                                }),
                            ));
                        }
                        Err(err) => {
                            results.push((*index, plan.rel_name.clone(), Err(err.into())));
                        }
                    }
                    continue;
                }
                match enable_in_game(&addons_dir, &name) {
                    Ok(()) => results.push((
                        *index,
                        plan.rel_name.clone(),
                        Ok(InstallResult {
                            file_name: name,
                            mode: "symlink".to_string(),
                            requested: "symlink".to_string(),
                            fallback: None,
                        }),
                    )),
                    Err(err) => results.push((*index, plan.rel_name.clone(), Err(err))),
                }
            }
        }
        Err(err) => {
            // 子程序整体起不来（文件缺失、权限不够…）：整批回退复制
            crate::logs::warn(
                "library",
                format!("批量符号链接失败，全部改用复制：{err}"),
            );
            for (index, plan) in todo {
                let name = plan
                    .target
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&plan.file_name)
                    .to_string();
                match copy_stream(&plan.src, &plan.target, on_bytes) {
                    Ok(()) => {
                        if let Err(err) = enable_in_game(&addons_dir, &name) {
                            results.push((index, plan.rel_name.clone(), Err(err)));
                            continue;
                        }
                        results.push((
                            index,
                            plan.rel_name.clone(),
                            Ok(InstallResult {
                                file_name: name,
                                mode: "copy".to_string(),
                                requested: "symlink".to_string(),
                                fallback: Some(err.to_string()),
                            }),
                        ));
                    }
                    Err(copy_err) => {
                        results.push((index, plan.rel_name.clone(), Err(copy_err.into())));
                    }
                }
            }
        }
    }

    results.sort_by_key(|(index, _, _)| *index);
    results
        .into_iter()
        .map(|(_, rel, outcome)| (rel, outcome))
        .collect()
}

/// 装进 addons 后立刻在游戏里启用（写 addonlist.txt）。
fn enable_in_game(addons_dir: &Path, name: &str) -> AppResult<()> {
    let l4d2_dir = addons_dir
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| AppError::other("addons 目录结构异常"))?;
    let mut list = AddonList::load(&l4d2_dir)?;
    if list.set(name, true) {
        list.save()?;
    }
    Ok(())
}

fn same_size(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len(),
        _ => false,
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn next_id(settings: &Settings) -> String {
    let base = now_millis();
    for offset in 0..1000 {
        let candidate = format!("lib_{}", base + offset);
        if settings.libraries.iter().all(|l| l.id != candidate) {
            return candidate;
        }
    }
    format!("lib_{}", base)
}

pub fn path_eq(a: &str, b: &str) -> bool {
    normalize(a) == normalize(b)
}

fn display(path: &Path) -> String {
    let s = path.to_string_lossy().to_string();
    s.strip_prefix(r"\\?\").map(|s| s.to_string()).unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("l4d2_install_{tag}_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn copy_mode_makes_independent_file() {
        let dir = temp_dir("copy");
        let src = dir.join("a.vpk");
        let dst = dir.join("b.vpk");
        std::fs::write(&src, b"payload").unwrap();

        let (used, fallback) =
            place_file_with(&src, &dst, InstallMode::Copy, &mut |_| {}).unwrap();
        assert_eq!(used, InstallMode::Copy);
        assert!(fallback.is_none());
        assert_eq!(std::fs::read(&dst).unwrap(), b"payload");

        // 真复制：改源文件目标不受影响
        std::fs::write(&src, b"changed!").unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"payload");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn hardlink_mode_shares_data() {
        let dir = temp_dir("hardlink");
        let src = dir.join("a.vpk");
        let dst = dir.join("b.vpk");
        std::fs::write(&src, b"payload").unwrap();

        let (used, fallback) =
            place_file_with(&src, &dst, InstallMode::Hardlink, &mut |_| {}).unwrap();
        assert_eq!(used, InstallMode::Hardlink, "同卷硬链接不该回退: {fallback:?}");
        assert!(fallback.is_none());

        // 同一份数据：写源文件，目标读到的是新内容
        std::fs::write(&src, b"changed!").unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"changed!");
        // 删源文件，目标仍然可读（硬链接不随名字消失而失效）
        std::fs::remove_file(&src).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"changed!");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn symlink_mode_points_at_source_or_falls_back() {
        let dir = temp_dir("symlink");
        let src = dir.join("a.vpk");
        let dst = dir.join("b.vpk");
        std::fs::write(&src, b"payload").unwrap();

        let (used, fallback) =
            place_file_with(&src, &dst, InstallMode::Symlink, &mut |_| {}).unwrap();
        match used {
            InstallMode::Symlink => {
                // Windows 需要管理员或开发者模式才会走到这里
                let meta = std::fs::symlink_metadata(&dst).unwrap();
                assert!(meta.file_type().is_symlink());
                assert_eq!(std::fs::read(&dst).unwrap(), b"payload");
            }
            InstallMode::Copy => {
                // 没权限就是预期内的回退，内容照样得对
                assert!(fallback.is_some(), "回退必须给出原因");
                assert_eq!(std::fs::read(&dst).unwrap(), b"payload");
            }
            other => panic!("非法结果: {other:?}"),
        }

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 造一个「假游戏目录 + 自建库」，用来测批量安装
    fn fake_library(tag: &str) -> (PathBuf, PathBuf, Settings, LibraryContext) {
        let dir = temp_dir(tag);
        // 假游戏目录：<game>/left4dead2/addons
        let game = dir.join("game");
        let addons = game.join("left4dead2").join("addons");
        std::fs::create_dir_all(&addons).unwrap();
        // 自建库
        let lib = dir.join("lib");
        std::fs::create_dir_all(&lib).unwrap();

        let mut settings = Settings::default();
        settings.game_dir = Some(game.to_string_lossy().to_string());
        settings.install_mode = "copy".to_string();

        let ctx = LibraryContext {
            entry: LibraryEntry {
                id: "test".to_string(),
                name: "测试库".to_string(),
                path: lib.to_string_lossy().to_string(),
                kind: LibraryKind::Folder,
                game_dir: None,
                created_at: 0,
            },
            mods_dir: lib.clone(),
            enabled: EnabledSet::Folder(FolderState::load(&lib)),
            installed: None,
        };
        (dir, addons, settings, ctx)
    }

    #[test]
    fn batch_install_keeps_order_and_skips_duplicates() {
        let (dir, addons, settings, ctx) = fake_library("batch");
        let names = ["a.vpk", "b.vpk", "c.vpk"];
        for name in names {
            std::fs::write(ctx.mods_dir.join(name), name.as_bytes()).unwrap();
        }
        let rels: Vec<String> = names.iter().map(|s| s.to_string()).collect();

        let results = install_many_to_game_with(&settings, &ctx, &rels, &mut |_| {});
        assert_eq!(results.len(), names.len());
        for (index, (rel, outcome)) in results.iter().enumerate() {
            assert_eq!(rel, &rels[index], "结果顺序必须和输入一致");
            assert!(outcome.is_ok(), "第 {index} 个应成功: {outcome:?}");
        }
        for name in names {
            assert_eq!(
                std::fs::read(addons.join(name)).unwrap(),
                name.as_bytes()
            );
        }

        // 再装一次：同名同体积 → 按「已安装」处理，不该多出 _1 副本
        let again = install_many_to_game_with(&settings, &ctx, &rels, &mut |_| {});
        assert_eq!(again.len(), names.len());
        assert!(again.iter().all(|(_, outcome)| outcome.is_ok()));
        assert_eq!(
            std::fs::read_dir(&addons).unwrap().count(),
            names.len(),
            "重复安装不该多出副本"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn batch_install_reports_missing_source() {
        let (dir, addons, settings, ctx) = fake_library("batch_missing");
        std::fs::write(ctx.mods_dir.join("a.vpk"), b"a").unwrap();
        let rels = vec!["a.vpk".to_string(), "nope.vpk".to_string()];

        let results = install_many_to_game_with(&settings, &ctx, &rels, &mut |_| {});
        assert_eq!(results.len(), 2);
        assert!(results[0].1.is_ok(), "存在的文件应装成功");
        assert!(results[1].1.is_err(), "不存在的文件应报错");
        // 失败的那条不影响其它：a.vpk 照样落地了
        assert!(addons.join("a.vpk").exists());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 有外来文件：只报告，一个字节都不许动
    #[test]
    fn sweep_stops_on_foreign_file_without_deleting_anything() {
        let (dir, addons, settings, ctx) = fake_library("sweep_foreign");
        std::fs::write(ctx.mods_dir.join("a.vpk"), b"a").unwrap();
        // addons 里：一个库里的副本、一个 `_1` 残留、一个谁都不是的
        std::fs::write(addons.join("a.vpk"), b"old").unwrap();
        std::fs::write(addons.join("a_1.vpk"), b"old").unwrap();
        std::fs::write(addons.join("stranger.vpk"), b"x").unwrap();

        let known = vec!["a.vpk".to_string()];
        let sweep = sweep_game_addons(&settings, &ctx, &known, None).unwrap();

        assert!(sweep.blocked(), "有外来文件必须拦住");
        assert_eq!(sweep.foreign, vec!["stranger.vpk".to_string()]);
        // 拦住时不能有任何副作用：`_1` 残留也得留着
        assert!(sweep.removed.is_empty(), "拦住时不该删任何东西");
        for name in ["a.vpk", "a_1.vpk", "stranger.vpk"] {
            assert!(addons.join(name).exists(), "{name} 不该被删掉");
        }

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 全是自己人：清掉旧副本（含 `_1`），外来文件为空
    #[test]
    fn sweep_clears_leftovers_including_numbered_copies() {
        let (dir, addons, settings, ctx) = fake_library("sweep_clean");
        for name in ["a.vpk", "b.vpk"] {
            std::fs::write(ctx.mods_dir.join(name), name.as_bytes()).unwrap();
            std::fs::write(addons.join(name), b"old").unwrap();
        }
        std::fs::write(addons.join("a_2.vpk"), b"old").unwrap();
        // 不相干的东西必须留着
        std::fs::write(addons.join("addonlist.txt"), b"\xff").unwrap();

        let known = vec!["a.vpk".to_string(), "b.vpk".to_string()];
        let sweep = sweep_game_addons(&settings, &ctx, &known, None).unwrap();

        assert!(!sweep.blocked());
        assert!(sweep.foreign.is_empty());
        // 回收站在某些环境里会失败，那时应落到 failed 而不是静默丢掉
        assert_eq!(sweep.removed.len() + sweep.failed.len(), 3);
        for name in &sweep.removed {
            assert!(!addons.join(name).exists(), "{} 应已移入回收站", name);
        }
        for name in &sweep.failed {
            assert!(addons.join(name).exists(), "{} 没删掉就该还在", name);
        }
        assert!(addons.join("addonlist.txt").exists(), "非 vpk 文件不归我们管");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 同名同体积 = 已经装好了，别删（复制模式下无脑删会让每次应用都重传整库）
    #[test]
    fn sweep_keeps_matching_copies() {
        let (dir, addons, settings, ctx) = fake_library("sweep_keep");
        std::fs::write(ctx.mods_dir.join("a.vpk"), b"same-bytes").unwrap();
        std::fs::write(addons.join("a.vpk"), b"same-bytes").unwrap();

        let sweep = sweep_game_addons(&settings, &ctx, &["a.vpk".to_string()], None).unwrap();

        assert!(!sweep.blocked());
        assert!(sweep.removed.is_empty(), "体积一致的不该被清掉");
        assert_eq!(
            sweep.reused,
            vec!["a.vpk".to_string()],
            "体积一致的还要报给调用方，让它跳过这次安装"
        );
        assert!(addons.join("a.vpk").exists());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 应用清单：本库收录、但不在清单里的 vpk 是上次推送留下的，要清掉
    #[test]
    fn sweep_drops_library_files_absent_from_the_list() {
        let (dir, addons, settings, ctx) = fake_library("sweep_list");
        for name in ["a.vpk", "b.vpk"] {
            std::fs::write(ctx.mods_dir.join(name), name.as_bytes()).unwrap();
            std::fs::write(addons.join(name), name.as_bytes()).unwrap();
        }

        let known = vec!["a.vpk".to_string(), "b.vpk".to_string()];
        let keep = vec!["a.vpk".to_string()];
        let sweep = sweep_game_addons(&settings, &ctx, &known, Some(&keep)).unwrap();

        assert!(!sweep.blocked(), "都是本库的文件，不该拦住");
        assert_eq!(sweep.removed.len() + sweep.failed.len(), 1, "只该清 b.vpk");
        assert!(!addons.join("b.vpk").exists() || sweep.failed.iter().any(|n| n == "b.vpk"));
        assert!(addons.join("a.vpk").exists(), "清单里的 a.vpk 要留着");
        assert_eq!(
            sweep.reused,
            vec!["a.vpk".to_string()],
            "清单里已就位的那个要报成「可复用」"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 已就位但不在清单里的：不能因为「体积一致」就留下（那正是应用清单要清掉的那批）
    #[test]
    fn sweep_reuses_only_files_the_list_keeps() {
        let (dir, addons, settings, ctx) = fake_library("sweep_reuse_scope");
        // 两个都在 addons 里、字节完全一致，但清单只要 a
        for name in ["a.vpk", "b.vpk"] {
            std::fs::write(ctx.mods_dir.join(name), name.as_bytes()).unwrap();
            std::fs::write(addons.join(name), name.as_bytes()).unwrap();
        }

        let known = vec!["a.vpk".to_string(), "b.vpk".to_string()];
        let keep = vec!["a.vpk".to_string()];
        let sweep = sweep_game_addons(&settings, &ctx, &known, Some(&keep)).unwrap();

        assert_eq!(sweep.reused, vec!["a.vpk".to_string()]);
        assert!(
            !sweep.reused.iter().any(|n| n == "b.vpk"),
            "不在清单里的不能算复用，否则它会一直留在游戏里"
        );
        assert_eq!(sweep.removed.len() + sweep.failed.len(), 1, "b.vpk 要清掉");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 库目录本身就是游戏 addons（配置串了）：那边全是原件，一个都不能碰
    #[test]
    fn sweep_skips_when_library_is_the_addons_dir() {
        let (dir, addons, settings, mut ctx) = fake_library("sweep_self");
        std::fs::write(addons.join("a.vpk"), b"kept").unwrap();
        ctx.mods_dir = addons.clone();

        let sweep = sweep_game_addons(&settings, &ctx, &["a.vpk".to_string()], None).unwrap();

        assert!(!sweep.blocked());
        assert!(sweep.removed.is_empty(), "库目录就是 addons 时不许清任何东西");
        assert!(addons.join("a.vpk").exists());

        std::fs::remove_dir_all(&dir).ok();
    }

    /* ---------- 游戏库不能当 MOD 库 ---------- */

    fn lib_entry(id: &str, kind: LibraryKind) -> LibraryEntry {
        LibraryEntry {
            id: id.to_string(),
            name: id.to_string(),
            path: format!("C:/{id}"),
            kind,
            game_dir: None,
            created_at: 0,
        }
    }

    /// 只有游戏库的时候等于「还没有 MOD 库」——不能让界面把 addons 当工作库打开。
    #[test]
    fn game_library_alone_means_no_active_library() {
        let mut settings = Settings::default();
        settings.libraries = vec![lib_entry("game", LibraryKind::Game)];

        assert!(settings.active_library().is_none());

        // 老配置里 active 指着游戏库（旧版本会自动那样做），仍然算没有库
        settings.active_library_id = Some("game".to_string());
        assert!(settings.active_library().is_none());

        // 建了自建库就自动落到它身上，不用等用户手动切
        settings.libraries.push(lib_entry("mine", LibraryKind::Folder));
        assert_eq!(
            settings.active_library().map(|l| l.id.as_str()),
            Some("mine")
        );
    }

    #[test]
    fn activate_refuses_the_game_library() {
        let mut settings = Settings::default();
        settings.libraries = vec![
            lib_entry("game", LibraryKind::Game),
            lib_entry("mine", LibraryKind::Folder),
        ];

        assert!(activate(&mut settings, "game").is_err());
        assert_eq!(settings.active_library_id, None, "被拒时不能已经改掉当前库");

        assert!(activate(&mut settings, "mine").is_ok());
        assert_eq!(settings.active_library_id.as_deref(), Some("mine"));
    }

    /// 移除当前库时回退到另一个自建库；只剩游戏库就该留空，不能退回 addons。
    #[test]
    fn removing_active_library_never_falls_back_to_the_game_library() {
        let mut settings = Settings::default();
        settings.libraries = vec![
            lib_entry("game", LibraryKind::Game),
            lib_entry("mine", LibraryKind::Folder),
        ];
        settings.active_library_id = Some("mine".to_string());

        remove(&mut settings, "mine").unwrap();
        assert_eq!(settings.active_library_id, None);
    }

    #[test]
    fn probe_same_volume_hardlink_ok_and_leaves_no_temp_files() {
        let (dir, addons, mut settings, ctx) = fake_library("probe_same");
        settings.install_mode = "hardlink".to_string();
        // 两处各放一个无关文件，用来数探测前后的目录项
        std::fs::write(ctx.mods_dir.join("real.vpk"), b"x").unwrap();
        std::fs::write(addons.join("keep.vpk"), b"y").unwrap();

        let probe = probe_install_modes(&settings, &ctx);

        assert_eq!(probe.configured, "hardlink");
        assert!(probe.hardlink_ok, "同卷临时目录之间硬链接应当可用");
        assert!(probe.copy_ok);
        assert_eq!(probe.recommended, "hardlink", "选的方式可用时不该改推荐");
        assert!(
            probe.reasons.get("hardlink").is_none(),
            "可用方式不该带失败原因"
        );
        // 临时文件（源 + 两个目标）都必须清掉，不能污染扫描
        let src_left: Vec<_> = std::fs::read_dir(&ctx.mods_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("saferoom_probe"))
            .collect();
        let dst_left: Vec<_> = std::fs::read_dir(&addons)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("saferoom_probe"))
            .collect();
        assert!(src_left.is_empty(), "库目录里残留了探测临时文件");
        assert!(dst_left.is_empty(), "addons 里残留了探测临时链接");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 子程序的原始报错要能翻成人话：老版本会把「两个完整路径 + os error 1314」整段塞回来，
    /// 原样摆到结果弹窗里就是一屏看不懂的东西。
    #[test]
    fn symlink_reason_text_translates_and_strips_paths() {
        let legacy = r"\\?\D:\MOD\111\111.vpk → \\?\C:\Games\addons\111.vpk 失败：客户端没有所需的特权。 (os error 1314)";
        let text = symlink_reason_text(legacy);
        assert!(text.contains("没有创建符号链接的权限"), "{text}");
        assert!(!text.contains(r"\\?\"), "不该把 Win32 前缀留给用户：{text}");
        assert!(!text.contains(" → "), "不该把两个路径都塞进提示：{text}");

        // 别的失败只剥掉路径那一段，原因照原样留着
        let other = r"\\?\D:\MOD\a.vpk → \\?\C:\Games\addons\a.vpk 失败：文件名太长。";
        assert_eq!(symlink_reason_text(other), "文件名太长。");

        // 已经是人话（新子程序）就不要再动
        assert_eq!(symlink_reason_text("建不出符号链接（磁盘已满）"), "建不出符号链接（磁盘已满）");
    }

    #[test]
    fn recommendation_prefers_symlink_then_copy() {
        // 设置里选的硬链接跨盘失败：能建软链接就推荐软链接（跨盘可用、不占空间）
        assert_eq!(
            pick_recommended("hardlink", false, false, true),
            "symlink".to_string()
        );
        // 软链接也没权限：同盘硬链接还能用就推荐硬链接
        assert_eq!(
            pick_recommended("symlink", false, true, false),
            "hardlink".to_string()
        );
        // 两种链接都不行：复制兜底
        assert_eq!(
            pick_recommended("hardlink", false, false, false),
            "copy".to_string()
        );
        // 设置的方式本身可用：不要多事去改
        assert_eq!(
            pick_recommended("hardlink", true, true, true),
            "hardlink".to_string()
        );
        assert_eq!(pick_recommended("copy", true, false, false), "copy".to_string());
    }

    #[test]
    fn probe_game_library_skips_checks() {
        let (dir, _addons, mut settings, mut ctx) = fake_library("probe_game");
        settings.install_mode = "hardlink".to_string();
        ctx.entry.kind = LibraryKind::Game;

        let probe = probe_install_modes(&settings, &ctx);

        assert!(probe.hardlink_ok && probe.symlink_ok && probe.copy_ok);
        assert_eq!(probe.recommended, "hardlink");
        assert!(probe.reasons.is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }
}
