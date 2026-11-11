//! 库内虚拟文件夹（分组）：`<库>/.saferoom/folders.json`。
//!
//! **只记归属，不移动文件。** 为什么不做真实子目录：
//!
//! - 游戏库是 `left4dead2/addons`，引擎只扫这个根目录和 `workshop/`。把 vpk 挪进
//!   `addons/我的武器/` 之后，程序里看着还在、`addonlist.txt` 也写着启用，但游戏
//!   根本不会加载——这种「静默失效」比不能分类难受得多。
//! - 自建库虽然可以随便建目录，但库分两种语义会让「文件夹」这个动作在两边表现不一致，
//!   用户没法形成稳定预期。
//!
//! 所以分组只是一层标签：`assign` 把 `fileName` 映射到 `folderId`，删文件夹只是把
//! 归属清掉，库里的 vpk 一个都不动。扫描是「顶层 + 一层子目录」，所以用户自己在
//! 资源管理器里建的目录（`myfolder/a.vpk`）仍然照旧出现在列表里，只是不受这里管。
//!
//! ```json
//! {
//!   "version": 1,
//!   "folders": [{ "id": "f1793800000000", "name": "武器", "createdAt": 1793800000000 }],
//!   "assign": { "workshop/123.vpk": "f1793800000000" }
//! }
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::mods_meta::state_dir;

pub const FOLDERS_FILE: &str = "folders.json";
/// 一个库最多多少个文件夹（再多侧栏就放不下了，也说明该用清单了）
pub const MAX_FOLDERS: usize = 200;

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 统一比对键：正斜杠 + 小写（与 `ModEntry.fileName` 的规范一致）
fn key(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub created_at: u64,
}

impl Default for Folder {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            created_at: 0,
        }
    }
}

/// 落盘结构。`assign` 的键是归一化后的 fileName。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FoldersFile {
    pub version: u32,
    pub folders: Vec<Folder>,
    pub assign: BTreeMap<String, String>,
}

pub struct FolderStore {
    path: PathBuf,
    data: FoldersFile,
}

impl FolderStore {
    pub fn load(mods_dir: &Path) -> Self {
        let path = state_dir(mods_dir).join(FOLDERS_FILE);
        let mut data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<FoldersFile>(&text).ok())
            .unwrap_or(FoldersFile {
                version: 1,
                folders: Vec::new(),
                assign: BTreeMap::new(),
            });
        if data.version == 0 {
            data.version = 1;
        }
        // 老版本可能留下指向已删文件夹的归属：读进来就清掉，别让 UI 拿到悬空 id
        let alive: std::collections::BTreeSet<String> =
            data.folders.iter().map(|f| f.id.clone()).collect();
        data.assign.retain(|_, folder| alive.contains(folder));
        Self { path, data }
    }

    pub fn save(&self) -> AppResult<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&self.data)
            .map_err(|e| AppError::other(format!("文件夹序列化失败: {e}")))?;
        std::fs::write(&self.path, text)?;
        Ok(())
    }

    pub fn snapshot(&self) -> FoldersFile {
        self.data.clone()
    }

    pub fn create(&mut self, name: &str) -> AppResult<Folder> {
        if self.data.folders.len() >= MAX_FOLDERS {
            return Err(AppError::other(format!("最多只能建 {MAX_FOLDERS} 个文件夹")));
        }
        let at = now_millis();
        // 毫秒会撞：同一毫秒连建两个会拿到同一个 id，之后重命名/删除全落在第一个上
        let mut id = format!("f{at}");
        let mut suffix = 0u32;
        while self.data.folders.iter().any(|f| f.id == id) {
            suffix += 1;
            id = format!("f{at}_{suffix}");
        }
        let folder = Folder {
            id,
            name: clean_name(name)?,
            created_at: at,
        };
        self.data.folders.push(folder.clone());
        Ok(folder)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> AppResult<()> {
        let next = clean_name(name)?;
        let folder = self
            .data
            .folders
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or_else(|| AppError::other("文件夹不存在，可能已被删除"))?;
        folder.name = next;
        Ok(())
    }

    /// 删文件夹 = 把归属清空，返回因此「回到根目录」的 MOD 数。库内文件不动。
    pub fn remove(&mut self, id: &str) -> AppResult<usize> {
        let before = self.data.folders.len();
        self.data.folders.retain(|f| f.id != id);
        if self.data.folders.len() == before {
            return Err(AppError::other("文件夹不存在，可能已被删除"));
        }
        let mut released = 0usize;
        self.data.assign.retain(|_, folder| {
            if folder == id {
                released += 1;
                false
            } else {
                true
            }
        });
        Ok(released)
    }

    /// 批量设置归属：`folder_id` 为 None 表示移回根目录（删掉映射）。
    /// 返回真正变化的条数（本来就是目标的那些不算）。
    pub fn assign(&mut self, files: &[String], folder_id: Option<&str>) -> AppResult<usize> {
        if let Some(folder) = folder_id {
            if !self.data.folders.iter().any(|f| f.id == folder) {
                return Err(AppError::other("文件夹不存在，可能已被删除"));
            }
        }
        let mut changed = 0usize;
        for file in files {
            let k = key(file);
            if k.is_empty() {
                continue;
            }
            match folder_id {
                Some(folder) => {
                    if self.data.assign.get(&k).map(String::as_str) != Some(folder) {
                        self.data.assign.insert(k, folder.to_string());
                        changed += 1;
                    }
                }
                None => {
                    if self.data.assign.remove(&k).is_some() {
                        changed += 1;
                    }
                }
            }
        }
        Ok(changed)
    }

    /// 某个 MOD 被删除时清掉它的归属（删文件后不该留悬空引用）。
    pub fn forget(&mut self, file: &str) -> bool {
        self.data.assign.remove(&key(file)).is_some()
    }
}

