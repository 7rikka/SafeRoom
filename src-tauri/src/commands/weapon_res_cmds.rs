//! 工具箱「武器资源」：浏览官方物品脚本参数、关联声音与试听。

use super::prelude::*;

/// 官方全部物品（枪械 / 近战 / 医疗 / 投掷物 / 可搬运物品 / 感染者攻击）目录。
#[tauri::command]
pub async fn item_catalog() -> AppResult<crate::weapon_res::ItemCatalog> {
    tauri::async_runtime::spawn_blocking(crate::weapon_res::catalog)
        .await
        .map_err(|e| AppError::other(format!("武器资源目录任务异常: {e}")))
}

/// 单个物品的完整脚本字段、关联声音与试听排程。
#[tauri::command]
pub async fn item_detail(key: String) -> AppResult<crate::weapon_res::ItemDetail> {
    tauri::async_runtime::spawn_blocking(move || crate::weapon_res::detail(&key))
        .await
        .map_err(|e| AppError::other(format!("武器资源详情任务异常: {e}")))?
}

/// 试听某个原版音效，返回 `data:audio/...;base64,...`。
#[tauri::command]
pub async fn item_sound(path: String) -> AppResult<String> {
    tauri::async_runtime::spawn_blocking(move || crate::weapon_res::sound_url(&path))
        .await
        .map_err(|e| AppError::other(format!("读取试听音频异常: {e}")))?
}
