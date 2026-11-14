//! 托盘图标与「关闭窗口不退出」。
//!
//! 关掉主窗口只把它藏起来，程序留在任务栏右下角：下载队列、深链监听、
//! 半成品清扫都还在跑，点托盘图标随时叫回来。真正退出走托盘右键菜单。
//!
//! 为什么不给「关闭时退出」的开关：一旦加了，用户点 X 之后按习惯会再打开任务管理器
//! 确认一遍，反而更麻烦；退出这条路径放在托盘菜单里，位置固定、也不用记快捷键。

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Runtime};

/// 主窗口的 label（与 `tauri.conf.json` 里那个一致）
pub const MAIN: &str = "main";
const TRAY_ID: &str = "saferoom-tray";

/// 正在真退出。钩子先于 `CloseRequested` 生效，靠它区分「关窗口」和「退出程序」。
static QUITTING: AtomicBool = AtomicBool::new(false);

/// 建托盘：左键点图标 = 显示主界面，右键 = 菜单。
pub fn setup<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示主界面", true, None::<&str>)?;
    let hint = MenuItem::with_id(
        app,
        "hint",
        "关闭窗口不会退出，仍在这里驻留",
        false,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "退出 SafeRoom", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &hint, &quit])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("安全屋 SafeRoom — 双击或右键查看菜单")
        .menu(&menu)
        // 左键自己处理成「叫回窗口」，不弹菜单
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => reveal(app),
            "quit" => exit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                reveal(tray.app_handle());
                return;
            }
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                reveal(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

/// 把主窗口叫回来：可能被隐藏、也可能被最小化，两种都处理。
pub fn reveal<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN) else {
        return;
    };
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// 真正退出：先立旗子，再让窗口走一次正常的关闭流程。
///
/// 只调 `app.exit(0)` 也行，但那样 `CloseRequested` 里看不到旗子，
/// 有些平台会先被我们自己的「藏起来」逻辑拦下、退不干净。
pub fn exit<R: Runtime>(app: &AppHandle<R>) {
    QUITTING.store(true, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.destroy();
    }
    app.exit(0);
}

/// 关窗口时是不是该藏起来（而不是退出）。
///
/// 调试窗口、提醒小窗各有自己的逻辑，只有主窗口走这条路。
pub fn should_hide(label: &str) -> bool {
    label == MAIN && !QUITTING.load(Ordering::SeqCst)
}
