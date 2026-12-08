//! 原生提示框（Windows `MessageBoxW`）。
//!
//! 有两个时刻 Tauri 自己的界面**一定用不上**：
//!
//! - **窗口还没建出来**：WebView2 创建失败时 panic 直接 abort（release 是
//!   `panic = "abort"`，连 `catch_unwind` 都没有），前端一行代码都跑不到；
//! - **进程正要退出**：初始化重启把旧进程换掉，单实例转发失败也要收摊。
//!
//! 这两种情况只剩 `MessageBoxW`：它不依赖事件循环、不需要窗口句柄（传 `None`
//! 就是无父窗口），而且是系统画的框，不会被自己的渲染问题连带拖死。

/// 标题统一用产品名，任务栏里认得出是哪个程序弹的。
const TITLE: &str = "安全屋 SafeRoom";

#[cfg(windows)]
fn show(text: &str, warn: bool) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
    };

    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let text = wide(text);
    let title = wide(TITLE);
    // TOPMOST + SETFOREGROUND：这时候程序可能没有前台窗口（甚至一个窗口都没有），
    // 不加这两项框会被别的窗口压在后面，等于没提示。
    let icon = if warn { MB_ICONWARNING } else { MB_ICONINFORMATION };
    // SAFETY: 两个缓冲区都是带结尾 0 的独立 Vec，活到调用结束；无父窗口是合法用法。
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_SETFOREGROUND | MB_TOPMOST | icon,
        );
    }
}

#[cfg(not(windows))]
fn show(text: &str, _warn: bool) {
    eprintln!("{TITLE}：{text}");
}

/// 中性提示：用来解释「为什么现在没反应」。
pub fn info(text: impl AsRef<str>) {
    show(text.as_ref(), false);
}

/// 出问题：启动失败、界面没加载出来。
pub fn warn(text: impl AsRef<str>) {
    show(text.as_ref(), true);
}
