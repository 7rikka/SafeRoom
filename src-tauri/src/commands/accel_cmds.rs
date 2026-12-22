//! Steam 浏览加速（原「本地加速」）：开启 / 关闭 / 状态查询。

use super::prelude::*;

/// 读取当前 Steam 浏览加速状态（是否运行、端口、域名数、根证书指纹、请求计数、上次错误）。
#[tauri::command]
pub async fn accel_status(state: State<'_, AppState>) -> AppResult<crate::accel::AccelStatus> {
    Ok(crate::accel::status(&state))
}

/// 开启 Steam 浏览加速：启动本机回环加速代理，并自动从 IP 优选获取 IP。
///
/// 保留给旧前端 / 深链兼容；新界面走 `steam_accel_set`（会一并持久化开关）。
#[tauri::command]
pub async fn accel_start(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<crate::accel::AccelStatus> {
    let previous = state.settings()?;
    let prev_accel = previous.steam_accel;
    let prev_ip = previous.ip_optimize;
    if !prev_accel || !prev_ip {
        state.mutate_settings(|s| {
            s.steam_accel = true;
            s.ip_optimize = true;
        })?;
    }
    match crate::accel::start(&state).await {
        Ok(status) => {
            if let Ok(settings) = state.settings() {
                crate::cdn_ip::ensure_pool(&settings);
                crate::cdn_ip::start_if_stale(&app);
            }
            Ok(status)
        }
        Err(err) => {
            if !prev_accel && !prev_ip {
                let _ = state.mutate_settings(|s| {
                    s.steam_accel = false;
                    s.ip_optimize = false;
                });
            } else if !prev_accel {
                let _ = state.mutate_settings(|s| s.steam_accel = false);
            }
            Err(err)
        }
    }
}

/// 关闭 Steam 浏览加速：停掉本机回环加速代理并关闭开关（不动 IP 优选独立开关）。
#[tauri::command]
pub async fn accel_stop(state: State<'_, AppState>) -> AppResult<crate::accel::AccelStatus> {
    let status = crate::accel::stop(&state).await?;
    state.mutate_settings(|s| s.steam_accel = false)?;
    let settings = state.settings()?;
    if !crate::cdn_ip::pool_needed(&settings) {
        crate::cdn_ip::drop_pool();
    }
    Ok(status)
}
