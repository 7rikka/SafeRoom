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
