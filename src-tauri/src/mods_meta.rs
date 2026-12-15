//! 库内加载顺序：`<库>/.saferoom/order.json`。
//!
//! 每个 MOD 自己的信息（工坊 id、标题、中文标题、简介、标签、拆包统计、自定义名）
//! 都跟着 MOD 走，存在它文件夹里的 `meta.json`。库级只剩一件东西——**加载优先级**：
//! 它不是某个 MOD 的属性，而是「这个库里的先后关系」，只能记在库旁边。
//!
//! ```json
//! { "order": ["2927231410/2927231410.vpk", "a.vpk"] }
//! ```
//!
//! 越靠前越优先。游戏库里它会同步写进 `addonlist.txt` 的条目顺序（游戏按这个顺序
//! 加载 addon，冲突文件后者覆盖前者）；自建库没有 addonlist，只在这里。
//!
//! 旧版本把这个文件叫 `mods.json`，里面还塞了标题 / 简介 / 标签 / 拆包结果。那些
//! 字段已经被各 MOD 的 `meta.json` 取代，读取时会把老文件改名成 `order.json`
//! （只保留 `order`，其余字段在下次保存时自然消失）。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::l4d2::addons::ModEntry;

/// 库内状态目录（隐藏目录），放 `order.json` / `groups.json` / `state.json`。
pub const STATE_DIR: &str = ".saferoom";
/// 旧目录名（曾用项目名）。只用于兼容读取，不再写入。
pub const LEGACY_STATE_DIR: &str = ".l4d2mm";
pub const ORDER_FILE: &str = "order.json";
/// 旧文件名。只在迁移时读一次，随后整份改名成 `order.json`。
const LEGACY_ORDER_FILE: &str = "mods.json";

