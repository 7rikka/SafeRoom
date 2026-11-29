//! 调试窗口：一个独立的、只显示后台日志的窗口。
//!
//! 用独立的 HTML 入口（`debug.html`）而不是在主界面里加一层浮层，
//! 好处是可以拖到副屏、和主窗口并排对照，关掉主窗口的页面状态也不互相影响。

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

/// 窗口标签，前后端约好用这个字符串
pub const LABEL: &str = "debug-log";

/// 打开（已存在就聚焦），不重复创建。
pub fn open(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        return Ok(());
    }

    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("debug.html".into()))
        .title("后台日志 · 调试模式")
        .inner_size(880.0, 560.0)
        .min_inner_size(520.0, 320.0)
        .resizable(true);
    // 必须和主窗口用同一组浏览器参数：否则同一个 user data dir 下 WebView2
    // 会拒绝第二个环境，报 0x8007139F（「组或资源的状态不是…」）。
    if let Some(args) = crate::main_browser_args(app) {
        builder = builder.additional_browser_args(&args);
    }
    builder
        .build()
        .map(|_| ())
        .map_err(|e| format!("无法打开日志窗口：{e}"))
}

/// 关闭日志窗口（不存在时静默）。
pub fn close(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.close();
    }
}

pub fn is_open(app: &AppHandle) -> bool {
    app.get_webview_window(LABEL).is_some()
}
