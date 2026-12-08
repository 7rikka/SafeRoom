mod authors;
mod cdn_ip;
mod commands;
mod config_bundle;
mod conflict_job;
mod compressonator;
mod content_tags;
mod crash;
mod debug_window;
mod disk;
mod fsx;
mod link_helper;
mod update;
mod deeplink;
mod downloads;
mod egress;
mod error;
mod favorites;
mod groups;
mod import;
mod import_archive;
mod l4d2;
mod libraries;
mod library_migrate;
mod library_toggle;
mod lists;
mod logs;
mod mods_meta;
mod net_cost;
mod netcheck;
mod netstat;
mod notify;
mod one_verify;
pub mod portable;
mod reset;
mod servers;
mod settings;
mod sha1;
mod single_instance;
mod spray;
mod state;
mod steam_config;
mod thumbs;
mod tray;
mod window_state;
mod ua;
mod vtf;
mod verify_job;
#[cfg(windows)]
mod window_chrome;
mod workshop;

pub use error::{AppError, AppResult};


use state::AppState;
use tauri::{Emitter, Manager};

/// 动态创建的 WebView 必须沿用主窗口的浏览器参数。
///
/// WebView2 在同一个 user data dir 下只认第一份环境配置：`additionalBrowserArgs`
/// 不一致时第二个 WebView 创建会失败，报 `0x8007139F`（组或资源的状态不是执行
/// 请求操作的正确状态）。字符串从主窗口配置里读，免得和 `tauri.conf.json` 写两份。
pub(crate) fn main_browser_args<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<String> {
    app.config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .and_then(|w| w.additional_browser_args.clone())
}

/// 带命令行参数启动：`SafeRoom.exe "saferoom://item/2927231410"`。
///
/// 浏览器里的「使用 SafeRoom 下载」按钮通过注册表拉起的正是这条命令。
/// 已经有一个实例在跑就通过本机回环把它转过去，自己直接退出，
/// 否则两个进程会抢同一个下载队列；对面明确回绝（链接格式不对）时同样退出，
/// 不再开一个空窗口重复失败。
pub fn launch() {
    // 单实例闸口放在最前面：双击 exe / 终端启动这两种不带参数的场景，
    // 以前统统会再开一个窗口（深链转发只覆盖带 saferoom:// 参数的启动）。
    if !single_instance::acquire() {
        if let Some(link) = deeplink::current_link() {
            deeplink::forward(&link);
        } else {
            deeplink::activate_existing();
        }
        return;
    }
    let link = deeplink::current_link();
    if let Some(link) = &link {
        match deeplink::forward(link) {
            deeplink::Forwarded::Taken | deeplink::Forwarded::Rejected => return,
            deeplink::Forwarded::NoPeer => {}
        }
    }
    run_with(link);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    run_with(None)
}