/// 解析库内状态目录。
///
/// 优先用新名；只找到旧目录时整目录改名过去（一次迁移），改不动就继续用旧的，
/// 免得老库的加载顺序在改名后集体消失。
pub fn state_dir(mods_dir: &Path) -> PathBuf {
    let current = mods_dir.join(STATE_DIR);
    if current.is_dir() {
        return current;
    }
    let legacy = mods_dir.join(LEGACY_STATE_DIR);
    if legacy.is_dir() {
        if std::fs::rename(&legacy, &current).is_ok() {
            crate::logs::info(
                "library",
                format!("库内状态目录已迁移：{LEGACY_STATE_DIR} → {STATE_DIR}"),
            );
            return current;
        }
        return legacy;
    }
    current
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct OrderFile {
    order: Vec<String>,
}

pub struct OrderStore {
    path: PathBuf,
    order: Vec<String>,
    dirty: bool,
    /// 本轮明确删掉的名字（统一 key）。
    ///
    /// `save()` 为了并发安全会把磁盘上「内存里没见过」的名字补回来——但那些名字
    /// 可能正是我们刚删的。删过就记一笔，合并时跳过，否则删 MOD / 清残留全白干。
    removed: BTreeSet<String>,
    /// 空壳模式：读出来永远是空的，`save()` 直接返回。
    ///
    /// 游戏库（`left4dead2/addons`）的加载顺序本来就由 `addonlist.txt` 说了算
    /// （游戏只认那个文件），库级再存一份只会两边打架。所以游戏库统一拿空壳：
    /// 不读旧文件（免得残留数据继续冒充当前状态），也不写新文件。
    disabled: bool,
}

/// 所有 `order.json` 写入的进程内闸门。重排、扫描补全、删 MOD 可能同时落盘，
/// 「读回 → 改 → 落盘」得是一步，否则后写的会把前一份的顺序盖掉。
static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// 统一比对键：正斜杠 + 小写（和扫描出来的 `fileName` 一致）
fn key(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

/// 读整份文件；坏了 / 不存在就当空的。
fn read_file(path: &Path) -> OrderFile {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<OrderFile>(&text).ok())
        .unwrap_or_default()
}

/// 把旧的 `mods.json` 改名成 `order.json`。
///
/// 里面只有 `order` 还用得上，其余字段（标题 / 简介 / 标签 …）早就在各 MOD 的
/// `meta.json` 里各存一份，下次保存时会被自然丢掉。
fn migrate_legacy(state: &Path) -> Option<PathBuf> {
    let legacy = state.join(LEGACY_ORDER_FILE);
    if !legacy.is_file() {
        return None;
    }
    let target = state.join(ORDER_FILE);
    if target.exists() {
        return None;
    }
    match std::fs::rename(&legacy, &target) {
        Ok(()) => {
            crate::logs::info(
                "library",
                format!("库级元数据已精简：{LEGACY_ORDER_FILE} → {ORDER_FILE}（只保留加载顺序）"),
            );
            Some(target)
        }
        Err(err) => {
            crate::logs::warn(
                "library",
                format!("改名 {LEGACY_ORDER_FILE} 失败，继续读旧文件：{err}"),
            );
            Some(legacy)
        }
    }
}

impl OrderStore {
    pub fn load(mods_dir: &Path) -> Self {
        let state = state_dir(mods_dir);
        let fresh = state.join(ORDER_FILE);
        let path = if fresh.exists() {
            fresh
        } else {
            migrate_legacy(&state).unwrap_or(fresh)
        };
        let order = read_file(&path).order;
        // 老格式（或刚改名过来的那份）里还带着标题 / 简介等字段。它们在各 MOD 的
        // `meta.json` 里各有备份，这里当场收敛成 `{"order": [...]}`，别留一份会
        // 让人以为是数据源的大文件。
        if let Ok(text) = std::fs::read_to_string(&path) {
            if text.contains("\"mods\"") {
                if let Ok(compact) = serde_json::to_string_pretty(&OrderFile {
                    order: order.clone(),
                }) {
                    let _ = std::fs::write(&path, compact);
                }
            }
        }
        Self {
            path,
            order,
            dirty: false,
            removed: BTreeSet::new(),
            disabled: false,
        }
    }

    /// 空壳：读不到任何顺序，写也写不出去。给游戏库用（顺序由 `addonlist.txt` 决定）。
    pub fn disabled() -> Self {
        Self {
            path: PathBuf::new(),
            order: Vec::new(),
            dirty: false,
            removed: BTreeSet::new(),
            disabled: true,
        }
    }

    pub fn save(&self) -> AppResult<()> {
        // 游戏库不落盘：连 `.saferoom` 目录都不建
        if self.disabled || !self.dirty {
            return Ok(());
        }

        let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 盘上那份可能刚被别的线程改过（新 MOD 补了位置）。顺序表整份合并没有
        // 意义——以自己这份为准，但把对方新加、自己没见过的名字按原顺序补在后面，
        // 免得两条线同时扫描时把对方的条目弄丢。
        //
        // 但「自己没见过」不等于「对方新加」：删 MOD / 清残留时，那个名字在自己这份
        // 里已经没了，在盘上却还在，会被当成新条目补回来——删了等于没删。所以
        // `remove()` / `reconcile()` 删过的名字单独记着，这里跳过。
        let mut order = self.order.clone();
        let mut seen: BTreeSet<String> = order.iter().map(|n| key(n)).collect();
        for name in read_file(&self.path).order {
            let k = key(&name);
            if !self.removed.contains(&k) && seen.insert(k) {
                order.push(name);
            }
        }

        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let payload = OrderFile { order };
        let text = serde_json::to_string_pretty(&payload)
            .map_err(|e| crate::error::AppError::other(format!("顺序表序列化失败: {e}")))?;
        // 先写临时文件再改名：半路失败不会把 order.json 留成半个 JSON。
        // 临时名带纳秒后缀——扫描、重排、删 MOD 可能同时各存一份，共用一个 `.tmp`
        // 会互相踩（Windows 上直接就是「拒绝访问」）。
        let tmp = self
            .path
            .with_extension(format!("json.{}.tmp", unique_suffix()));
        std::fs::write(&tmp, text)?;
        let mut last: Option<std::io::Error> = None;
        for attempt in 0..4 {
            match std::fs::rename(&tmp, &self.path) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    last = Some(err);
                    std::thread::sleep(std::time::Duration::from_millis(30 * (attempt + 1)));
                }
            }
        }
        let _ = std::fs::remove_file(&tmp);
        Err(crate::error::AppError::other(format!(
            "写 order.json 失败：{}",
            last.map(|e| e.to_string()).unwrap_or_default()
        )))
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// 优先级：数字越小越优先（0 最高）。
    pub fn rank(&self, name: &str) -> Option<usize> {
        let k = key(name);
        self.order.iter().position(|n| key(n) == k)
    }

    /// 用新的顺序覆盖 `order`；不在列表里的名字按原顺序追加在后面。
    pub fn reorder(&mut self, ordered: &[String]) {
        let mut next: Vec<String> = Vec::with_capacity(self.order.len());
        let mut seen = BTreeSet::new();
        for name in ordered {
            if !name.is_empty() && seen.insert(key(name)) {
                next.push(name.clone());
            }
        }
        for name in &self.order {
            if seen.insert(key(name)) {
                next.push(name.clone());
            }
        }
        if next != self.order {
            self.order = next;
            self.mark_dirty();
        }
    }

    /// 按 `order` 排稳定序列：未登记的条目按原相对顺序排在后面。
    pub fn sort_names(&self, names: &[String]) -> Vec<String> {
        let mut ranked: Vec<(usize, String)> = names
            .iter()
            .map(|n| (self.rank(n).unwrap_or(usize::MAX), n.clone()))
            .collect();
        ranked.sort_by_key(|a| a.0);
        ranked.into_iter().map(|(_, n)| n).collect()
    }

    /// 把顺序表和磁盘上的 MOD 对账：补上还没登记的，清掉文件已经不在的，返回有没有改动。
    ///
    /// 顺序表是「按需生成」的历史遗留：老库里只有用户动过的那几个有 rank，
    /// 其余全是 None——界面那一列就一堆「默认」，`addonlist.txt` 里也排不出来。
    /// 扫描时对账一次，从此全库都是 1..N 的完整顺序。
    ///
    /// 「清掉文件已经不在的」这一半不能省：MOD 若是在资源管理器里直接删 / 移走
    /// （没走应用里的删除按钮），这里就没人 `remove`，条目会一直挂着。库里只剩
    /// 1 个文件、它却排在第 6 位就是这么来的——`rank()` 数的是位置，不是存活数。
    /// 只有扫描能拿到「磁盘上现在到底有哪些文件」这份权威名单，所以放在这里对齐。
    pub fn reconcile(&mut self, names: &[String]) -> bool {
        let live: BTreeSet<String> = names.iter().map(|n| key(n)).collect();
        let before = self.order.len();
        let mut dropped: Vec<String> = Vec::new();
        self.order.retain(|n| {
            let keep = live.contains(&key(n));
            if !keep {
                dropped.push(key(n));
            }
            keep
        });
        let mut changed = self.order.len() != before;
        for k in dropped {
            self.removed.insert(k);
        }

        let mut seen: BTreeSet<String> = self.order.iter().map(|n| key(n)).collect();
        for name in names {
            if seen.insert(key(name)) {
                self.order.push(name.clone());
                changed = true;
            }
        }
        if changed {
            self.mark_dirty();
        }
        changed
    }

    /// 把每「块」成员在 `order` 里收拢到一起，位置取该块第一个成员原来的位置。
    ///
    /// 用给合集的：合集是「这几个 VPK 合起来才算一个 MOD」，那就必须**连续加载**——
    /// 中间插进别的 MOD，这张地图的分包在 addonlist.txt 里就被隔开了。建合集时成员
    /// 是按各自老位置散在库里的，这里把它们并到一块。
    ///
    /// 块内顺序以传进来的成员顺序为准（`groups.json` 里的顺序才是用户调的顺序）。
    /// 返回有没有真的改动。
    pub fn coalesce_blocks(&mut self, blocks: &[Vec<String>]) -> bool {
        let mut changed = false;
        for block in blocks.iter().filter(|b| b.len() > 1) {
            let keys: Vec<String> = block.iter().map(|m| key(m)).collect();
            let orig = self.order.clone();
            let mut at: Option<usize> = None;
            let mut kept: Vec<String> = Vec::with_capacity(orig.len());
            let mut found: Vec<String> = Vec::new();
            for name in orig {
                if keys.contains(&key(&name)) {
                    if at.is_none() {
                        at = Some(kept.len());
                    }
                    found.push(name);
                } else {
                    kept.push(name);
                }
            }
            let Some(at) = at else {
                // 成员都还没进顺序表（老库一次都没排过），保持原样
                continue;
            };
            let mut ordered: Vec<String> = Vec::new();
            for name in block {
                if let Some(hit) = found.iter().find(|n| key(n) == key(name)) {
                    ordered.push(hit.clone());
                }
            }
            for name in found {
                if !ordered.iter().any(|n| key(n) == key(&name)) {
                    ordered.push(name);
                }
            }
            kept.splice(at..at, ordered);
            if kept != self.order {
                changed = true;
            }
            self.order = kept;
            if changed {
                self.mark_dirty();
            }
        }
        changed
    }

    /// 删掉某个 MOD 的位置，返回是否命中。
    pub fn remove(&mut self, name: &str) -> bool {
        let k = key(name);
        let before = self.order.len();
        self.order.retain(|n| key(n) != k);
        let hit = self.order.len() != before;
        if hit {
            // 记下来，免得 save() 把盘上那条「自己没见过」的名字又合并回来
            self.removed.insert(k);
            self.mark_dirty();
        }
        hit
    }

    /// 把一个条目换个名字（本地 MOD 整理成文件夹时 `fileName` 变了）。
    /// 原位替换，加载顺序不变；同时把旧名放进 removed，免得 save() 从盘上合并回来。
    pub fn replace(&mut self, old: &str, new: &str) -> bool {
        let old_key = key(old);
        let mut hit = false;
        for name in &mut self.order {
            if key(name) == old_key {
                *name = new.to_string();
                hit = true;
                break;
            }
        }
        if hit {
            self.removed.insert(old_key);
            self.mark_dirty();
        }
        hit
    }

    /// 把加载优先级回填到扫描结果。
    ///
    /// 这是库级唯一还做的事：其余字段（标题、工坊信息、拆包统计）扫描时已经
    /// 从各 MOD 的 `meta.json` 读进 `ModEntry` 了。
    pub fn apply(&self, mods: &mut [ModEntry]) {
        for mod_entry in mods.iter_mut() {
            mod_entry.priority_rank = self.rank(&mod_entry.file_name);
        }
    }
}

