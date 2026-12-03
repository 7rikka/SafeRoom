//! 落盘安全网：原子写 + 坏文件留档。
//!
//! 库里那几份 JSON（设置 / 清单 / 合集 / 顺序）是**唯一一份**数据，没有第二处可恢复：
//! 直接 `fs::write` 是「先截断、再写入」，进程在中间被杀（更新重启、任务管理器结束、
//! 断电）或者两个线程同时写，落地的就是一个半截文件。而这几个 store 的读取全是
//! `from_str(...).unwrap_or_default()`——半截 JSON 解析失败，用户看到的是「库列表 /
//! 清单 / 合集全没了」，还没有任何提示。
//!
//! 所以：
//! 1. 写一律走同目录临时文件 + `rename`（同一卷上是原子的），旧文件要么完整旧内容、
//!    要么完整新内容；
//! 2. 覆盖前把上一份留成 `.bak`，解析坏掉时用它兜底；
//! 3. 真坏了就把那份改名成 `.bad-<时间戳>` 留在原地，方便事后捞数据，也方便让用户
//!    在反馈里带上这个文件名。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 同目录临时文件 + `rename` 原子替换。
///
/// 为什么不写到系统临时目录：跨卷 `rename` 会退化成「复制 + 删除」，既慢又不原子。
/// 临时文件名带 pid 和纳秒，两个进程/线程同时写也不会互相踩。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let tmp = unique_sibling(path, "tmp");
    // 先写完再改名：中途失败只留下这个临时文件，目标文件一点没动
    if let Err(err) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// 上一份好数据的备份路径：`settings.json` → `settings.json.bak`。
///
/// 用追加而不是 `with_extension`：`with_extension("bak")` 会把 `settings.json`
/// 变成 `settings.bak`，和原来的文件名对不上，用户按名字找不回来。
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".bak");
    path.with_file_name(name)
}

/// 把一份坏文件改名留档，返回留档后的路径（失败返回 `None`，调用方只记日志）。
pub fn quarantine(path: &Path) -> Option<PathBuf> {
    let target = unique_sibling(path, "bad");
    match std::fs::rename(path, &target) {
        Ok(()) => Some(target),
        Err(err) => {
            crate::logs::warn(
                "fs",
                format!("坏文件留档失败（{}）：{err}", path.display()),
            );
            None
        }
    }
}

/// 读一份 JSON，坏了就走「留档 → 试备份 → 用兜底值」。
///
/// 这三个 store（设置 / 清单 / 合集）的共同点：文件是唯一一份数据，读取侧全是
/// `unwrap_or_default()`。一旦解析失败，静默回默认等于把数据「藏起来」，用户还以为
/// 自己被清空了。至少要做到：坏文件留档、备份能救回来、日志里说得清发生了什么。
pub fn read_json_or_recover<T, F>(path: &Path, tag: &str, fallback: F) -> T
where
    T: serde::de::DeserializeOwned,
    F: FnOnce() -> T,
{
    let Ok(text) = std::fs::read_to_string(path) else {
        return fallback();
    };
    match serde_json::from_str::<T>(&text) {
        Ok(parsed) => parsed,
        Err(err) => {
            crate::logs::warn(
                tag,
                format!("{} 解析失败（{err}），尝试用备份恢复", path.display()),
            );
            if let Some(broken) = quarantine(path) {
                crate::logs::warn(tag, format!("坏文件已留档：{}", broken.display()));
            }
            let backup = backup_path(path);
            match std::fs::read_to_string(&backup)
                .ok()
                .and_then(|text| serde_json::from_str::<T>(&text).ok())
            {
                Some(recovered) => {
                    crate::logs::info(tag, format!("已从备份恢复：{}", backup.display()));
                    recovered
                }
                None => fallback(),
            }
        }
    }
}

/// `<文件名>.<后缀>-<纳秒>`，必要时撞名就加序号。
fn unique_sibling(path: &Path, suffix: &str) -> PathBuf {
    let base = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut candidate = parent.join(format!("{base}.{suffix}-{}-{stamp}", std::process::id()));
    let mut index = 1u32;
    while candidate.exists() {
        candidate = parent.join(format!(
            "{base}.{suffix}-{}-{stamp}-{index}",
            std::process::id()
        ));
        index += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "saferoom-fsx-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn atomic_write_leaves_no_temp_file() {
        let dir = temp_dir("atomic");
        let path = dir.join("settings.json");
        write_atomic(&path, b"{\"a\":1}").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"a\":1}");
        // 覆盖写也不该留临时文件
        write_atomic(&path, b"{\"a\":2}").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"a\":2}");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "不该留下临时文件: {leftovers:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn backup_name_keeps_the_original_stem() {
        let path = Path::new("C:/x/settings.json");
        assert_eq!(backup_path(path), Path::new("C:/x/settings.json.bak"));
    }

    #[test]
    fn quarantine_moves_the_broken_file_aside() {
        let dir = temp_dir("bad");
        let path = dir.join("lists.json");
        std::fs::write(&path, "{ 半个").unwrap();
        let moved = quarantine(&path).expect("应该能留档");
        assert!(!path.exists());
        assert!(moved.exists());
        assert!(moved.to_string_lossy().contains(".bad-"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
