//! VPK / VTF 工具与深链唤起。

use super::prelude::*;

/* ---------------- 工具箱：VPK ---------------- */

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractResult {
    pub files: usize,
    pub bytes: u64,
    pub out_dir: String,
    /// 只差大小写、落到同一个磁盘文件因而被合并的条目（`a ／ b`），空表示没有
    pub conflicts: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackResult {
    pub files: usize,
    pub bytes: u64,
    pub out_path: String,
}

#[tauri::command]
pub async fn vpk_summary(path: String) -> AppResult<vpk_write::VpkSummary> {
    tauri::async_runtime::spawn_blocking(move || vpk_write::summary(Path::new(&path)))
        .await
        .map_err(|e| AppError::other(format!("读取 VPK 异常: {e}")))?
}

/// 点开结构树里的某个文件：读出来并整理成可显示的形式（addoninfo.txt 会解析成键值表）。
#[tauri::command]
pub async fn vpk_entry_read(path: String, entry: String) -> AppResult<vpk_write::VpkEntryView> {
    logs::net("vpk", format!("读取条目 {entry} ← {path}"));
    tauri::async_runtime::spawn_blocking(move || {
        vpk_write::read_entry_view(Path::new(&path), &entry)
    })
    .await
    .map_err(|e| AppError::other(format!("读取条目异常: {e}")))?
}

/// 解析一个 VTF：磁盘上的文件，或 VPK 里的某个条目。
///
/// 只读、不改文件；预览是在后端解出来的（DXT 解码在前端做太费事），
/// 缩放到 384px 以内再把 RGBA 用 base64 传回去。
#[tauri::command]
pub async fn vtf_inspect(source: vtf::VtfSource) -> AppResult<vtf::VtfInfo> {
    tauri::async_runtime::spawn_blocking(move || vtf::inspect(&source))
        .await
        .map_err(|e| AppError::other(format!("VTF 解析任务异常: {e}")))?
}

/// 换 mip 层 / 换帧时单独取预览，不用把整个头部再算一遍。
#[tauri::command]
pub async fn vtf_preview(
    source: vtf::VtfSource,
    level: u32,
    frame: u32,
) -> AppResult<vtf::VtfPreview> {
    tauri::async_runtime::spawn_blocking(move || vtf::preview(&source, level, frame))
        .await
        .map_err(|e| AppError::other(format!("VTF 预览任务异常: {e}")))?
}

/// 取原始尺寸的一帧，给「导出 PNG」用（预览那条会缩到 384px）。
#[tauri::command]
pub async fn vtf_frame_rgba(
    source: vtf::VtfSource,
    level: u32,
    frame: u32,
) -> AppResult<vtf::FrameRgba> {
    tauri::async_runtime::spawn_blocking(move || vtf::frame_rgba(&source, level, frame))
        .await
        .map_err(|e| AppError::other(format!("VTF 取帧任务异常: {e}")))?
}

#[tauri::command]
pub async fn vpk_extract(path: String, out_dir: String) -> AppResult<ExtractResult> {
    tauri::async_runtime::spawn_blocking(move || -> AppResult<ExtractResult> {
        let outcome = vpk_write::extract(Path::new(&path), Path::new(&out_dir))?;
        Ok(ExtractResult {
            files: outcome.files,
            bytes: outcome.bytes,
            out_dir,
            conflicts: outcome.conflicts,
        })
    })
    .await
    .map_err(|e| AppError::other(format!("解包任务异常: {e}")))?
}

/// 把 VPK 预览里指定的单个文件导出到用户选定的路径。
#[tauri::command]
pub async fn vpk_extract_entry(path: String, entry: String, out_file: String) -> AppResult<u64> {
    logs::net("vpk", format!("导出条目 {entry} → {out_file}"));
    tauri::async_runtime::spawn_blocking(move || {
        vpk_write::extract_entry(Path::new(&path), &entry, Path::new(&out_file))
    })
    .await
    .map_err(|e| AppError::other(format!("导出条目异常: {e}")))?
}

/// 把 VPK 结构树里某个目录下的全部文件导出到用户选定的位置。
#[tauri::command]
pub async fn vpk_extract_tree(path: String, prefix: String, out_dir: String) -> AppResult<ExtractResult> {
    logs::net("vpk", format!("导出目录 {prefix} → {out_dir}"));
    tauri::async_runtime::spawn_blocking(move || -> AppResult<ExtractResult> {
        let outcome = vpk_write::extract_tree(Path::new(&path), &prefix, Path::new(&out_dir))?;
        Ok(ExtractResult {
            files: outcome.files,
            bytes: outcome.bytes,
            out_dir,
            conflicts: outcome.conflicts,
        })
    })
    .await
    .map_err(|e| AppError::other(format!("导出目录异常: {e}")))?
}

#[tauri::command]
pub async fn vpk_pack(dir: String, out_path: String) -> AppResult<PackResult> {
    tauri::async_runtime::spawn_blocking(move || -> AppResult<PackResult> {
        let (files, bytes) = vpk_write::pack_dir(Path::new(&dir), Path::new(&out_path))?;
        Ok(PackResult {
            files,
            bytes,
            out_path,
        })
    })
    .await
    .map_err(|e| AppError::other(format!("封包任务异常: {e}")))?
}

// ================= 浏览器扩展联动（saferoom:// 深链） =================

/// 协议注册现状。前端据此告诉用户「扩展按钮能不能拉起本程序」。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeeplinkStatus {
    /// 注册表里当前指向的命令行（`None` = 没注册）
    pub command: Option<String>,
    /// 当前进程的 exe 路径
    pub exe: String,
    /// 注册的命令行是否就是当前这个 exe
    /// （装了新版、或从别的目录跑起来时会不一致，点「注册」即可修正）
    pub matches_current: bool,
}

fn deeplink_status_now() -> DeeplinkStatus {
    let command = crate::deeplink::protocol_command();
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let matches_current = command
        .as_deref()
        .map(|c| !exe.is_empty() && c.to_lowercase().contains(&exe.to_lowercase()))
        .unwrap_or(false);
    DeeplinkStatus {
        command,
        exe,
        matches_current,
    }
}

#[tauri::command]
pub fn deeplink_status() -> DeeplinkStatus {
    deeplink_status_now()
}

/// 重新把 `saferoom://` 指到当前 exe（应用启动时已经自动做过一次，这里是手动兜底）。
#[tauri::command]
pub fn deeplink_register() -> AppResult<DeeplinkStatus> {
    let command = crate::deeplink::register_protocol()?;
    logs::info("deeplink", format!("已注册 saferoom:// → {command}"));
    Ok(deeplink_status_now())
}

/// 取走还没被前端看到的深链提示（冷启动时链接比界面挂载更早到）。
#[tauri::command]
pub fn deeplink_take() -> Option<crate::deeplink::DeeplinkNotice> {
    crate::deeplink::take_pending()
}

/// 手动喂一条链接，调试和「粘贴链接」入口都复用同一条路径。
#[tauri::command]
pub fn deeplink_open(app: AppHandle, url: String) -> AppResult<crate::deeplink::DeeplinkNotice> {
    crate::deeplink::handle(&app, &url)
}
