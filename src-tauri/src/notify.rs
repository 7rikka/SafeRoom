//! 桌面右下角的下载提醒。
//!
//! 为什么不用系统通知：这个应用目前是「绿色解压即用」的，Windows 上没打安装包、
//! 没有开始菜单快捷方式（AppUserModelID），系统 toast 会静默不显示。
//! 自己开一个贴在任务栏上方的小窗口，行为完全可控，也能跟应用主题保持一致。
//!
//! 关键细节：窗口用 `focused(false)` 创建，tao 会给它打上「不抢焦点」标记，
//! 之后 `show()` 走 `SW_SHOWNOACTIVATE`——弹提醒不会把用户正在打字的窗口顶掉。
//!
//! 一次只显示一条，其余排队。前端展示完调 `notify_dismiss`，后端再放下一条。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::state::AppState;

/// 提醒窗口的 label（重复创建会失败，必须复用）
pub const LABEL: &str = "notify";
/// 推给提醒窗口的事件名
pub const EVENT: &str = "notify://show";

const WIDTH: f64 = 380.0;
/// 窗口初始高度：页面挂载后会按卡片实际内容回调 `notify_resize` 改成贴合高度。
/// 先给足最大内容的空间，避免第一条长文案在回调到达前被裁一下。
const INITIAL_HEIGHT: f64 = 116.0;
/// 内容自适应时的上下限（标签+单行标题+单行正文约 81，两行标题+两行正文约 113）
const MIN_HEIGHT: f64 = 72.0;
const MAX_HEIGHT: f64 = 148.0;
const MARGIN: f64 = 16.0;

/// 当前窗口逻辑高度；`place()` 贴右下角时要用它，不能再用固定常量。
static WIN_HEIGHT: Mutex<f64> = Mutex::new(INITIAL_HEIGHT);

fn window_height() -> f64 {
    WIN_HEIGHT.lock().map(|h| *h).unwrap_or(INITIAL_HEIGHT)
}

/// 一条提醒。`kind` 决定图标和配色：created / done / error。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub kind: String,
    pub title: String,
    pub body: String,
}

struct Hub {
    queue: Vec<Notice>,
    /// 提醒窗口的页面已挂载（挂载前发事件会丢）
    ready: bool,
    /// 当前这条还在展示，展示完由前端回一句 `notify_dismiss`
    showing: bool,
}

static HUB: Mutex<Hub> = Mutex::new(Hub {
    queue: Vec::new(),
    ready: false,
    showing: false,
});

/// 每条任务上一次见到的状态，用来只在「状态变化」时提醒（进度回调太吵）
static LAST_STATUS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/* ---------------- 对外入口 ---------------- */

/// 下载任务状态变化 → 弹提醒。挂在 `downloads::emit_task` 里，所有状态更新都会经过。
pub fn on_task(app: &AppHandle, task: &crate::downloads::DownloadTask) {
    // 合集任务的子项一律不吭声：合集一进去就是十几二十个文件，逐个「开始下载 / 下载
    // 完成」会把屏幕糊满。合集任务自己会把总进度汇总成一条（完成、失败都在里面），
    // 那一条就够用户知道结果了。
    if task.parent.is_some() {
        return;
    }

    let prev = {
        let Ok(mut guard) = LAST_STATUS.lock() else {
            return;
        };
        let map = guard.get_or_insert_with(HashMap::new);
        let prev = map.insert(task.key.clone(), task.status.clone());
        // 队列不会几千条，但历史记录攒久了也会变大，超了就重新计数
        if map.len() > 300 {
            map.clear();
            map.insert(task.key.clone(), task.status.clone());
        }
        prev
    };

    let kind = match (prev.as_deref(), task.status.as_str()) {
        // 第一次见到这条任务 = 刚入队
        (None, s) if s != "done" && s != "error" => "created",
        (Some(p), "done") if p != "done" => "done",
        (Some(p), "error") if p != "error" => "error",
        _ => return,
    };

    let title = if task.title.trim().is_empty() {
        format!("工坊物品 {}", task.workshop_id)
    } else {
        task.title.clone()
    };

    // 「刚开始下载」这条最尴尬：浏览器深链进来的任务标题还是占位的
    // （`工坊物品 123456`），真实名字要等后台解析工坊接口。等一小会儿再弹，
    // 免得提醒里蹦出一串数字。
    if kind == "created" && placeholder_title(&task.title) {
        spawn_created_notice(app.clone(), task.key.clone(), title);
        return;
    }

    let body = match kind {
        // 库只有一个时「· mod」是噪音，通知里不重复说；下载页本来就能看到落到哪个库。
        "created" => "已加入下载队列".to_string(),
        "done" => "下载完成".to_string(),
        _ => {
            let raw = task
                .error
                .clone()
                .unwrap_or_else(|| "下载失败，详情见下载页".to_string());
            raw.chars().take(110).collect()
        }
    };

    push(app, Notice {
        kind: kind.to_string(),
        title,
        body,
    });
}

