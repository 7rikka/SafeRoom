//! 托盘图标、右键菜单、「关闭窗口不退出」。
//!
//! 关掉主窗口只把它藏起来，程序留在任务栏右下角：下载队列、深链监听、
//! 半成品清扫都还在跑，点托盘图标随时叫回来。真正退出走托盘右键菜单。
//!
//! 为什么不给「关闭时退出」的开关：一旦加了，用户点 X 之后按习惯会再打开任务管理器
//! 确认一遍，反而更麻烦；退出这条路径放在托盘菜单里，位置固定、也不用记快捷键。
//!
//! 菜单为什么是自己画的（而不是 `Menu::with_items`）：
//! 原生菜单由系统绘制，配色、圆角、字体一样都改不了，摆在精心调过皮肤的主界面旁边
//! 像另一个时代的控件。这里改成一个透明的无边框小窗（`tray.html`），菜单项在网页里
//! 画，于是能直接吃同一套 CSS 变量：留白是实色白卡，雾璃是半透明玻璃，配色与明暗
//! 都跟着主界面走。

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Rect, Runtime, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

/// 主窗口的 label（与 `tauri.conf.json` 里那个一致）
pub const MAIN: &str = "main";
/// 托盘菜单那个窗口的 label
pub const MENU: &str = "tray-menu";
const TRAY_ID: &str = "saferoom-tray";

/// 菜单卡片本身的逻辑尺寸。
///
/// **改这里必须同步 `src/TrayMenu.vue` 里的 `.menu`**：窗口尺寸由这里定，
/// 页面只负责把卡片撑满；行高 + 间距 + 内边距加起来得正好等于 `CARD_H`，
/// 否则要么底部多一条空隙，要么最后一行被裁掉半截。
///
/// 宽度按最长那项（「打开 MOD 库」约 75px + 图标 + 内边距 ≈ 118px）留了点余量：
/// 固定宽度的菜单一旦宽过内容太多，右边就会空出一大块，看着像没做完。
const CARD_W: f64 = 156.0;
const CARD_H: f64 = 159.0;
/// 卡片四周留给投影的透明边，和 CSS 里 `.tray` 的 padding 是同一个值
const SHADOW_PAD: f64 = 12.0;

/// 每次右键都发一次：页面收到后重新读一遍皮肤 / 明暗 / 配色。
///
/// 菜单窗口是启动时建好藏着的，只在加载时读过一次 localStorage；用户中途换了皮肤，
/// 下次右键就得靠这个事件把外观刷成新的。
const EVENT_OPEN: &str = "tray://open";
/// 「打开 MOD 库」：主界面收到就切到库页
pub const EVENT_NAV: &str = "tray://nav";

/// 正在真退出。钩子先于 `CloseRequested` 生效，靠它区分「关窗口」和「退出程序」。
static QUITTING: AtomicBool = AtomicBool::new(false);

/// 建托盘：左键点图标 = 显示主界面，右键 = 自绘菜单。
pub fn setup<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("安全屋 SafeRoom — 左键叫回窗口，右键打开菜单")
        // 左键自己处理成「叫回窗口」，系统菜单一个都不要
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            let app = tray.app_handle();
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => reveal(app),
                // 双击的第一下已经走过一次 Click，这里再叫一次不会有副作用
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => reveal(app),
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Up,
                    rect,
                    ..
                } => open_menu(app, rect),
                _ => {}
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;

    // 菜单窗口提前建好藏起来：右键要立刻出来，等 WebView 冷启动会慢半拍
    if menu_window(app).is_none() {
        crate::logs::warn("tray", "托盘菜单窗口创建失败，右键将没有反应");
    }
    Ok(())
}

/// 取（必要时创建）菜单窗口。创建失败返回 `None`。
fn menu_window<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    if let Some(win) = app.get_webview_window(MENU) {
        return Some(win);
    }

    let mut builder = WebviewWindowBuilder::new(app, MENU, WebviewUrl::App("tray.html".into()))
        .title("SafeRoom 菜单")
        .inner_size(CARD_W + SHADOW_PAD * 2.0, CARD_H + SHADOW_PAD * 2.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .closable(false)
        .focused(false)
        .visible(false);
    if let Some(args) = crate::main_browser_args(app) {
        builder = builder.additional_browser_args(&args);
    }
    let win = builder
        .build()
        .map_err(|e| crate::logs::warn("tray", format!("托盘菜单窗口创建失败：{e}")))
        .ok()?;

    // 点到别处就收起 —— 右键菜单最基本的期待。
    // 用窗口自己的回调，不和 lib.rs 那个全局 `on_window_event`（管「关窗口藏托盘」）抢。
    let handle = win.clone();
    win.on_window_event(move |event| {
        if let WindowEvent::Focused(false) = event {
            let _ = handle.hide();
        }
    });

    Some(win)
}

/// 右键：把菜单摆在图标旁边（贴屏幕下沿就往上长），再叫页面重读外观。
fn open_menu<R: Runtime>(app: &AppHandle<R>, rect: Rect) {
    let Some(win) = menu_window(app) else {
        return;
    };
    place(&win, rect);
    // 先发事件再显示：页面在隐藏状态下把皮肤 / 配色刷好，弹出时第一帧就是对的
    let _ = win.emit(EVENT_OPEN, ());
    if let Err(e) = win.show() {
        crate::logs::warn("tray", format!("托盘菜单弹出失败：{e}"));
        return;
    }
    // 拿不到焦点时点别处就不会触发 blur（Windows 偶尔会拒绝后台进程抢前台），
    // 这里补一次；失败也不影响用 —— Esc、再点一次图标都能关掉。
    let _ = win.set_focus();
}

