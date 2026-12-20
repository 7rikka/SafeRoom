//! 首页 Steam 卡片：本机登录状态 + 正在玩 L4D2 的好友。

use super::prelude::*;

/// 一次取完本机 Steam 登录状态与（有 Key 时）正在玩 L4D2 的好友。
///
/// 内部要跑 `tasklist` 并做若干次 HTTPS 请求，必须 async + `spawn_blocking`：
/// 同步命令跑在主线程上，网络一卡整窗都画不出来。
#[tauri::command]
pub async fn steam_presence(
    state: State<'_, AppState>,
) -> AppResult<crate::steam_friends::SteamPresence> {
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || crate::steam_friends::presence(&settings))
        .await
        .map_err(|e| AppError::other(format!("Steam 状态查询任务异常: {e}")))
}

/// 当前登录账号在 L4D2 下订阅的工坊 MOD 列表。
///
/// 只能走 Steam Web API（自带 Key）；没配 Key 或账号读不到时返回带原因的错误，
/// 界面直接把原因显示在弹窗里。
#[tauri::command]
pub async fn steam_subscriptions(
    state: State<'_, AppState>,
) -> AppResult<crate::steam_subs::SubscriptionsPayload> {
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || crate::steam_subs::subscriptions(&settings))
        .await
        .map_err(|e| AppError::other(format!("订阅列表查询任务异常: {e}")))?
}

/// 订阅或取消订阅一个工坊物品（写操作会改用户账号，失败原因原样回给界面）。
#[tauri::command]
pub async fn steam_subscription_set(
    state: State<'_, AppState>,
    id: String,
    subscribe: bool,
) -> AppResult<()> {
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::steam_subs::set_subscription(&settings, &id, subscribe)
    })
    .await
    .map_err(|e| AppError::other(format!("订阅操作任务异常: {e}")))?
}
