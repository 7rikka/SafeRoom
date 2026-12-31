//! 主线 `l4d2::addons` 的质检相关最小兼容层：
//! 让原样移植过来的 `qc.rs` 能读写 `<MOD 目录>/meta.json` 的 `qc` 字段，
//! 并保留原文件里的其它所有字段（工坊 id、标题、简介、旧版本事实等）。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::error::AppResult;
use crate::qc_engine::qc::QcReport;

const FOLDER_META: &str = "meta.json";

pub fn now_millis() -> u64 {
    crate::data::now_millis()
}

pub fn resolve_inside(root: &Path, rel: &str) -> AppResult<PathBuf> {
    crate::qc::resolve_inside(root, rel)
}

pub fn file_stamp(path: &Path) -> (u64, u64) {
    let meta = std::fs::metadata(path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    (size, mtime)
}

#[derive(Clone, Default)]
pub struct FolderMeta {
    pub qc: Option<QcReport>,
    pub qc_size: Option<u64>,
    pub qc_mtime: Option<u64>,
}

fn meta_path(vpk_path: &Path) -> Option<PathBuf> {
    Some(vpk_path.parent()?.join(FOLDER_META))
}

fn file_key(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase()
}

fn version_base(name: &str) -> String {
    let raw = file_key(name);
    let stem = match raw.rfind('.') {
        Some(dot) if dot > 0 => &raw[..dot],
        _ => raw.as_str(),
    };
    if let Some(at) = stem.rfind("_v") {
        let tail = &stem[at + 2..];
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            return stem[..at].to_owned();
        }
    }
    stem.to_owned()
}

fn is_current_version(name: &str) -> bool {
    let base = file_key(name);
    let stem = match base.rfind('.') {
        Some(dot) if dot > 0 => &base[..dot],
        _ => base.as_str(),
    };
    version_base(name) == stem
}

fn facts_for<'a>(v: &'a Value, file_name: &str) -> Option<&'a Value> {
    if is_current_version(file_name) {
        return Some(v);
    }
    v.get("oldVersions")?.get(file_key(file_name))
}

fn facts_for_mut<'a>(v: &'a mut Value, file_name: &str) -> Option<&'a mut Value> {
    if is_current_version(file_name) {
        return Some(v);
    }
    let obj = v.as_object_mut()?;
    let old = obj
        .entry("oldVersions")
        .or_insert_with(|| json!({}))
        .as_object_mut()?;
    Some(old.entry(file_key(file_name)).or_insert_with(|| json!({})))
}

pub fn read_folder_meta(vpk_path: &Path) -> Option<FolderMeta> {
    let text = std::fs::read_to_string(meta_path(vpk_path)?).ok()?;
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let name = vpk_path.file_name()?.to_str()?;
    let facts = facts_for(&v, name)?;
    Some(FolderMeta {
        qc: facts
            .get("qc")
            .and_then(|x| serde_json::from_value(x.clone()).ok()),
        qc_size: facts.get("qcSize").and_then(Value::as_u64),
        qc_mtime: facts.get("qcMtime").and_then(Value::as_u64),
    })
}

pub fn store_qc(
    vpk_path: &Path,
    mods_dir: &Path,
    report: &QcReport,
    size: u64,
    mtime: u64,
) -> bool {
    let Some(dir) = vpk_path.parent() else {
        return false;
    };
    if dir == mods_dir || dir == mods_dir.join("workshop") {
        return false;
    }
    let Some(mp) = meta_path(vpk_path) else {
        return false;
    };
    let Some(name) = vpk_path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let mut v: Value = std::fs::read_to_string(&mp)
        .ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_else(|| json!({}));
    let Some(facts) = facts_for_mut(&mut v, name) else {
        return false;
    };
    let Ok(qc) = serde_json::to_value(report) else {
        return false;
    };
    let obj = facts.as_object_mut();
    let Some(obj) = obj else { return false };
    obj.insert("qc".to_owned(), qc);
    obj.insert("qcSize".to_owned(), json!(size));
    obj.insert("qcMtime".to_owned(), json!(mtime));
    let Ok(text) = serde_json::to_string_pretty(&v) else {
        return false;
    };
    // 与主线一致：写 .new 再 rename，不先删原文件（Windows 杀软会拦直接覆盖）。
    let tmp = dir.join("meta.json.new");
    if std::fs::write(&tmp, text).is_err() {
        return false;
    }
    if std::fs::rename(&tmp, &mp).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}