/// 多版本选中哪一份：`<库>/.saferoom/versions.json`。
///
/// 一份 MOD 在库里可能同时躺着好几版（更新时旧版改名成 `<id>_v1.vpk` 留着回退）。
/// 「启用」只推其中一份进游戏，到底推哪一份是**用户的选择**，不是某个文件的属性
/// ——所以和加载顺序一样记在库旁边：
///
/// ```json
/// { "picks": { "3848573682": "3848573682_v1.vpk" } }
/// ```
///
/// 键是剥掉 `_vN` 的基名（小写），值是选中的文件名（小写、只留文件名）。只在
/// 用户明确点过「选中」时才有记录；没有记录就按「当前版本 > 最新那版」推。
const PICKS_FILE: &str = "versions.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PicksFile {
    picks: std::collections::BTreeMap<String, String>,
}

/// `versions.json` 的进程内闸门：两次点选中可能连着来。
static PICK_LOCK: Mutex<()> = Mutex::new(());

/// 读「多版本选中哪一份」。坏了 / 不存在都当没有记录。
pub fn read_picks(mods_dir: &Path) -> std::collections::BTreeMap<String, String> {
    let path = state_dir(mods_dir).join(PICKS_FILE);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<PicksFile>(&text).ok())
        .map(|file| file.picks)
        .unwrap_or_default()
}

