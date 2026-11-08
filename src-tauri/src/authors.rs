//! 作者名缓存：工坊物品 id → 作者昵称，全局复用。
//!
//! 工坊下载下来的 vpk 大多没有 addoninfo（`addonauthor` 是空的），列表里就只剩
//! `2927231410.vpk` 这种文件名——那是工坊 id，不是作者。
//!
//! 昵称只有工坊网页（或 `profiles/<id64>/?xml=1`，限流极凶）才给，抓一次就存下来：
//! 浏览详情、解析工坊页、下载、补齐任务都往这里写，扫描与列表只读。
//!
//! 文件放在 `%APPDATA%\<标识>\author-cache.json`，跟 `settings.json` 并排——
//! 「谁做的这个物品」是关于工坊的事实，不属于某个库：换库、换游戏目录、重装都还在。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::logs;

const FILE: &str = "author-cache.json";
/// 上限：工坊 id 无限增长，缓存必须封顶（4000 条约 300 KB）。
/// 超了先丢最久没更新的那条——昵称几乎不会变，丢掉的代价只是回头再抓一次。
const MAX_ENTRIES: usize = 4000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorEntry {
    /// 工坊物品 id（纯数字字符串）
    pub id: String,
    pub name: String,
    /// 写入时间（毫秒），调试面板按它倒序
    pub at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CacheFile {
    #[serde(default)]
    authors: BTreeMap<String, AuthorEntry>,
}

struct Cache {
    file: CacheFile,
    path: PathBuf,
}

static DIR: OnceLock<PathBuf> = OnceLock::new();
static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();

/// 由 `AppState::new` 调用一次，指定缓存文件所在目录（与 `settings.json` 同目录）。
pub fn init(dir: &Path) {
    let _ = DIR.set(dir.to_path_buf());
}

fn cache_path() -> PathBuf {
    DIR.get()
        .cloned()
        .unwrap_or_else(std::env::temp_dir)
        .join(FILE)
}

/// 取全局缓存。锁坏了（前面某个线程 panic）就当没有缓存，不影响主流程。
fn cache() -> Option<MutexGuard<'static, Cache>> {
    let cell = CACHE.get_or_init(|| {
        let path = cache_path();
        Mutex::new(Cache {
            file: load(&path),
            path,
        })
    });
    cell.lock().ok()
}

fn load(path: &Path) -> CacheFile {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(text.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

/// 先写临时文件再改名：写一半断电也不会留下半个 JSON 把缓存整体废掉。
fn save(path: &Path, file: &CacheFile) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(text) = serde_json::to_string_pretty(file) else {
        logs::warn("authors", "作者缓存序列化失败".to_string());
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

fn key(id: &str) -> String {
    id.trim().to_string()
}

/// 查昵称。没有就返回 `None`——调用方自己决定退回文件名还是留空。
pub fn name(id: &str) -> Option<String> {
    let key = key(id);
    if key.is_empty() {
        return None;
    }
    let guard = cache()?;
    guard.file.authors.get(&key).map(|e| e.name.clone())
}

/// 记一条。昵称没变时不写盘（`fetch` 每次解析都会走这里，别每次都碰磁盘）。
///
/// 返回 true 表示这次真的新增/更新了，调用方可以据此通知界面。
pub fn remember(id: &str, name: &str) -> bool {
    let key = key(id);
    let name = name.trim();
    if key.is_empty() || name.is_empty() {
        return false;
    }
    let Some(mut guard) = cache() else {
        return false;
    };
    if let Some(existing) = guard.file.authors.get(&key) {
        if existing.name == name {
            return false;
        }
    }
    guard.file.authors.insert(
        key.clone(),
        AuthorEntry {
            id: key.clone(),
            name: name.to_string(),
            at: now_millis(),
        },
    );
    prune(&mut guard.file.authors);
    let path = guard.path.clone();
    save(&path, &guard.file);
    logs::info("authors", format!("作者缓存：{key} → {name}"));
    true
}

/// 超上限时按写入时间丢最旧的。
fn prune(map: &mut BTreeMap<String, AuthorEntry>) {
    if map.len() <= MAX_ENTRIES {
        return;
    }
    let mut by_age: Vec<(String, u64)> = map.iter().map(|(k, v)| (k.clone(), v.at)).collect();
    by_age.sort_by_key(|(_, at)| *at);
    for (id, _) in by_age.into_iter().take(map.len() - MAX_ENTRIES) {
        map.remove(&id);
    }
}

/// 全部条目，新的在前（调试面板直接铺这个）。
pub fn all() -> Vec<AuthorEntry> {
    let Some(guard) = cache() else {
        return Vec::new();
    };
    let mut list: Vec<AuthorEntry> = guard.file.authors.values().cloned().collect();
    list.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.id.cmp(&b.id)));
    list
}

/// 单条查回来（补齐任务要把「这次补到了什么」回给前端）。
pub fn entry(id: &str) -> Option<AuthorEntry> {
    let key = key(id);
    if key.is_empty() {
        return None;
    }
    cache()?.file.authors.get(&key).cloned()
}

/// 清空缓存，返回清掉的条数。
pub fn clear() -> usize {
    let Some(mut guard) = cache() else {
        return 0;
    };
    let removed = guard.file.authors.len();
    guard.file.authors.clear();
    let path = guard.path.clone();
    save(&path, &guard.file);
    if removed > 0 {
        logs::info("authors", format!("作者缓存已清空（{removed} 条）"));
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("saferoom_authors_{tag}_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(FILE)
    }

    fn entry(id: &str, at: u64) -> AuthorEntry {
        AuthorEntry {
            id: id.to_string(),
            name: format!("作者{id}"),
            at,
        }
    }

    #[test]
    fn saves_and_loads_roundtrip() {
        let path = temp_path("roundtrip");
        let mut file = CacheFile::default();
        file.authors.insert("2927231410".into(), entry("2927231410", 1));

        save(&path, &file);
        let back = load(&path);
        assert_eq!(back.authors.len(), 1);
        assert_eq!(back.authors["2927231410"].name, "作者2927231410");

        // 文件坏了不该把整个缓存搞崩，读成空表就行
        std::fs::write(&path, "{ 半个 JSON").unwrap();
        assert!(load(&path).authors.is_empty());

        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn prune_drops_oldest_first() {
        let mut map: BTreeMap<String, AuthorEntry> = BTreeMap::new();
        for i in 0..(MAX_ENTRIES + 3) {
            let id = format!("{}", 1000 + i);
            map.insert(id.clone(), entry(&id, i as u64));
        }
        prune(&mut map);
        assert_eq!(map.len(), MAX_ENTRIES);
        // 最早写入的三条被丢掉，最新的还在
        assert!(!map.contains_key("1000"));
        assert!(!map.contains_key("1002"));
        assert!(map.contains_key("1003"));
        assert!(map.contains_key(&format!("{}", 1000 + MAX_ENTRIES + 2)));
    }

    #[test]
    fn blank_id_or_name_is_ignored() {
        // 只验证入参过滤，不碰全局单例（同一进程只能 init 一次目录）
        assert!(key("  ").is_empty());
        let key = key(" 2927231410 ");
        assert_eq!(key, "2927231410");
    }
}
