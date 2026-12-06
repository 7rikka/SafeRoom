//! 创意工坊收藏：把「看着不错但这次不想下」的物品记在本地，回头慢慢挑。
//!
//! 为什么要有它：工坊浏览页是**按排序翻的**，翻走了就再也找不回来；同一张卡点开
//! 解析页看完又得回列表重新翻。收藏就是给自己留个书签。
//!
//! **存的是快照，不是 id 列表**：标题、封面、订阅数、标签都在收藏那一刻抄一份。
//! 只存 id 的话，收藏页要么联网逐条重新查（一次十几条，且离线就白屏），要么
//! 只剩一串数字——两种都不能用。快照会随着再次收藏更新（见 `add`）。
//!
//! 文件放在**配置目录**（和 `settings.json` 并排），不进库：工坊页在没建库的时候
//! 也能用，收藏不该跟着库走、也不该因为换库消失。
//!
//! 上限 [`MAX_ENTRIES`]：收藏是人工点的，正常到不了几百条；真到了也只丢最老的，
//! 不封顶的话一天翻两千个物品点着点着就是一个几十兆的 JSON。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::logs;

const FILE: &str = "favorites.json";
/// 封顶条数：超了从**最早收藏**的开始丢
const MAX_ENTRIES: usize = 2000;

/// 一条收藏。字段全部是工坊列表 / 解析页能拿到的东西，够画一张卡片。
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
    /// 工坊侧的更新时间（秒），不是收藏时间
    #[serde(default)]
    pub time_updated: u64,
    #[serde(default)]
    pub is_collection: bool,
    /// 收藏时间（毫秒）：列表按它倒序，也就是「最近收的排前面」
    #[serde(default)]
    pub added_at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct FavFile {
    #[serde(default)]
    items: Vec<FavoriteItem>,
}

struct Store {
    path: Option<PathBuf>,
    file: FavFile,
}

static STORE: OnceLock<Mutex<Store>> = OnceLock::new();

/// 由 `AppState::new` 调用一次：记住配置目录并读出已有的收藏。
pub fn init(dir: &Path) {
    let _ = STORE.set(Mutex::new(Store {
        path: Some(dir.join(FILE)),
        file: load(&dir.join(FILE)),
    }));
}

fn lock() -> Option<MutexGuard<'static, Store>> {
    STORE.get()?.lock().ok()
}

fn load(path: &Path) -> FavFile {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(text.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

/// 先写临时文件再改名：写一半断电不会留下半个 JSON 把整份收藏废掉。
fn save(path: &Path, file: &FavFile) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(text) = serde_json::to_string_pretty(file) else {
        logs::warn("favorites", "收藏序列化失败".to_string());
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn ordered(items: &mut [FavoriteItem]) {
    // 新的在前：Reverse 让 sort_by_key 也能表达降序，不用手写比较函数
    items.sort_by_key(|item| std::cmp::Reverse(item.added_at));
}

/// 重新从磁盘读一遍。
///
/// 导入配置备份之后调用：内存里那份还是导入前的，不重读的话界面上的星标
/// 要等到下次启动才对得上（文件已经被覆盖了，两处状态是矛盾的）。
pub fn reload() {
    let Some(mut guard) = lock() else {
        return;
    };
    if let Some(path) = guard.path.clone() {
        guard.file = load(&path);
    }
}

/// 全部收藏，最近收的在前。
pub fn list() -> Vec<FavoriteItem> {
    let Some(guard) = lock() else {
        return Vec::new();
    };
    snapshot(&guard)
}

/// 收一条；已经收过的就把快照刷新一遍（标题会改、封面会换、订阅数会涨），
/// 但**保留原来的收藏时间**——重新点一下不该把它顶到列表最前面。
///
/// 返回刷新后的整份列表，前端直接用返回值覆盖本地状态，省一次往返。
pub fn add(item: FavoriteItem) -> Vec<FavoriteItem> {
    let Some(mut guard) = lock() else {
        return Vec::new();
    };
    let changed = upsert(&mut guard.file.items, item);
    if changed {
        if let Some(path) = guard.path.clone() {
            save(&path, &guard.file);
        }
    }
    // 注意：这里**不能**再调 `list()`——它要重新拿同一把锁，而 std 的 Mutex
    // 不可重入，等于当场死锁（表现是整条命令永远不返回，界面点了没反应）。
    snapshot(&guard)
}

/// 取消收藏；本来就没有也算成功（界面是幂等的开关，不该为此报错）。
pub fn remove(id: &str) -> Vec<FavoriteItem> {
    let Some(mut guard) = lock() else {
        return Vec::new();
    };
    if drop_id(&mut guard.file.items, id) {
        if let Some(path) = guard.path.clone() {
            save(&path, &guard.file);
        }
    }
    snapshot(&guard)
}

/// 从已持有的锁里拷一份排好序的副本（给上面几个已经拿着锁的函数用）。
fn snapshot(guard: &Store) -> Vec<FavoriteItem> {
    let mut items = guard.file.items.clone();
    ordered(&mut items);
    items
}

/* ---------------- 纯逻辑：不碰全局，单测直接打这里 ---------------- */

/// 收一条进列表；返回是否真的改动了什么（id 为空视为无效输入）。
fn upsert(items: &mut Vec<FavoriteItem>, item: FavoriteItem) -> bool {
    let id = item.id.trim().to_string();
    if id.is_empty() {
        return false;
    }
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
    // 超上限：先按时间排好再截断，留下最近收的那一批
    items.sort_by_key(|item| std::cmp::Reverse(item.added_at));
    items.truncate(MAX_ENTRIES);
    true
}

/// 按 id 删一条；返回是否删掉了。
fn drop_id(items: &mut Vec<FavoriteItem>, id: &str) -> bool {
    let id = id.trim();
    let before = items.len();
    items.retain(|it| it.id != id);
    items.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, title: &str) -> FavoriteItem {
        FavoriteItem {
            id: id.into(),
            title: title.into(),
            ..Default::default()
        }
    }

    #[test]
    fn upsert_keeps_one_row_and_refreshes_snapshot() {
        let mut items = Vec::new();
        assert!(upsert(&mut items, item("1", "旧标题")));
        let first_at = items[0].added_at;
        assert!(upsert(&mut items, item("1", "新标题")));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "新标题");
        // 收藏时间保留，重新点一下不把它顶到最前
        assert_eq!(items[0].added_at, first_at);
    }

    #[test]
    fn upsert_ignores_blank_id() {
        let mut items = Vec::new();
        assert!(!upsert(&mut items, item("  ", "x")));
        assert!(items.is_empty());
    }

    #[test]
    fn drop_id_is_idempotent() {
        let mut items = vec![item("2", "a")];
        assert!(!drop_id(&mut items, "404"));
        assert_eq!(items.len(), 1);
        assert!(drop_id(&mut items, "2"));
        assert!(items.is_empty());
    }
}
