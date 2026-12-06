//! 拖入压缩包时，只把里面的 `.vpk` 解到独立临时目录，再交给 `import` 走原来的候选流程。
//!
//! - `.zip`：复用项目已有的 `zip` crate；
//! - `.7z`：纯 Rust 的 `sevenz-rust`；
//! - `.rar`：**固定走系统自带的 bsdtar（libarchive）**，不绑定 RARLAB 的 UnRAR，
//!   也不用把闭源 DLL 塞进安装包。Windows 10/11 自带 `tar.exe` 就是 libarchive。
//!
//! 安全边界：
//! - 只认扩展名是 vpk 的条目，目录、隐藏元数据、`__MACOSX`、路径穿越、带盘符的名字一律跳过；
//! - 只读命中的条目，不整包展开；数量 / 单文件体积 / 累计体积都有上限，挡住 zip bomb；
//! - 每个压缩包一个会话目录，取消弹窗 / 导入完成 / 程序启动时清掉。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::{AppError, AppResult};

/// 单个压缩包里最多解出多少个 vpk（和散文件导入同一个上限）
const MAX_ENTRIES: usize = 500;
/// 单个条目 / 一次会话累计解压上限（8 GiB，VPK 本身已经压缩过）
const MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;
/// 异常压缩比：解出来比压缩包本身大 500 倍以上就当 bomb 丢掉
const MAX_RATIO: u64 = 500;
/// 启动清理时，超过这个时间的会话目录直接删掉
const SESSION_TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    SevenZ,
    Rar,
}

impl ArchiveKind {
    /// 按扩展名认（大小写不敏感）。内容不对由各自的解码器报错，不在这里猜。
    pub fn of(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "zip" => Some(Self::Zip),
            "7z" => Some(Self::SevenZ),
            "rar" => Some(Self::Rar),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::SevenZ => "7Z",
            Self::Rar => "RAR",
        }
    }
}

/// 从压缩包里解出来的一条 vpk。
#[derive(Debug, Clone)]
pub struct Extracted {
    /// 临时目录里的绝对路径（后面直接作为导入源）
    pub path: PathBuf,
    /// 条目在包内的名字，例如 `addons/123.vpk`
    pub entry_name: String,
}

/// 同进程内的会程序号。只靠时间戳不够：Windows 的 `SystemTime` 精度是 100ns 级，
/// 两个线程在同一纳秒取到同一个 stamp 很常见，而 `while dir.exists()` 挡不住
/// 「两边都还没建」的窗口——它们会一起 `create_dir_all` 成功，然后共用同一个目录。
static SESSION_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn sessions() -> &'static Mutex<Vec<PathBuf>> {
    static SESSIONS: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(Vec::new()))
}

fn session_root() -> AppResult<PathBuf> {
    // 跟配置目录同一个盘更稳：跨盘 rename 也无所谓，这里只是临时落点
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    Ok(base.join("SafeRoom").join("import-tmp"))
}

/// 建一个只给这次拖放用的目录，并登记进会话表。
pub fn new_session() -> AppResult<PathBuf> {
    let root = session_root()?;
    fs::create_dir_all(&root)
        .map_err(|e| AppError::other(format!("建压缩包临时目录失败：{e}")))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    // 进程内序号：`SystemTime` 在 Windows 上的精度是 100ns 级，两个线程在同一
    // 纳秒取到同一个 stamp 完全不稀奇，而 `while dir.exists()` 挡不住「两边都还没建」
    // 的那个窗口——它们会一起 create_dir_all 成功，然后共用同一个目录。
    let seq = SESSION_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut dir = root.join(format!("{stamp}-{}-{seq}", std::process::id()));
    let mut index = 1u32;
    while dir.exists() {
        dir = root.join(format!("{stamp}-{}-{}", std::process::id(), index));
        index += 1;
    }
    fs::create_dir_all(&dir)
        .map_err(|e| AppError::other(format!("建压缩包临时目录失败：{e}")))?;
    if let Ok(mut list) = sessions().lock() {
        list.push(dir.clone());
    }
    Ok(dir)
}

/// 丢掉指定会话（探测失败时用，避免半成品留到下次启动）。
fn drop_session(dir: &Path) {
    if let Ok(mut list) = sessions().lock() {
        list.retain(|p| p != dir);
    }
    let _ = fs::remove_dir_all(dir);
}

