//! 应用在线更新：下载安装包并启动安装程序（对应主线 `update.rs` + `UpdateBanner.vue`）。
//!
//! 校验用的是 `latest.json` 里写的 **SHA-256**，缺了摘要或者对不上，一律不下、不装。
//! 下载地址以 GitHub 原始地址为准，国内直连不通时按 `diag::candidate_urls`
//! 依次回退各中转；每条线路都按同一份摘要校验，中转改不动安装包。

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::data::SettingsFile;
use crate::diag;

/// 安装包体积上限（与主线一致）
const MAX_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
#[derive(Default, Clone, Debug)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub file: String,
}

/// 右下角更新横幅的状态（phase: 0 下载中 / 1 完成 / 2 错误 / 3 安装中）。
#[derive(Clone, Debug)]
pub struct Banner {
    pub phase: u8,
    pub done: u64,
    pub total: u64,
    pub path: Option<PathBuf>,
    pub error: Option<String>,
}

pub fn updates_dir() -> PathBuf {
    crate::data::config_dir().join("updates")
}

fn safe_file_name(url: &str) -> String {
    let raw = url.split('?').next().unwrap_or(url);
    let name = raw.rsplit('/').next().unwrap_or("SafeRoom-Setup.exe");
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_matches('_');
    if clean.is_empty() || !clean.to_ascii_lowercase().ends_with(".exe") {
        format!("{}.exe", if clean.is_empty() { "SafeRoom-Setup" } else { clean })
    } else {
        clean.to_owned()
    }
}

/// 清掉更新目录里除 `keep` 之外的安装包。
///
/// 只认 exe/msi：用户可能自己往 `updates/` 里放过东西，不能一把梭全删。
/// 失败一律忽略——清不掉只是多占几十兆，没理由因此阻断这次下载。
fn prune_old_installers(dir: &Path, keep: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep || !path.is_file() {
            continue;
        }
        let is_installer = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| {
                let ext = ext.to_ascii_lowercase();
                ext == "exe" || ext == "msi"
            })
            .unwrap_or(false);
        if is_installer {
            let _ = fs::remove_file(&path);
        }
    }
}

/// 字节 → 小写十六进制。
fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// 下载安装包到配置目录 `updates/`，进度写进 `prog`，进度更新通过 `wake` 通知界面。
///
/// `sha256` 为空一律拒绝：没有摘要就没法确认「下到的确实是发布者那份」。
/// 下载地址按 `diag::selected_candidate_urls` 生成候选：GitHub Release 原始地址先试，
/// 连不上或者下回来的内容校验不过，就换下一条中转重下；用户手工指定了线路时只走那一条。
pub fn download(
    url: &str,
    sha256: Option<&str>,
    settings: &SettingsFile,
    prog: &Arc<Mutex<Progress>>,
    cancel: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let expected = sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "更新信息里没有 sha256 摘要，无法确认安装包来源，已拒绝下载。\
             请发布者用新版本重新生成 latest.json"
                .to_owned()
        })?;
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("更新地址必须是 http(s) 链接".to_owned());
    }
    let dir = updates_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建更新目录失败：{e}"))?;
    let path = dir.join(safe_file_name(url));
    prune_old_installers(&dir, &path);

    let agent = crate::net::download_agent(settings);
    let candidates = diag::selected_candidate_urls(url, settings);
    if candidates.len() == 1 {
        download_once(&agent, &candidates[0], &expected, &path, prog, cancel)?;
        return Ok(path);
    }
    let mut failures = Vec::new();
    for candidate in &candidates {
        match download_once(&agent, candidate, &expected, &path, prog, cancel) {
            Ok(()) => return Ok(path),
            Err(err) => {
                // 换下一条线路前把半截文件清掉
                let _ = fs::remove_file(&path);
                if cancel.load(Ordering::Relaxed) {
                    return Err(err);
                }
                failures.push(format!("  {candidate}\n    {err}"));
            }
        }
    }
    Err(format!(
        "所有下载线路都没下到安装包：\n{}",
        failures.join("\n")
    ))
}

