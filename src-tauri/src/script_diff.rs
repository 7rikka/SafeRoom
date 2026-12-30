//! 脚本比对窗口：独立应用内窗口，并排显示原版脚本与当前 MOD 脚本的差异。
//!
//! 和调试窗口一样用独立 HTML 入口（`diff.html`），可以拖到副屏和主窗口并排看；
//! 同一个窗口只开一个，重复点不同武器的「脚本比对」时复用并刷新内容。

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

/// 窗口标签，前后端约好
pub const LABEL: &str = "script-diff";
/// 复用窗口时通知前端换一份内容
pub const EVENT: &str = "script-diff://load";

/// 当前要比对的目标（哪个库里的哪个 MOD 的哪个脚本）
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiffTarget {
    pub library_id: Option<String>,
    pub file_name: String,
    pub script: String,
    /// 武器显示名（窗口标题用）
    pub name: String,
}

static CURRENT: Mutex<Option<DiffTarget>> = Mutex::new(None);

/// 窗口首次加载时来拿当前目标（避免依赖事件到达时机）
pub fn current() -> Option<DiffTarget> {
    CURRENT.lock().ok().and_then(|slot| slot.clone())
}

/// 打开（已存在就聚焦并通知换内容），不重复创建。
pub fn open(app: &AppHandle, target: DiffTarget) -> Result<(), String> {
    if let Ok(mut slot) = CURRENT.lock() {
        *slot = Some(target.clone());
    }

    let title = if target.name.trim().is_empty() {
        "脚本比对".to_string()
    } else {
        format!("脚本比对 · {}", target.name.trim())
    };

    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.set_title(&title);
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        let _ = win.emit(EVENT, &target);
        return Ok(());
    }

    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("diff.html".into()))
        .title(title)
        .inner_size(1180.0, 760.0)
        .min_inner_size(760.0, 440.0)
        .resizable(true);
    // 必须和主窗口用同一组浏览器参数：否则同一个 user data dir 下 WebView2
    // 会拒绝第二个环境，报 0x8007139F。
    if let Some(args) = crate::main_browser_args(app) {
        builder = builder.additional_browser_args(&args);
    }
    builder
        .build()
        .map(|_| ())
        .map_err(|e| format!("无法打开脚本比对窗口：{e}"))
}