/// 取消弹窗 / 导入完成后清掉所有本次运行解出的临时 vpk。
pub fn discard_sessions() {
    let taken = sessions()
        .lock()
        .map(|mut list| std::mem::take(&mut *list))
        .unwrap_or_default();
    for dir in taken {
        let _ = fs::remove_dir_all(dir);
    }
}

/// 启动时清理上一次退出留下的临时目录；正在用的会话不在表里，不会被误删。
pub fn sweep_sessions() {
    let Ok(root) = session_root() else { return };
    let Ok(entries) = fs::read_dir(&root) else { return };
    let active = sessions().lock().map(|l| l.clone()).unwrap_or_default();
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || active.contains(&path) {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .map(|age| age > SESSION_TTL)
            .unwrap_or(true);
        if stale {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// 把包内名字收敛成安全的相对路径片段。返回 `None` 表示整条跳过。
///
/// 解出来的 vpk 一律平铺进会话目录，所以这里只保留名字本身；路径穿越、盘符、
/// ADS（`a.vpk:stream`）、隐藏元数据、`__MACOSX` 都不该变成库文件。
fn safe_entry_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim_start();
    if raw.contains('\0') || trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return None;
    }
    let normalized = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') || part.starts_with('.') {
            return None;
        }
        if part.eq_ignore_ascii_case("__MACOSX") {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn is_vpk_entry(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    !file.starts_with('.')
        && Path::new(file)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("vpk"))
            .unwrap_or(false)
}

/// 一个包里同名条目很常见（多版本打包），用 `_1` / `_2` 避让，别互相覆盖。
fn unique_path(dir: &Path, file_name: &str) -> PathBuf {
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("mod");
    for index in 1..1000 {
        let next = dir.join(format!("{stem}_{index}.vpk"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!(
        "{stem}_{}.vpk",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    ))
}

/// 按字节上限读一个条目。返回写出的字节数。
fn write_capped(reader: &mut dyn Read, target: &Path, cap: u64) -> io::Result<u64> {
    let mut out = File::create(target)?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let room = cap.saturating_sub(total);
        if room == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "压缩包条目超出解压上限",
            ));
        }
        let want = buf.len().min(room as usize);
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        total += n as u64;
    }
    out.flush()?;
    Ok(total)
}

/// 非 vpk 条目也要把流读到底：7z 的 solid 包后面条目依赖前面的解码状态。
fn drain(reader: &mut dyn Read) {
    let mut sink = io::sink();
    let mut buf = [0u8; 1024 * 1024];
    let mut total = 0u64;
    while total < MAX_BYTES {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let _ = sink.write_all(&buf[..n]);
                total += n as u64;
            }
        }
    }
}

fn too_big(entry_size: u64, archive_size: u64, written: u64) -> bool {
    entry_size > MAX_BYTES
        || written > MAX_BYTES
        || (archive_size > 0
            && entry_size.saturating_mul(100) > archive_size.saturating_mul(MAX_RATIO))
}

/// 解一个压缩包，返回本次命中的 vpk 列表。
pub fn extract(path: &Path, session: &Path) -> AppResult<Vec<Extracted>> {
    let archive_size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let kind = ArchiveKind::of(path)
        .ok_or_else(|| AppError::other("不是支持的压缩包（只认 zip / 7z / rar）"))?;
    let mut out = Vec::new();
    match kind {
        ArchiveKind::Zip => extract_zip(path, session, archive_size, &mut out)?,
        ArchiveKind::SevenZ => extract_7z(path, session, archive_size, &mut out)?,
        ArchiveKind::Rar => extract_rar(path, session, archive_size, &mut out)?,
    }
    Ok(out)
}

fn accept(
    out: &mut Vec<Extracted>,
    session: &Path,
    raw_name: &str,
    reader: &mut dyn Read,
    archive_size: u64,
    declared_size: u64,
) -> AppResult<()> {
    if out.len() >= MAX_ENTRIES {
        return Ok(());
    }
    let Some(entry_name) = safe_entry_name(raw_name) else {
        return Ok(());
    };
    if !is_vpk_entry(&entry_name) {
        return Ok(());
    }
    let file_name = entry_name.rsplit('/').next().unwrap_or(&entry_name).to_string();
    let target = unique_path(session, &file_name);
    let written = write_capped(reader, &target, MAX_BYTES)
        .map_err(|e| AppError::other(format!("解出 {entry_name} 失败：{e}")))?;
    if too_big(declared_size, archive_size, written) {
        let _ = fs::remove_file(&target);
        return Err(AppError::other(format!(
            "{entry_name} 体积异常（{written} 字节），已跳过整包解压"
        )));
    }
    if written == 0 {
        let _ = fs::remove_file(&target);
        return Ok(());
    }
    out.push(Extracted {
        path: target,
        entry_name,
    });
    Ok(())
}