/// 从一条线路下载并校验 sha256。失败时调用方负责清掉半截文件。
fn download_once(
    agent: &ureq::Agent,
    url: &str,
    expected: &str,
    path: &Path,
    prog: &Arc<Mutex<Progress>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消更新下载".to_owned());
    }
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("下载更新包失败：{e}"))?;
    let code = resp.status().as_u16();
    if code >= 400 {
        return Err(format!("下载安装包失败：服务器返回 HTTP {code}"));
    }
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    if total > MAX_DOWNLOAD_BYTES {
        return Err("安装包异常大（>1GB），已中止".to_owned());
    }
    if let Ok(mut g) = prog.lock() {
        *g = Progress {
            done: 0,
            total,
            file: path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default(),
        };
    }
    notify_progress();

    crate::netstat::count(crate::netstat::NetKind::Update);
    let mut reader = crate::netstat::Counting::new(
        resp.into_body().into_reader(),
        crate::netstat::NetKind::Update,
    );
    let mut file = fs::File::create(path).map_err(|e| format!("写入更新包失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut done = 0u64;
    let mut last = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(path);
            return Err("已取消更新下载".to_owned());
        }
        let n = reader.read(&mut buf).map_err(|e| format!("读取更新包失败：{e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("写入更新包失败：{e}"))?;
        hasher.update(&buf[..n]);
        done += n as u64;
        if done > MAX_DOWNLOAD_BYTES {
            drop(file);
            let _ = fs::remove_file(path);
            return Err("安装包超过 1GB，已中止并删除".to_owned());
        }
        // 150ms 一报：几十毫秒一条事件会把界面刷爆，人眼也看不清
        if last.elapsed() >= Duration::from_millis(150) {
            last = Instant::now();
            if let Ok(mut g) = prog.lock() {
                g.done = done;
                if total > 0 {
                    g.total = total;
                } else {
                    g.total = done;
                }
            }
            notify_progress();
        }
    }
    file.flush().map_err(|e| format!("写入更新包失败：{e}"))?;
    drop(file);
    if let Ok(mut g) = prog.lock() {
        g.done = done;
        g.total = total.max(done);
    }
    notify_progress();
    if done == 0 {
        let _ = fs::remove_file(path);
        return Err("更新包是空的，请稍后重试".to_owned());
    }
    let actual = hex(&hasher.finalize());
    if actual != expected {
        let _ = fs::remove_file(path);
        return Err(format!(
            "安装包校验失败：sha256 应为 {expected}，实际是 {actual}（文件已删除）"
        ));
    }
    Ok(())
}

/// 校验路径确实位于更新目录里，然后启动 exe / msi 安装程序。
pub fn install(path: &Path) -> Result<(), String> {
    let root = updates_dir();
    let canonical_root = root.canonicalize().unwrap_or(root);
    let canonical = path
        .canonicalize()
        .map_err(|_| "安装包不见了，请重新下载".to_owned())?;
    if !canonical.starts_with(&canonical_root) {
        return Err("安装包不在更新目录里，已拒绝执行".to_owned());
    }
    let ext = canonical
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext != "exe" && ext != "msi" {
        return Err("只支持 exe / msi 安装包".to_owned());
    }
    std::process::Command::new(&canonical)
        .spawn()
        .map_err(|e| format!("启动安装程序失败：{e}"))?;
    Ok(())
}

/// 把下载进度回传到界面所在的模块（由 `setup` 注入 Rune 的 Waker）。
static WAKE: Mutex<Option<Arc<dyn Fn() + Send + Sync>>> = Mutex::new(None);

pub fn set_waker(f: Arc<dyn Fn() + Send + Sync>) {
    if let Ok(mut g) = WAKE.lock() {
        *g = Some(f);
    }
}

pub fn notify_progress() {
    let f = WAKE.lock().ok().and_then(|g| g.clone());
    if let Some(f) = f {
        f();
    }
}
