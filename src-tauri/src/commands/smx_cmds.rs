//! SMX 反编译工具箱命令：本地文件 / VPK 条目解析、伪源码导出、目录扫描。

use super::prelude::*;
use crate::l4d2::vpk::VpkArchive;
use crate::smx::{analyze, SmxAnalysis};

/// 与 VtfSource 同形：既能打开磁盘 .smx，也能直接读 VPK 里的 .smx。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SmxSource {
    File { path: String },
    Vpk { vpk: String, entry: String },
}

fn read_source(src: &SmxSource) -> AppResult<(Vec<u8>, String)> {
    match src {
        SmxSource::File { path } => {
            let bytes = std::fs::read(path)
                .map_err(|e| AppError::other(format!("读取 SMX 失败: {e}")))?;
            Ok((bytes, path.clone()))
        }
        SmxSource::Vpk { vpk, entry } => {
            let archive = VpkArchive::open(Path::new(vpk))?;
            let needle = entry.trim_start_matches('/');
            let item = archive
                .entries
                .iter()
                .find(|e| e.path.eq_ignore_ascii_case(needle))
                .or_else(|| archive.find(needle))
                .ok_or_else(|| AppError::other(format!("VPK 里没有条目: {entry}")))?;
            let bytes = archive.read_entry_unbounded(item)?;
            Ok((bytes, entry.clone()))
        }
    }
}

#[tauri::command]
pub async fn smx_analyze(source: SmxSource) -> AppResult<SmxAnalysis> {
    tauri::async_runtime::spawn_blocking(move || {
        let (bytes, path) = read_source(&source)?;
        analyze(&bytes, &path).map_err(|e| AppError::other(e))
    })
    .await
    .map_err(|e| AppError::other(format!("SMX 解析任务异常: {e}")))?
}

#[tauri::command]
pub async fn smx_export(source: SmxSource, target: String) -> AppResult<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let label = match &source {
            SmxSource::File { path } => path.clone(),
            SmxSource::Vpk { entry, .. } => entry.clone(),
        };
        let (bytes, _) = read_source(&source)?;
        let result = analyze(&bytes, &label).map_err(AppError::other)?;
        std::fs::write(&target, result.pseudo_source)
            .map_err(|e| AppError::other(format!("导出 .sp 失败: {e}")))?;
        Ok(target)
    })
    .await
    .map_err(|e| AppError::other(format!("SMX 导出任务异常: {e}")))?
}

/// 扫描目录里所有 .smx（限 500 个，不递归进符号链接），供批量选择插件。
#[tauri::command]
pub async fn smx_scan_dir(path: String) -> AppResult<Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut out = Vec::new();
        let mut stack = vec![PathBuf::from(path)];
        while let Some(dir) = stack.pop() {
            let entries = match std::fs::read_dir(&dir) {
                Ok(e) => e,
                Err(_) => continue,
            };
            for ent in entries.flatten() {
                let p = ent.path();
                let Ok(ft) = ent.file_type() else { continue };
                if ft.is_dir() {
                    if out.len() < 500 {
                        stack.push(p);
                    }
                } else if ft.is_file()
                    && p.extension().and_then(|s| s.to_str()).map_or(false, |s| s.eq_ignore_ascii_case("smx"))
                {
                    out.push(p.to_string_lossy().into_owned());
                    if out.len() >= 500 {
                        break;
                    }
                }
            }
        }
        out.sort();
        Ok(out)
    })
    .await
    .map_err(|e| AppError::other(format!("SMX 扫描任务异常: {e}")))?
}
