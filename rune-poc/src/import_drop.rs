//! 拖入 VPK / 文件夹 / 压缩包导入（对应主线 `DropImport.vue` + `import.rs` / `import_archive.rs`）。
//!
//! 压缩包只提取里面的 `.vpk`，临时文件放在系统临时目录，原包绝不改动；
//! 含压缩包条目时整批强制按复制入库。

use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

const MAX_ENTRIES: usize = 200;
const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    /// 非空表示这个 VPK 是从压缩包里解出来的（记原压缩包名）
    pub source: Option<String>,
    pub exists: bool,
    pub workid: Option<String>,
    pub picked: bool,
}

fn is_vpk(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("vpk"))
}

fn archive_kind(p: &Path) -> Option<&'static str> {
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "zip" => Some("zip"),
        "7z" => Some("7z"),
        "rar" => Some("rar"),
        _ => None,
    }
}

fn workid_from_name(name: &str) -> Option<String> {
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    let digits: String = stem.chars().filter(|c| c.is_ascii_digit()).collect();
    (digits.len() >= 4 && digits.len() <= 20 && stem.chars().all(|c| c.is_ascii_digit() || !c.is_ascii_alphanumeric()))
        .then_some(digits)
}

fn make_candidate(path: PathBuf, source: Option<String>, lib: &Path) -> Candidate {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let exists = lib.join(&name).exists();
    Candidate {
        path,
        workid: workid_from_name(&name),
        name,
        size,
        source,
        exists,
        picked: true,
    }
}

fn safe_entry_name(raw: &str) -> Option<String> {
    let normalized = raw.replace('\\', "/");
    let name = normalized.rsplit('/').next()?;
    if name.is_empty() || name.starts_with('.') || !is_vpk(Path::new(name)) {
        return None;
    }
    Some(name.to_owned())
}

fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let target = dir.join(name);
    if !target.exists() {
        return target;
    }
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    let ext = name.rsplit_once('.').map(|(_, e)| format!(".{e}")).unwrap_or_default();
    for i in 1..1000 {
        let p = dir.join(format!("{stem} ({i}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem} ({}){ext}", crate::data::now_millis()))
}

fn tmp_session() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("saferoom-rune-drop-{}", crate::data::now_millis()));
    let _ = fs::create_dir_all(&dir);
    dir
}

