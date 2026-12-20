//! 提权辅助进程：改 hosts、装/删根证书、刷 DNS，并在主进程退出后自动还原。
//!
//! 主进程把要做的事写进一个带随机令牌的 job 文件，再通过 UAC 以管理员身份拉起
//! 同一可执行文件的 `--accel-helper <job>` 分支。辅助进程只做四件固定的事，
//! 不接受任意路径写文件：hosts 永远是系统 hosts，证书永远是 job 所在目录的 `ca.cer`。
//! 主进程活着多久，它就守多久；主进程退出或写入停止标记后立即还原并退出。

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{ca, hosts, rules};

const JOB_PREFIX: &str = "accel-job-";
const JOB_SUFFIX: &str = ".json";
const JOB_VERSION: u32 = 1;
const JOB_TTL: Duration = Duration::from_secs(300);
const MAX_JOB_BYTES: u64 = 64 * 1024;

#[derive(Debug, Serialize, Deserialize)]
struct Job {
    version: u32,
    token: String,
    /// 主进程 pid；辅助进程轮询它是否还活着
    parent: u32,
    /// 加速配置目录（job 所在目录），根证书文件固定在它下面的 ca.cer
    dir: String,
    domains: Vec<String>,
    /// 根证书 SHA-1 指纹（大写十六进制）
    ca_sha1: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HelperResult {
    pub ok: bool,
    pub error: Option<String>,
}

/// 生成 32 位十六进制随机令牌（时间、pid、栈地址混合后做 SHA-256）。
pub fn random_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let stack = &nanos as *const u128 as usize;
    let seed = format!("{nanos}:{}:{stack}", std::process::id());
    let digest = Sha256::digest(seed.as_bytes());
    let mut out = String::with_capacity(32);
    for b in &digest[..16] {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn is_hex32(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_sha1_hex(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn result_file(dir: &Path, token: &str) -> PathBuf {
    dir.join(format!("helper-result-{token}.json"))
}

pub fn done_file(dir: &Path, token: &str) -> PathBuf {
    dir.join(format!("helper-done-{token}.json"))
}

pub fn stop_file(dir: &Path, token: &str) -> PathBuf {
    dir.join(format!("stop-{token}"))
}

/// 由主进程调用：把 job 落到配置目录，返回 (token, job 路径)。
pub fn write_job(dir: &Path, parent: u32, domains: &[String], ca_sha1: &str) -> crate::AppResult<(String, PathBuf)> {
    std::fs::create_dir_all(dir)
        .map_err(|e| crate::AppError::other(format!("创建加速目录失败：{e}")))?;
    if domains.is_empty() || !domains.iter().all(|d| rules::is_allowed(d)) || !is_sha1_hex(ca_sha1) {
        return Err(crate::AppError::other("加速任务参数不合法"));
    }
    let token = random_token();
    let path = dir.join(format!("{JOB_PREFIX}{token}{JOB_SUFFIX}"));
    let job = Job {
        version: JOB_VERSION,
        token: token.clone(),
        parent,
        dir: dir.to_string_lossy().into_owned(),
        domains: domains.to_vec(),
        ca_sha1: ca_sha1.to_string(),
    };
    let text = serde_json::to_vec(&job).map_err(|e| crate::AppError::other(format!("序列化加速任务失败：{e}")))?;
    std::fs::write(&path, text).map_err(|e| crate::AppError::other(format!("写入加速任务失败：{e}")))?;
    Ok((token, path))
}

/// 清理上一次遗留的辅助文件（只清 1 天前的，避免误删另一个正在跑的实例）。
pub fn clean_stale_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let managed = name.starts_with(JOB_PREFIX)
            || name.starts_with("helper-result-")
            || name.starts_with("helper-done-")
            || name.starts_with("stop-");
        if !managed {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                if let Ok(modified) = meta.modified() {
                    if now.duration_since(modified).map(|d| d > Duration::from_secs(86400)).unwrap_or(false) {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
        }
    }
}

/// 辅助进程以管理员身份运行，只接受本程序自己的加速配置目录，不能被当成任意目录的
/// 文件读写工具：规范化后必须等于便携版 `<exe 目录>\data\accel` 或安装版
/// `%APPDATA%\com.saferoom.app\accel`。
fn job_dir_allowed(dir: &Path) -> bool {
    let Ok(actual) = std::fs::canonicalize(dir) else {
        return false;
    };
    let mut expected: Vec<PathBuf> = Vec::new();
    if let Some(root) = crate::portable::root() {
        expected.push(root.join("data").join("accel"));
    }
    if let Some(base) = std::env::var_os("APPDATA") {
        expected.push(PathBuf::from(base).join("com.saferoom.app").join("accel"));
    }
    expected
        .iter()
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .any(|p| p == actual)
}

/// 校验并读取 job 文件；读完即删（一次性）。
fn take_job(path: &Path) -> Result<Job, String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let Some(token) = name
        .strip_prefix(JOB_PREFIX)
        .and_then(|rest| rest.strip_suffix(JOB_SUFFIX))
        .filter(|token| is_hex32(token))
    else {
        return Err("加速任务文件名不合法".to_string());
    };
    let meta = std::fs::metadata(path).map_err(|e| format!("读不到加速任务：{e}"))?;
    if !meta.is_file() || meta.len() > MAX_JOB_BYTES {
        return Err("加速任务文件不合法".to_string());
    }
    let modified = meta.modified().map_err(|e| format!("读不到加速任务时间：{e}"))?;
    if SystemTime::now()
        .duration_since(modified)
        .map(|d| d > JOB_TTL)
        .unwrap_or(true)
    {
        return Err("加速任务已过期".to_string());
    }

    let bytes = std::fs::read(path).map_err(|e| format!("读取加速任务失败：{e}"))?;
    let _ = std::fs::remove_file(path);
    let job: Job = serde_json::from_slice(&bytes).map_err(|e| format!("解析加速任务失败：{e}"))?;

    if job.version != JOB_VERSION || job.token != token || job.parent == 0 {
        return Err("加速任务版本或令牌不匹配".to_string());
    }
    if job.domains.is_empty() || job.domains.len() > 64 || !job.domains.iter().all(|d| rules::is_allowed(d)) {
        return Err("加速任务包含不在白名单内的域名".to_string());
    }
    if !is_sha1_hex(&job.ca_sha1) {
        return Err("加速任务的证书指纹不合法".to_string());
    }
    let dir = PathBuf::from(&job.dir);
    let Some(parent) = path.parent() else {
        return Err("加速任务没有父目录".to_string());
    };
    if dir != parent || !dir.join("ca.cer").is_file() {
        return Err("加速任务目录与根证书不匹配".to_string());
    }
    if !job_dir_allowed(&dir) {
        return Err("加速任务目录不在本程序配置目录内".to_string());
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_foreign_job_directories() {
        let tmp = std::env::temp_dir().join(format!("saferoom-accel-test-{}", random_token()));
        let _ = std::fs::create_dir_all(&tmp);
        assert!(!job_dir_allowed(&tmp));
        assert!(!job_dir_allowed(Path::new(".")));
        let _ = std::fs::remove_dir(&tmp);
    }

    #[test]
    fn tokens_are_32_hex() {
        let a = random_token();
        let b = random_token();
        assert!(is_hex32(&a));
        assert!(is_hex32(&b));
        assert_ne!(a, b);
    }
}

fn write_result(path: &Path, result: &HelperResult) {
    if let Ok(bytes) = serde_json::to_vec(result) {
        let _ = std::fs::write(path, bytes);
    }
}

/// 提权辅助进程入口（由 main.rs 在 `--accel-helper <job>` 时调用）。
pub fn helper_main(job_path: &Path) -> i32 {
    let job = match take_job(job_path) {
        Ok(job) => job,
        Err(_) => return 2,
    };
    let dir = PathBuf::from(&job.dir);
    let result_path = result_file(&dir, &job.token);
    let done_path = done_file(&dir, &job.token);
    let stop_path = stop_file(&dir, &job.token);
    let hosts_path = hosts::system_hosts_path();
    let cert_file = dir.join("ca.cer");

    // 1. 改 hosts → 装根证书 → 刷 DNS；任何一步失败都回滚已做的部分
    let mut hosts_applied = false;
    let mut cert_applied = false;
    let setup: Result<(), String> = (|| {
        hosts::apply_to(&hosts_path, &job.domains).map_err(|e| format!("改写 hosts 失败：{e}"))?;
        hosts_applied = true;
        ca::install_root(&cert_file)?;
        cert_applied = true;
        ca::flush_dns();
        Ok(())
    })();
    if let Err(err) = setup {
        if cert_applied {
            let _ = ca::remove_root(&job.ca_sha1);
        }
        if hosts_applied {
            let _ = hosts::remove_from(&hosts_path);
        }
        ca::flush_dns();
        write_result(&result_path, &HelperResult { ok: false, error: Some(err) });
        return 1;
    }
    write_result(&result_path, &HelperResult { ok: true, error: None });

    // 2. 守到主进程退出或收到停止标记
    while !stop_path.exists() && parent_alive(job.parent) {
        std::thread::sleep(Duration::from_millis(250));
    }

    // 3. 还原 hosts 与证书库，再通知主进程
    let mut errors: Vec<String> = Vec::new();
    if let Err(err) = hosts::remove_from(&hosts_path) {
        errors.push(format!("还原 hosts 失败：{err}"));
    }
    if let Err(err) = ca::remove_root(&job.ca_sha1) {
        errors.push(err);
    }
    ca::flush_dns();
    let _ = std::fs::remove_file(&stop_path);
    write_result(
        &done_path,
        &HelperResult {
            ok: errors.is_empty(),
            error: if errors.is_empty() { None } else { Some(errors.join("；")) },
        },
    );
    0
}

#[cfg(windows)]
fn parent_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    // SAFETY: 只查询进程是否已退出，不读写目标进程内存；句柄用完立刻关闭。
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return false;
        };
        let wait = WaitForSingleObject(handle, 0);
        let _ = CloseHandle(handle);
        wait == WAIT_TIMEOUT
    }
}

#[cfg(not(windows))]
fn parent_alive(_pid: u32) -> bool {
    true
}

/// 以管理员身份拉起辅助进程。用户点「否」返回明确的取消错误。
#[cfg(windows)]
pub fn spawn_elevated_helper(job_path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let exe = std::env::current_exe().map_err(|e| format!("找不到程序自身路径：{e}"))?;
    let params = format!("--accel-helper \"{}\"", job_path.display());
    let mut file: Vec<u16> = exe.as_os_str().encode_wide().collect();
    file.push(0);
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let mut params_wide: Vec<u16> = params.encode_utf16().collect();
    params_wide.push(0);

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params_wide.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: 上述宽字符串都在调用期间存活；结构体按文档初始化 cbSize 与掩码。
    if let Err(err) = unsafe { ShellExecuteExW(&mut info) } {
        if err.code().0 as u32 & 0xFFFF == 1223 {
            return Err("已取消管理员授权，本地加速没有开启".to_string());
        }
        return Err(format!("拉起管理员辅助进程失败：{err}"));
    }
    if !info.hProcess.is_invalid() {
        // SAFETY: ShellExecuteExW 成功时给出的进程句柄只用于关闭，不等它结束（它是常驻守护进程）。
        unsafe {
            let _ = CloseHandle(info.hProcess);
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn spawn_elevated_helper(_job_path: &Path) -> Result<(), String> {
    Err("本地加速目前只支持 Windows".to_string())
}
