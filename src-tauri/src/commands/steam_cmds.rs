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