fn extract_zip(
    path: &Path,
    session: &Path,
    archive_size: u64,
    out: &mut Vec<Extracted>,
) -> AppResult<()> {
    let file = File::open(path).map_err(|e| AppError::other(format!("打不开压缩包：{e}")))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| AppError::other(format!("不是有效的 ZIP：{e}")))?;
    for index in 0..archive.len() {
        if out.len() >= MAX_ENTRIES {
            break;
        }
        let mut entry = archive
            .by_index(index)
            .map_err(|e| AppError::other(format!("读取 ZIP 条目失败：{e}")))?;
        if entry.is_dir() || entry.encrypted() {
            continue;
        }
        let name = entry
            .name()
            .map(|n| n.to_string())
            .map_err(|e| AppError::other(format!("ZIP 条目名读不出来：{e}")))?;
        let declared = entry.size();
        accept(out, session, &name, &mut entry, archive_size, declared)?;
    }
    Ok(())
}

fn extract_7z(
    path: &Path,
    session: &Path,
    archive_size: u64,
    out: &mut Vec<Extracted>,
) -> AppResult<()> {
    let mut reader = sevenz_rust::SevenZReader::open(path, sevenz_rust::Password::empty())
        .map_err(|e| AppError::other(format!("不是有效的 7Z：{e}")))?;
    let mut failure: Option<String> = None;
    let result = reader.for_each_entries(|entry, src| {
        if failure.is_some() || out.len() >= MAX_ENTRIES {
            drain(src);
            return Ok(true);
        }
        if entry.is_directory() || !entry.has_stream() {
            drain(src);
            return Ok(true);
        }
        match accept(out, session, &entry.name, src, archive_size, entry.size) {
            Ok(()) => Ok(true),
            Err(err) => {
                failure = Some(err.to_string());
                Ok(false)
            }
        }
    });
    if let Err(err) = result {
        return Err(AppError::other(format!("读取 7Z 失败：{err}")));
    }
    if let Some(msg) = failure {
        return Err(AppError::other(msg));
    }
    Ok(())
}

/// Windows 自带的 `tar.exe` 就是 bsdtar / libarchive，支持 RAR4 / RAR5 只读。
/// 不随程序分发任何 RARLAB 代码；用户系统没带（老 Windows / 精简版）才报明确错误。
fn libarchive_tool() -> &'static str {
    "tar.exe"
}

fn rar_entries(path: &Path) -> AppResult<Vec<String>> {
    // bsdtar 会把 "C:\..." 里的冒号当成远程主机；切到包所在目录、只传文件名最稳。
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| AppError::other("压缩包路径无效".to_string()))?;
    let output = Command::new(libarchive_tool())
        .current_dir(parent)
        .arg("-tf")
        .arg(file_name)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            AppError::other(format!(
                "找不到系统自带的 libarchive（tar.exe），无法读取 RAR：{e}"
            ))
        })?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(AppError::other(format!(
            "libarchive 读不了这个 RAR：{}",
            if err.is_empty() {
                "可能是加密包或分卷包".to_string()
            } else {
                err
            }
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty() && !line.ends_with('/'))
        .collect())
}

