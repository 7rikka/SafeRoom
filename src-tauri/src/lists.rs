//! 库内 MOD 清单：`<库>/.saferoom/lists.json`。
//!
//! 一个库可以有任意多个清单（「战役必装」「对抗服务器用」…），每个清单只记录
//! **文件名引用**，不复制、不移动 vpk 本体。所以：
//! - 从清单里删掉一个 MOD，库里的文件还在，只是不再属于这个清单；
//! - 同一个 MOD 可以同时出现在多个清单里；
//! - 清单可以导出成一段短码（前端拿去生成二维码），朋友扫码导入即可照着装。
//!
//! ```json
//! {
//!   "version": 1,
//!   "lists": [
//!     {
//!       "id": "l1793800000000",
//!       "name": "战役必装",
//!       "mods": [
//!         { "file": "a.vpk", "title": "AK47 换弹动作重制", "workshopId": null }
//!       ]
//!     }
//!   ]
//! }
//! ```
//!
//! 每条都带 `title` / `workshopId`：分享出去时对方库里没有这些文件，光有文件名
//! 是没法照着装的，得能显示「缺哪个 MOD」。
//!
//! **合集**（分包地图那类）整组进清单时，同组的条目共享 `groupId` / `groupName`，
//! 并且在 `mods` 里是连续的一段。清单本身仍然是一条条文件引用（应用 / 推送 / 校验
//! 都按文件名走，不用认识合集），带 group 字段只是让界面能把它们显示成一块、
//! 整块移动 / 整块移除，不至于把一整套分包地图拆散。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::mods_meta::state_dir;

pub const LISTS_FILE: &str = "lists.json";
/// 单个清单最多装多少个 MOD（防手抖，也保证分享码短到能塞进二维码）
pub const MAX_MODS_PER_LIST: usize = 200;
/// 一个库最多多少个清单
pub const MAX_LISTS: usize = 100;

