//! 工坊收藏（对应原版 `src-tauri/src/favorites.rs` + `src/composables/useFavorites.ts`）。
//!
//! 存的是快照不是 id 列表：标题、封面、订阅数、标签在收藏那一刻抄一份，离线也能看。
//! 文件放在配置目录 `favorites.json`（和 settings.json 并排），不进库。
//! 上限 [`MAX_ENTRIES`]：超了从最早收藏的开始丢。

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::data::config_dir;

const FILE: &str = "favorites.json";
const MAX_ENTRIES: usize = 2000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteItem {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub preview_url: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub subscriptions: u64,
    #[serde(default)]
    pub file_size: u64,
    /// 工坊侧的更新时间（秒；老数据里可能是毫秒，展示时做一次归一）
    #[serde(default)]
    pub time_updated: u64,
    #[serde(default)]
    pub is_collection: bool,
    /// 收藏时间（毫秒）：列表按它倒序
    #[serde(default)]
    pub added_at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct FavFile {
    #[serde(default)]
    items: Vec<FavoriteItem>,
}

fn path() -> PathBuf {
    config_dir().join(FILE)
}

fn load() -> Vec<FavoriteItem> {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|t| serde_json::from_str::<FavFile>(t.trim_start_matches('\u{feff}')).ok())
        .map(|f| f.items)
        .unwrap_or_default()
}

/// 先写临时文件再改名：写一半断电不会留下半个 JSON 把整份收藏废掉。
fn save(items: &[FavoriteItem]) {
    let p = path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = FavFile {
        items: items.to_vec(),
    };
    let Ok(text) = serde_json::to_string_pretty(&file) else {
        return;
    };
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn ordered(mut items: Vec<FavoriteItem>) -> Vec<FavoriteItem> {
    items.sort_by_key(|it| std::cmp::Reverse(it.added_at));
    items
}

/// 全部收藏，最近收的在前。
pub fn list() -> Vec<FavoriteItem> {
    ordered(load())
}

/// 收一条；已经收过的刷新快照但保留原来的收藏时间。返回操作后的整份列表。
pub fn add(item: FavoriteItem) -> Vec<FavoriteItem> {
    let id = item.id.trim().to_string();
    if id.is_empty() {
        return list();
    }
    let mut items = load();
    match items.iter().position(|it| it.id == id) {
        Some(index) => {
            let added_at = items[index].added_at;
            items[index] = FavoriteItem {
                id,
                added_at: if added_at == 0 { now_millis() } else { added_at },
                ..item
            };
        }
        None => items.push(FavoriteItem {
            id,
            added_at: now_millis(),
            ..item
        }),
    }
    items.sort_by_key(|it| std::cmp::Reverse(it.added_at));
    items.truncate(MAX_ENTRIES);
    save(&items);
    items
}

/// 取消收藏（幂等）。返回操作后的整份列表。
pub fn remove(id: &str) -> Vec<FavoriteItem> {
    let id = id.trim();
    let mut items = load();
    let before = items.len();
    items.retain(|it| it.id != id);
    if items.len() != before {
        save(&items);
    }
    ordered(items)
}

/// 展示用的更新时间毫秒：老数据存秒时乘 1000。
pub fn updated_ms(item: &FavoriteItem) -> u64 {
    if item.time_updated > 0 && item.time_updated < 100_000_000_000 {
        item.time_updated * 1000
    } else {
        item.time_updated
    }
}
