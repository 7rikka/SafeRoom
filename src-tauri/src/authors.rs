//! 作者名缓存：工坊物品 id → 作者昵称。
//!
//! 工坊下载下来的 vpk 大多没有 addoninfo（`addonauthor` 是空的），列表里就只剩
//! `2927231410.vpk` 这种文件名——那是工坊 id，不是作者。
//!
//! 昵称只有工坊网页（或 `profiles/<id64>/?xml=1`，限流极凶）才给，抓一次就存下来：
//! 浏览详情、解析工坊页、下载、补齐任务都往这里写，扫描与列表只读。
//!
//! 文件放在**当前库的 `.saferoom\author-cache.json`**（与 `mods.json` 并排）。
//! 缓存跟着库走：一个库的作者表只对这个库有用，换库没必要再读别人的那一份；
//! 库整个搬走/备份时作者名也跟着走。还没建库时（工坊页闲逛）退回到配置目录。
//!
//! 谁负责指路：`libraries::open`（按实际打开的库）和 `AppState::settings`
//! （按当前库）都会调 `bind`，所以扫库、下载、解析工坊都写到正确的库里。
//!
//! MOD 自己目录里的 `meta.json` 存的是作者 **SteamID64**（数字），昵称靠这份缓存
//! 翻译——工坊 id 与作者 id 都是稳定不变的，昵称会改。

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
    /// 当前缓存文件；`None` 表示还没 bind 过（此时只读不到任何东西）
    path: Option<PathBuf>,
    file: CacheFile,
}

/// 没有库时用的目录（配置目录，跟 `settings.json` 并排）
static DEFAULT_DIR: OnceLock<PathBuf> = OnceLock::new();
static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();

/// 由 `AppState::new` 调用一次：设置兜底目录并加载它。
pub fn init(dir: &Path) {
    let _ = DEFAULT_DIR.set(dir.to_path_buf());
    bind(dir);
}

/// 把缓存指到某个目录（通常是 `<库>/.saferoom`）。
///
/// 目录没变就什么都不做——下载线程、扫描、工坊抓取都会调它，不能每次都读一遍盘。
pub fn bind(dir: &Path) {
    let target = dir.join(FILE);
    let Some(mut guard) = lock() else { return };
    if guard.path.as_deref() == Some(target.as_path()) {
        return;
    }
    // 这个库还没有自己的缓存：把旧版本存在配置目录里的那份直接抄过来。
    // 不抄的话升级后 1000 多个 MOD 的作者名会集体消失，还得重新逐个抓（会被限流）。
    if !target.exists() {
        if let Some(fallback) = DEFAULT_DIR.get() {
            let legacy = fallback.join(FILE);
            if legacy != target {
                let seeded = load(&legacy);
                if !seeded.authors.is_empty() {
                    save(&target, &seeded);
                    logs::info(
                        "authors",
                        format!("作者缓存已迁入库内：{}（{} 条）", target.display(), seeded.authors.len()),
                    );
                }
            }
        }
    }
    guard.path = Some(target.clone());
    guard.file = load(&target);
    logs::info("authors", format!("作者缓存：{}", target.display()));
}

fn lock() -> Option<MutexGuard<'static, Cache>> {
    let cell = CACHE.get_or_init(|| {
        let mut cache = Cache {
            path: None,
            file: CacheFile::default(),
        };
        if let Some(dir) = DEFAULT_DIR.get() {
            let path = dir.join(FILE);
            cache.file = load(&path);
            cache.path = Some(path);
        }
        Mutex::new(cache)
    });
    // 锁坏了（前面某个线程 panic）就当没有缓存，不影响主流程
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
    let guard = lock()?;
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
    let Some(mut guard) = lock() else {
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
    // 没 bind 过目录（理论上只在初始化前）就只留内存
    if let Some(path) = guard.path.clone() {
        save(&path, &guard.file);
    }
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
    let Some(guard) = lock() else {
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
    lock()?.file.authors.get(&key).cloned()
}

/// 清空缓存，返回清掉的条数。
pub fn clear() -> usize {
    let Some(mut guard) = lock() else {
        return 0;
    };
    let removed = guard.file.authors.len();
    guard.file.authors.clear();
    if let Some(path) = guard.path.clone() {
        save(&path, &guard.file);
    }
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

    /// 作者缓存跟着库走：同一个 id 在两个库里可以有两个昵称，切换后各读各的。
    #[test]
    fn bind_switches_cache_file_with_library() {
        let a = temp_path("lib_a");
        let b = temp_path("lib_b");
        std::fs::write(&a, r#"{"authors":{"1":{"id":"1","name":"A库作者","at":1}}}"#).unwrap();
        std::fs::write(&b, r#"{"authors":{"1":{"id":"1","name":"B库作者","at":2}}}"#).unwrap();

        bind(a.parent().unwrap());
        assert_eq!(name("1").as_deref(), Some("A库作者"));
        bind(b.parent().unwrap());
        assert_eq!(name("1").as_deref(), Some("B库作者"));

        std::fs::remove_dir_all(a.parent().unwrap()).ok();
        std::fs::remove_dir_all(b.parent().unwrap()).ok();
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