/// 还没解析出真名字的任务标题长这样
fn placeholder_title(title: &str) -> bool {
    let t = title.trim();
    t.is_empty() || t.starts_with("工坊物品 ")
}

/// 等后台把标题补上再弹「开始下载」：最多等 1.6 秒，
/// 期间任务要是已经结束（失败/完成），就让那条终态提醒去说，不再补这一条。
fn spawn_created_notice(app: AppHandle, key: String, fallback: String) {
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_millis(1600);
        loop {
            let Some(state) = app.try_state::<AppState>() else {
                return;
            };
            let Some(task) = state.downloads.list().into_iter().find(|t| t.key == key) else {
                return;
            };
            if !placeholder_title(&task.title) {
                push(&app, Notice {
                    kind: "created".to_string(),
                    title: task.title,
                    body: "已加入下载队列".to_string(),
                });
                return;
            }
            let active = matches!(
                task.status.as_str(),
                "queued" | "resolving" | "downloading" | "copying" | "verifying" | "paused"
            );
            if !active {
                return;
            }
            if Instant::now() >= deadline {
                push(&app, Notice {
                    kind: "created".to_string(),
                    title: fallback,
                    body: "已加入下载队列".to_string(),
                });
                return;
            }
            std::thread::sleep(Duration::from_millis(120));
        }
    });
}

/// 压一条提醒进队列并尝试弹出。
pub fn push(app: &AppHandle, notice: Notice) {
    if !enabled(app) {
        return;
    }
    if let Ok(mut hub) = HUB.lock() {
        // 堆太多没意义，只留最近的几条
        if hub.queue.len() >= 5 {
            hub.queue.remove(0);
        }
        hub.queue.push(notice);
    }
    pump(app);
}

/// 关掉提醒开关时清空队列，并把这个窗口连同它的渲染进程一起还回去。
pub fn clear(app: &AppHandle) {
    if let Ok(mut hub) = HUB.lock() {
        hub.queue.clear();
        hub.showing = false;
        // 页面跟着窗口一起没了，重开时要等新页面挂载再报一次 ready
        hub.ready = false;
    }
    if let Some(win) = app.get_webview_window(LABEL) {
        // 只是 `hide()` 的话，那个 WebView2 渲染进程还会一直占着内存；
        // 关掉提醒的用户多半也希望它彻底让出去，下次真要弹时再重建。
        if win.destroy().is_err() {
            hide_window(&win);
        }
    }
}

/* ---------------- 前端回调 ---------------- */

/// 当前位置是否就是系统前台窗口（`is_focused` 走的是 GetForegroundWindow，
/// 不是页面里的 `document.hasFocus()`——前者才是「有没有抢你的键盘焦点」）。
///
/// 只在排查「弹提醒时打断了打字」这类问题时用得上。
#[tauri::command]
pub fn window_focus_state(app: AppHandle) -> serde_json::Value {
    let focus = |label: &str| {
        app.get_webview_window(label)
            .and_then(|w| w.is_focused().ok())
            .unwrap_or(false)
    };
    serde_json::json!({ "notify": focus(LABEL), "main": focus("main") })
}

/// 提醒窗口页面挂载完成。冷启动时第一条提醒可能比页面更早进队列，这里补发。
#[tauri::command]
pub fn notify_ready(app: AppHandle) {
    if let Ok(mut hub) = HUB.lock() {
        hub.ready = true;
    }
    pump(&app);
}

/// 前端量出卡片实际内容高度后回传，窗口跟着收放并重新贴右下角。
/// 这样短文案（「已加入下载队列」）不会留一大截空白，长文案也不会被裁。
#[tauri::command]
pub fn notify_resize(app: AppHandle, height: f64) {
    if !height.is_finite() || height < MIN_HEIGHT || height > MAX_HEIGHT {
        return;
    }
    if let Ok(mut cur) = WIN_HEIGHT.lock() {
        *cur = height;
    }
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.set_size(LogicalSize::new(WIDTH, height));
        place(&win);
    }
}

/// 当前这条展示完了（自动超时或用户点掉），接着放队列里的下一条。
#[tauri::command]
pub fn notify_dismiss(app: AppHandle) {
    if let Ok(mut hub) = HUB.lock() {
        if hub.showing {
            if !hub.queue.is_empty() {
                hub.queue.remove(0);
            }
            hub.showing = false;
        }
    }
    pump(&app);
}

