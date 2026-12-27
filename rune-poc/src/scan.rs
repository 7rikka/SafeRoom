//! 扫描 MOD 库（对应原版 `l4d2::addons::scan_with` 的轻量版）。
//!
//! 扫库根与一级子目录里的 `.vpk`，写 `<库>/.saferoom/scan-cache.json`（原版同格式），
//! 复用未变化条目的缓存；新文件 / 变动的文件读 VPK 里的 `addoninfo.txt` 与同目录
//! `meta.json`，并识别封面。启用状态以 `<库>/.saferoom/state.json` 为准。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Map, Value, json};

pub struct ScanOutcome {
    pub total: usize,
    pub enabled: usize,
    pub warnings: Vec<String>,
    pub elapsed_ms: u128,
    pub from_cache: usize,
}

struct Candidate {
    rel: String,
    abs: PathBuf,
    size: u64,
    mtime: u64,
    /// 按魔数认出的压缩包格式；VPK 为 None
    archive: Option<crate::archive::ArchiveKind>,
}

/// 扫描候选判断：VPK 或魔数确认为压缩包才收进 MOD 列表。
fn candidate_kind(path: &Path, name: &str) -> Option<Option<crate::archive::ArchiveKind>> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".vpk") {
        return Some(crate::archive::sniff(path));
    }
    if crate::archive::ArchiveKind::EXTS
        .iter()
        .any(|ext| lower.ends_with(&format!(".{ext}")))
    {
        return crate::archive::sniff(path).map(Some);
    }
    None
}

fn mtime_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn scan_candidates(root: &Path) -> Vec<Candidate> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_file() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Some(archive) = candidate_kind(&path, &name) else {
                continue;
            };
            let Ok(meta) = entry.metadata() else { continue };
            out.push(Candidate {
                rel: name,
                abs: path,
                size: meta.len(),
                mtime: mtime_ms(&meta),
                archive,
            });
        } else if ft.is_dir() {
            let Some(dir_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if dir_name.starts_with('.') {
                continue;
            }
            let Ok(files) = std::fs::read_dir(&path) else {
                continue;
            };
            for file in files.flatten() {
                let Ok(fft) = file.file_type() else { continue };
                if !fft.is_file() {
                    continue;
                }
                let Some(name) = file.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if name.starts_with('.') {
                    continue;
                }
                let Some(archive) = candidate_kind(&file.path(), &name) else {
                    continue;
                };
                let Ok(meta) = file.metadata() else { continue };
                out.push(Candidate {
                    rel: format!("{dir_name}/{name}"),
                    abs: file.path(),
                    size: meta.len(),
                    mtime: mtime_ms(&meta),
                    archive,
                });
            }
        }
    }
    out.sort_by(|a, b| a.rel.to_lowercase().cmp(&b.rel.to_lowercase()));
    out
}

/// 解出文本：UTF-16 LE BOM / UTF-8（去 BOM），坏字节按替换字符处理
fn decode_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(body).into_owned()
}

fn addoninfo_entry(vpk: &crate::vpk::Vpk) -> Option<&crate::vpk::VpkEntry> {
    let mut nested = None;
    for e in &vpk.entries {
        if e.path.eq_ignore_ascii_case("addoninfo.txt") {
            return Some(e);
        }
        if nested.is_none() && e.path.eq_ignore_ascii_case("scripts/addoninfo.txt") {
            nested = Some(e);
        }
    }
    nested.or_else(|| {
        vpk.entries
            .iter()
            .find(|e| e.path.to_ascii_lowercase().ends_with("/addoninfo.txt"))
    })
}

/// 从 addoninfo.txt 抽出一行里的一个 token：引号串或裸词；没有则 `None`
fn next_token(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start();
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix('"') {
        let mut out = String::new();
        let mut idx = 0;
        let bytes = rest.as_bytes();
        while idx < bytes.len() {
            if bytes[idx] == b'"' {
                return Some((out, &rest[idx + 1..]));
            }
            let ch = rest[idx..].chars().next()?;
            out.push(ch);
            idx += ch.len_utf8();
        }
        return Some((out, ""));
    }
    let end = s
        .find(|c: char| c.is_whitespace() || c == '{' || c == '}' || c == '"')
        .unwrap_or(s.len());
    if end == 0 {
        return None;
    }
    Some((s[..end].to_owned(), &s[end..]))
}

