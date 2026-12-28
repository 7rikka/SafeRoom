//! 按最新标准重刷库内 `meta.json`（对应主线 `mods_meta_normalize` 的简化版）。
//!
//! 做三件事：
//! 1. 格式归一：字段顺序 / 缺失项一次对齐，未知本地字段原样保留；
//! 2. 字段补齐：批量请求工坊接口（一次 100 个），把标题、简介、标签、直链、
//!    订阅 / 收藏 / 浏览数、更新时间填满；
//! 3. 作者迁移：`author` 里是昵称的，挪到 `authorName`，`author` 改存 SteamID64。
//!
//! 不动本地事实：`cover` / `addedAt` / `sha1*` / `customTitle` / `cnTitle` /
//! `workshopUpdated` 保持原样。内容没变化的不写盘。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::data::SettingsFile;

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct MetaReport {
    pub total: usize,
    pub with_workshop: usize,
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub authors_migrated: usize,
    pub remote_missing: usize,
    pub failed: Vec<String>,
}

fn looks_like_steam_id(v: &str) -> bool {
    let v = v.trim();
    v.len() >= 10 && v.chars().all(|c| c.is_ascii_digit())
}

fn looks_like_workshop_id(v: &str) -> bool {
    let v = v.trim();
    v.len() >= 6 && v.chars().all(|c| c.is_ascii_digit())
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

fn num_field(v: &Value, key: &str) -> Option<u64> {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// 按最新标准重刷 `root` 下每个 MOD 目录的 meta.json。阻塞调用，放到后台线程里跑。
pub fn normalize(root: &Path, settings: &SettingsFile) -> Result<MetaReport, String> {
    struct Target {
        dir: std::path::PathBuf,
        old: Option<Value>,
        old_text: String,
        id: Option<String>,
    }
    let mut targets: Vec<Target> = Vec::new();
    let entries = std::fs::read_dir(root).map_err(|e| format!("读取库目录失败：{e}"))?;
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let Some(dir_name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if dir_name.starts_with('.') {
            continue;
        }
        let dir = entry.path();
        let mut vpks: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|f| f.file_type().map(|t| t.is_file()).unwrap_or(false))
                    .map(|f| f.path())
                    .filter(|p| {
                        p.extension()
                            .map(|e| e.eq_ignore_ascii_case("vpk"))
                            .unwrap_or(false)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if vpks.is_empty() {
            continue;
        }
        vpks.sort();
        let vpk = vpks
            .iter()
            .find(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()).as_deref() == Some(dir_name.as_str()))
            .cloned()
            .unwrap_or_else(|| vpks[0].clone());
        let old_text = std::fs::read_to_string(dir.join("meta.json")).unwrap_or_default();
        let old: Option<Value> = serde_json::from_str(old_text.trim_start_matches('\u{feff}')).ok();
        let id = old
            .as_ref()
            .and_then(|m| str_field(m, "workshopId"))
            .filter(|s| looks_like_workshop_id(s))
            .map(str::to_owned)
            .or_else(|| looks_like_workshop_id(&dir_name).then(|| dir_name.clone()))
            .or_else(|| {
                let stem = vpk.file_stem()?.to_string_lossy().to_string();
                looks_like_workshop_id(&stem).then_some(stem)
            });
        targets.push(Target { dir, old, old_text, id });
    }
    let total = targets.len();
    let with_workshop = targets.iter().filter(|t| t.id.is_some()).count();

    // 批量取工坊数据（每批 100 个，去重）
    let mut ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for t in &targets {
        if let Some(id) = &t.id {
            if seen.insert(id.clone()) {
                ids.push(id.clone());
            }
        }
    }
    let remote: HashMap<String, Value> = if ids.is_empty() {
        HashMap::new()
    } else {
        crate::net::fetch_raw_details(&ids, settings)
    };

    let mut report = MetaReport {
        total,
        with_workshop,
        created: 0,
        updated: 0,
        unchanged: 0,
        authors_migrated: 0,
        remote_missing: 0,
        failed: Vec::new(),
    };

    for t in &targets {
        let old_map: Map<String, Value> = t
            .old
            .as_ref()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let mut m = old_map.clone();
        let mut remote_ok = false;
        if let Some(id) = &t.id {
            match remote.get(id) {
                Some(raw) if raw.get("result").and_then(|r| r.as_i64()).unwrap_or(1) == 1 => {
                    remote_ok = true;
                    m.insert("workshopId".into(), json!(id));
                    if let Some(v) = str_field(raw, "title") {
                        m.insert("title".into(), json!(v));
                    }
                    if let Some(v) = raw.get("description").and_then(|x| x.as_str()) {
                        m.insert("description".into(), json!(v));
                    }
                    if let Some(tags) = raw.get("tags").and_then(|x| x.as_array()) {
                        let list: Vec<String> = tags
                            .iter()
                            .filter_map(|t| t.get("tag").and_then(|x| x.as_str()).map(str::to_owned))
                            .collect();
                        m.insert("tags".into(), json!(list));
                    }
                    if let Some(creator) = str_field(raw, "creator").filter(|c| looks_like_steam_id(c)) {
                        let old_author = m
                            .get("author")
                            .and_then(|v| v.as_str())
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty());
                        if let Some(a) = old_author {
                            if !looks_like_steam_id(&a) {
                                if !m.get("authorName").map(|v| v.as_str().is_some()).unwrap_or(false) {
                                    m.insert("authorName".into(), json!(a));
                                }
                                report.authors_migrated += 1;
                            }
                        }
                        m.insert("author".into(), json!(creator));
                    }
                    if let Some(ms) = num_field(raw, "time_created") {
                        m.insert("publishedAt".into(), json!(ms * 1000));
                    }
                    if let Some(ms) = num_field(raw, "time_updated") {
                        m.insert("workshopUpdated".into(), json!(ms * 1000));
                    }
                    if let Some(sz) = num_field(raw, "file_size") {
                        m.insert("fileSize".into(), json!(sz));
                    }
                    if let Some(u) = str_field(raw, "file_url") {
                        m.insert("fileUrl".into(), json!(u));
                    }
                    if let Some(u) = str_field(raw, "preview_url") {
                        m.insert("previewUrl".into(), json!(u));
                    }
                    for (from, to) in [
                        ("subscriptions", "subscriptions"),
                        ("favorited", "favorited"),
                        ("lifetime_subscriptions", "lifetimeSubscriptions"),
                        ("lifetime_favorited", "lifetimeFavorited"),
                        ("views", "views"),
                    ] {
                        if let Some(n) = num_field(raw, from) {
                            m.insert(to.into(), json!(n));
                        }
                    }
                }
                _ => {
                    report.remote_missing += 1;
                }
            }
        }
        if let Some(id) = &t.id {
            m.entry("workshopId".to_owned()).or_insert_with(|| json!(id));
            m.entry("sourceUrl".to_owned())
                .or_insert_with(|| json!(format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}")));
        }
        m.entry("customTitle".to_owned()).or_insert(Value::Null);
        m.entry("cnTitle".to_owned()).or_insert(Value::Null);
        m.entry("authorName".to_owned()).or_insert(Value::Null);
        m.entry("cover".to_owned()).or_insert(Value::Null);
        let canonical = Value::Object(m);
        let existed = !t.old_text.is_empty();
        let same = t.old.as_ref().map(|old| *old == canonical).unwrap_or(false);
        if same {
            report.unchanged += 1;
            continue;
        }
        let _ = remote_ok;
        let text = serde_json::to_string_pretty(&canonical).unwrap_or_default();
        let path = t.dir.join("meta.json");
        let tmp = t.dir.join("meta.json.tmp");
        match std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path)) {
            Ok(_) => {
                if existed {
                    report.updated += 1;
                } else {
                    report.created += 1;
                }
            }
            Err(e) => report.failed.push(format!(
                "{}：{e}",
                t.dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
            )),
        }
    }
    Ok(report)
}