/// 记下「这份 MOD 选中了哪个版本文件」，返回落盘的键值。
///
/// 整体是「读回 → 改一条 → 落盘」，不同基名之间互不影响，所以不需要合并逻辑，
/// 只需要一把锁挡住同进程的并发写。
pub fn write_pick(mods_dir: &Path, base: &str, file: &str) -> AppResult<(String, String)> {
    let base_key = base.to_ascii_lowercase();
    // 只留文件名：同一个基名的几份永远在同一个文件夹里，存路径反而会因为库搬家失效
    let file_key = file
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file)
        .to_ascii_lowercase();

    let _guard = PICK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let state = state_dir(mods_dir);
    let path = state.join(PICKS_FILE);
    let mut picks = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<PicksFile>(&text).ok())
        .unwrap_or_default();
    if picks.picks.get(&base_key) == Some(&file_key) {
        return Ok((base_key, file_key));
    }
    picks.picks.insert(base_key.clone(), file_key.clone());

    std::fs::create_dir_all(&state)?;
    let text = serde_json::to_string_pretty(&picks)
        .map_err(|e| AppError::other(format!("versions.json 序列化失败: {e}")))?;
    let tmp = path.with_extension(format!("json.{}.tmp", unique_suffix()));
    std::fs::write(&tmp, text)?;
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::other(format!("写 versions.json 失败：{err}")));
    }
    crate::logs::cmd("library", format!("多版本选中：{base_key} → {file_key}"));
    Ok((base_key, file_key))
}

