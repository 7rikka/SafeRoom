//! 主线 `qc::normalize` / `addons::resolve_inside` 的最小移植：
//! 武器解析代码（`weapons.rs` / `weapon_res.rs`）里的路径归一化与包内路径解析。

use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};

/// 路径归一化：反斜杠转正斜杠、全小写、折叠重复斜杠、去掉开头的 `./`。
/// 与主线 `qc::normalize` 逻辑一致。
pub fn normalize(path: &str) -> String {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let mut out = String::with_capacity(lower.len());
    for ch in lower.trim_start_matches("./").chars() {
        if ch == '/' && (out.is_empty() || out.ends_with('/')) {
            continue;
        }
        out.push(ch);
    }
    out
}

/// 把包内相对路径拼到根目录下，拒绝绝对路径、`..` 与盘符。
/// 对应主线 `l4d2::addons::resolve_inside`（Rune 版基础函数在 `data::resolve_inside`）。
pub fn resolve_inside(root: &Path, rel: &str) -> AppResult<PathBuf> {
    let clean = rel.trim();
    if clean.is_empty()
        || clean.starts_with('/')
        || clean.starts_with('\\')
        || clean.contains(':')
        || clean.split(['/', '\\']).any(|seg| seg == "..")
    {
        return Err(AppError::InvalidPath(rel.to_string()));
    }
    crate::data::resolve_inside(root, clean).ok_or_else(|| AppError::InvalidPath(rel.to_string()))
}