/// 解析 addoninfo.txt 的 `键 值` 对（键统一小写；忽略注释与花括号行）
fn parse_kv(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with('{') || line.starts_with('}')
        {
            continue;
        }
        let Some((key, rest)) = next_token(line) else {
            continue;
        };
        let key_low = key.trim().to_ascii_lowercase();
        if key_low.is_empty() || key_low.starts_with('}') {
            continue;
        }
        let rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with("//") {
            continue;
        }
        let Some((val, _)) = next_token(rest) else {
            continue;
        };
        let val = val.trim().to_owned();
        if !val.is_empty() {
            map.entry(key_low).or_insert(val);
        }
    }
    map
}

fn first_kv(kv: &HashMap<String, String>, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(v) = kv.get(*k) {
            let t = v.trim();
            if !t.is_empty() {
                return Some(t.to_owned());
            }
        }
    }
    None
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

fn find_cover(dir: &Path, stem: &str, wid: Option<&str>) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let Some(n) = e.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let low = n.to_ascii_lowercase();
            let is_img = low.ends_with(".jpg")
                || low.ends_with(".jpeg")
                || low.ends_with(".png")
                || low.ends_with(".gif");
            if is_img && !low.starts_with('.') {
                names.push(n);
            }
        }
    }
    names.sort();
    // 与 vpk 同名 / 工坊 id 同名 / addonimage.*
    for n in &names {
        let low = n.to_ascii_lowercase();
        if low == format!("{}.jpg", stem.to_ascii_lowercase())
            || low == format!("{}.png", stem.to_ascii_lowercase())
        {
            return Some(n.clone());
        }
    }
    if let Some(w) = wid.filter(|w| !w.is_empty()) {
        for n in &names {
            let low = n.to_ascii_lowercase();
            if low == format!("{}.jpg", w.to_ascii_lowercase())
                || low == format!("{}.png", w.to_ascii_lowercase())
            {
                return Some(n.clone());
            }
        }
    }
    for n in &names {
        if n.to_ascii_lowercase().starts_with("addonimage.") {
            return Some(n.clone());
        }
    }
    names.into_iter().next()
}