fn clean_name(name: &str) -> AppResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::other("文件夹名称不能为空"));
    }
    if trimmed.chars().count() > 30 {
        return Err(AppError::other("文件夹名称最多 30 个字"));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("l4d2_folders_{tag}_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn creates_renames_and_deletes_folders() {
        let dir = temp_dir("basic");
        let mut store = FolderStore::load(&dir);
        let a = store.create("  武器  ").unwrap();
        assert_eq!(a.name, "武器");
        assert!(store.create("  ").is_err(), "空名字要拒绝");

        store.rename(&a.id, "枪械").unwrap();
        assert_eq!(store.snapshot().folders[0].name, "枪械");

        // 同一毫秒连建两个也不能撞 id
        let b = store.create("角色").unwrap();
        assert_ne!(a.id, b.id);

        store.assign(&["a.vpk".into()], Some(&a.id)).unwrap();
        let released = store.remove(&a.id).unwrap();
        assert_eq!(released, 1);
        assert!(!store.snapshot().assign.contains_key("a.vpk"));
        assert!(store.remove(&a.id).is_err(), "删不存在的要报错");

        store.save().unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn assign_is_idempotent_and_case_insensitive() {
        let dir = temp_dir("assign");
        let mut store = FolderStore::load(&dir);
        let f = store.create("地图").unwrap();

        let n = store
            .assign(&["A.vpk".into(), "a.VPK".into(), "sub\\b.vpk".into()], Some(&f.id))
            .unwrap();
        assert_eq!(n, 2, "大小写与反斜杠视为同一个");

        // 再来一次没有变化
        assert_eq!(
            store.assign(&["a.vpk".into()], Some(&f.id)).unwrap(),
            0
        );

        // 移回根目录
        assert_eq!(store.assign(&["a.vpk".into()], None).unwrap(), 1);
        assert!(!store.snapshot().assign.contains_key("a.vpk"));
        // 已经在根目录的再移一次不算变化
        assert_eq!(store.assign(&["a.vpk".into()], None).unwrap(), 0);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dangling_assign_is_dropped_on_load() {
        let dir = temp_dir("dangling");
        let state = crate::mods_meta::state_dir(&dir);
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join(FOLDERS_FILE),
            r#"{"version":1,"folders":[],"assign":{"a.vpk":"gone"}}"#,
        )
        .unwrap();

        let store = FolderStore::load(&dir);
        assert!(
            store.snapshot().assign.is_empty(),
            "指向不存在文件夹的归属要在读盘时清掉"
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
