//! 系统托盘图标与右键菜单（对应主线 `src-tauri/src/tray.rs` + `src/TrayMenu.vue`）。
//!
//! 左键点图标叫回主窗口，右键弹出五项菜单：显示窗口 / 打开游戏 / 打开 MOD 库 / 重启程序 / 退出，
//! 与主线完全一致。Rune 的 `rune::Tray` 在 Windows 上跑独立线程，窗口收进托盘后仍能
//! 响应点击，因此不需要自己写 `Shell_NotifyIcon`。
//!
//! Windows 下菜单不是系统原生绘制：把原生菜单留空，`TrayEvent::MenuOpened` 会在右键时
//! 仍被派发（且原生 `TrackPopupMenu` 因空菜单被跳过），由此打开 `views::tray_menu` 的
//! 无边框共享小窗，和主线一样吃同一套主题变量（雾璃白玻璃 / 实色卡 / 深浅配色）。
//! 当前 Rune 的 Windows 共享窗口不支持 transparent（会栈溢出），故外围无透明投影余量；
//! 非 Windows 或自绘小窗创建失败时退回原生菜单。

use std::sync::OnceLock;

use rune::{AppHandle, Tray, TrayError, TrayEvent, TrayIcon, TrayItem, TraySpec, WindowHandle};

use crate::App;

/// 主窗口的 `AppHandle`，供关闭按钮和托盘菜单动作从任意线程唤回 / 隐藏窗口。
static HANDLE: OnceLock<AppHandle<App>> = OnceLock::new();
/// 托盘图标句柄：自绘菜单创建失败时可切回原生菜单。
static TRAY: OnceLock<Tray> = OnceLock::new();
/// 自绘菜单小窗句柄。
static MENU_HANDLE: OnceLock<WindowHandle> = OnceLock::new();

/// 与主线 `tray.rs` 的 tooltip 一致。
const TOOLTIP: &str = "安全屋 SafeRoom — 左键叫回窗口，右键打开菜单";

/// 创建托盘图标。图标保存在进程级静态里，直到应用退出。
pub fn setup(handle: &AppHandle<App>) -> Result<(), TrayError> {
    let _ = HANDLE.set(handle.clone());
    // 与主线共用同一枚图标，缩到 32×32 供 Win32 托盘按 DPI 下采样。
    let icon = TrayIcon::from_png_resized(include_bytes!("../assets/icon.png"), 32)?;
    let spec = TraySpec::new("com.saferoom.app.tray", "SafeRoom", icon)
        .tooltip(TOOLTIP)
        // Windows 用 MenuOpened 打开自绘菜单，原生菜单必须为空，否则两个菜单会一起弹
        .menu(if cfg!(windows) { vec![] } else { menu_items() });
    let h = handle.clone();
    let tray = Tray::new(spec, move |event| match event {
        // 左键 / 键盘选中：收起菜单并唤回主窗口（对应主线 tray::reveal）
        TrayEvent::Activate { .. } => {
            hide_menu();
            h.open();
        }
        // 原生菜单兜底路径的菜单项在托盘线程上回调，交给主线程的 App::tray_action
        TrayEvent::Menu(id) => {
            h.update(move |s, tx| s.tray_action(&id, tx));
        }
        #[cfg(windows)]
        TrayEvent::MenuOpened => {
            if let Some((x, y)) = cursor_pos() {
                h.update(move |s, _tx| s.tray_menu_open_at(x, y));
            }
        }
        _ => {}
    })?;
    let _ = TRAY.set(tray);
    Ok(())
}

/// 菜单项与主线 `TrayMenu.vue` 的 ITEMS 一一对应（原生兜底路径用）。
pub fn menu_items() -> Vec<TrayItem> {
    vec![
        TrayItem::action("show", "显示窗口"),
        TrayItem::action("game", "打开游戏"),
        TrayItem::action("library", "打开 MOD 库"),
        TrayItem::action("restart", "重启程序"),
        TrayItem::Separator,
        TrayItem::action("quit", "退出"),
    ]
}

/// 自绘菜单窗口创建后登记句柄（由 `SharedWindowSpec::on_created` 调用）。
/// 共享窗口的 `visible(false)` 选项在 Windows 上不会生效，这里显式隐藏一次。
pub fn register_menu_handle(h: WindowHandle) {
    h.hide();
    let _ = MENU_HANDLE.set(h);
}

/// 自绘菜单是否已经就绪。
pub fn menu_handle() -> Option<&'static WindowHandle> {
    MENU_HANDLE.get()
}

/// 自绘菜单创建失败：退回系统原生菜单，保证托盘右键永远可用。
pub fn fallback_to_native_menu() {
    if let Some(t) = TRAY.get() {
        t.set_menu(menu_items());
    }
}

/// 右键位置弹出自绘菜单；句柄尚未就绪时什么也不做（首帧就会建好）。
pub fn show_menu_at(px: i32, py: i32) {
    let Some(h) = MENU_HANDLE.get() else { return };
    let (x, y) = crate::window_state::tray_menu_position(px, py);
    h.set_position((x, y));
    h.show();
    h.focus();
}

/// 收起自绘菜单。
pub fn hide_menu() {
    if let Some(h) = MENU_HANDLE.get() {
        h.hide();
    }
}

/// 把主窗口叫回来：隐藏或最小化都还原并激活。
pub fn reveal() -> bool {
    hide_menu();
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

/// 取鼠标当前位置（物理像素）；`MenuOpened` 在托盘线程上同步派发，正是右键的位置。
#[cfg(windows)]
fn cursor_pos() -> Option<(i32, i32)> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    unsafe extern "system" {
        fn GetCursorPos(lp_point: *mut Point) -> i32;
    }
    let mut p = Point { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut p) } != 0 {
        Some((p.x, p.y))
    } else {
        None
    }
}
