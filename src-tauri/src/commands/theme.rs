//! 换主题时的整页快照。
//!
//! 为什么不用 CSS transition：给所有元素挂颜色 transition 时，首页 2000 多个节点
//! 会创建 2300+ 条 CSSTransition，主线程重算样式就要 200~300ms，第一帧出来时
//! 200ms 的过渡时间已经过去，观感是「先卡一下再直接跳到新配色」（掉帧）。
//! 改成换主题前先截一张当前 WebView（JPEG），前端把旧图盖回页面上、立刻换主题，
//! 再让旧图 200ms opacity 淡出：opacity 走合成器，主线程重算样式期间也照常播。

use super::prelude::*;

/// 抓主窗口 WebView 当前一帧（JPEG 字节）。
///
/// 返回 `ipc::Response` 走裸二进制，避免 JSON 数字数组把几百 KB 放大成几 MB。
#[tauri::command]
pub async fn theme_snapshot(app: AppHandle) -> AppResult<tauri::ipc::Response> {
    #[cfg(windows)]
    {
        let bytes = snapshot::capture(app).await?;
        Ok(tauri::ipc::Response::new(bytes))
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err(AppError::other("主题快照仅支持 Windows"))
    }
}

#[cfg(windows)]
mod snapshot {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG;
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::Com::StructuredStorage::{
        CreateStreamOnHGlobal, GetHGlobalFromStream,
    };
    use windows::Win32::System::Com::IStream;
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    pub(super) async fn capture(app: AppHandle) -> AppResult<Vec<u8>> {
        let (tx, rx) = mpsc::channel::<AppResult<Vec<u8>>>();
        let win = app
            .get_webview_window(crate::tray::MAIN)
            .ok_or_else(|| AppError::other("找不到主窗口"))?;
        let tx_err = tx.clone();
        win.with_webview(move |webview| {
            let started = (|| -> windows::core::Result<()> {
                let controller = webview.controller();
                let core = unsafe { controller.CoreWebView2() }?;
                // 内存流：CapturePreview 把 JPEG 写进来，完成后从 HGLOBAL 拷出来
                let stream = unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true) }?;
                let stream_done = stream.clone();
                let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                    let out = result
                        .map_err(|e| AppError::other(format!("主题截图失败：{e}")))
                        .and_then(|_| read_stream(&stream_done));
                    let _ = tx.send(out);
                    Ok(())
                }));
                unsafe {
                    core.CapturePreview(
                        COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
                        &stream,
                        &handler,
                    )
                }
            })();
            if let Err(e) = started {
                let _ = tx_err.send(Err(AppError::other(format!("主题截图失败：{e}"))));
            }
        })
        .map_err(|e| AppError::other(format!("主窗口不可用：{e}")))?;
        // 不能阻塞主线程等回调：回调由主线程消息泵派发
        tauri::async_runtime::spawn_blocking(move || {
            rx.recv_timeout(Duration::from_secs(3))
                .map_err(|_| AppError::other("主题截图超时"))?
        })
        .await
        .map_err(|e| AppError::other(format!("主题截图任务异常：{e}")))?
    }

    fn read_stream(stream: &IStream) -> AppResult<Vec<u8>> {
        unsafe {
            let hglobal = GetHGlobalFromStream(stream)
                .map_err(|e| AppError::other(format!("主题截图读流失败：{e}")))?;
            let ptr = GlobalLock(hglobal) as *const u8;
            if ptr.is_null() {
                return Err(AppError::other("主题截图读流失败"));
            }
            let len = GlobalSize(hglobal);
            let bytes = std::slice::from_raw_parts(ptr, len).to_vec();
            let _ = GlobalUnlock(hglobal);
            Ok(bytes)
        }
    }
}
