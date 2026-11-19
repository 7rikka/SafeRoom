//! 库内附加元数据：`<库>/.saferoom/mods.json`。
//!
//! vpk 本身是只读的压缩包，改不了里面的 `addoninfo.txt`，所以「自定义名称」
//! 「工坊来源」「加载优先级」「拆包分析结果」这些都得记在库旁边。
//!
//! ```json
//! {
//!   "mods": {
//!     "workshop/123.vpk": {
//!       "customTitle": "我的名字",
//!       "workshopId": "123"
//!     }
//!   },
//!   "order": ["workshop/123.vpk", "a.vpk"]
//! }
//! ```
//!
//! 拆包分析**不在这里**：它跟着 MOD 走，存在 `<MOD 目录>/meta.json`。只有平铺在
//! 库根、没有自己文件夹的 vpk（游戏库）才退回这里的 `analysis` 字段。
//!
//! `order` 是**加载优先级**：越靠前越优先。游戏库里它会同步写进 `addonlist.txt`
//! 的条目顺序（游戏按这个顺序加载 addon，冲突文件后者覆盖前者）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::AppResult;
use crate::l4d2::addons::{ModAnalysis, ModEntry};

/// 库内状态目录（隐藏目录），放 `mods.json` / `lists.json` / `state.json`。
pub const STATE_DIR: &str = ".saferoom";
/// 旧目录名（曾用项目名）。只用于兼容读取，不再写入。
pub const LEGACY_STATE_DIR: &str = ".l4d2mm";
pub const META_FILE: &str = "mods.json";

/// 解析库内状态目录。
///
/// 优先用新名；只找到旧目录时整目录改名过去（一次迁移），改不动就继续用旧的，
/// 免得老库的启用状态、自定义名、加载顺序在改名后集体消失。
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
pub struct ModMeta {
    /// 用户自定义名称，空表示仍用 vpk 里 / 文件名里的原始标题
    pub custom_title: Option<String>,
    /// 从创意工坊下载时记录的物品 id，用于显示 WORKSHOP 标识与回链
    pub workshop_id: Option<String>,
    /// 工坊物品标题：下载时存一份，列表里就不用显示 `2396847377.vpk` 这种文件名
    pub workshop_title: Option<String>,
    /// 工坊上的发布时间（毫秒）。本地文件时间会被下载/复制改写，想看「这个 MOD 什么时候出的」只能靠它
    pub published_at: Option<u64>,
    /// 工坊页上的简介。vpk 里的 addoninfo 往往是英文，工坊简介才是作者主要维护的那份
    pub workshop_description: Option<String>,
    /// 工坊标签（英文原始值）。addoninfo 基本不填 addonTags，列表的「标签」列靠这份
    pub tags: Vec<String>,
    /// 拆包分析结果（懒加载，点开详情时才生成）。
    ///
    /// 正常情况下它存在 MOD 自己的 `meta.json` 里；这里只给平铺在库根的 vpk
    /// （游戏库）和老数据用，读取时以 `meta.json` 为准。
    pub analysis: Option<ModAnalysis>,
    /// 这份 analysis 是按多大的文件算出来的（字节）
    ///
    /// 和 `analysisMtime` 成对，判断缓存还能不能用。单个 `analyzedAt` 不够：
    /// 改过时间戳、搬过盘都不可靠，只有「当时看到的 size + mtime」和现在完全一样
    /// 才能确定 VPK 没被换过。
    pub analysis_size: Option<u64>,
    /// 这份 analysis 是按哪个修改时间算出来的（毫秒）
    pub analysis_mtime: Option<u64>,
    pub added_at: Option<u64>,
    /// 工坊侧「这一件是什么版本」的基线（`time_updated`，毫秒）。
    ///
    /// 检查更新就是拿它和接口上的现值比。下载新版后不更新它也没关系——
    /// 下次检查会照旧报「有新版」，直到用户真的把新版下下来（那时重新写基线）。
    pub workshop_updated: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MetaFile {
    pub mods: BTreeMap<String, ModMeta>,
    pub order: Vec<String>,
}

pub struct MetaStore {
    path: PathBuf,
    data: MetaFile,
    /// 合并模式：保存时只读回磁盘那份、把「自己动过的条目」盖上去。
    /// 全库校验四条线路各持一份旧快照，整份覆盖会把别人刚写的记录抹掉。
    merge: bool,
    dirty: BTreeSet<String>,
    removed: BTreeSet<String>,
    dirty_order: bool,
}

/// 所有 `mods.json` 写入的进程内闸门。合并模式下「读回 → 改 → 落盘」必须是一步，
/// 否则四条线路同时读回同一份，最后一份还是会把前面的覆盖掉。
static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// 统一比对键：正斜杠 + 小写（和扫描出来的 `fileName` 一致）
fn key(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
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

/// 读整份文件；坏了/不存在就当空的（和原来 `load` 的行为一致）。
fn read_file(path: &Path) -> MetaFile {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<MetaFile>(&text).ok())
        .unwrap_or_default()
}

impl MetaStore {
    pub fn load(mods_dir: &Path) -> Self {
        let path = state_dir(mods_dir).join(META_FILE);
        let data = read_file(&path);
        Self {
            path,
            data,
            // 一律走合并保存：校验四条线在跑时，下载完成还会触发重扫也写这份文件。
            // 整份覆盖会互相抹掉刚写进去的记录，按动过的条目合并就没有这个问题。
            merge: true,
            dirty: BTreeSet::new(),
            removed: BTreeSet::new(),
            dirty_order: false,
        }
    }

