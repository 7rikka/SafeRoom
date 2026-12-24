//! 「检查更新」的后端：批量问 Steam 工坊每个 MOD 的更新时间，和本地记下的基线比较。
//!
//! 主线把上次看到的工坊更新时间记在 `meta.json` / 缓存里（`workshopUpdated`）；
//! 这里优先用扫描缓存带出来的字段，缓存里没有时把第一次查到的值记到
//! `<库>/.saferoom/update-baseline.json`，下次再做比较（第一次只记基线）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::data::SettingsFile;
use crate::net;

#[derive(Clone)]
pub struct UpdateRow {
    pub key: String,
    pub title: String,
    pub workshop_id: String,
    /// 本地记下的工坊更新时间（毫秒）
    pub local_updated: Option<u64>,
    /// 本次查到的工坊更新时间（毫秒）
    pub remote_updated: u64,
    /// 工坊当前文件大小
    pub remote_size: u64,
    pub newer: bool,
    /// 第一次检查，这一轮只记基线，不提示有新版
    pub first_check: bool,
    pub error: Option<String>,
}

impl UpdateRow {
    pub fn is_ok(&self) -> bool {
        self.error.is_none()
    }
}

fn baseline_path(root: &Path) -> PathBuf {
    root.join(".saferoom").join("update-baseline.json")
}

fn load_baseline(root: &Path) -> HashMap<String, u64> {
    std::fs::read_to_string(baseline_path(root))
        .ok()
        .and_then(|t| serde_json::from_str::<HashMap<String, u64>>(&t).ok())
        .unwrap_or_default()
}

fn save_baseline(root: &Path, map: &HashMap<String, u64>) {
    let p = baseline_path(root);
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(map) {
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// 查询并比较一批工坊 MOD。`items`：`(key, 标题, 工坊 id, 缓存里的 workshopUpdated)`。
/// 阻塞调用，放在后台线程里跑。
pub fn run(
    root: &Path,
    items: &[(String, String, String, Option<u64>)],
    settings: &SettingsFile,
) -> Vec<UpdateRow> {
    let baseline = load_baseline(root);
    let ids: Vec<String> = items
        .iter()
        .map(|(_, _, id, _)| id.clone())
        .filter(|id| !id.is_empty())
        .collect();
    // 去重后批量查
    let mut uniq: Vec<String> = Vec::new();
    for id in &ids {
        if !uniq.contains(id) {
            uniq.push(id.clone());
        }
    }
    let remote = net::fetch_remote_infos(&uniq, settings);
    let mut new_baseline = baseline.clone();
    let mut rows = Vec::with_capacity(items.len());
    for (key, title, wid, cached_updated) in items {
        let mut row = UpdateRow {
            key: key.clone(),
            title: title.clone(),
            workshop_id: wid.clone(),
            local_updated: cached_updated.or_else(|| baseline.get(key).copied()),
            remote_updated: 0,
            remote_size: 0,
            newer: false,
            first_check: false,
            error: None,
        };
        if wid.is_empty() {
            row.error = Some("不是工坊来源的 MOD".to_owned());
            rows.push(row);
            continue;
        }
        match remote.get(wid) {
            Some(Ok(info)) => {
                row.remote_updated = info.time_updated;
                row.remote_size = info.file_size;
                match row.local_updated {
                    Some(local) => {
                        row.newer = info.time_updated > local;
                    }
                    None => {
                        row.first_check = true;
                        new_baseline.insert(key.clone(), info.time_updated);
                    }
                }
            }
            Some(Err(e)) => row.error = Some(e.clone()),
            None => row.error = Some("没有查到结果".to_owned()),
        }
        rows.push(row);
    }
    if new_baseline.len() != baseline.len()
        || new_baseline
            .iter()
            .any(|(k, v)| baseline.get(k) != Some(v))
    {
        save_baseline(root, &new_baseline);
    }
    rows
}
