//! 工具箱「音效缓存」：按指定目录重建 `sound.cache`，以及解码分析 `sound.cache`。

use super::prelude::*;

use crate::l4d2::sound_cache::{
    self, PhonemeId, SoundCacheAnalysis, SoundCacheDialogue, SoundCacheEntryExtra, SoundCacheResult,
};

/// 重建进度事件名：`{ done, total, current }`
pub const PROGRESS_EVENT: &str = "sound_cache://progress";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SoundCacheProgress {
    done: usize,
    total: usize,
    current: String,
}

/// 重建缓存。进度走 `sound_cache://progress` 事件（节流约 40ms 一帧），
/// 放到阻塞线程池里跑，避免扫描几万个文件时卡住界面。
#[tauri::command]
pub async fn sound_cache_rebuild(app: AppHandle, dir: String) -> AppResult<SoundCacheResult> {
    let handle = app.clone();
    let path = PathBuf::from(dir.trim());
    tauri::async_runtime::spawn_blocking(move || {
        let mut last: Option<std::time::Instant> = None;
        sound_cache::rebuild_with_progress(&path, |current, done, total| {
            let now = std::time::Instant::now();
            let due = last
                .map(|t| now.duration_since(t) >= std::time::Duration::from_millis(40))
                .unwrap_or(true);
            if done == 0 || done >= total || due {
                last = Some(now);
                let _ = handle.emit(
                    PROGRESS_EVENT,
                    SoundCacheProgress {
                        done,
                        total,
                        current: current.to_string(),
                    },
                );
            }
        })
    })
    .await
    .map_err(|e| AppError::other(format!("重建任务异常: {e}")))?
}

/// 解码并分析 `<sound_dir>/sound.cache`。
#[tauri::command]
pub async fn sound_cache_analyze(dir: String) -> AppResult<SoundCacheAnalysis> {
    let path = PathBuf::from(dir.trim());
    tauri::async_runtime::spawn_blocking(move || sound_cache::analyze(&path))
        .await
        .map_err(|e| AppError::other(format!("分析任务异常: {e}")))?
}

/// 解码 VPK 里的 `sound.cache` 条目（VPK 工具预览 `sound/sound.cache` 时跳转过来用）。
#[tauri::command]
pub async fn sound_cache_analyze_vpk(vpk: String, entry: String) -> AppResult<SoundCacheAnalysis> {
    let path = PathBuf::from(vpk.trim());
    tauri::async_runtime::spawn_blocking(move || sound_cache::analyze_vpk(&path, entry.trim()))
        .await
        .map_err(|e| AppError::other(format!("分析任务异常: {e}")))?
}

/// 解码 VPK 里 `sound.cache` 指定序号条目的口型附加数据。
#[tauri::command]
pub async fn sound_cache_entry_extra_vpk(
    vpk: String,
    entry: String,
    index: usize,
) -> AppResult<SoundCacheEntryExtra> {
    let path = PathBuf::from(vpk.trim());
    tauri::async_runtime::spawn_blocking(move || {
        sound_cache::entry_extra_vpk(&path, entry.trim(), index)
    })
    .await
    .map_err(|e| AppError::other(format!("解码任务异常: {e}")))?
}

/// 取 VPK 里 `sound.cache` 指定条目的台词（WAV VDAT 也从同一个 VPK 读）。
#[tauri::command]
pub async fn sound_cache_dialogue_vpk(
    vpk: String,
    entry: String,
    index: usize,
) -> AppResult<SoundCacheDialogue> {
    let path = PathBuf::from(vpk.trim());
    tauri::async_runtime::spawn_blocking(move || {
        sound_cache::dialogue_vpk(&path, entry.trim(), index)
    })
    .await
    .map_err(|e| AppError::other(format!("台词读取任务异常: {e}")))?
}

/// 解码 `sound.cache` 里指定序号条目的口型附加数据（分析页点条目时按需取）。
#[tauri::command]
pub async fn sound_cache_entry_extra(dir: String, index: usize) -> AppResult<SoundCacheEntryExtra> {
    let path = PathBuf::from(dir.trim());
    tauri::async_runtime::spawn_blocking(move || sound_cache::entry_extra(&path, index))
        .await
        .map_err(|e| AppError::other(format!("解码任务异常: {e}")))?
}

/// 取指定条目的台词：优先 WAV 内嵌 VDAT，退回语音脚本注释。
#[tauri::command]
pub async fn sound_cache_dialogue(dir: String, index: usize) -> AppResult<SoundCacheDialogue> {
    let path = PathBuf::from(dir.trim());
    tauri::async_runtime::spawn_blocking(move || sound_cache::dialogue(&path, index))
        .await
        .map_err(|e| AppError::other(format!("台词读取任务异常: {e}")))?
}

/// 完整的音素 ID 对照表（VDAT 数字 ID / IPA 码点 / 字符），给分析页悬浮面板用。
/// 纯静态数据，不需要目录参数、也不用丢到阻塞线程池。
#[tauri::command]
pub fn sound_cache_phoneme_table() -> Vec<PhonemeId> {
    sound_cache::phoneme_table()
}
