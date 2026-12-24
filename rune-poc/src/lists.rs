//! 库内 MOD 清单：`<库>/.saferoom/lists.json`（格式与主线 `src-tauri/src/lists.rs` 一致）。
//!
//! 每个清单只记录文件名引用，不复制、不移动 VPK 本体；应用清单 = 启用清单内的 MOD、
//! 关闭清单外的 MOD（对应主线 `apply_preset`）。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::data::ModItem;

pub const MAX_MODS_PER_LIST: usize = 200;
pub const MAX_LISTS: usize = 100;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ListItem {
    /// 相对库目录的文件名（正斜杠），与 `ModItem.key` 一致
    pub file: String,
    /// 加入清单时的显示名（自定义名 / 工坊标题 / 原始标题）
    pub title: Option<String>,
    pub workshop_id: Option<String>,
    pub group_id: Option<String>,
    pub group_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModList {
    pub id: String,
    pub name: String,
    pub mods: Vec<ListItem>,
    pub created_at: u64,
    pub updated_at: u64,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ListsFile {
    version: u32,
    lists: Vec<ModList>,
}

fn file_path(root: &Path) -> PathBuf {
    root.join(".saferoom").join("lists.json")
}

fn norm(k: &str) -> String {
    k.replace('\\', "/").to_ascii_lowercase()
}

pub fn load(root: &Path) -> Vec<ModList> {
    std::fs::read_to_string(file_path(root))
        .ok()
        .and_then(|t| serde_json::from_str::<ListsFile>(&t).ok())
        .map(|f| f.lists)
        .unwrap_or_default()
}

pub fn save(root: &Path, lists: &[ModList]) -> Result<(), String> {
    let p = file_path(root);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let data = ListsFile {
        version: 1,
        lists: lists.to_vec(),
    };
    let text = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写入清单失败：{e}"))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("替换 lists.json 失败：{e}"))
}

pub fn new_id(now: u64) -> String {
    format!("l{now}")
}

/// 把库里的一个 MOD 转成清单条目
pub fn item_of_mod(m: &ModItem) -> ListItem {
    ListItem {
        file: m.key.replace('\\', "/"),
        title: Some(m.custom_title.clone().unwrap_or_else(|| m.title.clone())),
        workshop_id: if m.workshop_id.is_empty() {
            None
        } else {
            Some(m.workshop_id.clone())
        },
        group_id: None,
        group_name: None,
    }
}

/// 新建清单（`items` 可空：先建一个空清单再往里加）
pub fn create(lists: &mut Vec<ModList>, name: &str, items: Vec<ListItem>, now: u64) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("清单名称不能为空".to_owned());
    }
    if lists.len() >= MAX_LISTS {
        return Err(format!("一个库最多 {MAX_LISTS} 个清单"));
    }
    if lists.iter().any(|l| l.name == name) {
        return Err(format!("已经有叫「{name}」的清单了"));
    }
    let mut uniq: Vec<ListItem> = Vec::new();
    for it in items {
        if uniq.len() >= MAX_MODS_PER_LIST {
            break;
        }
        if !uniq.iter().any(|x| norm(&x.file) == norm(&it.file)) {
            uniq.push(it);
        }
    }
    let id = new_id(now);
    lists.push(ModList {
        id: id.clone(),
        name: name.to_owned(),
        mods: uniq,
        created_at: now,
        updated_at: now,
        note: None,
    });
    Ok(id)
}

/// 往清单里追加条目（已存在的跳过），返回实际加入的数量
pub fn add_items(list: &mut ModList, items: Vec<ListItem>, now: u64) -> usize {
    let mut added = 0usize;
    for it in items {
        if list.mods.len() >= MAX_MODS_PER_LIST {
            break;
        }
        if list.mods.iter().any(|x| norm(&x.file) == norm(&it.file)) {
            continue;
        }
        list.mods.push(it);
        added += 1;
    }
    if added > 0 {
        list.updated_at = now;
    }
    added
}

/// 移出清单中的一个条目
pub fn remove_item(list: &mut ModList, file: &str, now: u64) -> bool {
    let before = list.mods.len();
    let target = norm(file);
    list.mods.retain(|x| norm(&x.file) != target);
    if list.mods.len() != before {
        list.updated_at = now;
        true
    } else {
        false
    }
}