/// 摆位：优先「贴着图标往上长」（托盘一般在屏幕下沿），图标在上半屏则往下。
fn place<R: Runtime>(win: &WebviewWindow<R>, rect: Rect) {
    // 缩放以**图标所在那块屏**为准：多屏不同 DPI 时，窗口当前的缩放可能还是上一块屏的，
    // 拿它算出来的尺寸挪过去就差一圈。
    let cursor_scale = win.scale_factor().unwrap_or(1.0);
    let monitor = {
        let icon = rect.position.to_physical::<i32>(cursor_scale);
        win.app_handle()
            .monitor_from_point(icon.x as f64, icon.y as f64)
            .ok()
            .flatten()
            .or_else(|| win.primary_monitor().ok().flatten())
    };
    let scale = monitor
        .as_ref()
        .map(|m| m.scale_factor())
        .unwrap_or(cursor_scale);

    let w = ((CARD_W + SHADOW_PAD * 2.0) * scale).round() as i32;
    let h = ((CARD_H + SHADOW_PAD * 2.0) * scale).round() as i32;
    // DPI 变了（换显示器、改缩放）窗口尺寸得跟着改，否则卡片会被拉伸或裁掉
    let _ = win.set_size(PhysicalSize::new(w.max(1) as u32, h.max(1) as u32));

    // `Rect` 里存的是 Logical / Physical 的枚举，统一换算成物理像素再算坐标
    let icon = rect.position.to_physical::<i32>(scale);
    let icon_size = rect.size.to_physical::<u32>(scale);
    let icon_w = icon_size.width as i32;
    let icon_h = icon_size.height as i32;
    let cx = icon.x + icon_w / 2;

    let (ax, ay, aw, ah) = match monitor {
        Some(m) => {
            let a = m.work_area();
            (
                a.position.x,
                a.position.y,
                a.size.width as i32,
                a.size.height as i32,
            )
        }
        // 拿不到屏幕信息就按 1080p 处理，至少别算出负数坐标
        None => (0, 0, 1920, 1080),
    };

    let up = icon.y + icon_h / 2 > ay + ah / 2;
    let y = if up { icon.y - h } else { icon.y + icon_h };
    let x = cx - w / 2;

    // 夹进工作区：靠边的图标也不会让菜单钻到屏幕外
    let x = x.clamp(ax, (ax + aw - w).max(ax));
    let y = y.clamp(ay, (ay + ah - h).max(ay));
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

/// 把主窗口叫回来：可能被隐藏、也可能被最小化，两种都处理。
pub fn reveal<R: Runtime>(app: &AppHandle<R>) {
    // 叫回窗口的路径不止一条（左键点图标、菜单里的「显示窗口」、菜单里的「打开 MOD 库」），
    // 都从这里收菜单，省得某个入口漏掉、菜单留在屏幕上。
    hide_menu(app);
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
    hide_menu(app);
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.destroy();
    }
    app.exit(0);
}

/// 收起菜单窗口（已经藏起来、没建过都算成功）。
pub fn hide_menu<R: Runtime>(app: &AppHandle<R>) {
    if let Some(win) = app.get_webview_window(MENU) {
        let _ = win.hide();
    }
}

/// 关窗口时是不是该藏起来（而不是退出）。
///
/// 调试窗口、提醒小窗各有自己的逻辑，只有主窗口走这条路。
pub fn should_hide(label: &str) -> bool {
    label == MAIN && !QUITTING.load(Ordering::SeqCst)
}

/* ---------------- 菜单页回调 ---------------- */

/// 收起菜单（按 Esc、页面兜底的失焦）
#[tauri::command]
pub fn tray_menu_hide(app: AppHandle) {
    hide_menu(&app);
}

/// 菜单项被点：先收菜单再干活，别让窗口在动作执行期间还挡在屏幕上。
#[tauri::command]
pub fn tray_menu_action(app: AppHandle, action: String) {
    hide_menu(&app);
    match action.as_str() {
        "show" => reveal(&app),
        "game" => launch_game(&app),
        "library" => {
            // 先把主窗口叫回来再切页：藏在托盘里时切了也看不见
            reveal(&app);
            let _ = app.emit_to(MAIN, EVENT_NAV, "library");
        }
        "quit" => exit(&app),
        other => crate::logs::warn("tray", format!("未知的托盘菜单动作：{other}")),
    }
}

/// 托盘里「打开游戏」：和主界面那颗按钮走同一套逻辑（带用户设的启动参数）。
///
/// 出错时这里没地方显示 toast（菜单已经收起来了），改用桌面提醒兜住 ——
/// 静默失败最难受：点了没反应，用户只能反复点。
fn launch_game(app: &AppHandle) {
    let state = app.state::<crate::state::AppState>();
    let options = state.settings().map(|s| s.launch_options).unwrap_or_default();
    if let Err(e) = crate::commands::game_launch(state, Some(options)) {
        crate::notify::push(
            app,
            crate::notify::Notice {
                kind: "error".to_string(),
                title: "启动游戏失败".to_string(),
                body: e.to_string(),
            },
        );
    }
}
