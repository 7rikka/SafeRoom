//! 托盘图标、右键菜单、「关闭窗口去哪」。
//!
//! 点主窗口的关闭按钮有两种去处，由设置里的 `close_behavior` 决定：默认收进托盘
//! （下载队列、深链监听、半成品清扫都还在跑，点托盘图标随时叫回来），也可以选
//! 「完全退出程序」。
//!
//! 不管走哪条路，真退出前都会数一眼队列：还有没跑完的下载时先弹一次确认，
//! 免得一按 X 把正下到一半的任务连着进程一起带走。
//!
//! 菜单为什么是自己画的（而不是 `Menu::with_items`）：
//! 原生菜单由系统绘制，配色、圆角、字体一样都改不了，摆在精心调过皮肤的主界面旁边
//! 像另一个时代的控件。这里改成一个透明的无边框小窗（`tray.html`），菜单项在网页里
//! 画，于是能直接吃同一套 CSS 变量：留白是实色白卡，雾璃是半透明玻璃，配色与明暗
//! 都跟着主界面走。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
const CARD_H: f64 = 194.0;
/// 卡片四周留给投影的透明边，和 CSS 里 `.tray` 的 padding 是同一个值
const SHADOW_PAD: f64 = 12.0;

/// 每次右键都发一次：页面收到后重新读一遍皮肤 / 明暗 / 配色。
///
/// 菜单窗口建好之后会一直藏着复用，页面只在加载时读过一次 localStorage；
/// 用户中途换了皮肤，下次右键就得靠这个事件把外观刷成新的。
/// （窗口本身是「指针划到托盘才建」，第一次右键时页面可能还没挂载，
/// 那种情况下 `TrayMenu.vue` 的 onMounted 会把外观读对。）
const EVENT_OPEN: &str = "tray://open";
/// 「打开 MOD 库」：主界面收到就切到库页
pub const EVENT_NAV: &str = "tray://nav";

/// 正在真退出。钩子先于 `CloseRequested` 生效，靠它区分「关窗口」和「退出程序」。
static QUITTING: AtomicBool = AtomicBool::new(false);

/// 菜单窗口最后一次被用到的时间（毫秒时间戳）。
///
/// 菜单窗建好之后一直藏着复用，但它本身是一整套 WebView2 渲染进程。用户一天
/// 只右键两三次的话，为一个菜单常驻六七十 MB 不划算，闲置久了就销毁，下次
/// 划到托盘图标上再重建（`warm_menu` 会在 hover 时就动手，来得及）。
static LAST_USED: AtomicU64 = AtomicU64::new(0);

/// 闲置多久销毁：10 分钟。短了会让「右键—收起—再右键」频繁重建（每次几百毫秒），
/// 长了等于白占内存；10 分钟足够覆盖连续操作，又不至于过夜还留着。
const IDLE_DESTROY_MS: u64 = 10 * 60 * 1000;
/// 多久查一次闲置状态
const IDLE_CHECK: Duration = Duration::from_secs(60);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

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
                // 指针一进托盘图标就把菜单窗悄悄建好（不显示）：右键时不用再等
                // WebView 冷启动，第一帧就是画好的菜单。用户从不碰托盘的话，
                // 这个窗口永远不会被创建，也就不占那套渲染进程。
                TrayIconEvent::Enter { .. } | TrayIconEvent::Move { .. } => warm_menu(app),
                _ => {}
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    start_idle_reaper(app);
    Ok(())
}

/// 每分钟看一眼：菜单窗藏着超过 [`IDLE_DESTROY_MS`] 就销毁，把渲染进程还回去。
fn start_idle_reaper<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(IDLE_CHECK);
        if handle.get_webview_window(MENU).is_none() {
            continue;
        }
        let sender = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            let Some(win) = sender.get_webview_window(MENU) else {
                return;
            };
            // 还开着（用户把它留在屏幕上了）就先不动，顺手把时间续上
            if win.is_visible().unwrap_or(false) {
                LAST_USED.store(now_ms(), Ordering::Relaxed);
                return;
            }
            if now_ms().saturating_sub(LAST_USED.load(Ordering::Relaxed)) < IDLE_DESTROY_MS {
                return;
            }
            // 只在主线程销毁；失败就退一步藏起来，至少别留在屏幕上
            if win.destroy().is_err() {
                let _ = win.hide();
            }
        });
    });
}

/// 正在后台预热菜单窗口。鼠标在图标上会连续发很多 `Move`，别每个都去建一次。
static WARMING: AtomicBool = AtomicBool::new(false);
/// 建过一次失败就别再试了，否则每次划过托盘都刷一条警告
static WARM_FAILED: AtomicBool = AtomicBool::new(false);

