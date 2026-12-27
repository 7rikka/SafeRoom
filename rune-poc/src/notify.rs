//! 桌面右下角下载提醒小窗（对应主线 `notify.rs` + `notify.html`）。
//!
//! 一个独立的无边框、置顶、**不抢焦点**的 Win32 顶层小窗（WS_EX_NOACTIVATE +
//! SW_SHOWNOACTIVATE），下线时保持隐藏、复用同一窗口；一次只显示一条，其余排队。
//! 这样主窗口收进托盘或被浏览器挡住时，下载开始/完成/失败照样看得见。

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

const W: i32 = 320;
const H: i32 = 88;
const WM_SHOW_NEXT: u32 = 0x8001;
const WM_HIDE: u32 = 0x8002;
const TIMER_ID: usize = 1;
const SHOW_MS: u32 = 4500;

#[derive(Clone, Debug)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub bg: u32,
    pub border: u32,
    pub text: u32,
    pub accent: u32,
}

#[derive(Default)]
struct State {
    /// Win32 HWND 以整数保存，保证 State 可跨线程 Send/Sync（句柄只在窗口线程使用）
    hwnd: usize,
    queue: VecDeque<Notice>,
    showing: bool,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

fn colorref(c: rune::Color) -> u32 {
    let r = (c.r * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = (c.g * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = (c.b * 255.0).round().clamp(0.0, 255.0) as u32;
    r | (g << 8) | (b << 16)
}

/// 从当前主题取一组配色，主线程调用（theme::cur() 是线程局部）。
pub fn notice(title: impl Into<String>, body: impl Into<String>, kind: u8) -> Notice {
    let t = crate::theme::cur();
    let (accent, border) = match kind {
        1 => (t.ok, t.ok),
        2 => (t.danger, t.danger),
        _ => (t.accent, t.accent),
    };
    Notice {
        title: title.into(),
        body: body.into(),
        bg: colorref(t.toast_bg),
        border: colorref(border.alpha(0.45)),
        text: colorref(t.text),
        accent: colorref(accent),
    }
}

/// 压一条提醒进队列并唤醒窗口线程。
pub fn push(n: Notice) {
    {
        let Ok(mut g) = state().lock() else {
            return;
        };
        g.queue.push_back(n);
        if g.queue.len() > 8 {
            g.queue.pop_front();
        }
    }
    let hwnd = state().lock().ok().map(|g| g.hwnd).unwrap_or(0);
    if hwnd == 0 {
        ensure_window();
    } else {
        post(hwnd, WM_SHOW_NEXT, 0);
    }
}

/// 用户关掉提醒开关时清空队列。
pub fn clear() {
    if let Ok(mut g) = state().lock() {
        g.queue.clear();
    }
    let hwnd = state().lock().ok().map(|g| g.hwnd).unwrap_or(0);
    if hwnd != 0 {
        post(hwnd, WM_HIDE, 0);
    }
}

#[cfg(windows)]
fn post(hwnd: usize, msg: u32, wp: usize) {
    win::post(hwnd, msg, wp);
}

#[cfg(windows)]
fn ensure_window() {
    win::ensure_window();
}

#[cfg(not(windows))]
fn post(_hwnd: usize, _msg: u32, _wp: usize) {}
#[cfg(not(windows))]
fn ensure_window() {}

#[cfg(windows)]
mod win {
    use super::*;

    #[repr(C)]
    pub struct Rect {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    pub struct PaintStruct {
        pub hdc: *mut c_void,
        pub erase: i32,
        pub rc_paint: Rect,
        pub restore: i32,
        pub update: i32,
        pub reserved: [u8; 32],
    }

    #[repr(C)]
    pub struct WndClassW {
        pub style: u32,
        pub lpfn_wnd_proc: Option<unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize>,
        pub cls_extra: i32,
        pub wnd_extra: i32,
        pub h_instance: *mut c_void,
        pub h_icon: *mut c_void,
        pub h_cursor: *mut c_void,
        pub hbr_background: *mut c_void,
        pub lpsz_menu_name: *const u16,
        pub lpsz_class_name: *const u16,
        pub h_icon_sm: *mut c_void,
    }

    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn RegisterClassW(lp: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: *mut c_void,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> *mut c_void;
        fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
        fn SetTimer(hwnd: *mut c_void, id: usize, ms: u32, proc: *mut c_void) -> usize;
        fn KillTimer(hwnd: *mut c_void, id: usize) -> i32;
        fn PostMessageW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> i32;
        fn GetMessageW(msg: *mut c_void, hwnd: *mut c_void, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const c_void) -> i32;
        fn DispatchMessageW(msg: *const c_void) -> isize;
        fn SystemParametersInfoW(action: u32, param: u32, out: *mut c_void, flags: u32) -> i32;
        fn BeginPaint(hwnd: *mut c_void, ps: *mut PaintStruct) -> *mut c_void;
        fn EndPaint(hwnd: *mut c_void, ps: *const PaintStruct) -> i32;
        fn RoundRect(hdc: *mut c_void, l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> i32;
        fn CreateSolidBrush(color: u32) -> *mut c_void;
        fn CreatePen(style: i32, width: i32, color: u32) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
        fn DeleteObject(obj: *mut c_void) -> i32;
        fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
        fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
        fn CreateFontW(
            height: i32,
            width: i32,
            esc: i32,
            orient: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strike: u32,
            charset: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch: u32,
            face: *const u16,
        ) -> *mut c_void;
        fn TextOutW(hdc: *mut c_void, x: i32, y: i32, text: *const u16, len: i32) -> i32;
        fn GetSysColorBrush(index: i32) -> *mut c_void;
    }

    const WM_PAINT: u32 = 0x000F;
    const WM_DESTROY: u32 = 0x0002;
    const WM_TIMER: u32 = 0x0113;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_NCHITTEST: u32 = 0x0084;
    const HTCLIENT: isize = 1;
    const WS_POPUP: u32 = 0x8000_0000;
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    const WS_EX_TOPMOST: u32 = 0x0000_0008;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const SW_SHOWNOACTIVATE: i32 = 4;
    const SW_HIDE: i32 = 0;
    const SPI_GETWORKAREA: u32 = 0x0030;
    const TRANSPARENT: i32 = 1;
    const PS_SOLID: i32 = 0;

    fn utf16(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn ellipsis(text: &str, max_chars: usize) -> String {
        let chars: Vec<char> = text.chars().collect();
        if chars.len() <= max_chars {
            text.to_owned()
        } else {
            format!("{}…", chars[..max_chars.saturating_sub(1)].iter().collect::<String>())
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: *mut c_void,
        msg: u32,
        wp: usize,
        _lp: isize,
    ) -> isize {
        match msg {
            WM_PAINT => {
                let mut ps = PaintStruct {
                    hdc: std::ptr::null_mut(),
                    erase: 0,
                    rc_paint: Rect { left: 0, top: 0, right: 0, bottom: 0 },
                    restore: 0,
                    update: 0,
                    reserved: [0; 32],
                };
                let hdc = BeginPaint(hwnd, &mut ps);
                let cur = state().lock().ok().and_then(|g| g.queue.front().cloned());
                if let Some(n) = cur {
                    let bg = CreateSolidBrush(n.bg);
                    let pen = CreatePen(PS_SOLID, 1, n.border);
                    let old_br = SelectObject(hdc, bg);
                    let old_pen = SelectObject(hdc, pen);
                    RoundRect(hdc, 0, 0, W, H, 14, 14);
                    SelectObject(hdc, old_pen);
                    SelectObject(hdc, old_br);
                    DeleteObject(pen as *mut c_void);
                    DeleteObject(bg as *mut c_void);
                    // 左侧强调色细条
                    let accent = CreateSolidBrush(n.accent);
                    let old = SelectObject(hdc, accent);
                    RoundRect(hdc, 8, 18, 12, H - 18, 2, 2);
                    SelectObject(hdc, old);
                    DeleteObject(accent as *mut c_void);

                    let title_w = utf16(&ellipsis(&n.title, 28));
                    let body_w = utf16(&ellipsis(&n.body, 40));
                    let f_title = CreateFontW(-16, 0, 0, 0, 650, 0, 0, 0, 1, 0, 0, 5, 0, utf16("Microsoft YaHei").as_ptr());
                    let f_body = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, utf16("Microsoft YaHei").as_ptr());
                    SetBkMode(hdc, TRANSPARENT);
                    let old_f = SelectObject(hdc, f_title);
                    SetTextColor(hdc, n.text);
                    TextOutW(hdc, 22, 18, title_w.as_ptr(), (title_w.len() - 1) as i32);
                    SelectObject(hdc, f_body);
                    SetTextColor(hdc, n.text);
                    TextOutW(hdc, 22, 44, body_w.as_ptr(), (body_w.len() - 1) as i32);
                    SelectObject(hdc, old_f);
                    DeleteObject(f_title as *mut c_void);
                    DeleteObject(f_body as *mut c_void);
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_SHOW_NEXT => {
                show_next(hwnd);
                0
            }
            WM_HIDE | WM_TIMER | WM_LBUTTONDOWN => {
                if wp == TIMER_ID || msg == WM_HIDE || msg == WM_LBUTTONDOWN {
                    KillTimer(hwnd, TIMER_ID);
                    ShowWindow(hwnd, SW_HIDE);
                    if let Ok(mut g) = state().lock() {
                        g.queue.pop_front();
                        g.showing = false;
                    }
                    show_next(hwnd);
                }
                0
            }
            // 让整块卡片对鼠标点击透明？不行，我们想点卡片关闭；非客户区全透明
            WM_NCHITTEST => HTCLIENT,
            WM_DESTROY => {
                if let Ok(mut g) = state().lock() {
                    g.hwnd = 0;
                    g.showing = false;
                }
                0
            }
            _ => 0,
        }
    }

    fn show_next(hwnd: *mut c_void) {
        let n = {
            let Ok(mut g) = state().lock() else {
                return;
            };
            if g.showing || g.queue.is_empty() {
                return;
            }
            g.showing = true;
            g.queue.front().cloned()
        };
        let Some(_) = n else { return };
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(hwnd, TIMER_ID, SHOW_MS, std::ptr::null_mut());
        }
    }

    pub fn post(hwnd: usize, msg: u32, _wp: usize) {
        unsafe {
            PostMessageW(hwnd as *mut c_void, msg, 0, 0);
        }
    }

    pub fn ensure_window() {
        if !state().lock().ok().is_some_and(|g| g.hwnd == 0) {
            return;
        }
        std::thread::spawn(|| {
            unsafe {
                let cls: Vec<u16> = utf16("SafeRoomRuneNotify");
                let mut area = Rect { left: 0, top: 0, right: 0, bottom: 0 };
                SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut _ as *mut c_void, 0);
                let wc = WndClassW {
                    style: 0,
                    lpfn_wnd_proc: Some(wnd_proc),
                    cls_extra: 0,
                    wnd_extra: 0,
                    h_instance: GetModuleHandleW(std::ptr::null()),
                    h_icon: std::ptr::null_mut(),
                    h_cursor: std::ptr::null_mut(),
                    hbr_background: GetSysColorBrush(0),
                    lpsz_menu_name: std::ptr::null(),
                    lpsz_class_name: cls.as_ptr(),
                    h_icon_sm: std::ptr::null_mut(),
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                    cls.as_ptr(),
                    cls.as_ptr(),
                    WS_POPUP,
                    area.right - W - 18,
                    area.bottom - H - 18,
                    W,
                    H,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::null_mut(),
                );
                if hwnd.is_null() {
                    return;
                }
                if let Ok(mut g) = state().lock() {
                    g.hwnd = hwnd as usize;
                }
                show_next(hwnd);
                let mut msg = [0u8; 48];
                while GetMessageW(msg.as_mut_ptr() as *mut c_void, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(msg.as_ptr() as *const c_void);
                    DispatchMessageW(msg.as_ptr() as *const c_void);
                }
            }
        });
    }
}