/* ---------------- 内部实现 ---------------- */

fn enabled(app: &AppHandle) -> bool {
    app.try_state::<AppState>()
        .and_then(|state| state.settings().ok())
        .map(|s| s.notifications)
        .unwrap_or(true)
}

/// 正在建窗口。下载完成的通知可能同时来好几条，别各自排一次创建。
static CREATING: AtomicBool = AtomicBool::new(false);

/// 真有提醒要弹时再建窗口，建完接着 `pump`。
///
/// 不启动就预建：那个窗口哪怕藏着，也要占一整套 WebView2 渲染进程
/// （实测约 60–70 MB 工作集）。而提醒本身不是每回都有的东西，多数用户
/// 一晚上也未必弹一条，没必要为此常驻一个渲染进程。
///
/// 窗口必须在主线程建，这里把创建动作投给事件循环，别在**当前**调用栈上直接
/// 初始化 WebView2：`pump` 常被下载线程、命令回调调用，栈已经很深，debug 构建
/// 主线程只有 1 MB 栈，历史上就是在这一层顶成 stack overflow 的。
fn request_window(app: &AppHandle) {
    if CREATING.swap(true, Ordering::SeqCst) {
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        let sender = handle.clone();
        let posted = handle.run_on_main_thread(move || {
            let built = ensure_window(&sender).is_some();
            CREATING.store(false, Ordering::SeqCst);
            // 建失败就别 pump 了，否则队列里那条会反复触发创建
            if built {
                pump(&sender);
            }
        });
        if posted.is_err() {
            CREATING.store(false, Ordering::SeqCst);
            crate::logs::warn("notify", "无法把提醒窗口创建投递到主线程");
        }
    });
}

/// 显示窗口但不抢焦点。
///
/// tao 的 `show()` 走的是 `SW_SHOW`，会把系统焦点抢过来——用户正在浏览器里打字时
/// 弹一条提醒就等于把他的光标顶掉。这里直接调 `SW_SHOWNOACTIVATE`，
/// 窗口出现、置顶、可点，但前台窗口不变。
#[cfg(windows)]
fn show_without_activate(win: &WebviewWindow) {
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
    if let Ok(hwnd) = win.hwnd() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

#[cfg(not(windows))]
fn show_without_activate(win: &WebviewWindow) {
    let _ = win.show();
}

fn hide_window(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
        if let Ok(hwnd) = win.hwnd() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = win.hide();
    }
}

/// 把队首交给提醒窗口；队列空了就把窗口藏起来。
fn pump(app: &AppHandle) {
    let win = match app.get_webview_window(LABEL) {
        Some(win) => win,
        None => {
            // 窗口还没建（第一次弹提醒）：发起一次创建，这条提醒留在队列里，
            // 等窗口页面挂载后调 `notify_ready` 会重新 pump 出来。
            request_window(app);
            return;
        }
    };

    let next = {
        let Ok(mut hub) = HUB.lock() else {
            return;
        };
        if !hub.ready || hub.showing {
            return;
        }
        match hub.queue.first().cloned() {
            Some(notice) => {
                hub.showing = true;
                Some(notice)
            }
            None => None,
        }
    };

    let Some(notice) = next else {
        hide_window(&win);
        return;
    };

    place(&win);
    show_without_activate(&win);
    let _ = win.emit(EVENT, &notice);
}

fn ensure_window(app: &AppHandle) -> Option<WebviewWindow> {
    if let Some(win) = app.get_webview_window(LABEL) {
        return Some(win);
    }
    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("notify.html".into()))
        .title("SafeRoom 提醒")
        .inner_size(WIDTH, INITIAL_HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .closable(false)
        // 不抢焦点：`focusable(false)` 才会让底层加上 WS_EX_NOACTIVATE，
        // 光靠 `focused(false)` 只影响首次创建，后面 show() 照样会把焦点抢走
        .focusable(false)
        .focused(false)
        .visible(false);
    if let Some(args) = crate::main_browser_args(app) {
        builder = builder.additional_browser_args(&args);
    }
    match builder.build() {
        Ok(win) => Some(win),
        Err(e) => {
            crate::logs::warn("notify", format!("提醒窗口创建失败: {e}"));
            None
        }
    }
}

/// 贴到主显示器工作区的右下角（工作区已排除任务栏）。
fn place(win: &WebviewWindow) {
    let Ok(Some(monitor)) = win.primary_monitor() else {
        return;
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let w = WIDTH * scale;
    let h = window_height() * scale;
    let m = MARGIN * scale;
    let x = area.position.x as f64 + area.size.width as f64 - w - m;
    let y = area.position.y as f64 + area.size.height as f64 - h - m;
    let _ = win.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
}
