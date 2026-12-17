//! 设置读写与界面偏好。

use super::prelude::*;
use super::*;

pub(super) fn same_settings(a: &Settings, b: &Settings) -> bool {
    a.game_dir == b.game_dir
        && a.game_dir_source == b.game_dir_source
        && a.active_library_id == b.active_library_id
        && a.libraries.len() == b.libraries.len()
        && a.libraries
            .iter()
            .zip(b.libraries.iter())
            .all(|(x, y)| x.id == y.id && x.path == y.path && x.name == y.name)
}

#[tauri::command]
pub fn settings_get(state: State<'_, AppState>) -> AppResult<Settings> {
    state.settings()
}

/// 重读磁盘上的 settings.json（导入备份之后调，省得让人重启）。
#[tauri::command]
pub fn settings_reload(state: State<'_, AppState>) -> AppResult<Settings> {
    state.reload_settings()
}

/// 初始化：删掉本机全部配置，然后重启到第一次打开的样子。
///
/// 真正动手删的是**下一个进程**（原因见 `reset` 模块的说明：旧进程还在写、WebView2 的
/// profile 也还占着）。这里只做三件事：停掉在跑的下载、留标记、重启。
///
/// 删的范围只到「配置」为止：MOD 文件、库目录、游戏目录、更新包、崩溃日志一个都不碰。
#[tauri::command]
pub fn factory_reset(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let dir = state
        .config_path()
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| AppError::other("找不到配置目录，初始化中止"))?;
    // 进程马上要被换掉：让下载线程自己停下，比在半路被拦腰切断干净
    let paused = state.downloads.pause_all();
    if paused > 0 {
        logs::info("reset", format!("初始化前先暂停了 {paused} 个下载"));
    }
    crate::reset::request(&dir)?;
    logs::cmd("reset", "初始化：删除全部配置并重启");
    // 新进程拉起来之后本进程走正常退出（见 reset::relaunch 的说明），所以这里能返回；
    // 拉不起来时会把标记撤掉并返回错误，界面弹提示，配置一个字节都没动。
    crate::reset::relaunch(&app, &dir).map_err(AppError::other)
}

/* ---------------- 界面偏好 ---------------- */

/// 保存界面偏好（标签语言 / 标签来源 / 正文语言 / 服务器区域 / 服务器分页大小）。
// 每一项都是前端 `settings_set_ui` 的独立可选字段，缺省表示「不改」；合成结构体后
// 语义就变成「整体覆盖」，会把没传的项清空。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn settings_set_ui(
    state: State<'_, AppState>,
    tag_lang: Option<String>,
    tag_source: Option<String>,
    mod_text_lang: Option<String>,
    server_region: Option<String>,
    server_filters: Option<crate::settings::ServerFilters>,
    server_page_size: Option<u32>,
    start_view: Option<String>,
    bulk_confirm_threshold: Option<u32>,
    experimental_features: Option<bool>,
) -> AppResult<Settings> {
    state.mutate_settings(|s| {
        if let Some(lang) = &tag_lang {
            if lang == "zh" || lang == "en" {
                s.tag_lang = lang.clone();
            }
        }
        if let Some(source) = &tag_source {
            if source == "workshop" || source == "content" {
                s.tag_source = source.clone();
            }
        }
        if let Some(lang) = &mod_text_lang {
            // zh = 网页中文那份，original = 接口原文；其余值一律忽略
            if lang == "zh" || lang == "original" {
                s.mod_text_lang = lang.clone();
            }
        }
        if let Some(region) = &server_region {
            if !region.trim().is_empty() {
                s.server_region = region.clone();
            }
        }
        if let Some(filters) = server_filters.clone() {
            s.server_filters = filters.cleaned();
        }
        if let Some(size) = server_page_size {
            // 0 = 不分页，其余按档位给个下限/上限；配置被手改成 3 或 999999 也能兜住
            s.server_page_size = if size == 0 {
                0
            } else {
                size.clamp(50, crate::settings::MAX_SERVER_PAGE_SIZE)
            };
        }
        if let Some(view) = &start_view {
            let view = view.trim();
            if crate::settings::START_VIEWS.contains(&view) {
                s.start_view = view.to_string();
            }
        }
        if let Some(n) = bulk_confirm_threshold {
            // 0 = 不询问；其余夹到上限，手改成天文数字也不至于让界面算不清
            s.bulk_confirm_threshold = n.min(crate::settings::MAX_BULK_CONFIRM_THRESHOLD);
        }
        if let Some(on) = experimental_features {
            s.experimental_features = on;
        }
    })
}

/// 点主窗口关闭按钮时的行为：`tray`（收进托盘，默认）/ `quit`（退出程序）。
///
/// 只改一个字符串，退出与否的判定在 `tray::on_main_close` 里做——那边点 X 和
/// 托盘菜单的「退出」走同一段逻辑，不会出现两条路行为不一致。
#[tauri::command]
pub fn close_behavior_set(state: State<'_, AppState>, behavior: String) -> AppResult<Settings> {
    let value = behavior.trim().to_ascii_lowercase();
    if !crate::settings::CLOSE_BEHAVIORS.contains(&value.as_str()) {
        return Err(AppError::other(format!("不支持的关闭行为：{behavior}")));
    }
    state.mutate_settings(|s| s.close_behavior = value)
}