fn build_entry(c: &Candidate, root: &Path, enabled: bool, warnings: &mut Vec<String>) -> Value {
    let abs_str = c.abs.to_string_lossy().to_string();
    let stem = c
        .abs
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("mod")
        .to_owned();
    let mod_dir = c.abs.parent().unwrap_or(root);
    let own_dir = mod_dir != root;

    let mut meta_json: Option<Value> = None;
    if own_dir {
        if let Ok(text) = std::fs::read_to_string(mod_dir.join("meta.json")) {
            meta_json = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok();
        }
    }

    let mut title: Option<String> = None;
    let mut author: Option<String> = None;
    let mut version: Option<String> = None;
    let mut description: Option<String> = None;
    let mut tags: Vec<String> = Vec::new();
    let content_tags: Vec<String> = Vec::new();
    let mut valid = true;
    let mut parse_error: Option<String> = None;

    if c.archive.is_none() {
    match crate::vpk::parse(&c.abs) {
        Ok(vpk) => {
            if let Some(e) = addoninfo_entry(&vpk) {
                match vpk.read_entry(e) {
                    Ok(bytes) => {
                        let kv = parse_kv(&decode_text(&bytes));
                        title = first_kv(&kv, &["addontitle", "title"]);
                        author = first_kv(&kv, &["addonauthor", "author"]);
                        version = first_kv(&kv, &["addonversion", "version"]);
                        description = first_kv(
                            &kv,
                            &["addondesc", "addondescription", "description", "desc"],
                        )
                        .map(|d| normalize_ws(&d));
                        if let Some(raw) = first_kv(&kv, &["addontag", "addontags", "tags"]) {
                            tags = raw
                                .split([',', ';', '|'])
                                .map(|t| t.trim().to_owned())
                                .filter(|t| !t.is_empty())
                                .collect();
                        }
                    }
                    Err(err) => {
                        warnings.push(format!("{}：读 addoninfo.txt 失败：{err}", c.rel));
                    }
                }
            }
        }
        Err(err) => {
            valid = false;
            parse_error = Some(err.clone());
            warnings.push(format!("{}：{err}", c.rel));
        }
    }
    }

    // meta.json（工坊下载时写入）：补工坊标题 / 作者 / 工坊 id / 封面名
    let mut workshop_id: Option<String> = None;
    let mut workshop_title: Option<String> = None;
    let mut workshop_desc: Option<String> = None;
    let mut custom_title: Option<String> = None;
    let mut cover: Option<String> = None;
    let mut is_workshop = false;
    let mut published_at: Option<u64> = None;
    let mut workshop_updated: Option<u64> = None;
    let mut filename: Option<String> = None;
    if let Some(m) = &meta_json {
        let s = |k: &str| {
            m.get(k)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        custom_title = s("customTitle");
        workshop_id = s("workshopId");
        workshop_title = s("title");
        workshop_desc = s("description");
        author = s("authorName").or(author);
        cover = s("cover");
        filename = s("filename");
        published_at = m.get("publishedAt").and_then(|v| v.as_u64());
        workshop_updated = m.get("workshopUpdated").and_then(|v| v.as_u64());
        if let Some(arr) = m.get("tags").and_then(|v| v.as_array()) {
            if tags.is_empty() {
                tags = arr
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
            }
        }
        if workshop_id.is_some() || !workshop_title.as_deref().unwrap_or("").is_empty() {
            is_workshop = true;
        }
    }
    if workshop_id.is_none() && all_digits(&stem) {
        workshop_id = Some(stem.clone());
        is_workshop = true;
    }
    if workshop_id.is_none() && own_dir {
        if let Some(dir_name) = mod_dir.file_name().and_then(|s| s.to_str()) {
            if all_digits(dir_name) {
                workshop_id = Some(dir_name.to_owned());
                is_workshop = true;
            }
        }
    }

    // 封面：meta.cover 优先，其次目录里的同名图 / addonimage.*
    let cover_name = if let Some(c0) = cover.clone() {
        if mod_dir.join(&c0).is_file() {
            Some(c0)
        } else {
            find_cover(mod_dir, &stem, workshop_id.as_deref())
        }
    } else {
        find_cover(mod_dir, &stem, workshop_id.as_deref())
    };
    let has_image = cover_name.is_some();

    json!({
        "fileName": c.rel,
        "absPath": abs_str,
        "title": title.unwrap_or_else(|| stem.clone()),
        "customTitle": custom_title,
        "workshopId": workshop_id,
        "workshopTitle": workshop_title,
        "requiredItems": [],
        "cnTitle": null,
        "publishedAt": published_at,
        "workshopDescription": workshop_desc,
        "priorityRank": null,
        "analysis": null,
        "filename": filename,
        "author": author,
        "version": version,
        "tags": tags,
        "contentTags": content_tags,
        "description": description,
        "enabled": if c.archive.is_some() { false } else { enabled },
        "archive": c.archive.map(|k| k.ext()),
        "sizeBytes": c.size,
        "modifiedAt": c.mtime,
        "hasImage": has_image,
        "isWorkshop": is_workshop,
        "valid": valid,
        "parseError": parse_error,
        "sha1": null,
        "workshopUpdated": workshop_updated,
        "groupId": null,
        "versions": 1,
    })
}

fn read_enabled(root: &Path) -> HashMap<String, bool> {
    let mut map = HashMap::new();
    let p = root.join(".saferoom").join("state.json");
    let Ok(text) = std::fs::read_to_string(p) else {
        return map;
    };
    let Ok(v) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
        return map;
    };
    if let Some(obj) = v.get("enabled").and_then(|e| e.as_object()) {
        for (k, val) in obj {
            if let Some(b) = val.as_bool() {
                map.insert(k.clone(), b);
            }
        }
    }
    map
}

