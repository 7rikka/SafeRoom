//! MOD 库的增删改与游戏目录定位。

use super::prelude::*;
use super::*;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryPayload {
    pub libraries: Vec<LibraryEntry>,
    pub active_id: Option<String>,
}

/* ---------------- 库管理 ---------------- */

fn payload(settings: &Settings) -> LibraryPayload {
    LibraryPayload {
        libraries: settings.libraries.clone(),
        // 只报自建库的 id：游戏库即便还留在配置里也不算「当前库」，否则前端
        // 会把它当工作库打开，MOD 转眼就进了 addons。
        active_id: settings.active_library().map(|l| l.id.clone()),
    }
}

#[tauri::command]
pub fn library_list(state: State<'_, AppState>) -> AppResult<LibraryPayload> {
    Ok(payload(&state.settings()?))
}

/// 创建自建库（目录不存在会自动创建），成功后设为当前库。
#[tauri::command]
pub fn library_create(
    state: State<'_, AppState>,
    name: String,
    path: String,
) -> AppResult<LibraryPayload> {
    // 先在副本上做，失败就不落盘
    let mut next = state.settings()?;
    libraries::create(&mut next, &name, &path)?;
    let settings = state.mutate_settings(|s| *s = next.clone())?;
    Ok(payload(&settings))
}

/// 移除库（只从列表移除，不动磁盘文件）。
#[tauri::command]
pub fn library_remove(state: State<'_, AppState>, id: String) -> AppResult<LibraryPayload> {
    let mut next = state.settings()?;
    libraries::remove(&mut next, &id)?;
    let settings = state.mutate_settings(|s| *s = next.clone())?;
    Ok(payload(&settings))
}

/// 重命名库（只改显示名，目录和启用状态都不动）。
#[tauri::command]
pub fn library_rename(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> AppResult<LibraryPayload> {
    let mut next = state.settings()?;
    let entry = libraries::rename(&mut next, &id, &name)?;
    let settings = state.mutate_settings(|s| *s = next.clone())?;
    logs::info("library", format!("库已重命名：{} → 「{}」", entry.path, entry.name));
    Ok(payload(&settings))
}

#[tauri::command]
pub fn library_activate(state: State<'_, AppState>, id: String) -> AppResult<LibraryPayload> {
    let mut next = state.settings()?;
    libraries::activate(&mut next, &id)?;
    let settings = state.mutate_settings(|s| *s = next.clone())?;
    Ok(payload(&settings))
}

#[tauri::command]
pub fn library_open(state: State<'_, AppState>, id: Option<String>) -> AppResult<()> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, id.as_deref())?;
    open_in_file_manager(&ctx.mods_dir)
}

/// 整库迁移预检：只读。给出文件数 / 体积 / 是否同卷 / 有多少已装进游戏。
///
/// 前端先拿这份数据把话说明白（尤其「跨卷要复制、空间够不够、软链接会失效」），
/// 用户确认了才真的动文件。
#[tauri::command]
pub async fn library_migrate_probe(
    state: State<'_, AppState>,
    id: String,
    target: String,
) -> AppResult<library_migrate::MigratePlan> {
    let settings = state.settings()?;
    // 要把整库文件树走一遍统计体积和硬链接数，大库能走几百毫秒到几秒。
    tauri::async_runtime::spawn_blocking(move || library_migrate::probe(&settings, &id, &target))
        .await
        .map_err(|e| AppError::other(format!("迁移探测异常: {e}")))?
}

/// 把整个库迁移到另一个目录，成功后把配置里的库路径换过去。
///
/// 进度走 `library://migrate`（copy / verify / done）。跨卷是「复制 → 校验 →
/// 改配置 → 删旧目录」，中途任何一步失败都不会让配置指向一个空目录。
#[tauri::command]
pub async fn library_migrate(
    app: AppHandle,
    id: String,
    target: String,
) -> AppResult<library_migrate::MigrateOutcome> {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = handle.state::<AppState>();
        let settings = state.settings()?;

        // 进度节流：复制时每 120ms 一帧，比逐块刷事件省事得多
        let mut last = std::time::Instant::now();
        let mut outcome = library_migrate::run(&settings, &id, &target, &mut |progress| {
            let important = matches!(progress.phase.as_str(), "verify" | "done");
            if important || last.elapsed() >= std::time::Duration::from_millis(120) {
                last = std::time::Instant::now();
                let _ = handle.emit("library://migrate", progress);
            }
        })?;

        let new_path = outcome.plan.target.clone();
        let saved = state.mutate_settings(|next| {
            if let Some(entry) = next.libraries.iter_mut().find(|l| l.id == id) {
                entry.path = new_path.clone();
            }
        });

        match saved {
            Ok(_) => {
                // 配置已经指向新目录，这时才删旧目录：反过来的话，写配置失败就会
                // 留下一个「库路径指着空目录」的状态。
                library_migrate::finalize(&mut outcome);
                logs::cmd(
                    "library",
                    format!(
                        "库已迁移：{} → {}（{} 个文件）",
                        outcome.plan.source, outcome.plan.target, outcome.plan.files
                    ),
                );
                Ok(outcome)
            }
            Err(err) => {
                // 配置没写成：把文件搬回去，别让库路径和磁盘对不上
                library_migrate::undo(&outcome);
                Err(err)
            }
        }
    })
    .await
    .map_err(|e| AppError::other(format!("迁移任务异常: {e}")))?
}

/// 手动指定游戏目录（会同步更新游戏库指向）。
#[tauri::command]
pub fn game_set_dir(state: State<'_, AppState>, dir: String) -> AppResult<GameLocation> {
    let trimmed = dir.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err(AppError::InvalidPath("路径为空".to_string()));
    }
    let mut found = locator::validate(trimmed).ok_or_else(|| {
        AppError::InvalidPath(format!(
            "该目录下没有找到 left4dead2 文件夹，请选择 Left 4 Dead 2 的安装根目录: {trimmed}"
        ))
    })?;
    found.source = "manual".to_string();

    let loc = found.clone();
    state.mutate_settings(|s| {
        s.game_dir = Some(loc.game_dir.clone());
        s.game_dir_source = Some("manual".to_string());
        libraries::ensure_game_library(s, &loc);
    })?;

    Ok(found)
}

/// 自动探测游戏目录（成功时会写入配置并注册游戏库）。
#[tauri::command]
pub fn game_detect(state: State<'_, AppState>) -> AppResult<Option<GameLocation>> {
    let Some(found) = locator::detect() else {
        return Ok(None);
    };
    let loc = found.clone();
    state.mutate_settings(|s| {
        s.game_dir = Some(loc.game_dir.clone());
        s.game_dir_source = Some(loc.source.clone());
        libraries::ensure_game_library(s, &loc);
    })?;
    Ok(Some(found))
}
