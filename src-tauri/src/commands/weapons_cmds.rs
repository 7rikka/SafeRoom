//! 质检「武器」页签：解析一个 MOD 改了哪些武器 / 文本 / 声音，并读取试听音频。

use super::prelude::*;

/// 读一个 MOD 的武器改动报告。不是武器 MOD 时返回 `isWeapon: false`。
#[tauri::command]
pub async fn mod_weapons(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<crate::weapons::WeaponReport> {
    let settings = state.settings()?;
    let key = file_name.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        crate::weapons::report(&ctx.mods_dir, &key)
    })
    .await
    .map_err(|e| AppError::other(format!("武器解析任务异常: {e}")))?
}

/// 试听某个音效文件，返回 `data:audio/...;base64,...`（MOD 内优先，缺了用官方）。
#[tauri::command]
pub async fn weapon_sound(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
    path: String,
) -> AppResult<String> {
    let settings = state.settings()?;
    let key = file_name.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        crate::weapons::sound_data_url(&ctx.mods_dir, &key, &path)
    })
    .await
    .map_err(|e| AppError::other(format!("读取试听音频异常: {e}")))?
}

/// 读取原版 + MOD 的脚本原文，供脚本比对窗口做行级差异展示。
#[tauri::command]
pub async fn weapon_script_pair(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
    script: String,
) -> AppResult<crate::weapons::ScriptPair> {
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        crate::weapons::script_pair(&ctx.mods_dir, &file_name, &script)
    })
    .await
    .map_err(|e| AppError::other(format!("脚本比对读取异常: {e}")))?
}

/// 打开脚本比对窗口；已存在时复用并刷新内容。
///
/// 必须是 async：窗口创建需要主线程继续泵消息，同步命令里 `build()` 会把窗口
/// 卡死在 about:blank（同调试窗口）。
#[tauri::command]
pub async fn open_script_diff(
    app: AppHandle,
    library_id: Option<String>,
    file_name: String,
    script: String,
    name: String,
) -> AppResult<()> {
    let handle = app.clone();
    let target = crate::script_diff::DiffTarget {
        library_id,
        file_name,
        script,
        name,
    };
    tauri::async_runtime::spawn_blocking(move || crate::script_diff::open(&handle, target))
        .await
        .map_err(|e| AppError::other(format!("打开脚本比对窗口异常: {e}")))?
        .map_err(AppError::other)
}

/// 脚本比对窗口挂载时来拿当前目标。
#[tauri::command]
pub fn script_diff_current() -> Option<crate::script_diff::DiffTarget> {
    crate::script_diff::current()
}