    /// 语义同 `load`，只是调用点用它表明「这里会和其它任务同时写」。
    pub fn load_shared(mods_dir: &Path) -> Self {
        Self::load(mods_dir)
    }

    pub fn save(&self) -> AppResult<()> {
        // 闸门只在「组装最终内容 + 写盘」这一段，不跨网络/读 vpk 的等待。
        // 中毒的锁（别的线程在锁里 panic）按空壳继续：宁可冒一点竞争，也别让
        // 一次无关 panic 把后面所有保存都变成「写 mods.json 失败」。
        let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let payload = if self.merge {
            let mut base = read_file(&self.path);
            for k in &self.removed {
                base.mods.remove(k);
                base.order.retain(|n| key(n) != *k);
            }
            for k in &self.dirty {
                if let Some(meta) = self.data.mods.get(k) {
                    base.mods.insert(k.clone(), meta.clone());
                }
            }
            if self.dirty_order {
                base.order = self.data.order.clone();
            }
            base
        } else {
            self.data.clone()
        };
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&payload)
            .map_err(|e| crate::error::AppError::other(format!("元数据序列化失败: {e}")))?;
        // 先写临时文件再改名：半路失败不会把 mods.json 留成半个 JSON。
        // 临时名带纳秒后缀——扫描、校验、改名可能同时各存一份，共用一个 `.tmp`
        // 会互相踩（Windows 上直接就是「拒绝访问」）。
        let tmp = self
            .path
            .with_extension(format!("json.{}.tmp", unique_suffix()));
        std::fs::write(&tmp, text)?;
        // 改名那一下如果撞上别人正开着这个文件，也会「拒绝访问」；短促重试几次
        // 比让界面弹「写 mods.json 失败」要好——这类竞争几百毫秒就过去了。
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
            "写 mods.json 失败：{}",
            last.map(|e| e.to_string()).unwrap_or_default()
        )))
    }

    pub fn meta(&self, name: &str) -> Option<&ModMeta> {
        self.data.mods.get(&key(name))
    }

    fn entry_mut(&mut self, name: &str) -> &mut ModMeta {
        let k = key(name);
        if self.merge {
            self.dirty.insert(k.clone());
            self.removed.remove(&k);
        }
        self.data.mods.entry(k).or_default()
    }

    /// 合并模式下标记「这个条目整条被改过」；非合并模式是空操作。
    fn mark_dirty(&mut self, name: &str) {
        if self.merge {
            let k = key(name);
            self.dirty.insert(k.clone());
            self.removed.remove(&k);
        }
    }

    fn mark_order_dirty(&mut self) {
        if self.merge {
            self.dirty_order = true;
        }
    }

    /// 自定义名称：`None` 或空白表示恢复原始名称。
    pub fn set_custom_title(&mut self, name: &str, title: Option<String>) {
        let value = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        self.entry_mut(name).custom_title = value;
    }

    pub fn set_workshop_id(&mut self, name: &str, id: Option<String>) {
        self.entry_mut(name).workshop_id = id;
    }

    pub fn set_workshop_title(&mut self, name: &str, title: Option<String>) {
        let value = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        self.entry_mut(name).workshop_title = value;
    }

    /// 工坊来源里还缺信息的 MOD（标题 / 发布时间 / 简介 / 标签），用于启动后补一次。
    pub fn workshop_mods_needing_meta(&self) -> Vec<(String, String)> {
        self.data
            .mods
            .iter()
            .filter_map(|(name, meta)| match &meta.workshop_id {
                Some(id)
                    if meta.workshop_title.is_none()
                        || meta.published_at.is_none()
                        || meta.workshop_description.is_none()
                        || meta.tags.is_empty() =>
                {
                    Some((name.clone(), id.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// 工坊标签：先合并去重再写回，避免 addoninfo 带来的同名标签重复。
    pub fn set_tags(&mut self, name: &str, tags: Vec<String>) {
        let entry = self.entry_mut(name);
        for tag in tags {
            let tag = tag.trim();
            if !tag.is_empty() && !entry.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                entry.tags.push(tag.to_string());
            }
        }
    }

    pub fn set_published_at(&mut self, name: &str, at: Option<u64>) {
        self.entry_mut(name).published_at = at;
    }

    pub fn set_workshop_updated(&mut self, name: &str, at: Option<u64>) {
        self.entry_mut(name).workshop_updated = at;
    }

    pub fn set_workshop_description(&mut self, name: &str, desc: Option<String>) {
        let value = desc
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        self.entry_mut(name).workshop_description = value;
    }

    /// 记下拆包分析，同时记下「这是按哪个文件状态算的」。
    ///
    /// 之后 `analysis_fresh()` 拿当前 size + mtime 一比就知道还能不能复用，
    /// 不必每次点开详情都把 VPK 目录树重新解一遍。
    pub fn set_analysis(&mut self, name: &str, analysis: ModAnalysis, size: u64, mtime: u64) {
        let entry = self.entry_mut(name);
        entry.analysis = Some(analysis);
        entry.analysis_size = Some(size);
        entry.analysis_mtime = Some(mtime);
    }

    /// 取出可复用的拆包分析：文件没变才给，变了返回 `None`（调用方重新算）。
    ///
    /// 老数据没有 `analysisSize`（早期只存了结果、没存基线），这里一律当不新鲜：
    /// 宁可多算一次把基线补上，也别拿旧版本的文件数糊弄人。
    pub fn analysis_fresh(&self, name: &str, size: u64, mtime: u64) -> Option<ModAnalysis> {
        let meta = self.meta(name)?;
        let analysis = meta.analysis.clone()?;
        if meta.analysis_size == Some(size) && meta.analysis_mtime == Some(mtime) {
            Some(analysis)
        } else {
            None
        }
    }

    /// 丢掉缓存的拆包分析（「校验」发现本地内容真的换了才调）。
    ///
    /// 分析结果是按内容算的：sha1 变了还留着旧的那份，详情里会显示上一个版本
    /// 的文件数、目录树，比空着更容易误导人。
    ///
    /// 新数据存在 `<MOD 目录>/meta.json` 里，这里只清库级的老记录。返回有没有
    /// 真清掉东西——调用方据此决定要不要写盘，1300 个 MOD 的校验不该每个都存一次。
    pub fn clear_analysis(&mut self, name: &str) -> bool {
        let k = key(name);
        let has = self.data.mods.get(&k).is_some_and(|meta| {
            meta.analysis.is_some() || meta.analysis_size.is_some() || meta.analysis_mtime.is_some()
        });
        if !has {
            return false;
        }
        self.mark_dirty(name);
        let meta = self.data.mods.get_mut(&k).expect("刚查过，一定有条目");
        meta.analysis = None;
        meta.analysis_size = None;
        meta.analysis_mtime = None;
        true
    }

    /// 优先级：数字越小越优先（0 最高）。
    pub fn rank(&self, name: &str) -> Option<usize> {
        let k = key(name);
        self.data.order.iter().position(|n| key(n) == k)
    }

    /// 用新的顺序覆盖 `order`；不在列表里的名字按原顺序追加在后面。
    pub fn reorder(&mut self, ordered: &[String]) {
        let mut next: Vec<String> = Vec::with_capacity(self.data.order.len());
        let mut seen = std::collections::BTreeSet::new();
        for name in ordered {
            if self.data.mods.contains_key(&key(name)) || !name.is_empty() {
                if seen.insert(key(name)) {
                    next.push(name.clone());
                }
            }
        }
        for name in &self.data.order {
            if seen.insert(key(name)) {
                next.push(name.clone());
            }
        }
        self.data.order = next;
        self.mark_order_dirty();
    }

    /// 按 `order` 排稳定序列：未登记的条目按原相对顺序排在后面。
    pub fn sort_names(&self, names: &[String]) -> Vec<String> {
        let mut ranked: Vec<(usize, String)> = names
            .iter()
            .map(|n| (self.rank(n).unwrap_or(usize::MAX), n.clone()))
            .collect();
        ranked.sort_by(|a, b| a.0.cmp(&b.0));
        ranked.into_iter().map(|(_, n)| n).collect()
    }

    /// 给还没排过位置的条目补一个（追加到末尾），返回有没有改动。
    ///
    /// 顺序表是「按需生成」的历史遗留：老库里只有用户动过的那几个有 rank，
    /// 其余全是 None——界面那一列就一堆「默认」，`addonlist.txt` 里也排不出来。
    /// 扫描时补全一次，从此全库都是 1..N 的完整顺序。
    pub fn complete_order(&mut self, names: &[String]) -> bool {
        let mut seen: std::collections::BTreeSet<String> =
            self.data.order.iter().map(|n| key(n)).collect();
        let mut changed = false;
        for name in names {
            if seen.insert(key(name)) {
                self.data.order.push(name.clone());
                changed = true;
            }
        }
        if changed {
            self.mark_order_dirty();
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
            let orig = self.data.order.clone();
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
            if kept != self.data.order {
                changed = true;
            }
            self.data.order = kept;
            self.mark_order_dirty();
        }
        changed
    }

    /// 删掉某个 MOD 的全部元数据（同时清 `mods` 与 `order`），返回是否命中。
    pub fn remove(&mut self, name: &str) -> bool {
        let k = key(name);
        let dropped = self.data.mods.remove(&k).is_some();
        let before = self.data.order.len();
        self.data.order.retain(|n| key(n) != k);
        if dropped || self.data.order.len() != before {
            self.mark_order_dirty();
            if self.merge {
                self.removed.insert(k.clone());
                self.dirty.remove(&k);
            }
        }
        dropped || self.data.order.len() != before
    }

    pub fn record_added(&mut self, name: &str) {
        let entry = self.entry_mut(name);
        if entry.added_at.is_none() {
            entry.added_at = Some(crate::l4d2::addons::now_millis());
        }
    }

    /// 把元数据合并进扫描结果。
    pub fn apply(&self, mods: &mut [ModEntry]) {
        for mod_entry in mods.iter_mut() {
            if let Some(meta) = self.meta(&mod_entry.file_name) {
                mod_entry.custom_title = meta.custom_title.clone();
                // 单条 MOD 文件夹里的 meta.json 优先级更高：库级记录里没有的字段
                // 不要拿 `None` 把它冲掉，否则搬过目录的 MOD 会丢工坊 id。
                if meta.workshop_id.is_some() {
                    mod_entry.workshop_id = meta.workshop_id.clone();
                }
                if meta.workshop_title.is_some() {
                    mod_entry.workshop_title = meta.workshop_title.clone();
                }
                if meta.published_at.is_some() {
                    mod_entry.published_at = meta.published_at;
                }
                if meta.workshop_description.is_some() {
                    mod_entry.workshop_description = meta.workshop_description.clone();
                }
                // 工坊标签和 addoninfo 里的合并（同一份可能在两边都有）
                for tag in &meta.tags {
                    let tag = tag.trim();
                    if !tag.is_empty() && !mod_entry.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
                    {
                        mod_entry.tags.push(tag.to_string());
                    }
                }
                if meta.workshop_updated.is_some() {
                    mod_entry.workshop_updated = meta.workshop_updated;
                }
                // 拆包分析现在跟着 MOD 走（`<MOD 目录>/meta.json`），这里只是老数据的
                // 兜底：扫描时 `finish_entry` 已经从 meta.json 填过就不要覆盖——库级
                // 那份可能是上一版留下的，比 meta.json 旧。
                if mod_entry.analysis.is_none() {
                    mod_entry.analysis = meta.analysis.clone();
                }
                // 自建库里下回来的工坊 mod 不在 workshop/ 目录下，
                // 光看路径判断不出来源，得靠下载时记下的 workshop_id
                if meta.workshop_id.is_some() {
                    mod_entry.is_workshop = true;
                }
            }
            mod_entry.priority_rank = self.rank(&mod_entry.file_name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_custom_title_and_order() {
        let dir = std::env::temp_dir().join("l4d2_meta_test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = MetaStore::load(&dir);

        store.set_custom_title("workshop/1.vpk", Some("  新名字  ".to_string()));
        store.set_workshop_id("workshop/1.vpk", Some("1".to_string()));
        store.set_custom_title("b.vpk", Some("".to_string()));
        assert_eq!(
            store.meta("WORKSHOP\\1.VPK").and_then(|m| m.custom_title.clone()),
            Some("新名字".to_string())
        );
        assert!(store.meta("b.vpk").and_then(|m| m.custom_title.clone()).is_none());

        store.reorder(&["b.vpk".to_string(), "workshop/1.vpk".to_string()]);
        assert_eq!(store.rank("b.vpk"), Some(0));
        assert_eq!(store.rank("workshop/1.vpk"), Some(1));
        assert_eq!(store.rank("missing.vpk"), None);

        store.save().unwrap();
        let reloaded = MetaStore::load(&dir);
        assert_eq!(reloaded.rank("b.vpk"), Some(0));
        assert_eq!(
            reloaded.meta("workshop/1.vpk").and_then(|m| m.workshop_id.clone()),
            Some("1".to_string())
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn coalesce_pulls_group_members_together() {
        let dir = std::env::temp_dir().join("l4d2_meta_coalesce_test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = MetaStore::load(&dir);

        // a b c d e；合集 = (d, b)
        store.reorder(&["a", "b", "c", "d", "e"].map(String::from).to_vec());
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
