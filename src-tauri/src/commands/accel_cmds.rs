//! 本地加速：开启 / 关闭 / 状态查询。

use super::prelude::*;

/// 读取当前本地加速状态（是否运行、端口、域名数、根证书指纹、请求计数、上次错误）。
#[tauri::command]
pub async fn accel_status(state: State<'_, AppState>) -> AppResult<crate::accel::AccelStatus> {
    Ok(crate::accel::status(&state))
}

/// 开启本地加速：会弹一次管理员授权（改 hosts、安装受信任根证书）。
#[tauri::command]
pub async fn accel_start(state: State<'_, AppState>) -> AppResult<crate::accel::AccelStatus> {
    crate::accel::start(&state).await
}

/// 关闭本地加速：还原 hosts 与根证书，停止本机代理。
#[tauri::command]
pub async fn accel_stop(state: State<'_, AppState>) -> AppResult<crate::accel::AccelStatus> {
    crate::accel::stop(&state).await
}