fn read_order(root: &Path) -> Vec<String> {
    let p = root.join(".saferoom").join("order.json");
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| {
            v.get("order").and_then(|o| o.as_array()).map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写入 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("替换 {} 失败：{e}", path.display()))
}

pub fn scan(root: &Path) -> Result<ScanOutcome, String> {
    let started = Instant::now();
    let state_dir = root.join(".saferoom");
    std::fs::create_dir_all(&state_dir).map_err(|e| format!("无法创建状态目录：{e}"))?;
    let cache_path = state_dir.join("scan-cache.json");

    let mut root_json: Value = std::fs::read_to_string(&cache_path)
        .ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .filter(|v: &Value| v.is_object())
        .unwrap_or_else(|| json!({ "version": 20, "entries": {} }));
    let old_entries: Map<String, Value> = root_json
        .get("entries")
        .and_then(|e| e.as_object())
        .cloned()
        .unwrap_or_default();

    let enabled_map = read_enabled(root);
    let candidates = scan_candidates(root);
    let mut new_entries: BTreeMap<String, Value> = BTreeMap::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut enabled_count = 0usize;
    let mut from_cache = 0usize;

    for c in &candidates {
        let state_enabled = enabled_map.get(&c.rel).copied();
        if let Some(rec) = old_entries.get(&c.rel) {
            let same_size = rec.get("size").and_then(|v| v.as_u64()) == Some(c.size);
            let same_mtime = rec.get("mtime").and_then(|v| v.as_u64()) == Some(c.mtime);
            let has_entry = rec.get("entry").map(|e| e.is_object()).unwrap_or(false);
            let is_archive = rec["entry"]["archive"].as_str().is_some();
            if same_size && same_mtime && has_entry {
                let mut rec = rec.clone();
                let prev = rec["entry"]["enabled"].as_bool().unwrap_or(false);
                let en = !is_archive && state_enabled.unwrap_or(prev);
                rec["entry"]["enabled"] = json!(en);
                if en {
                    enabled_count += 1;
                }
                new_entries.insert(c.rel.clone(), rec);
                from_cache += 1;
                continue;
            }
        }
        let en = c.archive.is_none() && state_enabled.unwrap_or(false);
        if en {
            enabled_count += 1;
        }
        let entry = build_entry(c, root, en, &mut warnings);
        let cover_name = {
            let mod_dir = c.abs.parent().unwrap_or(root);
            let stem = c.abs.file_stem().and_then(|s| s.to_str()).unwrap_or("mod");
            let wid = entry.get("workshopId").and_then(|v| v.as_str());
            let has_image = entry.get("hasImage").and_then(|v| v.as_bool()).unwrap_or(false);
            if has_image {
                find_cover(mod_dir, stem, wid)
            } else {
                None
            }
        };
        new_entries.insert(
            c.rel.clone(),
            json!({
                "size": c.size,
                "mtime": c.mtime,
                "coverName": cover_name,
                "entry": entry,
            }),
        );
    }

    let entries_val = Value::Object(new_entries.into_iter().collect());
    root_json["version"] = json!(20);
    root_json["entries"] = entries_val;
    let text = serde_json::to_string(&root_json).map_err(|e| e.to_string())?;
    write_atomic(&cache_path, &text)?;

    // 加载顺序对账：保留旧顺序里还在的，新文件补到末尾
    let names: Vec<String> = root_json["entries"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let mut order: Vec<String> = read_order(root)
        .into_iter()
        .filter(|k| names.iter().any(|n| n == k))
        .collect();
    for n in &names {
        if !order.iter().any(|k| k == n) {
            order.push(n.clone());
        }
    }
    if let Ok(order_text) = serde_json::to_string_pretty(&json!({ "order": order })) {
        let _ = write_atomic(&state_dir.join("order.json"), &order_text);
    }

    Ok(ScanOutcome {
        total: candidates.len(),
        enabled: enabled_count,
        warnings,
        elapsed_ms: started.elapsed().as_millis(),
        from_cache,
    })
}
