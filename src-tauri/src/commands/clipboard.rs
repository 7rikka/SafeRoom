//! 系统剪贴板：只给输入框自定义右键菜单的「粘贴」用。
//!
//! 为什么不用 Web 那套：WebView2 里 `navigator.clipboard.readText()` 需要权限询问，
//! Tauri 没接这个询问，实测 Promise 永远不 settle（30 秒都不返回）；
//! `document.execCommand("paste")` 在 WebView2 里也直接返回 false。
//! 读剪贴板只能走 Rust：arboard 在 Windows 下调 Win32 剪贴板 API，不受窗口焦点
//! 和权限弹窗影响。写剪贴板仍在前端（`utils.copyText`：navigator + execCommand 兜底）。

use super::prelude::*;

/// 读系统剪贴板里的纯文本。
///
/// 剪贴板为空、或里面是图片 / 文件时返回空串而不是报错：那只是「没有可粘贴的
/// 文字」，前端据此给一句轻提示，不该按异常处理。
#[tauri::command]
pub fn clipboard_read_text() -> AppResult<String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| AppError::other(format!("打开剪贴板失败：{e}")))?;
    match clipboard.get_text() {
        Ok(text) => Ok(text),
        Err(arboard::Error::ContentNotAvailable) => Ok(String::new()),
        Err(e) => Err(AppError::other(format!("读取剪贴板失败：{e}"))),
    }
}
