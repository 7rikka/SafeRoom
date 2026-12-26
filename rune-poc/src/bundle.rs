//! 配置备份：把配置目录里的六份 JSON 打成一个包（这里用单文件 JSON 容器，
//! 不依赖 zip），或者反过来从包里还原。只认白名单里的文件名，不让外部文件
//! 决定往磁盘写哪儿。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

pub const ENTRIES: [(&str, &str, &str); 6] = [
    (
        "settings.json",
        "设置",
        "外观与皮肤、字号、库列表、代理、下载参数、启动参数——换机器时最要紧的就是这一份",
    ),
    (
        "downloads.json",
        "下载记录",
        "排队中和已完成的工坊任务。恢复后不用重新订阅一遍，历史也还在",
    ),
    (
        "favorites.json",
        "工坊收藏",
        "收藏时抄下的标题、封面与订阅数快照，和库无关",
    ),
    (
        "author-cache.json",
        "作者昵称缓存",
        "作者 SteamID64 → 昵称。丢了也能用，只是要重新去工坊网页抓一遍",
    ),
    ("cdn-ips.json", "CDN 优选 IP", "上次测速挑出来的下载节点"),
    ("netstat.json", "流量统计", "按日累计的下载流量。纯记录，不影响任何功能"),
];

pub struct BundleFile {
    pub name: String,
    pub title: &'static str,
    pub note: &'static str,
    pub exists: bool,
    pub size: u64,
}

pub fn list() -> Vec<BundleFile> {
    let dir = crate::data::config_dir();
    ENTRIES
        .iter()
        .map(|(name, title, note)| {
            let meta = std::fs::metadata(dir.join(name)).ok();
            BundleFile {
                name: (*name).to_owned(),
                title,
                note,
                exists: meta.is_some(),
                size: meta.map(|m| m.len()).unwrap_or(0),
            }
        })
        .collect()
}

pub fn backup_dir() -> PathBuf {
    crate::data::config_dir().join("backups")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn stamp(ms: u64) -> String {
    // 仅供文件名排序用：UTC 日期时间，简单由毫秒换算
    let secs = ms / 1000;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // 1970-01-01 起的天数 → 公历日期（Howard Hinnant 算法）
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}{mo:02}{d:02}-{h:02}{m:02}{s:02}")
}

/// 导出：把本地存在且勾中的白名单文件打进一个 JSON 容器，默认写到配置目录 `backups/` 下。
/// 返回 `(文件路径, 条目数, 总字节, 不存在的项)`。
pub fn export(dest: Option<&Path>) -> Result<(PathBuf, usize, u64, Vec<String>), String> {
    let all: Vec<String> = list()
        .into_iter()
        .filter(|f| f.exists)
        .map(|f| f.name)
        .collect();
    export_selected(dest, &all)
}

/// 按勾选的文件名导出；没勾中的文件跳过，不存在的记进 `missing`。
pub fn export_selected(
    dest: Option<&Path>,
    picked: &[String],
) -> Result<(PathBuf, usize, u64, Vec<String>), String> {
    let dir = crate::data::config_dir();
    let mut files = serde_json::Map::new();
    let mut missing: Vec<String> = Vec::new();
    let mut count = 0usize;
    let mut bytes = 0u64;
    for (name, title, _) in ENTRIES {
        if !picked.iter().any(|p| p == name) {
            continue;
        }
        match std::fs::read_to_string(dir.join(name)) {
            Ok(text) if !text.trim().is_empty() => {
                bytes += text.len() as u64;
                count += 1;
                files.insert(name.to_owned(), json!({ "title": title, "text": text }));
            }
            _ => missing.push((*name).to_owned()),
        }
    }
    if count == 0 {
        return Err("没有勾选任何可导出的配置文件".to_owned());
    }
    let now = now_ms();
    let path = match dest {
        Some(p) => p.to_path_buf(),
        None => backup_dir().join(format!("saferoom-config-{}.json", stamp(now))),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建备份目录失败：{e}"))?;
    }
    let body = json!({
        "kind": "saferoom-config-bundle",
        "version": 1,
        "exportedAt": now,
        "files": files,
    });
    let text = serde_json::to_string_pretty(&body).map_err(|e| format!("序列化失败：{e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写入备份失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("保存备份失败：{e}"))?;
    Ok((path, count, bytes, missing))
}

/// 读一份备份包，列出里面认得的配置项（带大小）与不认识的条目。
pub fn inspect(path: &Path) -> Result<(Vec<BundleFile>, Vec<String>), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("读取备份文件失败：{e}"))?;
    let root: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("备份文件格式不对：{e}"))?;
    if root.get("kind").and_then(|v| v.as_str()) != Some("saferoom-config-bundle") {
        return Err("这不是本程序导出的配置备份文件".to_owned());
    }
    let files = root
        .get("files")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "备份文件里没有 files".to_owned())?;
    let mut entries = Vec::new();
    let mut others = Vec::new();
    for (key, val) in files {
        let Some(content) = val.get("text").and_then(|v| v.as_str()) else {
            others.push(key.clone());
            continue;
        };
        if let Some((name, title, note)) = ENTRIES.iter().find(|(n, _, _)| *n == key) {
            entries.push(BundleFile {
                name: (*name).to_owned(),
                title,
                note,
                exists: true,
                size: content.len() as u64,
            });
        } else {
            others.push(key.clone());
        }
    }
    // 按 ENTRIES 顺序排列
    entries.sort_by_key(|e| ENTRIES.iter().position(|(n, _, _)| *n == e.name).unwrap_or(99));
    others.sort();
    Ok((entries, others))
}