fn write_capped<R: Read + ?Sized>(reader: &mut R, target: &Path) -> Result<u64, String> {
    let mut file = fs::File::create(target).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_BYTES {
            return Err("压缩包里的 VPK 超过 4 GB，已跳过".to_owned());
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    Ok(total)
}

fn extract_zip(path: &Path, session: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let file = fs::File::open(path).map_err(|e| format!("打开 zip 失败：{e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("读取 zip 失败：{e}"))?;
    for i in 0..archive.len().min(MAX_ENTRIES) {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let entry_name = entry.name().map_err(|e| e.to_string())?.to_string();
        let Some(name) = safe_entry_name(&entry_name) else {
            continue;
        };
        let target = unique_path(session, &name);
        if write_capped(&mut entry, &target)? == 0 {
            let _ = fs::remove_file(&target);
            continue;
        }
        out.push(target);
    }
    Ok(())
}

fn extract_7z(path: &Path, session: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut reader = sevenz_rust::SevenZReader::open(path, sevenz_rust::Password::empty())
        .map_err(|e| format!("不是有效的 7z：{e}"))?;
    let mut err: Option<String> = None;
    let result = reader.for_each_entries(|entry, src| {
        if err.is_some() || out.len() >= MAX_ENTRIES {
            return Ok(true);
        }
        if entry.is_directory() || !entry.has_stream() {
            return Ok(true);
        }
        let Some(name) = safe_entry_name(&entry.name) else {
            return Ok(true);
        };
        let target = unique_path(session, &name);
        match write_capped(src, &target) {
            Ok(0) => {
                let _ = fs::remove_file(&target);
            }
            Ok(_) => out.push(target),
            Err(e) => err = Some(e),
        }
        Ok(err.is_none())
    });
    result.map_err(|e| format!("读取 7z 失败：{e}"))?;
    if let Some(e) = err {
        return Err(e);
    }
    Ok(())
}

fn extract_rar(path: &Path, session: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let list = std::process::Command::new("tar.exe")
        .arg("-tf")
        .arg(path)
        .output()
        .map_err(|e| format!("调用系统 tar.exe 失败：{e}"))?;
    if !list.status.success() {
        return Err("读取 rar 失败：系统 tar.exe 不支持这个压缩包".to_owned());
    }
    let names = String::from_utf8_lossy(&list.stdout);
    for raw in names.lines().take(MAX_ENTRIES) {
        let Some(name) = safe_entry_name(raw) else {
            continue;
        };
        let status = std::process::Command::new("tar.exe")
            .arg("-xf")
            .arg(path)
            .arg("-C")
            .arg(session)
            .arg(raw)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("解出 {name} 失败"));
        }
        let target = session.join(&name);
        if target.is_file() {
            out.push(target);
        }
    }
    Ok(())
}

fn extract_archive(path: &Path, out: &mut Vec<PathBuf>, errors: &mut Vec<String>) {
    let session = tmp_session();
    let res = match archive_kind(path) {
        Some("zip") => extract_zip(path, &session, out),
        Some("7z") => extract_7z(path, &session, out),
        Some("rar") => extract_rar(path, &session, out),
        _ => Ok(()),
    };
    if let Err(e) = res {
        errors.push(format!(
            "{}：{e}",
            path.file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
        ));
    }
}

/// 探测拖进来的一批路径（VPK / 文件夹 / zip / 7z / rar），返回候选 VPK 列表。
pub fn probe(paths: &[PathBuf], lib: &Path) -> (Vec<Candidate>, Vec<String>) {
    let mut vpks: Vec<(PathBuf, Option<String>)> = Vec::new();
    let mut errors = Vec::new();
    let mut stack: Vec<(PathBuf, Option<String>)> = paths
        .iter()
        .filter(|p| {
            p.components().all(|c| matches!(c, Component::Normal(_) | Component::RootDir | Component::Prefix(_) | Component::CurDir | Component::ParentDir))
        })
        .cloned()
        .map(|p| (p, None))
        .collect();
    let mut dir_depth = 0usize;
    while let Some((p, src)) = stack.pop() {
        if p.is_dir() {
            if dir_depth >= 6 {
                continue;
            }
            dir_depth += 1;
            if let Ok(rd) = fs::read_dir(&p) {
                for e in rd.flatten() {
                    stack.push((e.path(), src.clone()));
                }
            }
        } else if is_vpk(&p) {
            vpks.push((p, src));
        } else if archive_kind(&p).is_some() {
            let label = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut found = Vec::new();
            extract_archive(&p, &mut found, &mut errors);
            for f in found {
                vpks.push((f, Some(label.clone())));
            }
        }
    }
    // 同一个文件重复拖入时去重
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (p, src) in vpks {
        if seen.insert(p.clone()) {
            out.push(make_candidate(p, src, lib));
        }
    }
    (out, errors)
}

/// 把勾中的候选导入库根目录；`move_files` 为 true 时移动源文件（含压缩包条目强制复制）。
pub fn execute(
    candidates: &[Candidate],
    lib: &Path,
    move_files: bool,
) -> Result<(usize, usize), String> {
    fs::create_dir_all(lib).map_err(|e| format!("创建库目录失败：{e}"))?;
    let mut ok = 0usize;
    let mut renamed = 0usize;
    for c in candidates.iter().filter(|c| c.picked) {
        let target = unique_path(lib, &c.name);
        if target != lib.join(&c.name) {
            renamed += 1;
        }
        let from_archive = c.source.is_some();
        if move_files && !from_archive {
            match fs::rename(&c.path, &target) {
                Ok(()) => ok += 1,
                Err(_) => {
                    fs::copy(&c.path, &target).map_err(|e| format!("复制 {} 失败：{e}", c.name))?;
                    let _ = fs::remove_file(&c.path);
                    ok += 1;
                }
            }
        } else {
            fs::copy(&c.path, &target).map_err(|e| format!("复制 {} 失败：{e}", c.name))?;
            ok += 1;
        }
    }
    Ok((ok, renamed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workid_from_file_names() {
        assert_eq!(workid_from_name("3482847628.vpk").as_deref(), Some("3482847628"));
        assert_eq!(workid_from_name("My Mod.vpk"), None);
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_entry_name("dir/abc.vpk").as_deref(), Some("abc.vpk"));
        assert_eq!(safe_entry_name("../escape.vpk").as_deref(), Some("escape.vpk"));
        assert_eq!(safe_entry_name("a.txt"), None);
    }
}
