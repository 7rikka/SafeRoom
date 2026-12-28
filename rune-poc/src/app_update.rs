//! 应用在线更新：下载安装包并启动安装程序（对应主线 `update.rs` + `UpdateBanner.vue`）。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::data::SettingsFile;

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

/// 下载安装包到配置目录 `updates/`，进度写进 `prog`，进度更新通过 `wake` 通知界面。
pub fn download(
    url: &str,
    settings: &SettingsFile,
    prog: &Arc<Mutex<Progress>>,
    cancel: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("更新地址必须是 http(s) 链接".to_owned());
    }
    let dir = updates_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建更新目录失败：{e}"))?;
    let path = dir.join(safe_file_name(url));
    let agent = crate::net::agent(settings);
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("下载更新包失败：{e}"))?;
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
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
    let mut reader = resp.into_body().into_reader();
    let mut file = fs::File::create(&path).map_err(|e| format!("写入更新包失败：{e}"))?;
    let mut buf = [0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&path);
            return Err("已取消更新下载".to_owned());
        }
        let n = reader.read(&mut buf).map_err(|e| format!("读取更新包失败：{e}"))?;
        if n == 0 {
            break;
        }
        use std::io::Write;
        file.write_all(&buf[..n])
            .map_err(|e| format!("写入更新包失败：{e}"))?;
        done += n as u64;
        if let Ok(mut g) = prog.lock() {
            g.done = done;
        }
        notify_progress();
    }
    if done == 0 {
        let _ = fs::remove_file(&path);
        return Err("更新包是空的，请稍后重试".to_owned());
    }
    Ok(path)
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