/// 清单的「读-改-写」串行闸口。
///
/// 每次操作都是 `load → 改 → save`，两个命令同时跑会互相看不见对方的改动：一个新建、
/// 一个改名，后落盘的把前一个整份覆盖掉。这把锁罩住整段（只包含本地文件读写，
/// 不跨网络），代价可以忽略。
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// 拿写闸口。调用方在**整个**读改写过程里持有它，出了作用域自动放开。
pub fn write_guard() -> std::sync::MutexGuard<'static, ()> {
    // 上一个持有者 panic 了也不该让清单永久写不进去：恢复被毒化的锁继续用
    WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 清单里的一项：只记引用 + 展示用的元信息。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ListItem {
    /// 相对库目录的文件名（正斜杠），和 `ModEntry.fileName` 一致
    pub file: String,
    /// 加入清单时的显示名（自定义名 / 工坊标题 / 原始标题）
    pub title: Option<String>,
    /// 工坊 id，方便「对方库里没有时」直接照着下
    pub workshop_id: Option<String>,
    /// 所属合集（清单内的归组 id）。`None` = 单独加进来的，不属于任何合集
    pub group_id: Option<String>,
    /// 合集名快照：库里那个合集被删了 / 换了名字，清单这边还能显示原来的
    pub group_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModList {
    pub id: String,
    pub name: String,
    pub mods: Vec<ListItem>,
    pub created_at: u64,
    pub updated_at: u64,
    /// 备注（从分享码导入时记一句来源）
    pub note: Option<String>,
}

impl Default for ModList {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            mods: Vec::new(),
            created_at: 0,
            updated_at: 0,
            note: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ListsFile {
    pub version: u32,
    pub lists: Vec<ModList>,
}

impl Default for ListsFile {
    fn default() -> Self {
        Self {
            version: 1,
            lists: Vec::new(),
        }
    }
}

pub struct ListStore {
    path: PathBuf,
    data: ListsFile,
}

/// 统一比对键：正斜杠 + 小写（和扫描出来的 `fileName` 一致）
fn key(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl ListStore {
    pub fn load(mods_dir: &Path) -> Self {
        let path = state_dir(mods_dir).join(LISTS_FILE);
        let data = crate::fsx::read_json_or_recover::<ListsFile, _>(&path, "lists", Default::default);
        Self { path, data }
    }

    /// 落盘：备份上一份 → 原子替换。
    pub fn save(&self) -> AppResult<()> {
        let text = serde_json::to_string_pretty(&self.data)
            .map_err(|e| AppError::other(format!("清单序列化失败: {e}")))?;
        if let Ok(current) = std::fs::read_to_string(&self.path) {
            if serde_json::from_str::<ListsFile>(&current).is_ok() {
                let _ = crate::fsx::write_atomic(
                    &crate::fsx::backup_path(&self.path),
                    current.as_bytes(),
                );
            }
        }
        crate::fsx::write_atomic(&self.path, text.as_bytes())?;
        Ok(())
    }

    pub fn all(&self) -> &[ModList] {
        &self.data.lists
    }

    pub fn get(&self, id: &str) -> Option<&ModList> {
        self.data.lists.iter().find(|l| l.id == id)
    }

    fn position(&self, id: &str) -> AppResult<usize> {
        self.data
            .lists
            .iter()
            .position(|l| l.id == id)
            .ok_or_else(|| AppError::other("清单不存在，可能已被删除"))
    }

    pub fn create(&mut self, name: &str) -> AppResult<ModList> {
        if self.data.lists.len() >= MAX_LISTS {
            return Err(AppError::other(format!("最多只能建 {MAX_LISTS} 个清单")));
        }
        let at = now_millis();
        // 毫秒时间戳会撞：同一毫秒连建两个清单会拿到同一个 id，
        // 之后 add_mods / rename 全落在第一份上，第二份永远是空的。
        let mut id = format!("l{at}");
        let mut suffix = 0u32;
        while self.data.lists.iter().any(|l| l.id == id) {
            suffix += 1;
            id = format!("l{at}_{suffix}");
        }
        let item = ModList {
            id,
            name: clean_name(name)?,
            mods: Vec::new(),
            created_at: at,
            updated_at: at,
            note: None,
        };
        self.data.lists.push(item.clone());
        Ok(item)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> AppResult<()> {
        let next = clean_name(name)?;
        let index = self.position(id)?;
        self.data.lists[index].name = next;
        self.data.lists[index].updated_at = now_millis();
        Ok(())
    }

    /// 删清单只删这份「引用列表」，库里的 vpk 一个都不动。
    pub fn remove(&mut self, id: &str) -> AppResult<()> {
        let index = self.position(id)?;
        self.data.lists.remove(index);
        Ok(())
    }

    /// 整体覆盖清单内容（去重、保持给定顺序）。
    pub fn set_mods(&mut self, id: &str, items: Vec<ListItem>) -> AppResult<()> {
        let index = self.position(id)?;
        let next = normalize(items);
        if next.len() > MAX_MODS_PER_LIST {
            return Err(AppError::other(format!(
                "一个清单最多 {MAX_MODS_PER_LIST} 个 MOD"
            )));
        }
        self.data.lists[index].mods = next;
        self.data.lists[index].updated_at = now_millis();
        Ok(())
    }

    /// 追加（已在清单里的自动跳过），返回真正新增的条数。
    pub fn add_mods(&mut self, id: &str, items: Vec<ListItem>) -> AppResult<usize> {
        let index = self.position(id)?;
        let mut seen: std::collections::BTreeSet<String> =
            self.data.lists[index].mods.iter().map(|m| key(&m.file)).collect();
        let mut added = 0usize;
        for item in normalize(items) {
            if seen.insert(key(&item.file)) {
                self.data.lists[index].mods.push(item);
                added += 1;
            }
        }
        if self.data.lists[index].mods.len() > MAX_MODS_PER_LIST {
            return Err(AppError::other(format!(
                "一个清单最多 {MAX_MODS_PER_LIST} 个 MOD"
            )));
        }
        if added > 0 {
            self.data.lists[index].updated_at = now_millis();
        }
        Ok(added)
    }

    pub fn remove_mod(&mut self, id: &str, file: &str) -> AppResult<()> {
        let index = self.position(id)?;
        let target = key(file);
        self.data.lists[index].mods.retain(|m| key(&m.file) != target);
        self.data.lists[index].updated_at = now_millis();
        Ok(())
    }

    /// 一次摘掉多个文件（整块移除一个合集），返回真正删掉的条数。
    pub fn remove_mods(&mut self, id: &str, files: &[String]) -> AppResult<usize> {
        let index = self.position(id)?;
        let targets: std::collections::BTreeSet<String> = files.iter().map(|f| key(f)).collect();
        let before = self.data.lists[index].mods.len();
        self.data.lists[index]
            .mods
            .retain(|m| !targets.contains(&key(&m.file)));
        let removed = before - self.data.lists[index].mods.len();
        if removed > 0 {
            self.data.lists[index].updated_at = now_millis();
        }
        Ok(removed)
    }

    /// 按给定顺序重排清单内容（清单内的「加载优先级」）。
    ///
    /// `files` 里没提到的条目**不会丢**：按原来的相对顺序补在末尾。
    /// 前端只发个顺序数组，漏掉一两条（比如另一处刚好删了）也不至于把清单打散。
    pub fn reorder(&mut self, id: &str, files: &[String]) -> AppResult<()> {
        let index = self.position(id)?;
        let current = std::mem::take(&mut self.data.lists[index].mods);

        // 记住原顺序，后面的"漏项补齐"要靠它
        let old_order: Vec<String> = current.iter().map(|m| key(&m.file)).collect();
        let mut by_key: std::collections::HashMap<String, ListItem> = current
            .into_iter()
            .map(|item| (key(&item.file), item))
            .collect();

        let mut next: Vec<ListItem> = Vec::with_capacity(by_key.len());
        for file in files {
            if let Some(item) = by_key.remove(&key(file)) {
                next.push(item);
            }
        }
        for old in old_order {
            if let Some(item) = by_key.remove(&old) {
                next.push(item);
            }
        }

        self.data.lists[index].mods = next;
        self.data.lists[index].updated_at = now_millis();
        Ok(())
    }
}

/// 去掉空文件名、按文件名去重，保持首次出现的顺序。
fn normalize(items: Vec<ListItem>) -> Vec<ListItem> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());
    for mut item in items {
        item.file = item.file.trim().replace('\\', "/");
        if item.file.is_empty() {
            continue;
        }
        if seen.insert(key(&item.file)) {
            item.title = item
                .title
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            item.workshop_id = item
                .workshop_id
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            item.group_id = item
                .group_id
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            // 没有 groupId 就不留孤零零的 groupName，否则界面会以为它属于某个合集
            item.group_name = match (&item.group_id, item.group_name) {
                (Some(_), Some(name)) => Some(name.trim().to_string()).filter(|t| !t.is_empty()),
                _ => None,
            };
            out.push(item);
        }
    }
    out
}

fn clean_name(name: &str) -> AppResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::other("清单名称不能为空"));
    }
    if trimmed.chars().count() > 40 {
        return Err(AppError::other("清单名称最多 40 个字"));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("l4d2_lists_{tag}_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn item(file: &str, title: &str) -> ListItem {
        ListItem {
            file: file.to_string(),
            title: Some(title.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn keeps_group_fields_and_drops_orphan_names() {
        let dir = temp_dir("group");
        let mut store = ListStore::load(&dir);
        let created = store.create("合集清单").unwrap();
        let id = created.id.clone();

        let mut a = item("g/1.vpk", "A");
        a.group_id = Some(" g1 ".to_string());
        a.group_name = Some("  死亡中心  ".to_string());
        let mut b = item("g/2.vpk", "B");
        b.group_id = Some("g1".to_string());
        b.group_name = Some("死亡中心".to_string());
        // 只有 groupName 没有 groupId：不认，免得界面以为它属于某个合集
        let mut orphan = item("c.vpk", "C");
        orphan.group_name = Some("野合集".to_string());

        store.add_mods(&id, vec![a, b, orphan]).unwrap();
        let mods = &store.get(&id).unwrap().mods;
        assert_eq!(mods[0].group_id.as_deref(), Some("g1"));
        assert_eq!(mods[0].group_name.as_deref(), Some("死亡中心"));
        assert_eq!(mods[1].group_id.as_deref(), Some("g1"));
        assert!(mods[2].group_id.is_none() && mods[2].group_name.is_none());

        // 整块移除
        let removed = store
            .remove_mods(&id, &["g/1.vpk".to_string(), "g\\2.vpk".to_string()])
            .unwrap();
        assert_eq!(removed, 2);
        assert_eq!(store.get(&id).unwrap().mods.len(), 1);

        store.save().unwrap();
        let reloaded = ListStore::load(&dir);
        assert_eq!(reloaded.get(&id).unwrap().mods[0].file, "c.vpk");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn creates_renames_and_deletes_lists() {
        let dir = temp_dir("basic");
        let mut store = ListStore::load(&dir);
        assert!(store.all().is_empty());

        let created = store.create("  战役必装  ").unwrap();
        assert_eq!(created.name, "战役必装");
        assert_eq!(store.all().len(), 1);

        store.rename(&created.id, "日常").unwrap();
        assert_eq!(store.get(&created.id).unwrap().name, "日常");

        assert!(store.create("   ").is_err(), "空名字要拒绝");

        store.remove(&created.id).unwrap();
        assert!(store.all().is_empty());
        assert!(store.remove(&created.id).is_err(), "删不存在的清单要报错");

        store.save().unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn add_remove_mods_dedupes_and_persists() {
        let dir = temp_dir("mods");
        let mut store = ListStore::load(&dir);
        let created = store.create("测试").unwrap();
        let id = created.id.clone();

        let added = store
            .add_mods(
                &id,
                vec![
                    item("a.vpk", "A"),
                    item("A.VPK", "A 重复"), // 大小写不同视为同一个
                    item("workshop/1.vpk", "GZ"),
                ],
            )
            .unwrap();
        assert_eq!(added, 2);

        store.remove_mod(&id, "workshop\\1.vpk").unwrap();
        let mods = &store.get(&id).unwrap().mods;
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].file, "a.vpk");

        store
            .set_mods(&id, vec![item("b.vpk", "B"), item("a.vpk", "A"), item("b.vpk", "B")])
            .unwrap();
        let files: Vec<String> = store
            .get(&id)
            .unwrap()
            .mods
            .iter()
            .map(|m| m.file.clone())
            .collect();
        assert_eq!(files, vec!["b.vpk".to_string(), "a.vpk".to_string()]);

        store.save().unwrap();
        let reloaded = ListStore::load(&dir);
        assert_eq!(reloaded.all().len(), 1);
        assert_eq!(reloaded.all()[0].mods.len(), 2);
        assert_eq!(reloaded.all()[0].mods[0].title.as_deref(), Some("B"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reorder_keeps_unsent_items_at_the_end() {
        let dir = temp_dir("reorder");
        let mut store = ListStore::load(&dir);
        let created = store.create("顺序").unwrap();
        let id = created.id.clone();
        store
            .add_mods(
                &id,
                vec![item("a.vpk", "A"), item("b.vpk", "B"), item("c.vpk", "C")],
            )
            .unwrap();

        // 只发了 c 和 a：b 没提到，必须补在末尾而不是消失
        store
            .reorder(&id, &["c.vpk".to_string(), "a.vpk".to_string()])
            .unwrap();
        let files: Vec<String> = store
            .get(&id)
            .unwrap()
            .mods
            .iter()
            .map(|m| m.file.clone())
            .collect();
        assert_eq!(files, vec!["c.vpk", "a.vpk", "b.vpk"]);

        // 大小写 + 反斜杠也要认
        store
            .reorder(&id, &["B.VPK".to_string(), "A.vpk".to_string(), "c.vpk".to_string()])
            .unwrap();
        let files: Vec<String> = store
            .get(&id)
            .unwrap()
            .mods
            .iter()
            .map(|m| m.file.clone())
            .collect();
        assert_eq!(files, vec!["b.vpk", "a.vpk", "c.vpk"]);

        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "saferoom_lists_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// lists.json 被写坏时，靠 `.bak` 把清单捞回来（否则用户看到的就是「清单全没了」）。
    #[test]
    fn corrupt_file_recovers_from_backup() {
        let dir = temp_dir("recover");
        let mut store = ListStore::load(&dir);
        store.create("战役必装").unwrap();
        store.save().unwrap();
        // 第二次保存会把上一份（含一份清单）留成 .bak
        store.create("对抗服").unwrap();
        store.save().unwrap();

        let path = state_dir(&dir).join(LISTS_FILE);
        std::fs::write(&path, "{ \"version\": 1, \"lists\": [").unwrap();
        let recovered = ListStore::load(&dir);
        assert_eq!(recovered.all().len(), 1, "应从备份恢复出上一份");
        assert_eq!(recovered.all()[0].name, "战役必装");

        let quarantined = std::fs::read_dir(state_dir(&dir))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".bad-"))
            .count();
        assert_eq!(quarantined, 1, "坏文件应该被改名留档");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 原子写的直接结果：落盘后读回来永远是完整 JSON
    #[test]
    fn save_is_atomic_and_parseable() {
        let dir = temp_dir("atomic");
        let mut store = ListStore::load(&dir);
        store.create("a").unwrap();
        store.save().unwrap();
        let path = state_dir(&dir).join(LISTS_FILE);
        let text = std::fs::read_to_string(&path).unwrap();
        let _: ListsFile = serde_json::from_str(&text).expect("写出来的必须能解析");
        std::fs::remove_dir_all(&dir).ok();
    }
}