fn extract_rar(
    path: &Path,
    session: &Path,
    archive_size: u64,
    out: &mut Vec<Extracted>,
) -> AppResult<()> {
    for name in rar_entries(path)? {
        if out.len() >= MAX_ENTRIES {
            break;
        }
        let Some(entry_name) = safe_entry_name(&name) else {
            continue;
        };
        if !is_vpk_entry(&entry_name) {
            continue;
        }
        let file_name = entry_name.rsplit('/').next().unwrap_or(&entry_name).to_string();
        let target = unique_path(session, &file_name);

        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .ok_or_else(|| AppError::other("压缩包路径无效".to_string()))?;
        let mut child = Command::new(libarchive_tool())
            .current_dir(parent)
            .arg("-xOf")
            .arg(file_name)
            // 用清洗过的包内名：原条目可能带盘符或反斜杠，bsdtar 一样会误判
            .arg(&entry_name)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| AppError::other(format!("启动 libarchive 失败：{e}")))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::other("libarchive 没有输出流".to_string()))?;
        let written = match write_capped(&mut stdout, &target, MAX_BYTES) {
            Ok(n) => n,
            Err(err) => {
                let _ = child.kill();
                let _ = fs::remove_file(&target);
                return Err(AppError::other(format!("解出 {entry_name} 失败：{err}")));
            }
        };
        let status = child
            .wait()
            .map_err(|e| AppError::other(format!("等待 libarchive 失败：{e}")))?;
        if !status.success() {
            let _ = fs::remove_file(&target);
            return Err(AppError::other(format!(
                "libarchive 解出 {entry_name} 失败（密码保护或包已损坏）"
            )));
        }
        if too_big(written, archive_size, written) {
            let _ = fs::remove_file(&target);
            return Err(AppError::other(format!("{entry_name} 体积异常，已跳过整包解压")));
        }
        if written == 0 {
            let _ = fs::remove_file(&target);
            continue;
        }
        out.push(Extracted {
            path: target,
            entry_name,
        });
    }
    Ok(())
}

/// 探测失败时把这次的会话删掉，别把半个包留在磁盘上。
pub fn rollback(session: &Path) {
    drop_session(session);
}

/// 给单测用的名字清洗入口。
#[cfg(test)]
pub fn test_safe_entry_name(raw: &str) -> Option<String> {
    safe_entry_name(raw)
}

/// 单测里统计一次会话里落了几个文件。
#[cfg(test)]
pub fn list_session(dir: &Path) -> std::collections::BTreeSet<String> {
    fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(|s| s.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "l4d2_archive_{tag}_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn entry_names_are_sanitized() {
        assert_eq!(
            test_safe_entry_name("addons\\nested\\a.VPK").as_deref(),
            Some("addons/nested/a.VPK")
        );
        assert_eq!(test_safe_entry_name("../a.vpk"), None);
        assert_eq!(test_safe_entry_name("/abs/a.vpk"), None);
        assert_eq!(test_safe_entry_name("C:/a.vpk"), None);
        assert_eq!(test_safe_entry_name("a.vpk:stream"), None);
        assert_eq!(test_safe_entry_name("__MACOSX/a.vpk"), None);
        assert_eq!(test_safe_entry_name(".hidden/a.vpk"), None);
    }

    #[test]
    fn zip_only_extracts_safe_vpks() {
        let dir = temp_dir("zip");
        let archive = dir.join("pack.zip");
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        {
            let mut writer = zip::ZipWriter::new(File::create(&archive).unwrap());
            for (name, body) in [
                ("addons/a.vpk", "aaa"),
                ("nested/B.VPK", "bbb"),
                ("notes.txt", "nope"),
                ("__MACOSX/skipped.vpk", "nope"),
                ("../evil.vpk", "nope"),
            ] {
                writer.start_file(name, options).unwrap();
                writer.write_all(body.as_bytes()).unwrap();
            }
            writer.finish().unwrap();
        }
        let session = new_session().unwrap();
        let found = extract(&archive, &session).unwrap();
        let names = list_session(&session);
        assert_eq!(found.len(), 2, "只收安全的 vpk 条目");
        assert!(names.contains("a.vpk") && names.contains("B.VPK"));
        assert!(!names.iter().any(|n| n.contains("evil") || n.contains("notes")));
        assert_eq!(fs::read(session.join("a.vpk")).unwrap(), b"aaa");
        rollback(&session);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn sevenz_extracts_vpk_entries() {
        let dir = temp_dir("7z");
        let src = dir.join("src");
        let archive = dir.join("pack.7z");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.vpk"), b"seven").unwrap();
        fs::write(src.join("notes.txt"), b"nope").unwrap();
        sevenz_rust::compress_to_path(&src, &archive).unwrap();

        let session = new_session().unwrap();
        let found = extract(&archive, &session).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].entry_name.ends_with("a.vpk"));
        assert_eq!(fs::read(session.join("a.vpk")).unwrap(), b"seven");
        rollback(&session);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rar_kind_is_detected_and_bad_archives_fail_cleanly() {
        assert_eq!(
            ArchiveKind::of(Path::new("pack.RAR")),
            Some(ArchiveKind::Rar)
        );
        let dir = temp_dir("rar");
        let fake = dir.join("broken.rar");
        fs::write(&fake, b"not a rar").unwrap();
        assert!(extract(&fake, &dir).is_err());
        fs::remove_dir_all(dir).ok();
    }
}
