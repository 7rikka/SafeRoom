//! 启动握手与应用信息。

use super::prelude::*;
use super::*;

/// serde 默认 true：老前端不带这个字段时保持「生成 VMT」的旧行为
pub(super) fn default_true() -> bool {
    true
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
        platform: std::env::consts::OS.to_string(),
        config_path: state.config_path().to_string_lossy().to_string(),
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
