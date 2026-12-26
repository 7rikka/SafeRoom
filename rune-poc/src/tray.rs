//! 系统托盘图标与右键菜单（对应主线 `src-tauri/src/tray.rs` + `src/TrayMenu.vue`）。
//!
//! 左键点图标叫回主窗口，右键弹出四项菜单：显示窗口 / 打开游戏 / 打开 MOD 库 / 退出，
//! 与主线完全一致。Rune 的 `rune::Tray` 在 Windows 上跑独立线程，窗口收进托盘后仍能
//! 响应点击，因此不需要自己写 `Shell_NotifyIcon`。
//!
//! 菜单由系统原生绘制（Rune 的托盘 API 只提供原生菜单），而主线是透明无边框自绘窗口；
//! 菜单项、顺序、分隔线、动作路径都按主线对齐。

use std::sync::OnceLock;

use rune::{AppHandle, Tray, TrayError, TrayEvent, TrayIcon, TrayItem, TraySpec};

use crate::App;

/// 主窗口的 `AppHandle`，供关闭按钮和托盘菜单动作从任意线程唤回 / 隐藏窗口。
static HANDLE: OnceLock<AppHandle<App>> = OnceLock::new();

/// 与主线 `tray.rs` 的 tooltip 一致。
const TOOLTIP: &str = "安全屋 SafeRoom — 左键叫回窗口，右键打开菜单";

/// 创建托盘图标。返回值必须由调用方持有到 `App::run()` 结束，drop 即移除图标。
pub fn setup(handle: &AppHandle<App>) -> Result<Tray, TrayError> {
    let _ = HANDLE.set(handle.clone());
    // 与主线共用同一枚图标，缩到 32×32 供 Win32 托盘按 DPI 下采样。
    let icon = TrayIcon::from_png_resized(include_bytes!("../assets/icon.png"), 32)?;
    let spec = TraySpec::new("com.saferoom.app.tray", "SafeRoom", icon)
        .tooltip(TOOLTIP)
        .menu(menu_items());
    let h = handle.clone();
    Tray::new(spec, move |event| match event {
        // 左键 / 键盘选中：唤回并激活主窗口（对应主线 tray::reveal）
        TrayEvent::Activate { .. } => h.open(),
        // 原生菜单项在托盘线程上回调，交给主线程的 App::tray_action 处理
        TrayEvent::Menu(id) => {
            h.update(move |s, tx| s.tray_action(&id, tx));
        }
        _ => {}
    })
}

/// 菜单项与主线 `TrayMenu.vue` 的 ITEMS 一一对应。
fn menu_items() -> Vec<TrayItem> {
    vec![
        TrayItem::action("show", "显示窗口"),
        TrayItem::action("game", "打开游戏"),
        TrayItem::action("library", "打开 MOD 库"),
        TrayItem::Separator,
        TrayItem::action("quit", "退出"),
    ]
}

/// 把主窗口叫回来：隐藏或最小化都还原并激活。
pub fn reveal() -> bool {
    if let Some(h) = HANDLE.get() {
        h.open();
        true
    } else {
        false
    }
}

/// 收进托盘：隐藏窗口但保留进程与状态（不同于最小化，任务栏不留按钮）。
pub fn hide() -> bool {
    if let Some(h) = HANDLE.get() {
        h.hide();
        true
    } else {
        false
    }
}
