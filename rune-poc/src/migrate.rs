//! MOD 库迁移：把整个库目录搬到新位置（同盘直接改名，跨盘递归复制后删源）。
//! 只负责搬文件；改库路径、重载列表由调用方做。

use std::path::{Path, PathBuf};

pub struct MigrateOutcome {
    pub new_path: String,
    pub files: usize,
    pub bytes: u64,
}

fn norm(s: &str) -> String {
    s.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
}

fn copy_tree(src: &Path, dst: &Path, files: &mut usize, bytes: &mut u64) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("创建目录 {} 失败：{e}", dst.display()))?;
    let rd = std::fs::read_dir(src).map_err(|e| format!("读取目录 {} 失败：{e}", src.display()))?;
    for entry in rd.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let ft = entry.file_type().map_err(|e| format!("读取 {} 类型失败：{e}", from.display()))?;
        if ft.is_dir() {
            copy_tree(&from, &to, files, bytes)?;
        } else if ft.is_file() {
            let n = std::fs::copy(&from, &to)
                .map_err(|e| format!("复制 {} 失败：{e}", from.display()))?;
            *files += 1;
            *bytes += n;
        }
    }
    Ok(())
}

/// 把 `src` 整个搬到 `dst`。阻塞调用，放到后台线程里跑。
pub fn move_library(src: &str, dst: &str) -> Result<MigrateOutcome, String> {
    let src_trim = src.trim().trim_matches('"');
    let dst_trim = dst.trim().trim_matches('"');
    if dst_trim.is_empty() {
        return Err("目标目录为空".to_owned());
    }
    let src_path = PathBuf::from(src_trim);
    let dst_path = PathBuf::from(dst_trim);
    if !src_path.is_dir() {
        return Err(format!("原库目录不存在或不是目录：{src_trim}"));
    }
    if norm(src_trim) == norm(dst_trim) {
        return Err("目标目录和原目录是同一个".to_owned());
    }
    let s_norm = norm(src_trim);
    let d_norm = norm(dst_trim);
    if d_norm.starts_with(&format!("{s_norm}\\")) || s_norm.starts_with(&format!("{d_norm}\\")) {
        return Err("目标目录不能放在原目录里面（或反过来）".to_owned());
    }
    if dst_path.exists() {
        let empty = std::fs::read_dir(&dst_path)
            .map(|mut rd| rd.next().is_none())
            .unwrap_or(false);
        if !empty {
            return Err(format!("目标目录已存在且不为空：{dst_trim}"));
        }
    }
    if let Some(parent) = dst_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建上级目录失败：{e}"))?;
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    // 同盘：直接改名（原子、最快）
    match std::fs::rename(&src_path, &dst_path) {
        Ok(_) => {
            for e in walk_files(&dst_path).unwrap_or_default() {
                files += 1;
                if let Ok(m) = std::fs::metadata(&e) {
                    bytes += m.len();
                }
            }
        }
        Err(_) => {
            // 跨盘或目标已存在空目录：复制后删源
            copy_tree(&src_path, &dst_path, &mut files, &mut bytes)?;
            if let Err(e) = std::fs::remove_dir_all(&src_path) {
                return Err(format!(
                    "已复制到新位置，但清理原目录失败（请手动删除 {src_trim}）：{e}"
                ));
            }
        }
    }
    let new_path = std::fs::canonicalize(&dst_path)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| dst_trim.to_owned());
    let new_path = new_path.strip_prefix(r"\\?\").unwrap_or(&new_path).to_owned();
    Ok(MigrateOutcome {
        new_path,
        files,
        bytes,
    })
}

fn walk_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    fn rec(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
        let rd = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                rec(&p, out)?;
            } else {
                out.push(p);
            }
        }
        Ok(())
    }
    rec(root, &mut out)?;
    Ok(out)
}