/// 导入：从容器文件还原勾选的白名单配置（先原样备份现有文件再覆盖）。
/// 返回 `(恢复的文件名列表, 覆盖前留下的 .bak 份数)`。
pub fn import_selected(path: &Path, picked: &[String]) -> Result<(Vec<String>, usize), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("读取备份文件失败：{e}"))?;
    let root: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("备份文件格式不对：{e}"))?;
    if root.get("kind").and_then(|v| v.as_str()) != Some("saferoom-config-bundle") {
        return Err("这不是本程序导出的配置备份文件".to_owned());
    }
    let files = root
        .get("files")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "备份文件里没有 files".to_owned())?;
    let dir = crate::data::config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建配置目录失败：{e}"))?;
    let mut names: Vec<String> = Vec::new();
    let mut backup = 0usize;
    for (name, _, _) in ENTRIES {
        if !picked.iter().any(|p| p == name) {
            continue;
        }
        let Some(entry) = files.get(name) else { continue };
        let Some(content) = entry.get("text").and_then(|v| v.as_str()) else {
            continue;
        };
        // 覆盖前留一份当前文件的副本，导错还能手动找回
        let current = dir.join(name);
        if current.exists() {
            if std::fs::copy(&current, dir.join(format!("{name}.before-import.bak"))).is_ok() {
                backup += 1;
            }
        }
        let tmp = dir.join(format!("{name}.tmp"));
        std::fs::write(&tmp, content).map_err(|e| format!("写入 {name} 失败：{e}"))?;
        std::fs::rename(&tmp, &current).map_err(|e| format!("替换 {name} 失败：{e}"))?;
        names.push((*name).to_owned());
    }
    if names.is_empty() {
        return Err("备份文件里没有勾选任何本程序认识的配置项".to_owned());
    }
    Ok((names, backup))
}

/// 导入：从容器文件还原白名单内的全部配置（先原样备份现有文件再覆盖）。
/// 返回 `(恢复条数, 覆盖的文件名列表)`。
pub fn import(path: &Path) -> Result<(usize, Vec<String>), String> {
    let (entries, _) = inspect(path)?;
    let picked: Vec<String> = entries.into_iter().map(|e| e.name).collect();
    let (names, _) = import_selected(path, &picked)?;
    Ok((names.len(), names))
}

/// 备份目录下已有的备份文件（新的在前）：`(路径, 文件名, 大小, 修改时间 ms)`。
pub fn exports() -> Vec<(PathBuf, String, u64, u64)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(backup_dir()) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().map(|e| e.eq_ignore_ascii_case("json")).unwrap_or(false) {
            let meta = entry.metadata().ok();
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let mtime = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            out.push((p, name, size, mtime));
        }
    }
    out.sort_by(|a, b| b.3.cmp(&a.3));
    out
}