/// 封面填充方式：`auto`（各处的默认观感）/ `cover`（裁切填满）/ `contain`（整张显示）。
///
/// 四个位置分开存，因为它们的默认本来就不一样（表格行里 34×34 的小方块只能裁，
/// 卡片里 16:9 的格子适合整张露出），一个全局开关没法同时满足。
#[tauri::command]
pub fn cover_fit_set(state: State<'_, AppState>, slot: String, mode: String) -> AppResult<Settings> {
    let slot = slot.trim().to_ascii_lowercase();
    let mode = mode.trim().to_ascii_lowercase();
    if !crate::settings::COVER_FIT_SLOTS.contains(&slot.as_str()) {
        return Err(AppError::other(format!("不支持的封面位置：{slot}")));
    }
    if !crate::settings::COVER_FITS.contains(&mode.as_str()) {
        return Err(AppError::other(format!("不支持的封面填充方式：{mode}")));
    }
    state.mutate_settings(move |s| {
        let fit = &mut s.cover_fit;
        match slot.as_str() {
            "workshop" => fit.workshop = mode.clone(),
            "card" => fit.card = mode.clone(),
            "row" => fit.row = mode.clone(),
            "detail" => fit.detail = mode.clone(),
            _ => {}
        }
    })
}

/// 启动时是否自动补工坊标题/标签（一次几千条，会连着跑很久）。
///
/// 关掉的瞬间就把正在跑的那一趟叫停：用户点这个开关的意思就是「现在别拉了」，
/// 让他等到跑完再生效等于没关。
#[tauri::command]
pub fn auto_backfill_set(state: State<'_, AppState>, enabled: bool) -> AppResult<bool> {
    state.mutate_settings(|s| s.auto_backfill_titles = enabled)?;
    if !enabled {
        BACKFILL_CANCEL.store(true, Ordering::Relaxed);
        logs::info("mods", "已关闭自动补全，正在中止当前任务");
    }
    Ok(enabled)
}

/// 下载任务的状态提醒（桌面右下角小窗）开关。
#[tauri::command]
pub fn notifications_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<bool> {
    state.mutate_settings(|s| s.notifications = enabled)?;
    // 关掉时把还没弹的、正弹着的都收走，别留一个孤零零的窗口在角落
    if !enabled {
        crate::notify::clear(&app);
    }
    logs::cmd(
        "settings",
        if enabled { "已开启下载提醒" } else { "已关闭下载提醒" },
    );
    Ok(enabled)
}

/// 下载完成、MOD 入库后自动启用。
///
/// 开关只管「要不要做」，真正动手在下载线程里（见
/// `downloads::auto_enable_downloaded`）：每条任务落盘成功后，只把**它自己的**
/// 文件交给 `library_toggle` 走一遍启用，和手动勾选是同一条路。
#[tauri::command]
pub fn auto_enable_after_download_set(
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<bool> {
    state.mutate_settings(|s| s.auto_enable_after_download = enabled)?;
    logs::cmd(
        "settings",
        if enabled {
            "已开启：下载完成后自动启用 MOD"
        } else {
            "已关闭：下载完成后自动启用 MOD"
        },
    );
    Ok(enabled)
}

/// 下载 / 更新 MOD 时是否保留旧版本。
///
/// 检查更新和手动下载共用这一条规则：开启时旧版改名为 `<id>_v1.vpk` 留档，
/// 关闭时新版直接覆盖旧版。已经入队的任务不受影响，下一次下载才按新设置走。
#[tauri::command]
pub fn keep_old_version_on_update_set(
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<bool> {
    state.mutate_settings(|s| s.keep_old_version_on_update = enabled)?;
    logs::cmd(
        "settings",
        if enabled {
            "已开启：下载 / 更新 MOD 时保留旧版本"
        } else {
            "已关闭：下载 / 更新 MOD 时直接覆盖旧版本"
        },
    );
    Ok(enabled)
}

/// 侧栏底部那枚帧率读数的开关。
///
/// 纯显示开关，不碰后端任何东西：前端按这个值决定要不要挂那个 250ms 结算一次的
/// 计数器。存进 settings.json 而不是 localStorage，是因为它属于「这台机器上怎么用」
/// 的配置，跟着配置文件走才不会每次启动都要重新打开。
#[tauri::command]
pub fn fps_meter_set(state: State<'_, AppState>, enabled: bool) -> AppResult<bool> {
    state.mutate_settings(|s| s.show_fps = enabled)?;
    logs::cmd(
        "settings",
        if enabled { "已显示帧率" } else { "已隐藏帧率" },
    );
    Ok(enabled)
}

/// 切页动画：效果 + 时长 + 缓动，一次写完。
///
/// 三项一起提交而不是拆成三个命令：界面上的「预览」要的是这一组值的组合效果，
/// 分三次落盘会出现「时长改了、缓动还是旧的」那么几帧。参数一律在
/// `Settings::sanitize` 里收口（白名单 + 夹边界），这里只负责存和记账。
#[tauri::command]
pub fn page_motion_set(
    state: State<'_, AppState>,
    effect: String,
    ms: u32,
    ease: String,
) -> AppResult<bool> {
    let settings = state.mutate_settings(|s| {
        s.page_motion = effect.clone();
        s.page_motion_ms = ms;
        s.page_motion_ease = ease.clone();
    })?;
    logs::cmd(
        "settings",
        format!(
            "切页动画：{} · {}ms · {}",
            settings.page_motion, settings.page_motion_ms, settings.page_motion_ease
        ),
    );
    Ok(true)
}