/// 睡前预热：指针停在托盘图标上时提前把菜单窗建好（隐藏），右键就能立刻弹出。
///
/// 创建动作投递到主线程跑，不在托盘的消息回调栈里直接初始化 WebView2。
fn warm_menu<R: Runtime>(app: &AppHandle<R>) {
    if app.get_webview_window(MENU).is_some() || WARM_FAILED.load(Ordering::Relaxed) {
        return;
    }
    if WARMING.swap(true, Ordering::SeqCst) {
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        let sender = handle.clone();
        let posted = handle.run_on_main_thread(move || {
            if menu_window(&sender).is_none() {
                WARM_FAILED.store(true, Ordering::Relaxed);
            }
            WARMING.store(false, Ordering::SeqCst);
        });
        if posted.is_err() {
            WARMING.store(false, Ordering::SeqCst);
        }
    });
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
    LAST_USED.store(now_ms(), Ordering::Relaxed);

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
    LAST_USED.store(now_ms(), Ordering::Relaxed);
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
    // 回到前台：把 WebView2 从低内存档位调回正常
    crate::memory::on_window_shown(app);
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

/// 「退出被拦下、等用户确认」事件。载荷是还在跑的任务数。
pub const EVENT_QUIT_CONFIRM: &str = "app://quit-confirm";

/// 已经在退出流程里了（放行关闭，别再拦一次）。
pub fn is_quitting() -> bool {
    QUITTING.load(Ordering::SeqCst)
}

/// 关窗口时该不该收进托盘：读设置，坏值（手改错 / 老配置没这一项）按默认。
fn close_to_tray<R: Runtime>(app: &AppHandle<R>) -> bool {
    let behavior = app
        .try_state::<crate::state::AppState>()
        .and_then(|state| state.settings().ok())
        .map(|s| s.close_behavior)
        .unwrap_or_else(|| crate::settings::CLOSE_BEHAVIOR_TRAY.to_string());
    behavior != crate::settings::CLOSE_BEHAVIOR_QUIT
}

/// 退出前的统一入口：有下载在跑就先问一句，没有就直接退。
///
/// 返回 `true` 表示已经发起退出，调用方不用再做什么；`false` 表示被拦下了——
/// 前端会收到 [`EVENT_QUIT_CONFIRM`]，由用户在弹框里决定退不退。
pub fn request_quit<R: Runtime>(app: &AppHandle<R>) -> bool {
    let running = app
        .try_state::<crate::state::AppState>()
        .map(|state| state.downloads.running_count())
        .unwrap_or(0);
    if running == 0 {
        exit(app);
        return true;
    }
    // 窗口可能正藏在托盘里：不叫回来，弹框就没地方显示
    reveal(app);
    let _ = app.emit_to(MAIN, EVENT_QUIT_CONFIRM, running);
    crate::logs::info("tray", format!("{running} 个下载任务未完成，退出前先确认"));
    false
}

/// 主窗口点了关闭按钮。
///
/// 两种去处都先 `prevent_close`（见 `lib.rs` 的调用点）：就算是要退出，也统一走
/// [`exit`]，那样 QUITTING 旗子和窗口销毁只有一条路径，不会漏清理。
pub fn on_main_close<R: Runtime>(app: &AppHandle<R>) {
    if close_to_tray(app) {
        if let Some(win) = app.get_webview_window(MAIN) {
            let _ = win.hide();
            // 收进托盘后界面看不见了：让 WebView2 进低内存档位并回收工作集
            crate::memory::on_window_hidden(app);
        }
        crate::logs::info("tray", "主窗口已收进托盘（程序仍在运行）");
        return;
    }
    request_quit(app);
}

/// 收起菜单窗口（已经藏起来、没建过都算成功）。
pub fn hide_menu<R: Runtime>(app: &AppHandle<R>) {
    if let Some(win) = app.get_webview_window(MENU) {
        let _ = win.hide();
    }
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
        "restart" => {
            restart(&app);
        }
        // 托盘里的「退出」和点 X 走同一条路：有下载在跑就先问一句
        "quit" => {
            request_quit(&app);
        }
        other => crate::logs::warn("tray", format!("未知的托盘菜单动作：{other}")),
    }
}

/// 托盘里「重启程序」：拉起一个新进程替换自己，不删任何配置。
///
/// 复用 [`crate::reset::relaunch`] 的拉起经验：先起新进程（带重启暗号，单实例闸口会让它
/// 等旧进程退出），等它站稳再让旧进程正常退出；出错时把原因用桌面通知报出来。
///
/// 不碰下载队列：这里和点 X 退出再打开走同一条恢复路径——没下完的任务在
/// `DownloadManager::restore` 里重新排回 `queued`，新进程启动后自动接着下。
/// 要是先 `pause_all` 再退，落盘的状态会变成「已暂停」，重启后就没人替用户点继续了。
fn restart(app: &AppHandle) {
    let state = app.state::<crate::state::AppState>();
    let Some(dir) = state.config_path().parent().map(|p| p.to_path_buf()) else {
        crate::logs::warn("tray", "重启：找不到配置目录");
        return;
    };
    crate::logs::info("tray", "托盘菜单：重启程序");
    if let Err(e) = crate::reset::relaunch(app, &dir) {
        crate::logs::warn("tray", format!("重启程序失败：{e}"));
        crate::notify::push(
            app,
            crate::notify::Notice {
                kind: "error".to_string(),
                title: "重启程序失败".to_string(),
                body: e,
            },
        );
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
