//! 启动握手与应用信息。

use super::prelude::*;
use super::*;

/// serde 默认 true：老前端不带这个字段时保持「生成 VMT」的旧行为
pub(super) fn default_true() -> bool {
    true
}

/// 读取本机 WebView2 Runtime 版本号（形如 `151.0.4129.107`）。
///
/// EdgeUpdate 的 Clients 表里用 Evergreen Runtime 的固定 product code 登记了已装版本，
/// `pv` 就是版本号；32 位视图（WOW6432Node）是桌面端最常见的落点，再兜 64 位视图和
/// 当前用户分支。读不到就返回 None，界面据此显示「未知」，不影响启动。
fn webview2_version() -> Option<String> {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        use winreg::RegKey;

        const PRODUCT: &str = r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
        const WOW64: &str = r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
        let candidates = [
            (RegKey::predef(HKEY_LOCAL_MACHINE), WOW64),
            (RegKey::predef(HKEY_LOCAL_MACHINE), PRODUCT),
            (RegKey::predef(HKEY_CURRENT_USER), PRODUCT),
        ];
        for (root, path) in candidates {
            if let Ok(key) = root.open_subkey(path) {
                if let Ok(pv) = key.get_value::<String, _>("pv") {
                    if !pv.trim().is_empty() {
                        return Some(pv.trim().to_string());
                    }
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 操作系统版本，形如 `Windows 11 专业版 23H2 (22631)`。
///
/// Win11 在注册表的 ProductName 里仍写「Windows 10」，靠 CurrentBuild >= 22000 区分；
/// DisplayVersion 是 23H2 这类功能更新号，RtlGetVersion 拿不到，所以读注册表。
fn os_version() -> Option<String> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_LOCAL_MACHINE;
        use winreg::RegKey;

        let key = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
            .ok()?;
        let product: String = key.get_value("ProductName").ok()?;
        let build: String = key.get_value("CurrentBuildNumber").unwrap_or_default();
        let display: String = key.get_value("DisplayVersion").unwrap_or_default();

        let build_num: u32 = build.trim().parse().unwrap_or(0);
        let mut name = product.trim().to_string();
        // Win11 的 ProductName 仍是 "Windows 10 …"，按 build 号纠正
        if build_num >= 22000 {
            if let Some(pos) = name.to_ascii_lowercase().find("windows 10") {
                name.replace_range(pos..pos + "windows 10".len(), "Windows 11");
            }
        }
        let mut out = name;
        if !display.trim().is_empty() {
            out.push(' ');
            out.push_str(display.trim());
        }
        if !build.trim().is_empty() {
            out.push_str(&format!(" ({})", build.trim()));
        }
        Some(out)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// CPU 架构，把 Rust 的 target triple 值映射成用户熟悉的叫法。
fn cpu_arch() -> String {
    match std::env::consts::ARCH {
        "x86_64" => "x64".to_string(),
        "aarch64" => "ARM64".to_string(),
        other => other.to_string(),
    }
}

/// 物理总内存，形如 `16.0 GB`。走 GlobalMemoryStatusEx，拿的是真实装机容量。
fn total_memory() -> Option<String> {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: dwLength 已按结构体大小初始化，指针有效
        if unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok() {
            let gb = status.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0);
            return Some(format!("{:.1} GB", gb));
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 前端传来的某一级 mip 覆盖图：`rgba` 是这一级分辨率的 w*h*4 像素。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MipOverrideRequest {
    pub level: u32,
    pub rgba: String,
}

/// 把 base64 覆盖图解码成 `级别 → RGBA`。级别/尺寸的实际校验放在 VTF 构建里，
/// 那里才知道按当前尺寸算出来的 mip 链有多长。
pub(super) fn decode_mip_overrides(
    list: &[MipOverrideRequest],
) -> AppResult<std::collections::HashMap<usize, Vec<u8>>> {
    use base64::Engine;

    let mut out = std::collections::HashMap::new();
    for item in list {
        let data = base64::engine::general_purpose::STANDARD
            .decode(item.rgba.trim())
            .map_err(|e| {
                AppError::other(format!("mip {} 的像素数据解码失败：{e}", item.level))
            })?;
        out.insert(item.level as usize, data);
    }
    Ok(out)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub settings: Settings,
    pub location: Option<GameLocation>,
    pub app_version: String,
    /// 本机 WebView2 Runtime 版本号（Windows 上从 EdgeUpdate 注册表读，读不到为 None）
    pub webview2_version: Option<String>,
    /// 操作系统版本、CPU 架构、物理总内存（供「关于」卡片展示运行环境）
    pub os_version: Option<String>,
    pub cpu_arch: String,
    pub total_memory: Option<String>,
    pub platform: String,
    pub config_path: String,
    /// 上次启动连续「没走到窗口建好」的次数（0 = 上次正常）。>0 时前端提一句，
    /// 常见成因是 WebView2 profile 被占用 / 损坏，或者上次是被强杀的。
    pub boot_aborted: u32,
    /// 上一轮初始化没删掉的项（本来就是「这台机器上的使用状态」）。
    ///
    /// 有这个字段就说明状态是拧着的：磁盘上还留着旧配置，而本次进程跑的是默认值——
    /// 用户关掉再打开，旧配置又回来了。以前它只活在日志里（而日志那会儿还没开），
    /// 现在交给前端提一句，至少人是知道「初始化没成功」的。
    pub reset_failed: Option<String>,
}

/// 前端启动时调用：返回配置 + 场景信息（必要时自动探测游戏目录并注册游戏库）。
#[tauri::command]
pub fn bootstrap(app: AppHandle, state: State<'_, AppState>) -> AppResult<Bootstrap> {
    let mut settings = state.settings()?;

    // 已配置的目录失效时尝试重新探测
    let mut location = settings
        .game_dir
        .as_ref()
        .and_then(locator::validate);

    if location.is_none() {
        if let Some(found) = locator::detect() {
            settings.game_dir = Some(found.game_dir.clone());
            settings.game_dir_source = Some(found.source.clone());
            location = Some(found);
        }
    }

    // 有游戏目录就保证「游戏库」已注册（只注册，不接管当前库）
    if let Some(loc) = &location {
        libraries::ensure_game_library(&mut settings, loc);
    }
    // 当前库必须是自建库：老配置可能指向游戏库（旧版本会自动那样做），也可能
    // 指向已经被移除的库。`active_library()` 会退回「第一个自建库」，一个都没有
    // 就返回 None —— 前端看到空当前库就弹新建引导，这是唯一能继续用下去的路。
    let normalized = settings.active_library().map(|l| l.id.clone());
    if normalized != settings.active_library_id {
        settings.active_library_id = normalized;
    }

    // 与磁盘上的配置比对，有变化才写，避免每次启动都改文件
    let stored = state.settings()?;
    if !same_settings(&stored, &settings) {
        settings = state.mutate_settings(|s| *s = settings.clone())?;
    }

    Ok(Bootstrap {
        app_version: app.package_info().version.to_string(),
        webview2_version: webview2_version(),
        os_version: os_version(),
        cpu_arch: cpu_arch(),
        total_memory: total_memory(),
        platform: std::env::consts::OS.to_string(),
        config_path: crate::l4d2::locator::real_case_path(state.config_path()),
        reset_failed: state
            .config_path()
            .parent()
            .and_then(crate::reset::take_failure),
        boot_aborted: crate::boot_aborted(),
        settings,
        location,
    })
}

/// 前端崩了就把原因落盘。
///
/// 白屏是用户最难描述、我们最难复现的一类故障：窗口一片空白，控制台又拿不到
/// （WebView2 的远程调试端口在这个环境里不开放）。前端在启动兜底里把错误原文
/// 发过来，这里追加到 `%LOCALAPPDATA%\SafeRoom\frontend-error.log`，
/// 事后直接看文件就知道断在哪一步。
///
/// 刻意用「追加」而不是「覆盖」：连着崩几次时，第一次的现场最完整。
#[tauri::command]
pub fn client_error(message: String, detail: Option<String>) -> AppResult<()> {
    let base = std::env::var("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    let dir = base.join("SafeRoom");
    let _ = std::fs::create_dir_all(&dir);

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().to_string())
        .unwrap_or_default();
    let line = format!(
        "[{stamp}] {message}\n{}\n\n",
        detail.unwrap_or_default()
    );

    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("frontend-error.log"))
    {
        let _ = file.write_all(line.as_bytes());
    }
    Ok(())
}

#[tauri::command]
pub fn app_info(app: AppHandle) -> AppResult<serde_json::Value> {
    let cfg = app.config();
    Ok(serde_json::json!({
        "name": cfg.product_name.clone(),
        "version": app.package_info().version.to_string(),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
    }))
}

/// 用户在「还有下载没跑完」的确认框里选了「仍然退出」。
///
/// 直接退，不再问第二次：能走到这个命令，说明前端已经确认过一遍。
#[tauri::command]
pub fn app_quit(app: AppHandle) {
    crate::tray::exit(&app);
}