pub fn run_with(initial: Option<String>) {
    // WebView2 的 profile 目录必须在建窗口之前定下来（见 portable::prepare 的说明）
    let context = tauri::generate_context!();
    let identifier = context.config().identifier.clone();
    // 「初始化」之后的重启：上一轮只留了个标记，真正的删除安排在这里——
    // 旧进程已经退出（单实例闸口确认过），WebView2 也还没起来，profile 删得动。
    // 再往下走，AppState 读到的就是一份不存在的配置，等于第一次打开。
    if let Some(dir) = portable::dir_for(&identifier) {
        reset::apply_if_pending(&dir);
    }
    portable::prepare(&identifier);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let handle = app.handle().clone();
            let state = AppState::new(&handle);
            // 作者名缓存放在配置目录里（跟 settings.json 并排）：它不是库的一部分，
            // 换库、换游戏目录、重装 MOD 都不该丢
            if let Some(dir) = state.config_path().parent() {
                authors::init(dir);
                // 工坊收藏也是「人」的东西，跟着配置走：换库、换游戏目录都不该丢
                favorites::init(dir);
                // panic hook 要先装上：后面这些 init 里任何一个 unwrap 命中了，
                // 至少能留下现场，而不是让窗口无声消失
                crash::install(handle.clone(), dir.to_path_buf());
            }
            let debug_on = state.settings().map(|s| s.debug_mode).unwrap_or(false);
            app.manage(state);

            logs::attach(handle.clone());
            logs::set_enabled(debug_on);
            // 列表缩略图缓存在 app_cache_dir/thumbs 下，前端用 asset 协议取。
            // 这个目录必须显式放行：asset 协议默认什么都不给，不放行就是 403。
            {
                let dir = thumbs::cache_dir(&handle);
                let _ = std::fs::create_dir_all(&dir);
                if let Err(e) = app.asset_protocol_scope().allow_directory(&dir, true) {
                    logs::warn("thumbs", format!("缩略图目录放行失败，列表将退回原图：{e}"));
                }
            }
            // 上次拖压缩包时没点「取消」就退出的临时 vpk，超过一天的直接清掉。
            import_archive::sweep_sessions();
            // 缩略图巡检：启动 20s 后跑一次，之后每 12 小时一次。
            //
            // 清的是三样东西：编码中断留下的 `.jpg.tmp`（宽限十分钟，别抽走正在写的
            // 那份）、源封面已经换掉或 MOD 已经删掉的野缓存（键里带着源图 mtime，
            // 对不上任何现存封面就是野的）、以及没人会再读的 `-full` 变体（四个位置
            // 都不选「完整显示」时它白占磁盘）。延后 20s 是为了不和启动扫描抢磁盘。
            {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(20));
                    loop {
                        if let Some(state) = handle.try_state::<AppState>() {
                            if let Ok(settings) = state.settings() {
                                let dirs: Vec<std::path::PathBuf> = settings
                                    .libraries
                                    .iter()
                                    .map(|lib| std::path::PathBuf::from(&lib.path))
                                    .collect();
                                let keep = thumbs::live_keys(&dirs);
                                // 卡片和表格行走缩略图，两者都不选「完整显示」时
                                // `-full` 那一份就没有读者了
                                let keep_full =
                                    settings.cover_fit.card == settings::COVER_FIT_CONTAIN
                                        || settings.cover_fit.row == settings::COVER_FIT_CONTAIN;
                                // 兜底：只对真的落在缓存目录（…\thumbs）里的东西动手。
                                // 路径算错一次就是几百个文件的误删，一行判断比事后解释便宜；
                                // 清掉的文件全部进回收站，删错了也能捞回来。
                                let dir = thumbs::cache_dir(&handle);
                                if dir.file_name().and_then(|s| s.to_str()) != Some("thumbs") {
                                    logs::warn(
                                        "thumbs",
                                        format!("巡检跳过：缓存目录不像缓存目录 {}", dir.display()),
                                    );
                                } else {
                                    let report = thumbs::sweep(&dir, &keep, keep_full);
                                    if report.removed() > 0 {
                                        logs::info("thumbs", report.summary());
                                    }
                                }
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_secs(12 * 3600));
                    }
                });
            }
            // 自绘标题栏的窗口仍会被 DWM 描一圈 1px 边框（深色主题下是黑线），
            // 它在客户区外面，CSS 盖不住，只能把 DWM 的边框颜色关掉。
            #[cfg(windows)]
            if let Some(win) = app.get_webview_window("main") {
                window_chrome::strip_border(&win);
            }
            // 窗口位置：上次关在哪就回哪。放在建窗口之后、开调试窗口之前，
            // 避免用户看到「先居中再跳过去」那一下。
            window_state::restore(&handle);
            if debug_on {
                // 上次退出时调试模式是开着的，这次直接把它恢复出来
                logs::info("debug", "调试模式已恢复（上次退出时处于开启状态）");
                if let Err(e) = debug_window::open(&handle) {
                    logs::warn("debug", e);
                    // 跟运行时打开失败保持一致：配置别留在 true，不然每次启动
                    // 都会重试一个开不出来的窗口。
                    if let Some(state) = handle.try_state::<AppState>() {
                        let _ = state.mutate_settings(|s| s.debug_mode = false);
                    }
                    logs::set_enabled(false);
                }
            }

            // 浏览器扩展能不能拉起本程序，全看这条注册表项。幂等，每次启动刷一遍。
            match deeplink::register_protocol() {
                Ok(cmd) => logs::info("deeplink", format!("saferoom:// 已注册 → {cmd}")),
                Err(e) => logs::warn(
                    "deeplink",
                    format!("saferoom:// 注册失败，浏览器里的按钮将拉不起本程序: {e}"),
                ),
            }
            // 本机回环服务：之后再被拉起时，新进程把链接转给这里
            deeplink::start(handle.clone());
            // 残留半成品的定期清扫：启动 30s 后跑一次，之后每 6 小时一次。
            // 只删「下载队列里没主」的 `*.part`，正在下载/暂停续传的一律留着，
            // 否则用户暂停了一晚上的进度会被自己清掉（见 downloads::sweep_parts）。
            {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(30));
                    loop {
                        if let Some(state) = handle.try_state::<AppState>() {
                            let libs: Vec<(String, String)> = state
                                .settings()
                                .map(|s| {
                                    s.libraries
                                        .iter()
                                        .map(|lib| (lib.id.clone(), lib.path.clone()))
                                        .collect()
                                })
                                .unwrap_or_default();
                            for (id, path) in libs {
                                downloads::sweep_parts(
                                    state.inner(),
                                    std::path::Path::new(&path),
                                    &id,
                                );
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_secs(6 * 3600));
                    }
                });
            }
            // 托盘：关窗口只藏起来，退出走托盘右键菜单
            if let Err(e) = tray::setup(&handle) {
                logs::warn("tray", format!("托盘图标创建失败：{e}"));
            }
            // 提醒小窗不预建：真要弹第一条提醒时再在主线程建（见 `notify::request_window`），
            // 省下一整套藏着不用的 WebView2 渲染进程
            // 节点优选：只在用户开着开关、缓存过期时才联网测速。
            // 延后 5s 再开始，别和启动时的扫描、托盘、更新检查抢带宽。
            {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    cdn_ip::start_if_stale(&handle);
                    // 老缓存里的节点没有归属地：开着优选时顺手补一次（只发几个 IP，查不到就算了）
                    if handle
                        .try_state::<AppState>()
                        .and_then(|s| s.settings().ok())
                        .map(|s| s.download_cdn_optimize && !s.download_via_proxy)
                        .unwrap_or(false)
                    {
                        cdn_ip::backfill_geo();
                    }
                });
            }
            if let Some(link) = initial {
                // 别在 setup 里同步跑：这时候事件循环还没转起来，窗口画不出来，
                // 冷启动点「用 SafeRoom 下载」会先干等解析的几秒。解析完的提示
                // 存在 PENDING 里，前端挂载后自己会取走，早跑晚跑都不会丢。
                std::thread::spawn(move || match deeplink::handle(&handle, &link) {
                    Ok(notice) => logs::info(
                        "deeplink",
                        format!("启动参数里的深链已入队: 工坊 {}", notice.workshop_id),
                    ),
                    Err(e) => logs::warn("deeplink", format!("启动参数里的深链处理失败: {e}")),
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // 托盘菜单开着的时候点回主窗口：顺手把菜单收掉。
            // 菜单窗口拿不到焦点时收不到 blur（Windows 会拒绝后台进程抢前台桌面），
            // 这里的焦点事件是兜底，不然菜单会一直挂在那儿。
            if window.label() == tray::MAIN {
                if let tauri::WindowEvent::Focused(true) = event {
                    tray::hide_menu(window.app_handle());
                }
                // 拖动 / 缩放只更新内存里的那一份，真正关窗（进托盘或退出）才落盘：
                // 一秒几十次 Moved，每次都写 settings.json 太浪费。
                match event {
                    tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
                        window_state::observe(window);
                    }
                    tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed => {
                        window_state::save(window.app_handle());
                    }
                    _ => {}
                }
            }
            // 主窗口点 X：按设置决定收进托盘还是退出。两种都先 prevent_close——
            // 就算是退出也统一走 `tray::exit`，QUITTING 旗子和窗口销毁只留一条路径。
            // 真退出时如果队列里还有没跑完的下载，会先让前端弹一次确认。
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == tray::MAIN && !tray::is_quitting() {
                    api.prevent_close();
                    tray::on_main_close(window.app_handle());
                    return;
                }
            }
            // 用户点 X 关掉日志窗口时，把设置里的开关同步关掉，
            // 否则下次启动又会莫名其妙弹出来。
            if window.label() != debug_window::LABEL {
                return;
            }
            if matches!(event, tauri::WindowEvent::Destroyed) {
                let app = window.app_handle();
                if let Some(state) = app.try_state::<AppState>() {
                    let _ = state.mutate_settings(|s| s.debug_mode = false);
                }
                logs::set_enabled(false);
                let _ = app.emit("debug://mode", false);
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::settings_get,
            commands::settings_set_ui,
            commands::launch_options_set,
            commands::game_set_dir,
            commands::game_detect,
            commands::library_list,
            commands::library_create,
            commands::library_remove,
            commands::library_rename,
            commands::library_activate,
            commands::library_open,
            commands::library_migrate_probe,
            commands::library_migrate,
            commands::mods_scan,
            commands::cleanup_parts,
            commands::mod_set_enabled_many,
            commands::mod_thumb,
            commands::mod_image,
            commands::mod_cover_fetch,
            commands::mod_detail,
            commands::mod_analyze,
            commands::mod_rename,
            commands::mods_reorder,
            commands::mods_order_save,
            commands::addonlist_lock_set,
            commands::mod_install_to_game,
            commands::mod_reveal,
            commands::mod_delete,
            commands::mod_delete_many,
            commands::addons_dir_open,
            commands::game_addons_open,
            commands::path_open,
            commands::path_reveal,
            commands::read_file_bytes,
            tray::tray_menu_hide,
            tray::tray_menu_action,
            commands::config_bundle_list,
            commands::config_bundle_export,
            commands::config_bundle_inspect,
            commands::config_bundle_import,
            commands::settings_reload,
            commands::factory_reset,
            commands::image_meta,
            commands::image_save,
            commands::image_fetch,
            commands::url_open,
            commands::dev_mode_open,
            commands::workshop_open_in_steam,
            commands::game_launch,
            commands::steam_launch_options_sync,
            commands::server_connect,
            commands::servers_browse,
            commands::servers_query,
            commands::server_detail,
            commands::mods_backfill_titles,
            commands::mods_backfill_stop,
            commands::mods_cn_titles_fill,
            commands::auto_backfill_set,
            commands::mod_workshop_refresh,
            commands::mod_meta_read,
            commands::mod_meta_raw,
            commands::mod_desc_refresh,
            commands::mod_verify,
            commands::verify_all_start,
            commands::verify_all_state,
            commands::verify_all_cancel,
            commands::conflict_start,
            commands::conflict_state,
            commands::conflict_cancel,
            commands::mods_meta_normalize,
            commands::server_blocks_set,
            commands::server_blacklist_set,
            commands::server_via_proxy_set,
            commands::server_favorite_toggle,
            commands::vpk_entry_read,
            commands::vtf_inspect,
            commands::vtf_preview,
            commands::vtf_frame_rgba,
            commands::workshop_resolve,
            commands::workshop_browse,
            commands::workshop_relay_set,
            commands::workshop_page_desc,
            commands::authors_list,
            commands::authors_clear,
            commands::authors_fill,
            commands::favorites_list,
            commands::favorites_add,
            commands::favorites_remove,
            commands::download_add,
            commands::download_group_add,
            commands::download_list,
            commands::download_cancel,
            commands::download_retry,
            commands::download_pause,
            commands::download_resume,
            commands::download_pause_all,
            commands::download_resume_all,
            commands::download_cancel_all,
            commands::download_remove,
            commands::download_clear,
            commands::spray_build,
            commands::spray_plan,
            commands::spray_stage_item,
            commands::spray_pack_finish,
            commands::spray_abort,
            commands::vpk_summary,
            commands::vpk_extract,
            commands::vpk_extract_entry,
            commands::vpk_extract_tree,
            commands::vpk_pack,
            commands::window_reveal,
            commands::proxy_set,
            commands::steam_key_set,
            commands::request_mode_set,
            commands::steam_key_verify,
            commands::proxy_auth_set,
            commands::proxy_detect,
            commands::download_proxy_set,
            commands::download_egress_set,
            commands::cdn_optimize_set,
            commands::cdn_status,
            commands::cdn_measure_start,
            commands::cdn_measure_state,
            commands::cdn_measure_cancel,
            commands::cdn_custom_ip_set,
            commands::net_stats,
            commands::net_stats_reset,
            commands::net_cost,
            commands::metered_guard_set,
            commands::lists_load,
            commands::groups_load,
            commands::group_create,
            commands::group_rename,
            commands::group_delete,
            commands::group_add_members,
            commands::group_remove_members,
            commands::group_set_members,
            commands::mods_sha1,
            commands::mods_check_updates,
            commands::mod_update_download,
            commands::import_probe,
            commands::import_discard,
            commands::import_verify,
            commands::import_vpks,
            commands::list_create,
            commands::list_rename,
            commands::list_delete,
            commands::list_add_mods,
            commands::list_remove_mod,
            commands::list_remove_mods,
            commands::list_import,
            commands::list_prune,
            commands::list_reorder,
            commands::list_apply_push,
            commands::close_behavior_set,
            commands::cover_fit_set,
            commands::app_quit,
            commands::debug_mode_set,
            commands::update_check,
            commands::update_download,
            commands::update_install,
            commands::update_settings_set,
            commands::debug_shortcut_set,
            commands::debug_logs,
            commands::debug_clear,
            commands::debug_log,
            commands::crash_last_report,
            commands::debug_window_state,
            commands::debug_export,
            commands::save_image,
            commands::save_text,
            commands::debug_caches,
            commands::download_threads_set,
            commands::download_strategy_set,
            commands::download_block_set,
            commands::download_concurrency_set,
            commands::download_verify_set,
            commands::install_mode_set,
            commands::install_probe,
            commands::client_error,
            commands::network_probe,
            commands::net_check,
            commands::deeplink_status,
            commands::deeplink_register,
            commands::deeplink_take,
            commands::deeplink_open,
            notify::notify_ready,
            notify::notify_dismiss,
            notify::window_focus_state,
            commands::notifications_set,
            commands::fps_meter_set,
            commands::page_motion_set,
            commands::app_info,
        ])
        .run(context)
        .expect("启动 Tauri 应用失败");
}