/// 临时文件名后缀：纳秒 + 进程内自增，保证同一毫秒里两次保存也不会撞名。
fn unique_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos}-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_across_reload() {
        let dir = std::env::temp_dir().join("l4d2_order_test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = OrderStore::load(&dir);

        store.reorder(&["b.vpk".to_string(), "workshop/1.vpk".to_string()]);
        assert_eq!(store.rank("b.vpk"), Some(0));
        assert_eq!(store.rank("WORKSHOP\\1.VPK"), Some(1));
        assert_eq!(store.rank("missing.vpk"), None);

        store.save().unwrap();
        let reloaded = OrderStore::load(&dir);
        assert_eq!(reloaded.rank("b.vpk"), Some(0));
        assert_eq!(reloaded.rank("workshop/1.vpk"), Some(1));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reconcile_drops_entries_whose_file_is_gone() {
        let dir = std::env::temp_dir().join("l4d2_order_reconcile_test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = OrderStore::load(&dir);

        // 库里原有 6 个，磁盘上只剩最后 1 个（前 5 个在资源管理器里被直接删了）
        store.reorder(
            [
                "a.vpk",
                "b.vpk",
                "c.vpk",
                "d.vpk",
                "e.vpk",
                "141632373/141632373.vpk",
            ]
            .map(String::from).as_ref(),
        );
        let live = vec!["141632373/141632373.vpk".to_string()];
        assert!(store.reconcile(&live));
        // 残留清掉后它排到 0 位，界面显示 #1 而不是 #6
        assert_eq!(store.rank("141632373/141632373.vpk"), Some(0));
        assert_eq!(store.rank("a.vpk"), None);
        // 已经对齐了就不该再写盘
        assert!(!store.reconcile(&live));

        // 关键：save() 会把盘上「内存里没见过」的名字合并回来，删过的必须跳过，
        // 否则这里的清理在落盘那一刻就被撤销了。
        store.save().unwrap();
        let reloaded = OrderStore::load(&dir);
        assert_eq!(reloaded.rank("141632373/141632373.vpk"), Some(0));
        assert_eq!(reloaded.rank("a.vpk"), None);
        assert_eq!(reloaded.rank("b.vpk"), None);

        // 新出现的 MOD 追加到末尾，和清理一起完成
        let mut store2 = OrderStore::load(&dir);
        let with_new = vec![
            "141632373/141632373.vpk".to_string(),
            "new.vpk".to_string(),
        ];
        assert!(store2.reconcile(&with_new));
        store2.save().unwrap();
        assert_eq!(store2.rank("new.vpk"), Some(1));
        assert_eq!(OrderStore::load(&dir).rank("a.vpk"), None);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn remove_survives_save_merge() {
        let dir = std::env::temp_dir().join("l4d2_order_remove_merge_test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = OrderStore::load(&dir);
        store.reorder(&["a.vpk".to_string(), "b.vpk".to_string()]);
        store.save().unwrap();

        // 应用内删除：remove 之后 save 不该从盘上把 b.vpk 合并回来
        let mut store = OrderStore::load(&dir);
        assert!(store.remove("b.vpk"));
        store.save().unwrap();
        let reloaded = OrderStore::load(&dir);
        assert_eq!(reloaded.rank("a.vpk"), Some(0));
        assert_eq!(reloaded.rank("b.vpk"), None);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn migrates_legacy_mods_json() {
        let dir = std::env::temp_dir().join("l4d2_order_migrate_test");
        let state = dir.join(STATE_DIR);
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join(LEGACY_ORDER_FILE),
            r#"{"mods":{"a.vpk":{"customTitle":"x"}},"order":["a.vpk","b.vpk"]}"#,
        )
        .unwrap();

        let store = OrderStore::load(&dir);
        assert_eq!(store.rank("a.vpk"), Some(0));
        assert_eq!(store.rank("b.vpk"), Some(1));
        // 老文件整份改名成 order.json，并且当场收敛成只有 order
        assert!(!state.join(LEGACY_ORDER_FILE).exists());
        let text = std::fs::read_to_string(state.join(ORDER_FILE)).unwrap();
        assert!(text.contains("order"));
        assert!(!text.contains("customTitle"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn coalesce_pulls_group_members_together() {
        let dir = std::env::temp_dir().join("l4d2_order_coalesce_test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = OrderStore::load(&dir);

        // a b c d e；合集 = (d, b)
        store.reorder(["a", "b", "c", "d", "e"].map(String::from).as_ref());
        let changed = store.coalesce_blocks(&[vec!["d".to_string(), "b".to_string()]]);
        assert!(changed);
        // 位置取合集里第一个成员（b）原来的槽位，块内顺序以传进来的为准
        assert_eq!(store.rank("a"), Some(0));
        assert_eq!(store.rank("d"), Some(1));
        assert_eq!(store.rank("b"), Some(2));
        assert_eq!(store.rank("c"), Some(3));
        assert_eq!(store.rank("e"), Some(4));

        // 已经连续了就不再动
        assert!(!store.coalesce_blocks(&[vec!["d".to_string(), "b".to_string()]]));

        // 单成员不理会
        assert!(!store.coalesce_blocks(&[vec!["a".to_string()]]));

        std::fs::remove_dir_all(&dir).ok();
    }
}
