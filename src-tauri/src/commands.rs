use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use trash;

use crate::debug_window;
use crate::downloads;
use crate::error::{AppError, AppResult};
use crate::groups;
use crate::import;
use crate::l4d2::addons::{self, ModDetail, ModEntry, ScanResult};
use crate::l4d2::addonlist::EnabledSource;
use crate::l4d2::locator::{self, GameLocation};
use crate::l4d2::vpk_write;
use crate::libraries::{self, LibraryContext};
use crate::library_migrate;
use crate::library_toggle;
use crate::lists;
use crate::logs;
use crate::servers::{self, ServerInfo};
use crate::settings::{
    InstallMode, LibraryEntry, LibraryKind, Settings, REQUEST_MODE_ANONYMOUS, REQUEST_MODE_OWN_KEY,
};
use crate::spray::{self, PixelFormat, SprayOptions};
use crate::state::AppState;
use crate::update;
use crate::vtf;
use crate::workshop::{self, WorkshopLookup};

/// serde 默认 true：老前端不带这个字段时保持「生成 VMT」的旧行为
fn default_true() -> bool {
    true
}

/// 前端传来的某一级 mip 覆盖图：`rgba` 是这一级分辨率的 w*h*4 像素。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MipOverrideRequest {
    pub level: u32,
    pub rgba: String,
}

/// 把 base64 覆盖图解码成 `级别 → RGBA`。级别/尺寸的实际校验放在 VTF 构建里，
/// 那里才知道按当前尺寸算出来的 mip 链有多长。
fn decode_mip_overrides(
    list: &[MipOverrideRequest],
) -> AppResult<std::collections::HashMap<usize, Vec<u8>>> {
    use base64::Engine;

    let mut out = std::collections::HashMap::new();
    for item in list {
        let data = base64::engine::general_purpose::STANDARD
            .decode(item.rgba.trim())
            .map_err(|e| {
                AppError::other(format!("mip {} 的像素数据解码失败：{e}", item.level))
            })?;
        out.insert(item.level as usize, data);
    }
    Ok(out)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub settings: Settings,
    pub location: Option<GameLocation>,
    pub app_version: String,
    pub platform: String,
    pub config_path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryPayload {
    pub libraries: Vec<LibraryEntry>,
    pub active_id: Option<String>,
}

/// 前端启动时调用：返回配置 + 场景信息（必要时自动探测游戏目录并注册游戏库）。
#[tauri::command]
pub fn bootstrap(app: AppHandle, state: State<'_, AppState>) -> AppResult<Bootstrap> {
    let mut settings = state.settings()?;

    // 已配置的目录失效时尝试重新探测
    let mut location = settings
        .game_dir
        .as_ref()
        .and_then(|dir| locator::validate(dir));

    if location.is_none() {
        if let Some(found) = locator::detect() {
            settings.game_dir = Some(found.game_dir.clone());
            settings.game_dir_source = Some(found.source.clone());
            location = Some(found);
        }
    }

    // 有游戏目录就保证「游戏库」已注册（只注册，不接管当前库）
    if let Some(loc) = &location {
        libraries::ensure_game_library(&mut settings, loc);
    }
    // 当前库必须是自建库：老配置可能指向游戏库（旧版本会自动那样做），也可能
    // 指向已经被移除的库。`active_library()` 会退回「第一个自建库」，一个都没有
    // 就返回 None —— 前端看到空当前库就弹新建引导，这是唯一能继续用下去的路。
    let normalized = settings.active_library().map(|l| l.id.clone());
    if normalized != settings.active_library_id {
        settings.active_library_id = normalized;
    }

    // 与磁盘上的配置比对，有变化才写，避免每次启动都改文件
    let stored = state.settings()?;
    if !same_settings(&stored, &settings) {
        settings = state.mutate_settings(|s| *s = settings.clone())?;
    }

    Ok(Bootstrap {
        app_version: app.package_info().version.to_string(),
        platform: std::env::consts::OS.to_string(),
        config_path: state.config_path().to_string_lossy().to_string(),
        settings,
        location,
    })
}

fn same_settings(a: &Settings, b: &Settings) -> bool {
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

/* ---------------- 扫描与 mod 操作 ---------------- */

/// 扫描进度事件：`{ libraryId, done, total }`。
///
/// 大库（几千个 MOD）首次扫描要十几秒，界面只把按钮改成「扫描中…」的话
/// 用户会以为卡死了。前端拿它画一条细进度条。
pub const SCAN_PROGRESS: &str = "scan://progress";

/// 扫描指定库（`library_id` 为空时用当前库）。
#[tauri::command]
pub async fn mods_scan(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<ScanResult> {
    let settings = state.settings()?;

    // 扫之前先把「空目录」收掉。下载入队时就会建 `<mods>/<id>/`，任务在写第一个
    // 字节前被取消，那个目录就空着留在库里：列表里看不见，资源管理器里却是一堆数字
    // 文件夹。纯数字 + 真空 + 队列里没在跑，三条都满足才删（见 sweep_empty_dirs）。
    if let Ok(ctx) = libraries::open(&settings, library_id.as_deref()) {
        let gone = downloads::sweep_empty_dirs(&state, &ctx.mods_dir);
        if !gone.is_empty() {
            crate::logs::info(
                "download",
                format!("清理空 MOD 目录 {} 个：{}", gone.len(), gone.join("、")),
            );
        }
    }

    let scan_result = tauri::async_runtime::spawn_blocking(move || -> AppResult<ScanResult> {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        let started = std::time::Instant::now();
        // 文件没变的条目直接复用上次的解析结果（见 `addons::ScanCache`）：
        // 二次扫描通常从几秒掉到几百毫秒
        let mut cache = addons::ScanCache::load(&ctx.mods_dir);
        let cached_before = cache.len();
        let lib_id = ctx.entry.id.clone();
        // 进度事件节流 120ms：1300 条会触发几百次，每次 emit 都要跨进程序列化
        let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let (mut mods, warnings) = addons::scan_with(
            &ctx.mods_dir,
            // 自建库的启用状态看 addons 里的实际文件，游戏库看 addonlist.txt
            ctx.source(),
            Some(&mut cache),
            |done, total| {
                if done == total || last_emit.elapsed() >= std::time::Duration::from_millis(120) {
                    last_emit = std::time::Instant::now();
                    let _ = app.emit(
                        SCAN_PROGRESS,
                        serde_json::json!({ "libraryId": lib_id, "done": done, "total": total }),
                    );
                }
            },
        );
        if let Err(e) = cache.save() {
            logs::warn("scan", format!("写扫描缓存失败：{e}"));
        }
        logs::info(
            "scan",
            format!(
                "扫描解析：{} 个文件，命中缓存 {} 条，{}ms",
                mods.len(),
                cached_before.min(mods.len()),
                started.elapsed().as_millis()
            ),
        );
        // 库级只剩加载顺序：标题、工坊来源、拆包统计扫描时已从各自的 meta.json 读进来
        let mut order = ctx.order_store();
        // 把顺序表和磁盘对账：新进来的 MOD 补到末尾，文件已经不在的条目删掉。
        // 后者管的是「在资源管理器里直接删了文件」——没走应用的删除按钮，
        // order.json 里的旧位置不会自己消失，下面那个 MOD 才会库里只剩 1 个却显示 #6。
        let names: Vec<String> = mods.iter().map(|m| m.file_name.clone()).collect();
        let mut order_changed = order.reconcile(&names);
        // 合集的归属和文件夹不一样，没并进 MetaStore：合集是「必须一起用」的整体，
        // 单独一份 groups.json 管，扫描完按文件回填到条目上即可
        let groups = groups::GroupStore::load(&ctx.mods_dir).snapshot();
        // 合集内成员在顺序里必须挨着——补完位置后成员可能是按文件名散开的
        let blocks: Vec<Vec<String>> = groups.groups.iter().map(|g| g.members.clone()).collect();
        if !blocks.is_empty() && order.coalesce_blocks(&blocks) {
            order_changed = true;
        }
        if order_changed {
            let _ = order.save();
        }
        order.apply(&mut mods);
        for entry in mods.iter_mut() {
            entry.group_id = groups.group_of(&entry.file_name).map(|s| s.to_string());
        }

        Ok(ScanResult {
            library_id: ctx.entry.id.clone(),
            library_name: ctx.entry.name.clone(),
            library_kind: match ctx.entry.kind {
                LibraryKind::Game => "game".to_string(),
                LibraryKind::Folder => "folder".to_string(),
            },
            mods_dir: ctx.mods_dir.to_string_lossy().to_string(),
            enabled_count: mods.iter().filter(|m| m.enabled).count(),
            total_size: mods.iter().map(|m| m.size_bytes).sum(),
            mods,
            warnings,
            scanned_at: addons::now_millis(),
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    })
    .await
    .map_err(|e| AppError::other(format!("扫描任务异常: {e}")))??;

    let count = scan_result.mods.len();
    let at = scan_result.scanned_at;
    logs::info(
        "scan",
        format!(
            "扫描「{}」：{} 个 MOD，{} 个启用，{} 条警告，{}ms",
            scan_result.library_name,
            count,
            scan_result.enabled_count,
            scan_result.warnings.len(),
            scan_result.elapsed_ms
        ),
    );
    for warning in scan_result.warnings.iter().take(8) {
        logs::warn("scan", warning.clone());
    }
    let _ = state.mutate_settings(|s| {
        s.last_scan_at = Some(at);
        s.last_scan_count = Some(count);
    });

    Ok(scan_result)
}

/// 扫一遍库并复用扫描缓存——不需要进度事件的调用方用这个。
///
/// 「检查更新」「删除 MOD」原来各自 `addons::scan`，等于每次操作都把几千个 VPK
/// 重新打开一遍；现在它们和主扫描共用同一份缓存，第二次起基本是 stat 的量级。
/// 扫一遍库里的 MOD（走扫描缓存）。全库校验要的只是「有哪些文件」，
/// 和 `mods_scan` 用的是同一份缓存，所以点完立即就有一份清单。
pub(crate) fn scan_library(ctx: &LibraryContext) -> (Vec<ModEntry>, Vec<String>) {
    let mut cache = addons::ScanCache::load(&ctx.mods_dir);
    let result = addons::scan_with(&ctx.mods_dir, ctx.source(), Some(&mut cache), |_, _| {});
    if let Err(e) = cache.save() {
        logs::warn("scan", format!("写扫描缓存失败：{e}"));
    }
    result
}

/// 清掉库里残留的下载半成品（`*.part`），正在下载/暂停续传的不动。
#[tauri::command]
pub async fn cleanup_parts(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<downloads::PartCleanup> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let mods_dir = ctx.mods_dir.clone();
    let library_id = ctx.entry.id.clone();
    // 扫整库找 `*.part` 是磁盘活；`AppState` 借不出来，closure 里用 app 再取一次。
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        downloads::sweep_parts(&state, &mods_dir, &library_id)
    })
    .await
    .map_err(|e| AppError::other(format!("清理任务异常: {e}")))
}

/// 启用 / 禁用一批 MOD —— **真的装进游戏 / 真的从游戏里撤掉**。
///
/// 自建库的 MOD 列表是唯一真值：启用 = 走清单推送那条路把文件放进 addons
/// （按设置的方式，失败回退复制）并按库内顺序写进 `addonlist.txt`；禁用 = 把
/// addons 里那份移进回收站、连同 `addonlist.txt` 里那条一起删掉。批量就是同一套
/// 流程跑一遍：文件只搬一次、`addonlist.txt` 只重写一次。
///
/// 进度走 `mods://toggle` 事件：复制模式下这是几百 MB 的搬运，光转个圈会被当成卡死。
///
/// 游戏库本身**就是** addons，文件不能为了「禁用」而删掉（那等于删 MOD），
/// 所以那一支只改 `addonlist.txt` 的 `0` / `1`，和游戏内菜单的语义一致。
#[tauri::command]
pub async fn mod_set_enabled_many(
    app: AppHandle,
    library_id: Option<String>,
    files: Vec<String>,
    enabled: bool,
    // 启停前预检后用户确认改用的方式；不传则用设置里的方式。
    // 只作用于本次启停，不写回设置文件。
    mode: Option<String>,
) -> AppResult<library_toggle::ToggleReport> {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> AppResult<library_toggle::ToggleReport> {
        let state = handle.state::<AppState>();
        let mut settings = state.settings()?;
        if let Some(wanted) = mode.as_deref() {
            let parsed = InstallMode::parse(wanted);
            if parsed.as_str() == wanted.trim().to_ascii_lowercase() {
                settings.install_mode = parsed.as_str().to_string();
            }
        }
        let mut ctx = libraries::open(&settings, library_id.as_deref())?;

        if ctx.is_game() {
            return toggle_in_game(&mut ctx, &files, enabled);
        }

        let ops: Vec<(String, bool)> = files
            .iter()
            .map(|file| (file.clone(), enabled))
            .collect();
        let mut emit = |progress: &library_toggle::ToggleProgress| {
            let _ = handle.emit("mods://toggle", progress);
        };
        library_toggle::apply(&settings, &mut ctx, &ops, &mut emit)
    })
    .await
    .map_err(|e| AppError::other(format!("写入任务异常: {e}")))?
}

/// 游戏库的开关：只改 `addonlist.txt`。
///
/// 这一支没有物理搬运可言（库目录就是 addons），禁用一个 MOD 不能把文件删掉，
/// 否则等于从库里删掉它。所以这里写 `0`，文件留着。
fn toggle_in_game(
    ctx: &mut LibraryContext,
    files: &[String],
    enabled: bool,
) -> AppResult<library_toggle::ToggleReport> {
    let mut report = library_toggle::ToggleReport::default();
    for file in files {
        addons::resolve_inside(&ctx.mods_dir, file)?;
        if !ctx.enabled.set(file, enabled) {
            // 已经是这个值：不写盘，但结果里照样算它到位了
            continue;
        }
    }
    ctx.enabled.save()?;

    for file in files {
        if ctx.enabled.is_enabled(file, true) == enabled {
            if enabled {
                report.enabled.push(file.clone());
            } else {
                report.disabled.push(file.clone());
            }
        } else {
            report.failed.push(library_toggle::ToggleFailure {
                file_name: file.clone(),
                message: "addonlist.txt 没写进去（文件可能被游戏或安全软件占着）".to_string(),
            });
        }
    }

    // 回读校验：save() 返回 Ok 不代表内容落地了
    match ctx.enabled.verify_addonlist() {
        Ok(Some(receipt)) => {
            report.addonlist_entries = Some(receipt.entries);
            report.addonlist_ok = Some(true);
        }
        Ok(None) => {}
        Err(err) => {
            report.addonlist_ok = Some(false);
            report.addonlist_note = Some(format!("addonlist.txt 回读失败：{err}"));
        }
    }

    crate::logs::cmd(
        "library",
        format!(
            "游戏库启停：{} {} 个文件",
            if enabled { "启用" } else { "禁用" },
            files.len()
        ),
    );
    Ok(report)
}

/// 列表用的小封面：返回缩略图在磁盘上的绝对路径（前端转成 asset URL）。
///
/// 和 `mod_image` 分开：详情抽屉 / 灯箱要的是原图（就一张，解码多少无所谓），
/// 列表要的是“看着清楚就行”。这里拿到的图由前端 `<img>` 直接按 URL 加载，
/// 不再走 base64——那串字符串要驻留在 JS 堆里，长度还是原图的 1.33 倍。
///
/// `full`：设置里把卡片/行封面选成「完整显示」时为真，出保比例不裁的那份；
/// 默认那份是中心裁好 16:9 的，拿来 `contain` 也只能显示一张被裁过的图。
#[tauri::command]
pub async fn mod_thumb(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
    full: Option<bool>,
) -> AppResult<Option<String>> {
    let settings = state.settings()?;
    let dir = crate::thumbs::cache_dir(&app);
    let fit = crate::thumbs::Fit::from_flag(full);

    let thumb = tauri::async_runtime::spawn_blocking(move || -> AppResult<Option<String>> {
        let ctx: LibraryContext = libraries::open(&settings, library_id.as_deref())?;
        let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
        Ok(crate::thumbs::for_mod(&dir, &path, fit)?
            .map(|p| p.to_string_lossy().to_string()))
    })
    .await
    .map_err(|e| AppError::other(format!("生成缩略图异常: {e}")))??;

    Ok(thumb)
}

/// 懒加载封面图（data URI）。
#[tauri::command]
pub async fn mod_image(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<Option<String>> {
    let settings = state.settings()?;

    let image = tauri::async_runtime::spawn_blocking(move || -> AppResult<Option<String>> {
        let ctx: LibraryContext = libraries::open(&settings, library_id.as_deref())?;
        let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
        // 只读 `meta.json` 里记的那张图；没记就当没有，不去解包
        addons::read_cover_from_meta(&path)
    })
    .await
    .map_err(|e| AppError::other(format!("读取封面异常: {e}")))??;

    Ok(image)
}

/// 缺封面时按工坊 `previewUrl` 补下一张（详情面板专用）。
///
/// 列表滚屏不走这条：一屏几十张、每张都要过代理，既慢又容易被限流。详情面板
/// 一次只开一个，补一张几十 KB，落盘之后就永远走 `mod_image` 的本地快路径。
#[tauri::command]
pub async fn mod_cover_fetch(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<Option<String>> {
    let settings = state.settings()?;

    tauri::async_runtime::spawn_blocking(move || -> AppResult<Option<String>> {
        let ctx: LibraryContext = libraries::open(&settings, library_id.as_deref())?;
        let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
        // 已经有的就别联网（列表那一路可能刚好补上了，或者用户手动放了图）
        if let Some(uri) = addons::read_cover_from_meta(&path)? {
            return Ok(Some(uri));
        }

        // `workshop/` 是所有工坊物品共用的，不能往里写 meta.json
        let own_folder = path
            .parent()
            .is_some_and(|dir| !addons::is_shared_addons_dir(dir, &ctx.mods_dir));
        // 同理也不该**读**：共用目录里那份 `meta.json` 记的是别人的封面地址，
        // 拿来用会给这个 MOD 下错图
        let mut meta = if own_folder {
            addons::read_folder_meta(&path).unwrap_or_default()
        } else {
            addons::FolderMeta::default()
        };
        let mut preview = meta.preview_url.clone().filter(|u| !u.trim().is_empty());

        // 老 MOD 的 meta.json 里没有预览图地址：问一次接口，顺手把工坊字段补齐
        if preview.is_none() {
            if let Some(id) = meta.workshop_id.clone().filter(|s| !s.trim().is_empty()) {
                if let Ok(item) = workshop::item_meta(&id, &settings) {
                    meta.fill_workshop(&item);
                    preview = item.preview_url.clone().filter(|u| !u.trim().is_empty());
                    if own_folder {
                        let _ = addons::write_folder_meta(&path, &meta);
                    }
                }
            }
        }

        let Some(url) = preview else { return Ok(None) };
        let stem = meta
            .workshop_id
            .clone()
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let dir = path.parent().unwrap_or(ctx.mods_dir.as_path());
        let Some(name) = workshop::save_cover(&settings, &url, dir, &stem, false)? else {
            return Ok(None);
        };
        if own_folder {
            meta.cover = Some(name);
            let _ = addons::write_folder_meta(&path, &meta);
        }
        addons::read_cover_from_meta(&path)
    })
    .await
    .map_err(|e| AppError::other(format!("补封面异常: {e}")))?
}

/// 把拆包分析存进「最合适的那份元数据」。
///
/// 自建库每个 MOD 有自己的文件夹 → 存它自己的 `meta.json`：跟着 MOD 走，搬目录、
/// 换库、换机器都还在，库级也不用为几条统计养一份索引。
/// 平铺在库根的 vpk（游戏库）没有自己的 `meta.json`，写下去等于全库共用一份，
/// 所以那边干脆不存（下次打开重算）。
fn save_analysis(
    mods_dir: &Path,
    path: &Path,
    rel_name: &str,
    analysis: addons::ModAnalysis,
    size: u64,
    mtime: u64,
) {
    let own_folder = path
        .parent()
        .is_some_and(|dir| !addons::is_shared_addons_dir(dir, mods_dir));
    if own_folder {
        if let Err(err) = addons::write_folder_analysis(path, &analysis, size, mtime) {
            logs::warn("mods", format!("写 {rel_name} 的 meta.json 失败：{err}"));
        }
    } else {
        // 平铺的 vpk（游戏库）既没有自己的 `meta.json`，库级那份也不再存：
        // 拆包结果只在这一趟里返回给界面，下次打开重算一次。
    }
}

/// 把「本地这份对应工坊哪一版」的基线写进 MOD 自己的 `meta.json`。
///
/// 平铺在库根 / `workshop/` 的 vpk 没有自己的 meta.json（写下去等于全库共用一份），
/// 跳过即可：下次检查更新照样能比出来，只是每次都得问一次接口。
fn save_workshop_baseline(mods_dir: &Path, rel_name: &str, remote_updated: Option<u64>) {
    let Ok(path) = addons::resolve_inside(mods_dir, rel_name) else {
        return;
    };
    if path
        .parent()
        .is_some_and(|dir| addons::is_shared_addons_dir(dir, mods_dir))
    {
        return;
    }
    let mut meta = addons::read_folder_meta(&path).unwrap_or_default();
    if meta.workshop_updated == remote_updated {
        return;
    }
    meta.workshop_updated = remote_updated;
    if let Err(err) = addons::write_folder_meta(&path, &meta) {
        logs::warn("mods", format!("写 {rel_name} 的版本基线失败：{err}"));
    }
}

/// addon 详情（完整描述 + addoninfo 原文 + 拆包分析）。
///
/// 拆包分析第一次算完就写进 MOD 自己的 `meta.json`，并记下当时文件的 size + mtime；
/// 之后每次打开先拿这两个数比一次，一样就直接用缓存——不再重复解包。
#[tauri::command]
pub async fn mod_detail(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<ModDetail> {
    let settings = state.settings()?;
    let key = file_name.clone();

    let (mut detail, order) = tauri::async_runtime::spawn_blocking(
        move || -> AppResult<(ModDetail, crate::mods_meta::OrderStore)> {
            let ctx = libraries::open(&settings, library_id.as_deref())?;
            let path = addons::resolve_inside(&ctx.mods_dir, &key)?;
            let (size, mtime) = addons::file_stamp(&path);

            // 拆包分析只存在 MOD 自己的 meta.json 里（跟着文件夹走）
            let cached = addons::analysis_fresh_from(&path, size, mtime);
            let recompute = cached.is_none();
            let detail = addons::read_detail(&path, &ctx.enabled, &key, cached)?;
            // 第一次算：存到 MOD 自己的 meta.json
            if recompute {
                if let Some(analysis) = detail.analysis.clone() {
                    save_analysis(&ctx.mods_dir, &path, &key, analysis, size, mtime);
                }
            }
            // 内容标签顺手写进 meta.json：反正已经在写这个文件了，多一个字段不多一次操作。
            // 扫描阶段不写——那会变成几千次磁盘写（实测每个 ~110ms）
            addons::persist_content_tags(
                &path,
                &ctx.mods_dir,
                &detail.entry.content_tags,
                size,
                mtime,
            );
            // 「文件」格读的是 meta.json 里的 fileCount：老数据没有这个字段，
            // 打开一次详情就补齐（一个数字不值得每次开面板都去数一遍 vpk）
            if let Some(analysis) = detail.analysis.as_ref() {
                addons::persist_file_count(&path, &ctx.mods_dir, analysis.file_count);
            }
            // 游戏库这里是空壳，`apply` 只补加载序号（那边本来也没有）
            let order = ctx.order_store();
            Ok((detail, order))
        },
    )
    .await
    .map_err(|e| AppError::other(format!("读取详情异常: {e}")))??;

    // 详情里的 entry 也要带上加载序号（标题等信息 `read_detail` 已从 meta.json 读到）
    order.apply(std::slice::from_mut(&mut detail.entry));

    Ok(detail)
}

/// 重新拆包分析（详情页里的「重新分析」）。
///
/// **每次都重新读 vpk 目录树**，不复用任何缓存——这个按钮存在的意义就是「我不信
/// 上次那份」。算完直接覆盖 MOD 自己的 `meta.json`。
#[tauri::command]
pub async fn mod_analyze(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<addons::ModAnalysis> {
    let settings = state.settings()?;
    let key = file_name.clone();

    let (analysis, mods_dir, path, size, mtime) =
        tauri::async_runtime::spawn_blocking(
            move || -> AppResult<(addons::ModAnalysis, PathBuf, PathBuf, u64, u64)> {
                let ctx = libraries::open(&settings, library_id.as_deref())?;
                let path = addons::resolve_inside(&ctx.mods_dir, &key)?;
                let (size, mtime) = addons::file_stamp(&path);
                let analysis = addons::analyze_vpk(&path)?;
                Ok((analysis, ctx.mods_dir.clone(), path, size, mtime))
            },
        )
        .await
        .map_err(|e| AppError::other(format!("分析任务异常: {e}")))??;

    save_analysis(&mods_dir, &path, &file_name, analysis.clone(), size, mtime);
    logs::cmd("mods", format!("重新拆包分析 {file_name}"));
    Ok(analysis)
}

/// 设置自定义名称（`title` 为空表示恢复原始名称）。
///
/// 名字写进 MOD 自己的 `meta.json`：跟着文件夹走，搬目录、换库、换机器都还在。
/// 平铺在库根 / `workshop/` 的 vpk 没有自己的 `meta.json`（写下去等于全库共用
/// 一份），所以那里改名直接拒绝，让它先有个文件夹。
#[tauri::command]
pub fn mod_rename(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
    title: Option<String>,
) -> AppResult<Option<String>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let value = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());

    let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
    let own_folder = path
        .parent()
        .is_some_and(|dir| !addons::is_shared_addons_dir(dir, &ctx.mods_dir));

    if !own_folder {
        // 平铺在库根 / `workshop/` 的 vpk 没有自己的 meta.json，库级又只存加载顺序，
        // 名字没地方落——写进 addons 根那份 meta.json 会被所有平铺 MOD 共用
        return Err(AppError::other(
            "这个 MOD 是散装 vpk，没有自己的 meta.json，改不了名；先把它放进一个文件夹",
        ));
    }

    let mut folder = addons::read_folder_meta(&path).unwrap_or_default();
    if folder.custom_title != value {
        folder.custom_title = value.clone();
        addons::write_folder_meta(&path, &folder)?;
    }

    Ok(value)
}

/// 保存加载优先级：`order` 里越靠前越优先。
///
/// 游戏库里会同步重写 `addonlist.txt` 的条目顺序（游戏按这个顺序加载，
/// 冲突文件后者覆盖前者），自建库只记在库内 `order.json`。
#[tauri::command]
pub fn mods_reorder(
    state: State<'_, AppState>,
    library_id: Option<String>,
    order: Vec<String>,
) -> AppResult<Vec<String>> {
    let settings = state.settings()?;
    let mut ctx = libraries::open(&settings, library_id.as_deref())?;

    let mut store = ctx.order_store();
    store.reorder(&order);
    // 合集必须连续加载：界面送来的顺序里成员可能被拆开了（比如在文件夹视图里
    // 单独挪了其中一个），在这里统一并拢，块内顺序以 groups.json 为准
    store.coalesce_blocks(&group_blocks(&ctx.mods_dir));
    let order = store.sort_names(&order);
    store.save()?;

    if ctx.is_game() {
        ctx.enabled.reorder(&order)?;
    } else {
        // 自建库：顺序真正的去处是游戏目录那份 addonlist.txt。拖完就对齐一遍，
        // 否则新顺序得等下一次启用 / 禁用写盘时才生效，中间进游戏还是老顺序。
        library_toggle::align_addonlist(&settings, &ctx);
    }
    Ok(order)
}

/// 「保存加载顺序」的结果：写到哪、写了多少条、有没有锁上。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderSaveResult {
    /// `addonlist.txt` 的完整路径（自建库没有这个文件，为 null）
    pub path: Option<String>,
    /// 写入的条目数
    pub count: usize,
    /// 文件现在是不是只读
    pub locked: bool,
}

/// 把当前顺序写进游戏的 `addonlist.txt`，并按设置把它设成只读。
///
/// 和 `mods_reorder` 的区别：那个是拖一下写一次（顺带存顺序），这个是用户明确点
/// 「保存」时调的，会**确保**文件被锁定——游戏退出时整个重写 addonlist.txt，
/// 不锁的话辛苦调的顺序下次进游戏就散了。
#[tauri::command]
pub fn mods_order_save(
    state: State<'_, AppState>,
    library_id: Option<String>,
    order: Vec<String>,
) -> AppResult<OrderSaveResult> {
    let settings = state.settings()?;
    let lock = settings.addonlist_lock;
    let mut ctx = libraries::open(&settings, library_id.as_deref())?;

    // 顺序先在库里落一份（自建库只有这一份，游戏库同时也决定游戏里的加载先后）
    let mut store = ctx.order_store();
    store.reorder(&order);
    store.coalesce_blocks(&group_blocks(&ctx.mods_dir));
    let order = store.sort_names(&order);
    store.save()?;

    // 写哪儿：游戏库就是自己的 addonlist.txt；自建库的本体在库内 order.json，
    // 但游戏读的是游戏目录那一份，所以顺手按新顺序对齐一遍并把条目数报回去，
    // 界面上「已写入 addonlist.txt（N 条）」才对得上真正落盘的东西。
    let (path, count) = if ctx.is_game() {
        let count = ctx.enabled.sync_order(&order)?;
        // 只读是给游戏看的：不锁，退出游戏时它会把 addonlist.txt 整个重写回自己的顺序
        if lock {
            ctx.enabled.lock_addonlist(true)?;
        }
        (
            ctx.addonlist_path()
                .map(|path| path.to_string_lossy().to_string()),
            count,
        )
    } else {
        let count = library_toggle::align_addonlist(&settings, &ctx).unwrap_or(0);
        if lock {
            if let Some(game_dir) = settings.game_dir.as_deref() {
                if let Err(err) = libraries::set_game_addonlist_lock(std::path::Path::new(game_dir), true)
                {
                    logs::warn("library", format!("锁定 addonlist.txt 失败：{err}"));
                }
            }
        }
        (
            library_toggle::game_addonlist_path(&settings)
                .map(|path| path.to_string_lossy().to_string()),
            count,
        )
    };

    let result = OrderSaveResult {
        path,
        count,
        locked: if ctx.is_game() {
            ctx.enabled.addonlist_locked()
        } else {
            settings.game_dir.as_deref().map_or(false, |dir| {
                libraries::game_addonlist_locked(std::path::Path::new(dir))
            })
        },
    };
    logs::cmd(
        "library",
        format!(
            "保存加载顺序 · {} 条 · {}",
            result.count,
            if result.locked { "已锁定" } else { "未锁定" }
        ),
    );
    Ok(result)
}

/// 打开 / 关掉 `addonlist.txt` 的只读保护。
///
/// 顺手写回设置：用户关了它，说明希望游戏还能自己改 addonlist（比如在游戏里勾选 MOD），
/// 这时就得立刻把文件属性松开，不然设置和实际情况对不上。
#[tauri::command]
pub fn addonlist_lock_set(
    state: State<'_, AppState>,
    library_id: Option<String>,
    lock: bool,
) -> AppResult<bool> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    if ctx.is_game() {
        ctx.enabled.lock_addonlist(lock)?;
    } else if let Some(game_dir) = settings.game_dir.as_deref() {
        // 自建库里也要管游戏那份：这个开关是给游戏看的，跟当前打开哪个库无关，
        // 以前对自建库直接跳过，于是「设置里锁着、文件却可写」。
        libraries::set_game_addonlist_lock(std::path::Path::new(game_dir), lock)?;
    }
    state.mutate_settings(|s| s.addonlist_lock = lock)?;
    Ok(lock)
}

/// 「应用清单」的结果。
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyListResult {
    pub name: String,
    /// 这条清单里启用上的 MOD 数
    pub enabled: usize,
    /// 为了让它成为「独立的一份列表」而被关掉的库内 MOD 数
    pub disabled: usize,
    /// 清单里有几个文件当前库里没有（被跳过了）
    pub missing: usize,
    pub path: Option<String>,
    pub locked: bool,
    /// 这次推送进游戏的个数（只有自建库 + 要求推送时才有）
    pub pushed: usize,
    /// 推送失败的个数
    pub push_failed: usize,
    /// 清单里的、addons 里本来就有的文件（这次跳过、没有重复搬）。
    ///
    /// 和 `pushed` 分开记：跳过多少要能说清楚，不然用户看到「推送 0 个」会以为
    /// 什么都没干，实际上 addonlist 已经按清单重排过了。
    pub reused: Vec<String>,
    /// **实际**用的安装方式统计：方式 → 个数。
    ///
    /// 不能只报「设置里选的方式」—— 硬链接跨卷建不起来时会自动回退复制，
    /// 界面上还写着「硬链接」就成了误导。
    pub push_modes: Vec<(String, usize)>,
    /// 回退成别的方式的说明（最多几条，够用户看懂就行）
    ///
    /// 只放**文件名**，原因在 `push_fallback_reason`：同一批文件往往是同一个原因
    /// （没权限建符号链接），逐条重复一遍既啰嗦又占满弹窗。
    pub push_fallbacks: Vec<String>,
    /// 回退过方式的文件数（可能比 `push_fallbacks` 长，那边封顶几个）
    pub push_fallback_count: usize,
    /// 回退原因（去重，多条用「；」连）；没回退是 None
    pub push_fallback_reason: Option<String>,
    /// addonlist.txt 写完回读到的启用条数（自建库没有这个文件 → None）
    pub addonlist_entries: Option<usize>,
    /// 回读结果是否与预期一致（自建库 → None）
    pub addonlist_ok: Option<bool>,
    /// 回读失败 / 条数不符时的说明，成功时是 None
    pub addonlist_note: Option<String>,
    /// 这次顺手清掉的失效条目数（文件已经不在 addons 里的那些）。
    ///
    /// 老 addonlist 里会堆着装过又删掉的 MOD：条目还在、文件早没了。它们对游戏没影响，
    /// 但会让「只启用 6 个」和文件里 93 条全写 1 自相矛盾，所以应用清单时一并清掉。
    pub addonlist_pruned: usize,
    /// 推送前对游戏 addons 的体检结果（没推送 / 没配游戏目录时是 None）。
    ///
    /// `foreign` 非空代表这次**没有推送**：addons 里有不属于本库的文件，
    /// 进去会被清单挤掉、删掉又是在动别人的东西，只能停下来问。
    pub sweep: Option<libraries::AddonsSweep>,
}

/// 推送进度事件的负载（前端画进度条用）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListPushProgress {
    /// start / push / apply / done
    pub phase: String,
    pub total: usize,
    pub done: usize,
    /// 当前正在处理的文件名
    pub current: Option<String>,
    /// 这次实际用的安装方式：copy / hardlink / symlink
    pub mode: String,
    /// 本次是否真的要搬文件（游戏库 / 没配游戏目录 / 不安装时 false，只是改 addonlist）
    pub push: bool,
    /// 复制模式下的累计字节与总字节（链接模式两者都是 0）
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// 应用清单，并把清单里的 MOD 推送进游戏（自建库才真的搬文件）。
///
/// 进度走 `list://push` 事件。为什么不写成普通同步命令：推送要复制上百 MB，
/// 同步命令会把界面卡死，也就没地方画进度条了。
#[tauri::command]
pub async fn list_apply_push(
    app: AppHandle,
    library_id: Option<String>,
    id: String,
    install: bool,
    // 推送前预检后用户确认改用的方式；不传则用设置里的方式。
    // 只作用于本次推送，不写回设置文件。
    mode: Option<String>,
) -> AppResult<ApplyListResult> {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = handle.state::<AppState>();
        let mut settings = state.settings()?;
        // 用户确认改用推荐方式时覆盖本次推送；无效值忽略，仍用设置里的
        if let Some(wanted) = mode.as_deref() {
            let parsed = InstallMode::parse(wanted);
            if parsed.as_str() == wanted.trim().to_ascii_lowercase() {
                settings.install_mode = parsed.as_str().to_string();
            }
        }
        let lock = settings.addonlist_lock;
        let mut ctx = libraries::open(&settings, library_id.as_deref())?;

        let store = lists::ListStore::load(&ctx.mods_dir);
        let list = store
            .get(&id)
            .cloned()
            .ok_or_else(|| AppError::other("这个清单已经不存在了"))?;

        let all: Vec<String> = addons::list_vpks(&ctx.mods_dir)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let present: std::collections::HashSet<String> =
            all.iter().map(|name| name.to_ascii_lowercase()).collect();

        let mut order: Vec<String> = Vec::new();
        for item in &list.mods {
            let file = item.file.replace('\\', "/");
            if present.contains(&file.to_ascii_lowercase()) && !order.contains(&file) {
                order.push(file);
            }
        }
        let missing = list.mods.len().saturating_sub(order.len());
        if order.is_empty() {
            return Err(AppError::other(format!(
                "《{}》里的 MOD 都还没下载到当前库，无法应用。请先打开清单点「校验并下载」，下载完成后再应用。",
                list.name
            )));
        }

        // 只有自建库需要「推送」：游戏库本来就是 addons 目录，写 addonlist 就够了
        let push = install && !ctx.is_game() && settings.game_dir.is_some();
        let mode = settings.install_mode().as_str().to_string();

        // 推送前先体检游戏 addons：把以前推送留下的旧副本清进回收站；
        // 碰上库里没有的文件就整单中止 —— 那既不是我们能删的，也不能让它被清单挤掉
        let mut sweep: Option<libraries::AddonsSweep> = None;
        if push {
            // 「这次要留的」按清单原文算，而不是 order：清单里引用了、但库里已经
            // 找不到的条目，addons 里那份也别顺手删掉（那可能是唯一一份）
            let keep: Vec<String> = list
                .mods
                .iter()
                .map(|item| item.file.replace('\\', "/"))
                .collect();
            let outcome = libraries::sweep_game_addons(&settings, &ctx, &all, Some(&keep))?;
            if outcome.blocked() {
                let preview = outcome
                    .foreign
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、");
                logs::warn(
                    "library",
                    format!(
                        "《{}》推送中止：游戏 addons 里有 {} 个文件不属于本库（{}）",
                        list.name,
                        outcome.foreign.len(),
                        preview
                    ),
                );
                return Ok(ApplyListResult {
                    name: list.name.clone(),
                    missing,
                    locked: ctx.enabled.addonlist_locked(),
                    sweep: Some(outcome),
                    ..Default::default()
                });
            }
            if !outcome.removed.is_empty() {
                logs::cmd(
                    "library",
                    format!(
                        "推送前清理游戏 addons：{} 个旧副本已移入回收站",
                        outcome.removed.len()
                    ),
                );
            }
            sweep = Some(outcome);
        }

        // 清单里已经在 addons 里就位的那批：这次不重复搬，但 addonlist 仍要写它们。
        //
        // 判定来自刚才那次体检（同一个文件 / 体积一致），不是又比一遍。真去复制
        // 一遍 300 MB 的包、或者重建一条本来就对的链接，都是白干活；而跳过之后
        // addonlist 少写它们，才会真的把「本来就在的 MOD」从游戏里关掉。
        let reused_lower: std::collections::HashSet<String> = sweep
            .as_ref()
            .map(|s| {
                s.reused
                    .iter()
                    .map(|name| name.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        let base_of = |file: &str| -> String {
            file.rsplit('/').next().unwrap_or(file).to_ascii_lowercase()
        };
        // 这次要真的落地的（清单顺序不变）
        let pending: Vec<String> = order
            .iter()
            .filter(|file| !reused_lower.contains(&base_of(file)))
            .cloned()
            .collect();
        let skipped = order.len().saturating_sub(pending.len());

        let bytes_total: u64 = if push && mode == "copy" {
            pending
                .iter()
                .filter_map(|file| addons::resolve_inside(&ctx.mods_dir, file).ok())
                .filter_map(|path| std::fs::metadata(path).ok())
                .map(|meta| meta.len())
                .sum()
        } else {
            0
        };

        let emit = |phase: &str, done: usize, current: Option<String>, bytes: u64| {
            let _ = handle.emit(
                "list://push",
                ListPushProgress {
                    phase: phase.to_string(),
                    total: order.len(),
                    done,
                    current,
                    mode: mode.clone(),
                    push,
                    bytes_done: bytes,
                    bytes_total,
                },
            );
        };

        let mut pushed = 0usize;
        let mut push_failed = 0usize;
        // 清单里的文件 → addons 里的实际文件名（含这次跳过的）。
        //
        // addonlist 必须写全：跳过一个「本来就在」的文件却没写进 addonlist，
        // 等于在游戏里把它关掉了，正好和「只跳过复制」的意图相反。
        let mut landed: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        // 实际用了什么方式 + 回退原因：跨卷硬链接会自动退成复制，
        // 只报「设置里选的方式」会让用户以为跨卷硬链接成功了。
        //
        // 回退说明拆成「哪几个文件」+「一个原因」：同一个原因（比如没权限建符号
        // 链接）会命中整批文件，以前每条都拼一段「文件名：完整报错」，五条就能把
        // 结果弹窗糊成一屏路径，用户只想知道「为什么不是链接、要不要改设置」。
        let mut mode_counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let mut fallback_files: Vec<String> = Vec::new();
        let mut fallback_reasons: Vec<String> = Vec::new();
        let mut fallback_total = 0usize;
        let mut note_install = |install: &libraries::InstallResult| {
            *mode_counts.entry(install.mode.clone()).or_insert(0) += 1;
            if let Some(reason) = &install.fallback {
                fallback_total += 1;
                if fallback_files.len() < 6 {
                    fallback_files.push(install.file_name.clone());
                }
                if !fallback_reasons.iter().any(|seen| seen == reason) {
                    fallback_reasons.push(reason.clone());
                }
            }
        };

        // start 无条件发一次：前端要拿 mode / total / push 才能先把对话框画出来，
        // 等到第一次 on_bytes 才发的话，「链接模式」和「不推送」这两种情况会一直空着。
        emit("start", 0, None, 0);

        if push {
            // 已就位的先记进 landed，后面的进度从它们之后开始算
            for file in &order {
                let base = base_of(file);
                if reused_lower.contains(&base) {
                    landed.insert(
                        base,
                        file.rsplit('/').next().unwrap_or(file).to_string(),
                    );
                }
            }

            if mode == "symlink" {
                // 符号链接：整批交给子程序，只启动一次进程
                // （以前每个文件都拉起一次 SafeRoomLink，装几十个就是几十次启动）
                emit("push", skipped, pending.first().cloned(), 0);
                let results =
                    libraries::install_many_to_game_with(&settings, &ctx, &pending, &mut |_| {});
                for (index, (file, outcome)) in results.iter().enumerate() {
                    match outcome {
                        Ok(install) => {
                            pushed += 1;
                            landed.insert(base_of(file), install.file_name.clone());
                            note_install(install);
                        }
                        Err(err) => {
                            push_failed += 1;
                            logs::warn("library", format!("推送 {file} 失败：{err}"));
                        }
                    }
                    emit("push", skipped + index + 1, Some(file.clone()), 0);
                }
            } else {
                let mut carried = 0u64;
                for (index, file) in pending.iter().enumerate() {
                    emit("push", skipped + index, Some(file.clone()), carried);
                    let mut block_total = 0u64;
                    let mut last_emit = std::time::Instant::now();
                    let mut failed: Option<AppError> = None;
                    let mut installed: Option<libraries::InstallResult> = None;
                    {
                        // 每 1MB 回调一次；节流到 120ms 一发，免得几百次事件把界面刷爆
                        let mut on_bytes = |chunk: u64| {
                            block_total = chunk;
                            if last_emit.elapsed() >= std::time::Duration::from_millis(120) {
                                last_emit = std::time::Instant::now();
                                emit(
                                    "push",
                                    skipped + index,
                                    Some(file.clone()),
                                    carried + chunk,
                                );
                            }
                        };
                        match libraries::install_to_game_with(&settings, &ctx, file, &mut on_bytes)
                        {
                            Ok(result) => installed = Some(result),
                            Err(err) => failed = Some(err),
                        }
                    }
                    match (&installed, failed) {
                        (Some(result), None) => {
                            pushed += 1;
                            landed.insert(base_of(file), result.file_name.clone());
                            note_install(result);
                        }
                        (_, Some(err)) => {
                            push_failed += 1;
                            logs::warn("library", format!("推送 {file} 失败：{err}"));
                        }
                        (None, None) => {}
                    }
                    carried += block_total;
                    emit("push", skipped + index + 1, Some(file.clone()), carried);
                }
            }
        }

        // 按清单顺序排出这次 addons 里确实可用的文件（跳过的 + 刚装上的）
        let ready_names: Vec<String> = order
            .iter()
            .filter_map(|file| landed.get(&base_of(file)).cloned())
            .collect();
        // 其中「本来就在、这次没重复搬」的那批（前端要报给用户，别让 0 个推送看着像没干活）
        let reused_names: Vec<String> = order
            .iter()
            .filter(|file| reused_lower.contains(&base_of(file)))
            .map(|file| file.rsplit('/').next().unwrap_or(file).to_string())
            .collect();

        emit("apply", order.len(), None, bytes_total);

        let outcome = ctx.enabled.apply_preset(&order, &all)?;
        let mut store = ctx.order_store();
        store.reorder(&order);
        store.save()?;

        // 推送进游戏的那批文件（含这次跳过的、本来就在的）：把清单顺序写进
        // **游戏**的 addonlist.txt。
        // 以前只有 `enable_in_game()` 逐条 append —— 条目第一次出现就钉在文件末尾，
        // 之后再调清单顺序都不写盘（值没变 → 不 save），清单里排 #2 的游戏里排最后。
        let mut pruned = outcome.pruned;
        let mut game_written: Option<usize> = None;
        if push && !ready_names.is_empty() {
            if let Some(game_dir) = settings.game_dir.as_deref() {
                match libraries::sync_game_addonlist(std::path::Path::new(game_dir), &ready_names) {
                    Ok((entries, removed)) => {
                        pruned += removed;
                        game_written = Some(entries);
                        // 写完之后按设置上锁：游戏退出时会整份重写 addonlist，
                        // 不锁的话刚写进去的顺序下次进游戏就散了。
                        if lock {
                            if let Err(err) =
                                libraries::set_game_addonlist_lock(std::path::Path::new(game_dir), true)
                            {
                                logs::warn("library", format!("锁定 addonlist.txt 失败：{err}"));
                            }
                        }
                    }
                    Err(err) => {
                        logs::warn("library", format!("写游戏 addonlist.txt 失败：{err}"));
                    }
                }
            }
        }

        // 写完立刻回读一次：`save()` 返回 Ok 不代表内容落地了（游戏独占、只读、
        // 安全软件拦写都可能让它悄悄失败）。用户要的「最后写入成功没有」就是这一步。
        let (addonlist_entries, addonlist_ok, addonlist_note) =
            if let Some(entries) = game_written {
                // 自建库推送到游戏：刚才是我们自己写的游戏文件，条目数就是回读结果
                (Some(entries), Some(true), None)
            } else {
                match ctx.enabled.verify_addonlist() {
                    Ok(Some(receipt)) => {
                        if receipt.enabled >= outcome.enabled {
                            (Some(receipt.enabled), Some(true), None)
                        } else {
                            let note = format!(
                            "addonlist.txt 里只有 {} 条启用（文件共 {} 条），预期 {} 条——文件可能被游戏或安全软件占用，没能写进去",
                            receipt.enabled, receipt.entries, outcome.enabled
                        );
                            logs::warn("library", note.clone());
                            (Some(receipt.enabled), Some(false), Some(note))
                        }
                    }
                    // 自建库：本来就没有 addonlist.txt，不算失败
                    Ok(None) => (None, None, None),
                    Err(err) => {
                        let note = format!("addonlist.txt 回读失败：{err}");
                        logs::warn("library", note.clone());
                        (None, Some(false), Some(note))
                    }
                }
            };

        if ctx.is_game() && lock {
            ctx.enabled.lock_addonlist(true)?;
        }

        let push_modes: Vec<(String, usize)> = mode_counts.into_iter().collect();
        let mode_text = if push_modes.is_empty() {
            "—".to_string()
        } else {
            push_modes
                .iter()
                .map(|(m, n)| format!("{m} {n}"))
                .collect::<Vec<_>>()
                .join("、")
        };

        let result = ApplyListResult {
            name: list.name.clone(),
            enabled: outcome.enabled,
            disabled: outcome.disabled,
            missing,
            path: ctx
                .addonlist_path()
                .map(|path| path.to_string_lossy().to_string()),
            locked: settings
                .game_dir
                .as_deref()
                .map(|dir| libraries::game_addonlist_locked(std::path::Path::new(dir)))
                .unwrap_or_else(|| ctx.enabled.addonlist_locked()),
            pushed,
            push_failed,
            reused: reused_names.clone(),
            push_modes: push_modes.clone(),
            push_fallback_count: fallback_total,
            push_fallbacks: fallback_files.clone(),
            push_fallback_reason: if fallback_reasons.is_empty() {
                None
            } else {
                Some(fallback_reasons.join("；"))
            },
            addonlist_entries,
            addonlist_ok,
            addonlist_note,
            addonlist_pruned: pruned,
            sweep,
        };

        emit("done", order.len(), None, bytes_total);
        // 日志多带一句回退原因：弹窗里只留摘要，事后翻日志能知道到底为什么没建成链接
        let fallback_note = match &result.push_fallback_reason {
            Some(reason) => format!(" · 回退 {} 个（{reason}）", result.push_fallback_count),
            None => String::new(),
        };
        logs::cmd(
            "library",
            format!(
                "应用清单《{}》· 启用 {} · 关闭 {} · 缺失 {} · 推送 {}（跳过 {} 个已在 addons·失败 {}·实际方式 {}{fallback_note}）· addonlist {}",
                result.name,
                outcome.enabled,
                outcome.disabled,
                missing,
                pushed,
                skipped,
                push_failed,
                mode_text,
                match addonlist_entries {
                    Some(n) if addonlist_ok == Some(true) => {
                        if pruned > 0 {
                            format!("写入 {n} 条（回读校验通过，清掉 {pruned} 条失效记录）")
                        } else {
                            format!("写入 {n} 条（回读校验通过）")
                        }
                    }
                    Some(n) => format!("只回读到 {n} 条（校验未通过）"),
                    None => "不涉及（自建库）".to_string(),
                }
            ),
        );
        Ok(result)
    })
    .await
    .map_err(|e| AppError::other(format!("应用清单任务异常: {e}")))?
}

/// 把自建库里的 mod 安装到游戏 addons（并启用）。
#[tauri::command]
pub async fn mod_install_to_game(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<libraries::InstallResult> {
    let settings = state.settings()?;

    let installed = tauri::async_runtime::spawn_blocking(move || -> AppResult<libraries::InstallResult> {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        let installed = libraries::install_to_game(&settings, &ctx, &file_name)?;
        // 装完把 addonlist 对齐成「库内已装的那些，按加载顺序」：只 `enable_in_game`
        // 追加一条的话，它会永远钉在文件末尾，和列表里的顺序对不上
        library_toggle::align_addonlist(&settings, &ctx);
        Ok(installed)
    })
    .await
    .map_err(|e| AppError::other(format!("安装任务异常: {e}")))??;

    Ok(installed)
}

/// 设置「安装到游戏」的方式：copy / hardlink / symlink。
#[tauri::command]
pub fn install_mode_set(state: State<'_, AppState>, mode: String) -> AppResult<String> {
    let value = InstallMode::parse(&mode).as_str().to_string();
    state.mutate_settings(|s| s.install_mode = value.clone())?;
    Ok(value)
}

/// 推送前预检：探测当前库到游戏 addons 之间，硬链接/符号链接到底能不能用。
///
/// 前端据此在真正推送前弹确认框（指定方式不可用时推荐复制），而不是等几百个
/// 文件逐个回退完再甩一屏警告。探测不改任何设置，**不建链接也不写文件**：
/// 硬链接只比卷号，软链接只看「开发者模式」这个注册表开关。所以正常情况下是
/// 毫秒级，也不会触发安全软件对「创建链接」的拦截。
///
/// 结果缓存一分钟：同一次运行里连点几次「应用」不必每次重探，也避开杀软在
/// 受保护目录上的一次扫描把一次点击拖成好几秒。
#[tauri::command]
pub async fn install_probe(
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<libraries::InstallProbe> {
    let settings = state.settings()?;
    let key = libraries::probe_key(&settings, library_id.as_deref());
    if let Some(hit) = state.probe_cached(&key) {
        return Ok(hit);
    }
    // 预检是同步的文件系统操作，扔到阻塞线程去：慢的时候也别占着主线程
    let probe = tauri::async_runtime::spawn_blocking(move || {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        Ok::<_, AppError>(libraries::probe_install_modes(&settings, &ctx))
    })
    .await
    .map_err(|e| AppError::other(format!("预检未能完成：{e}")))??;
    state.probe_store(key, probe.clone());
    Ok(probe)
}

/// 前端崩了就把原因落盘。
///
/// 白屏是用户最难描述、我们最难复现的一类故障：窗口一片空白，控制台又拿不到
/// （WebView2 的远程调试端口在这个环境里不开放）。前端在启动兜底里把错误原文
/// 发过来，这里追加到 `%LOCALAPPDATA%\SafeRoom\frontend-error.log`，
/// 事后直接看文件就知道断在哪一步。
///
/// 刻意用「追加」而不是「覆盖」：连着崩几次时，第一次的现场最完整。
#[tauri::command]
pub fn client_error(message: String, detail: Option<String>) -> AppResult<()> {
    let base = std::env::var("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    let dir = base.join("SafeRoom");
    let _ = std::fs::create_dir_all(&dir);

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().to_string())
        .unwrap_or_default();
    let line = format!(
        "[{stamp}] {message}\n{}\n\n",
        detail.unwrap_or_default()
    );

    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("frontend-error.log"))
    {
        let _ = file.write_all(line.as_bytes());
    }
    Ok(())
}

/// 在资源管理器里定位 vpk 文件。
#[tauri::command]
pub fn mod_reveal(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<()> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
    open_in_file_manager(&path)
}

/// 打开当前库目录。
#[tauri::command]
pub fn addons_dir_open(state: State<'_, AppState>, library_id: Option<String>) -> AppResult<()> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    open_in_file_manager(&ctx.mods_dir)
}

/// 打开**游戏自带**的 addons 目录（与「当前库」无关）。
///
/// 设置页「游戏目录」那张卡写的是游戏安装位置，按钮就必须落到
/// `<游戏目录>/left4dead2/addons`。不能复用 `addons_dir_open`：那个按当前库解析，
/// 一切到自建库，点了打开的就是自建库目录，跟卡片上显示的路径对不上。
#[tauri::command]
pub fn game_addons_open(state: State<'_, AppState>) -> AppResult<()> {
    let settings = state.settings()?;
    let game_dir = settings.game_dir.clone().ok_or(AppError::GameDirMissing)?;
    let loc = locator::validate(&game_dir)
        .ok_or_else(|| AppError::InvalidPath("游戏目录已失效，请重新设置".to_string()))?;

    let addons = PathBuf::from(&loc.addons_dir);
    // 没装过 MOD 的游戏可能还没有 addons 目录，先建出来再打开，别让资源管理器报错
    std::fs::create_dir_all(&addons)?;
    open_in_file_manager(&addons)
}

/// 打开任意已存在路径（用于打开配置目录等）。
#[tauri::command]
pub fn path_open(path: String) -> AppResult<()> {
    let p = PathBuf::from(&path);
    if !p.exists() {
        return Err(AppError::InvalidPath(path));
    }
    open_in_file_manager(&p)
}

/// 在资源管理器里**定位**任意路径：文件会被选中。
///
/// 与 `path_open` 的区别是文件不在时不算失败——退回最近一层存在的父目录就好，
/// 返回值说明到底选中了没有（`addonlist.txt` 在自建库 / 没启用过 MOD 时可能还没生成）。
#[tauri::command]
pub fn path_reveal(path: String) -> AppResult<bool> {
    let p = PathBuf::from(&path);
    if p.exists() {
        open_in_file_manager(&p)?;
        return Ok(true);
    }

    let mut dir = p.parent().map(|d| d.to_path_buf());
    while let Some(d) = dir {
        if d.is_dir() {
            open_in_file_manager(&d)?;
            return Ok(false);
        }
        dir = d.parent().map(|x| x.to_path_buf());
    }
    Err(AppError::InvalidPath(path))
}

/// 文件体积上限：喷漆图片再大也就几十 MB，挡住误拖视频/压缩包把内存吃爆
const READ_FILE_MAX: u64 = 256 * 1024 * 1024;

/// 把本地文件的原始字节读回来（喷漆页把图片从资源管理器拖进来时用）。
///
/// 为什么要有这条命令：WebView2 里打开了窗口级拖放（`dragDropEnabled: true`），
/// 页面的 HTML5 `drop` 拿不到东西，只有 Tauri 那边给得到磁盘路径；而喷漆的
/// 解码/抽帧全在前端（canvas + ImageDecoder），需要的是字节而不是路径。
///
/// 返回 `ipc::Response` 而不是 `Vec<u8>`：后者会被序列化成 JSON 数字数组，
/// 一张 20 MB 的 GIF 会膨胀成几百 MB 文本，IPC 直接卡死。
#[tauri::command]
pub fn read_file_bytes(path: String) -> AppResult<tauri::ipc::Response> {
    let p = PathBuf::from(&path);
    let meta = std::fs::metadata(&p).map_err(AppError::Io)?;
    if !meta.is_file() {
        return Err(AppError::InvalidPath(path));
    }
    if meta.len() > READ_FILE_MAX {
        return Err(AppError::other(format!(
            "文件超过 {} MB，不能读进内存",
            READ_FILE_MAX / 1024 / 1024
        )));
    }
    Ok(tauri::ipc::Response::new(std::fs::read(&p)?))
}

/* ---------------- 配置备份包：导出 / 导入 ---------------- */

/// 配置目录里可导出的那几份文件（含大小与是否存在）。
#[tauri::command]
pub fn config_bundle_list(app: AppHandle) -> AppResult<Vec<crate::config_bundle::BundleFile>> {
    Ok(crate::config_bundle::list(&crate::portable::config_dir(&app)))
}

/// 把选中的几份文件打成 zip 写到 `dest`。
#[tauri::command]
pub fn config_bundle_export(
    app: AppHandle,
    items: Vec<String>,
    dest: String,
) -> AppResult<crate::config_bundle::ExportReport> {
    crate::config_bundle::export(
        &crate::portable::config_dir(&app),
        &items,
        Path::new(&dest),
    )
}

/// 看一眼 zip 里有什么（导入前先把可选项列给用户）。
#[tauri::command]
pub fn config_bundle_inspect(path: String) -> AppResult<crate::config_bundle::InspectReport> {
    crate::config_bundle::inspect(Path::new(&path))
}

/// 从 zip 还原选中的几份文件，旧文件先备份成 `.bak`。
#[tauri::command]
pub fn config_bundle_import(
    app: AppHandle,
    path: String,
    items: Vec<String>,
) -> AppResult<crate::config_bundle::ImportReport> {
    let report = crate::config_bundle::import(
        &crate::portable::config_dir(&app),
        Path::new(&path),
        &items,
    )?;
    // 收藏是启动时读进内存的（OnceLock），文件被覆盖后必须重读一遍，
    // 否则收藏页和列表里的星标还是导入前那份。settings 由前端另外调 settings_reload。
    if report.restored.iter().any(|name| name == "favorites.json") {
        crate::favorites::reload();
    }
    Ok(report)
}

/// 重读磁盘上的 settings.json（导入备份之后调，省得让人重启）。
#[tauri::command]
pub fn settings_reload(state: State<'_, AppState>) -> AppResult<Settings> {
    state.reload_settings()
}

/* ---------------- 工坊图片：大小探测 / 保存到本地 ---------------- */

/// 只放行 Steam 图床：URL 来自工坊数据，别让这两个命令变成通用下载器。
fn check_image_url(url: &str) -> AppResult<String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return Err(AppError::InvalidPath("只支持 https 图片链接".to_string()));
    }
    let host = trimmed
        .splitn(2, "://")
        .nth(1)
        .unwrap_or_default()
        .split('/')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    const ALLOW: &[&str] = &[
        "steamusercontent.com",
        "steamstatic.com",
        "akamaihd.net",
        "steampowered.com",
    ];
    let ok = ALLOW
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")));
    if !ok {
        return Err(AppError::InvalidPath(format!("不是 Steam 图床的地址：{host}")));
    }
    Ok(trimmed.to_string())
}

/// 文件名里去掉路径分隔符与 Windows 不允许的字符，兜底 `.jpg`。
fn safe_image_name(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .take(80)
        .collect();
    let name = cleaned.trim().trim_matches('.').trim();
    let name = if name.is_empty() { fallback } else { name };
    let lower = name.to_ascii_lowercase();
    if [".jpg", ".jpeg", ".png", ".webp", ".gif"]
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        name.to_string()
    } else {
        format!("{name}.jpg")
    }
}

/// 图片的字节数（`Content-Length`）。拿不到就返回 `None`，界面不显示大小即可。
#[tauri::command]
pub async fn image_meta(state: State<'_, AppState>, url: String) -> AppResult<Option<u64>> {
    let url = check_image_url(&url)?;
    // 图片也吃「设置 → 网络代理」里的代理，跟工坊接口一个策略
    let proxy = state.settings().ok().and_then(|s| s.proxy_url());
    tauri::async_runtime::spawn_blocking(move || -> AppResult<Option<u64>> {
        let agent = workshop::http_agent(proxy.as_deref())?;
        // HEAD 被图床拒掉不算错误：这只是个「顺手显示大小」的附加信息
        let resp = match agent.head(&url).call() {
            Ok(resp) => {
                // HEAD 没有响应体，只记一次请求
                crate::netstat::count(crate::netstat::NetKind::Image);
                resp
            }
            Err(err) => {
                logs::net("image", format!("HEAD 拿不到大小 · {err}"));
                return Ok(None);
            }
        };
        Ok(crate::netstat::header_str(&resp, "Content-Length")
            .and_then(|v| v.trim().parse::<u64>().ok()))
    })
    .await
    .map_err(|e| AppError::other(format!("探测任务异常: {e}")))?
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedImage {
    pub path: String,
    pub bytes: u64,
}

/// 把看中的截图另存到本地（走跟 Steam 接口同一套代理）。
///
/// 顺序是「先下载再弹另存为」：下载失败时不该让用户白选一遍目录。
/// 用户取消对话框返回 `Ok(None)`，前端据此不弹提示。
#[tauri::command]
pub async fn image_save(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    name: String,
) -> AppResult<Option<SavedImage>> {
    let url = check_image_url(&url)?;
    let file_name = safe_image_name(&name, "saferoom-image");
    let proxy = state.settings().ok().and_then(|s| s.proxy_url());
    tauri::async_runtime::spawn_blocking(move || -> AppResult<Option<SavedImage>> {
        use tauri_plugin_dialog::DialogExt;

        let agent = workshop::http_agent(proxy.as_deref())?;
        let resp = agent
            .get(&url)
            .call()
            .map_err(|e| AppError::other(format!("下载图片失败：{e}")))?;
        // 图片不可能上百 MB，给个上限免得被异常响应写爆内存
        let bytes = crate::netstat::read_bytes(resp, crate::netstat::NetKind::Image, 64 * 1024 * 1024)?;
        if bytes.is_empty() {
            return Err(AppError::other("下载到的图片是空的"));
        }

        let picked = app
            .dialog()
            .file()
            .set_file_name(&file_name)
            .blocking_save_file();
        let Some(picked) = picked else {
            logs::info("image", "保存图片：用户取消");
            return Ok(None);
        };
        let path = picked
            .into_path()
            .map_err(|e| AppError::other(format!("这个保存位置不可用：{e}")))?;
        std::fs::write(&path, &bytes)?;
        let bytes_len = bytes.len() as u64;
        logs::info(
            "image",
            format!("图片已保存 · {} · {bytes_len} 字节", path.display()),
        );
        Ok(Some(SavedImage {
            path: path.display().to_string(),
            bytes: bytes_len,
        }))
    })
    .await
    .map_err(|e| AppError::other(format!("保存任务异常: {e}")))?
}

/// 简介里的图片可能有外链（imgur / 各种图床），WebView 直连常被墙。
/// 这里用后端把图抓回来，转成 `data:` URL 交给前端显示——走的是同一套代理策略。
///
/// 只放行公网 http(s)：简介是别人写的，别让它顺手去摸内网地址。
fn check_public_http(url: &str) -> AppResult<String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(AppError::InvalidPath("只支持 http/https 图片链接".to_string()));
    }
    let host = trimmed
        .splitn(2, "://")
        .nth(1)
        .unwrap_or_default()
        .split('/')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let blocked = host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host.starts_with("169.254.")
        || host == "[::1]"
        || (host.starts_with("172.") && {
            let second: u8 = host
                .split('.')
                .nth(1)
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            (16..=31).contains(&second)
        });
    if blocked {
        return Err(AppError::InvalidPath(format!("不抓内网地址：{host}")));
    }
    Ok(trimmed.to_string())
}

/// 把外链图片抓回来（`data:` URL）。简介里的图床直连常失败，落到这里兜底。
#[tauri::command]
pub async fn image_fetch(state: State<'_, AppState>, url: String) -> AppResult<String> {
    let url = check_public_http(&url)?;
    // 简介里的图（imgur 之类）同样走「设置 → 网络代理」那份代理
    let proxy = state.settings().ok().and_then(|s| s.proxy_url());
    tauri::async_runtime::spawn_blocking(move || -> AppResult<String> {
        use base64::Engine;

        let agent = workshop::http_agent(proxy.as_deref())?;
        let resp = agent
            .get(&url)
            .call()
            .map_err(|e| AppError::other(format!("取图失败：{e}")))?;
        let mime = crate::netstat::header_str(&resp, "Content-Type")
            .filter(|v| v.starts_with("image/"))
            .unwrap_or("image/jpeg")
            .to_string();
        // 简介里的配图一般几百 KB，给 8 MB 上限足够，也防着被超大响应拖死
        let bytes = crate::netstat::read_bytes(resp, crate::netstat::NetKind::Image, 8 * 1024 * 1024)?;
        if bytes.is_empty() {
            return Err(AppError::other("取回来的图片是空的"));
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(format!("data:{mime};base64,{b64}"))
    })
    .await
    .map_err(|e| AppError::other(format!("取图任务异常: {e}")))?
}

/// 用系统默认程序打开一个 URL / 文件 / 文件夹（Windows 走 `ShellExecuteW`）。
///
/// **不要改回 `cmd /C start`**：cmd 会在 `&` `|` `^` 处拆分命令。链接来自工坊作者写的
/// 简介（`<a href>` 是别人写的），路径来自用户自己的目录名（`A & B` 完全合法），
/// 两者都能让「打开一个东西」变成「顺带执行一段命令」。
/// `ShellExecuteW` 收的是完整字符串，不经过任何命令行解析。
#[cfg(windows)]
fn shell_open(target: &str) -> AppResult<()> {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    // 带控制字符的字符串转 HSTRING 会截断，先挡掉
    if target.chars().any(|c| c.is_control()) {
        return Err(AppError::InvalidPath(target.to_string()));
    }
    let verb = HSTRING::from("open");
    let file = HSTRING::from(target);
    // 返回值 > 32 才算成功（沿用 Win16 时代的老约定）
    let code = unsafe { ShellExecuteW(None, &verb, &file, None, None, SW_SHOWNORMAL) };
    let raw = code.0 as isize;
    if raw <= 32 {
        return Err(AppError::other(format!(
            "系统没能打开「{target}」（错误码 {raw}）"
        )));
    }
    Ok(())
}

/// 用系统默认浏览器打开链接（工坊页面等）。只允许 http/https。
#[tauri::command]
pub fn url_open(url: String) -> AppResult<()> {
    let target = url.trim();
    if !target.starts_with("https://") && !target.starts_with("http://") {
        return Err(AppError::InvalidPath(url));
    }

    #[cfg(windows)]
    {
        shell_open(target)
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(target).spawn()?;
        Ok(())
    }

    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(target).spawn()?;
        Ok(())
    }
}

/// 打开 Windows「设置 → 系统 → 开发者选项」页。
///
/// 不复用 `url_open`：那条只放行 http/https，而 `ms-settings:` 是 Windows 自己的
/// 设置协议。这里把目标写死成一个页面、不收任何参数，前端也就没有「让它开任意
/// 协议」的能力（走 `shell_open`，同样不经过命令行解析）。
///
/// 开发者模式值得单独开个口子：开了之后普通账号（非管理员）也能建符号链接，
/// 推送时不再一次次弹「用户账户控制」。这是我们最推荐用户打开的那个开关。
#[tauri::command]
pub fn dev_mode_open() -> AppResult<()> {
    #[cfg(windows)]
    {
        shell_open("ms-settings:developers")
    }
    #[cfg(not(windows))]
    {
        Err(AppError::Other(
            "只有 Windows 需要「开发者模式」".to_string(),
        ))
    }
}

/// 在 Steam 客户端里打开工坊页面。
///
/// 走 `steam://url/CommunityFilePage/<id>`：参数是 Steam 自己的社区路径，域名由客户端补，
/// 打开的是客户端里的工坊物品页，订阅按钮、评论区都在。
///
/// 不用 `steam://openurl/https://...`：那条要拼完整 URL（`&` `#` 进了 `cmd /C start`
/// 会被当成命令分隔符，必须一路转义），而且外面调它打开站外页面会被 Steam 直接忽略。
///
/// id 只收数字 —— 这条命令最后是一次 shell 调用，别的字符一个都不放进来。
/// 拼 Steam 工坊深链：`steam://url/CommunityFilePage/<id>`。
///
/// 单独拆出来是为了能测：这条最后要交给系统去拉起 Steam，测试里不能真去开窗口。
fn workshop_steam_url(raw: &str) -> AppResult<String> {
    let id = raw.trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::InvalidPath(raw.to_string()));
    }
    Ok(format!("steam://url/CommunityFilePage/{id}"))
}

#[tauri::command]
pub fn workshop_open_in_steam(id: String) -> AppResult<()> {
    let url = workshop_steam_url(&id)?;
    open_external(&url)?;
    logs::info("workshop", format!("在 Steam 中打开 {url}"));
    Ok(())
}

/* ---------------- 作者缓存 ---------------- */

/// 缓存里的全部作者（调试窗口的「作者缓存」面板直接铺这个）。
#[tauri::command]
pub fn authors_list() -> Vec<crate::authors::AuthorEntry> {
    crate::authors::all()
}

/// 清空作者缓存，返回清掉的条数。
#[tauri::command]
pub fn authors_clear() -> usize {
    crate::authors::clear()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorFilled {
    /// 这次补的是哪个**工坊物品**（前端按它更新列表里那一条）
    pub workshop_id: String,
    /// 作者 SteamID64（缓存里的键，同一个作者的多个 MOD 共用一条）
    pub author_id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorFillResult {
    /// 这次真正要去抓的条数（已经缓存过的不算）
    pub requested: usize,
    pub filled: Vec<AuthorFilled>,
    /// 抓失败的条数：网络不通、物品已下架都算，**不进缓存**，下次还能再试
    pub failed: usize,
}

/// 补一批没有昵称的工坊物品。
///
/// 前端在扫描后挑出「是工坊来源、但 author 为空」的 id 传进来。逐个抓网页有成本，
/// 所以一次最多 `limit` 个（默认 12）——抓太多不但慢，还容易被 steamcommunity 429。
#[tauri::command]
pub async fn authors_fill(
    state: State<'_, AppState>,
    ids: Vec<String>,
    limit: Option<usize>,
) -> AppResult<AuthorFillResult> {
    let settings = state.settings()?;
    let limit = limit.unwrap_or(12).clamp(1, 64);
    // 每个作者都要抓一次网页、中间还 sleep 250 ms，64 个能跑好几分钟。
    // 同步命令跑在主线程上，这段时间窗口会一直假死，必须挪到阻塞线程池。
    tauri::async_runtime::spawn_blocking(move || fill_authors(settings, ids, limit))
        .await
        .map_err(|e| AppError::other(format!("补作者任务异常: {e}")))?
}

fn fill_authors(settings: Settings, ids: Vec<String>, limit: usize) -> AppResult<AuthorFillResult> {
    let mut queue: Vec<String> = Vec::new();
    for raw in ids {
        let id = raw.trim().to_string();
        // 只认纯数字：它会被拼进 URL，别让奇怪的东西漏进去
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if queue.contains(&id) {
            continue;
        }
        queue.push(id);
        if queue.len() >= limit {
            break;
        }
    }

    let requested = queue.len();
    let mut filled = Vec::new();
    let mut failed = 0usize;
    for (index, id) in queue.iter().enumerate() {
        // 连着抓会被限流，间隔一下；第一个不用等
        if index > 0 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        // 昵称和作者 id 都在同一页上：id 来自「创建者」区块里那个 profiles 链接，
        // 缓存按它建键（同一个作者的其他 MOD 立刻跟着有名字）
        let got = workshop::page_desc(id, &settings).and_then(|page| {
            let name = page.author_name?.trim().to_string();
            let author_id = page.author_id?;
            (!name.is_empty()).then_some((author_id, name))
        });
        match got {
            Some((author_id, name)) => {
                crate::authors::remember(&author_id, &name);
                filled.push(AuthorFilled {
                    workshop_id: id.clone(),
                    author_id,
                    name,
                });
            }
            None => {
                failed += 1;
                crate::logs::warn(
                    "authors",
                    format!("补作者失败：{id}（网页没抓到昵称或作者 id）"),
                );
            }
        }
    }
    if requested > 0 {
        crate::logs::info(
            "authors",
            format!("补作者：{requested} 个待补，成功 {} 个，失败 {failed} 个", filled.len()),
        );
    }
    Ok(AuthorFillResult {
        requested,
        filled,
        failed,
    })
}

/* ---------------- 创意工坊收藏 ---------------- */

/// 全部收藏，最近收的在前。
#[tauri::command]
pub fn favorites_list() -> Vec<crate::favorites::FavoriteItem> {
    crate::favorites::list()
}

/// 收藏一条（带上当时的标题 / 封面 / 订阅数快照）。
///
/// 返回整份列表：前端拿到就整体替换，不用自己 splice，「同一条点两次」也不会出现两行。
#[tauri::command]
pub fn favorites_add(item: crate::favorites::FavoriteItem) -> Vec<crate::favorites::FavoriteItem> {
    crate::favorites::add(item)
}

/// 取消收藏（本来就没有也算成功），返回整份列表。
#[tauri::command]
pub fn favorites_remove(id: String) -> Vec<crate::favorites::FavoriteItem> {
    crate::favorites::remove(&id)
}

/* ---------------- 创意工坊 ---------------- */

/// 解析工坊链接并拉取详情。合集返回子项清单，普通物品返回物品本身。
///
/// `library_id` 是界面上「下载到」选的那本库，只用来判断「这份文件在不在目标库里」。
/// 不传就退回当前库——这个判断决定列表里标不标「已在库中」，认错库会让人以为
/// 已经下好了（或者以为白下了）。
#[tauri::command]
pub async fn workshop_resolve(
    state: State<'_, AppState>,
    input: String,
    library_id: Option<String>,
) -> AppResult<WorkshopLookup> {
    let id = workshop::parse_id(&input).ok_or_else(|| {
        AppError::InvalidPath(
            "看起来不是一个工坊链接。可以粘贴 https://steamcommunity.com/sharedfiles/filedetails/?id=xxx 或直接输入物品 id"
                .to_string(),
        )
    })?;
    let settings = state.settings()?;
    // `workshop/` 是合集页、`sharedfiles/` 是单个物品页，先按网址给个提示，接口返回再校正
    let hint = workshop::link_kind(&input);
    let target = library_id;

    tauri::async_runtime::spawn_blocking(move || {
        workshop::lookup(&id, hint, &settings, target.as_deref())
    })
    .await
    .map_err(|e| AppError::other(format!("请求任务异常: {e}")))?
}

/// 浏览工坊列表（排序 / 搜索 / 标签 / 分页），配了中转地址走 Worker，否则直连 Steam。
///
/// 每页固定 100 条，前端不传条数：条数是客户端与 `server-api/worker-query.js` 之间的
/// 硬约定，放开只会让边缘缓存分成好几份、命中率下降。
#[tauri::command]
pub async fn workshop_browse(
    state: State<'_, AppState>,
    page: Option<u32>,
    sort: Option<String>,
    search: Option<String>,
    tags: Option<Vec<String>>,
    match_all: Option<bool>,
    excluded_tags: Option<Vec<String>>,
    recent_votes: Option<bool>,
    cursor: Option<String>,
    filetype: Option<u8>,
) -> AppResult<workshop::BrowsePage> {
    let query = workshop::BrowseQuery {
        page: page.unwrap_or(1),
        sort: sort.unwrap_or_default(),
        search: search.unwrap_or_default(),
        tags: tags.unwrap_or_default(),
        match_all: match_all.unwrap_or(false),
        excluded_tags: excluded_tags.unwrap_or_default(),
        recent_votes: recent_votes.unwrap_or(false),
        cursor,
        filetype: filetype.unwrap_or(0),
    };
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || workshop::browse(&query, &settings))
        .await
        .map_err(|e| AppError::other(format!("请求任务异常: {e}")))?
}

/// 取工坊网页（简体中文）上的标题与简介。
///
/// MOD 详情面板在「拆包分析」上方显示的就是这一份：本地 addoninfo 里的简介
/// 多半是英文甚至没有，作者真正在维护的是工坊页面上那段中文。
#[tauri::command]
pub async fn workshop_page_desc(
    state: State<'_, AppState>,
    id: String,
) -> AppResult<Option<workshop::PageDesc>> {
    let id = workshop::parse_id(&id)
        .ok_or_else(|| AppError::InvalidPath(format!("不是有效的工坊 id：{id}")))?;
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || workshop::page_desc(&id, &settings))
        .await
        .map_err(|e| AppError::other(format!("抓取简介异常: {e}")))
}

/// 下载工坊物品到指定库。
///
/// 现在走「下载队列」：这里只负责入队，进度由 `downloads://update` 推给前端。
#[tauri::command]
pub async fn download_add(
    app: AppHandle,
    workshop_id: String,
    library_id: Option<String>,
    title: Option<String>,
    thumb: Option<String>,
    direct_url: Option<String>,
) -> AppResult<downloads::EnqueueResult> {
    // 清单的「校验并下载」只有 id + 标题（清单条目本来就不存封面），deeplink 更是
    // 连标题都没有。入队前用**只打接口**的 item_api 补一次预览图地址：
    // 封面要在下载收尾时落进 MOD 目录，任务自己没带 thumb 就只能显示占位块。
    // 这一步是网络 IO，别堵在命令线程上；失败不拦入队，下载照常跑。
    tauri::async_runtime::spawn_blocking(move || {
        let mut title = title.filter(|t| !t.trim().is_empty());
        let mut thumb = thumb.filter(|t| !t.trim().is_empty());
        if thumb.is_none() {
            let state = app.state::<AppState>();
            if let Ok(settings) = state.settings() {
                match workshop::item_api(&workshop_id, &settings) {
                    Ok(item) => {
                        if title.is_none() {
                            let name = item.title.trim();
                            if !name.is_empty() {
                                title = Some(name.to_string());
                            }
                        }
                        thumb = item.preview_url.filter(|u| !u.trim().is_empty());
                    }
                    Err(err) => logs::warn(
                        "download",
                        format!("入队时补封面失败（#{workshop_id}）：{err}"),
                    ),
                }
            }
        }
        downloads::quick_add(
            &app,
            &workshop_id,
            library_id.as_deref(),
            title,
            thumb,
            direct_url,
        )
    })
    .await
    .map_err(|e| AppError::other(format!("下载入队异常: {e}")))?
}

/// 把一个工坊合集当作「合集」整体下载。
///
/// 队列里只多一条合集任务（显示文件数、总大小），实际下载由它拆出的子任务完成——
/// 分包地图必须整个合集一起用，拆开单独下等于缺关卡。
#[tauri::command]
pub fn download_group_add(
    app: AppHandle,
    library_id: Option<String>,
    name: String,
    collection_id: Option<String>,
    cover: Option<String>,
    items: Vec<downloads::GroupItem>,
) -> AppResult<downloads::EnqueueResult> {
    downloads::enqueue_group(
        &app,
        &name,
        collection_id.as_deref(),
        library_id.as_deref(),
        cover.as_deref(),
        items,
    )
}

#[tauri::command]
pub fn download_list(state: State<'_, AppState>) -> AppResult<Vec<downloads::DownloadTask>> {
    let settings = state.settings()?;
    let mut list = state.downloads.list();
    // 历史记录里的「已完成」要按当前磁盘再核一遍：MOD 库里删掉文件之后
    // 工坊页不该继续显示「已下载 · 已写入」
    downloads::mark_presence(&settings, &mut list);
    // 老记录的节点归属地补一下（字段是后加的）：只查本地测速缓存，不发请求，
    // 缓存里没有就维持 None，界面照旧只显示 IP
    for task in list.iter_mut() {
        if task.cdn_geo.is_none() {
            let geo = task.cdn_ip.as_deref().and_then(crate::cdn_ip::geo_of);
            task.cdn_geo = geo;
        }
    }
    Ok(list)
}

#[tauri::command]
pub fn download_cancel(app: AppHandle, state: State<'_, AppState>, key: String) -> AppResult<bool> {
    let ok = state.downloads.cancel(&key);
    if ok {
        if let Some(task) = state.downloads.list().into_iter().find(|t| t.key == key) {
            let _ = app.emit(downloads::EVENT, &task);
        }
    }
    Ok(ok)
}

#[tauri::command]
pub fn download_retry(app: AppHandle, state: State<'_, AppState>, key: String) -> AppResult<bool> {
    let ok = state.downloads.retry(&key);
    if ok {
        // 重试清掉了上一轮的出口标记，这里立刻按当前设置补回去：卡片不用等到
        // worker 取到它才从「直连」跳成「代理」
        if let Ok(settings) = state.settings() {
            let egress = crate::egress::of(&settings);
            state
                .downloads
                .mark_egress(&key, egress.proxy.as_deref(), egress.cdn);
        }
        // 重试的若是合集内子项，父合集任务此刻刚被拉回 grouping —— 一起广播，
        // 否则界面要等这个子任务第一次进度回调才会把它从「已完成」挪回「进行中」
        let all = state.downloads.list();
        let parent = all.iter().find(|t| t.key == key).and_then(|t| t.parent.clone());
        for task in all.iter().filter(|t| {
            t.key == key || Some(t.key.as_str()) == parent.as_deref()
        }) {
            let _ = app.emit(downloads::EVENT, task);
        }
        downloads::ensure_worker(&app);
    }
    Ok(ok)
}

/// 暂停一条任务：正在跑的文件保留（半成品），下次「开始」从断点续传。
#[tauri::command]
pub fn download_pause(app: AppHandle, state: State<'_, AppState>, key: String) -> AppResult<bool> {
    let ok = state.downloads.pause(&key);
    if ok {
        // 合集任务是级联暂停的：子任务的状态、以及父任务汇总的 items 都变了，
        // 只推父任务那一条的话，展开列表里还挂着「排队」。
        emit_all_tasks(&app, &state);
    }
    Ok(ok)
}

/// 开始一条被暂停的任务（回到队列，worker 按断点接着下）。
#[tauri::command]
pub fn download_resume(app: AppHandle, state: State<'_, AppState>, key: String) -> AppResult<bool> {
    let ok = state.downloads.resume(&key);
    if ok {
        // 同 pause：合集是级联恢复的，子任务也刚从 paused 回到 queued
        emit_all_tasks(&app, &state);
        downloads::ensure_worker(&app);
    }
    Ok(ok)
}

/// 全部暂停：连队列一起停，不再自动开始下一个。
#[tauri::command]
pub fn download_pause_all(app: AppHandle, state: State<'_, AppState>) -> AppResult<usize> {
    let n = state.downloads.pause_all();
    emit_all_tasks(&app, &state);
    Ok(n)
}

#[tauri::command]
pub fn download_resume_all(app: AppHandle, state: State<'_, AppState>) -> AppResult<usize> {
    let n = state.downloads.resume_all();
    emit_all_tasks(&app, &state);
    downloads::ensure_worker(&app);
    Ok(n)
}

/// 全部取消：排队/暂停的直接取消，跑着的通知线程收尾（半成品会删掉）。
/// 前端要在这里做二次确认，误点会把整队任务清掉。
#[tauri::command]
pub fn download_cancel_all(app: AppHandle, state: State<'_, AppState>) -> AppResult<usize> {
    let n = state.downloads.cancel_all();
    emit_all_tasks(&app, &state);
    Ok(n)
}

/// 批量操作后把整张队列推一遍，前端不用猜哪几条变了。
fn emit_all_tasks(app: &AppHandle, state: &State<'_, AppState>) {
    for task in state.downloads.list() {
        let _ = app.emit(downloads::EVENT, &task);
    }
}

#[tauri::command]
pub fn download_remove(state: State<'_, AppState>, key: String) -> AppResult<bool> {
    Ok(state.downloads.remove(&key))
}

#[tauri::command]
pub fn download_clear(state: State<'_, AppState>) -> AppResult<usize> {
    Ok(state.downloads.clear_finished())
}

/// 设置工坊下载的并发连接数（1 = 单线程）。
#[tauri::command]
pub fn download_threads_set(state: State<'_, AppState>, threads: u32) -> AppResult<u32> {
    let value = threads.clamp(1, crate::settings::MAX_DOWNLOAD_THREADS);
    state.mutate_settings(|s| s.download_threads = value)?;
    Ok(value)
}

/// 设置分片策略：`queue`（小块队列，默认）或 `segmented`（按线程均分区间）。
#[tauri::command]
pub fn download_strategy_set(state: State<'_, AppState>, strategy: String) -> AppResult<String> {
    let raw = strategy.trim().to_ascii_lowercase();
    let value = if crate::settings::DOWNLOAD_STRATEGIES.contains(&raw.as_str()) {
        raw
    } else {
        crate::settings::DEFAULT_DOWNLOAD_STRATEGY.to_string()
    };
    state.mutate_settings(|s| s.download_strategy = value.clone())?;
    Ok(value)
}

/// 设置小块队列的块大小（MB）。只认 1/2/4/8/16，其它值回到默认 8。
#[tauri::command]
pub fn download_block_set(state: State<'_, AppState>, mb: u64) -> AppResult<u64> {
    let value = if crate::settings::DOWNLOAD_BLOCK_CHOICES.contains(&mb) {
        mb
    } else {
        crate::settings::DEFAULT_DOWNLOAD_BLOCK_MB
    };
    state.mutate_settings(|s| s.download_block_mb = value)?;
    Ok(value)
}

/// 设置同时下载的任务数（1~5）。改完立刻生效，正在跑的任务不打断。
#[tauri::command]
pub fn download_concurrency_set(
    app: AppHandle,
    state: State<'_, AppState>,
    count: u32,
) -> AppResult<u32> {
    let value = count.clamp(1, crate::settings::MAX_CONCURRENT_DOWNLOADS);
    state.mutate_settings(|s| s.max_concurrent_downloads = value)?;
    state.downloads.set_limit(value as usize);
    // 槽位变多了，可能还有排队任务没被派出去
    downloads::ensure_worker(&app);
    Ok(value)
}

/// 下载完成后是否做 VPK 内容校验（逐文件 CRC32）。
#[tauri::command]
pub fn download_verify_set(state: State<'_, AppState>, enabled: bool) -> AppResult<bool> {
    state.mutate_settings(|s| s.verify_downloads = enabled)?;
    Ok(enabled)
}

/// 下载 MOD 本身是否走代理（关掉 = CDN 直连，也不再跟随系统代理）。
///
/// 只影响拉文件那一段：解析直链、读物品信息仍然按「网络代理」里那份配置走。
///
/// 排队中 / 已暂停的任务还没连网，顺手把卡片上的出口标记改成新值——用户在这一页
/// 拨开关，看到的就是「接下来会怎么走」；真正发请求仍然等轮到它们时再读一次设置。
#[tauri::command]
pub fn download_proxy_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<bool> {
    let settings = state.mutate_settings(|s| s.download_via_proxy = enabled)?;
    logs::cmd(
        "settings",
        if enabled {
            "下载将使用代理"
        } else {
            "下载改为直连（不走代理）"
        },
    );
    let egress = crate::egress::of(&settings);
    for task in state
        .downloads
        .refresh_pending_egress(egress.proxy.as_deref(), egress.cdn)
    {
        downloads::emit_task(&app, &task);
    }
    Ok(enabled)
}

/// 下载出口三选一：直连 / 代理 / IP 优选。
///
/// 以前是两个独立开关（「下载时使用代理」+「CDN 节点优选」），互斥关系只写在说明
/// 文字里，界面上能同时打开——于是「我明明开了优选」和「怎么还在走代理」轮流出现。
/// 三档一次只有一个成立：这里一次写两个字段，不会停在中间态。
///
/// 正在下载的任务也会换：下载线程每取一块前看一眼全局出口（见 `egress` 模块），
/// 变了就重建连接，不用整轮重来，也不用用户手动暂停再开始。
#[tauri::command]
pub fn download_egress_set(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: String,
) -> AppResult<String> {
    let (via_proxy, optimize) = match mode.as_str() {
        "direct" => (false, false),
        "proxy" => (true, false),
        "cdn" => (false, true),
        other => {
            return Err(AppError::other(format!("未知的下载出口：{other}")));
        }
    };
    let settings = state.mutate_settings(|s| {
        s.download_via_proxy = via_proxy;
        s.download_cdn_optimize = optimize;
    })?;
    logs::cmd(
        "settings",
        match mode.as_str() {
            "proxy" => "下载出口：代理",
            "cdn" => "下载出口：IP 优选",
            _ => "下载出口：直连",
        },
    );
    // 优选要先把池子建起来（缓存为空就顺手测一轮），否则线程切过去也没有节点可用；
    // 离开优选就把池清掉，免得还拿着旧节点
    if optimize {
        crate::cdn_ip::pool(&settings);
        crate::cdn_ip::start_if_stale(&app);
    } else {
        crate::cdn_ip::drop_pool();
    }
    // 排队 / 暂停的任务还没连网：先把卡片上的徽标改成新出口
    let egress = crate::egress::of(&settings);
    for task in state
        .downloads
        .refresh_pending_egress(egress.proxy.as_deref(), egress.cdn)
    {
        downloads::emit_task(&app, &task);
    }
    Ok(mode)
}

// ---------------------------------------------------------------------------
// CDN 节点优选
// ---------------------------------------------------------------------------

/// 打开 / 关闭 CDN 节点优选。
///
/// 打开时缓存为空或过期就顺手发起一轮测速；关掉只清池，缓存文件留着，
/// 下次打开不用重新测。真正生效还要求下载不走代理——代理模式下 resolver
/// 看到的是代理主机，钉 CDN 的 IP 没有意义。
#[tauri::command]
pub fn cdn_optimize_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<bool> {
    state.mutate_settings(|s| s.download_cdn_optimize = enabled)?;
    logs::cmd(
        "settings",
        if enabled {
            "已开启 CDN 节点优选"
        } else {
            "已关闭 CDN 节点优选，下载按系统 DNS"
        },
    );
    if enabled {
        crate::cdn_ip::start_if_stale(&app);
    } else {
        crate::cdn_ip::drop_pool();
    }
    // 关掉优选后排队任务的「节点」徽标已经不作数了：清掉，让卡片落回直连 / 代理
    let settings = state.settings()?;
    let egress = crate::egress::of(&settings);
    for task in state
        .downloads
        .refresh_pending_egress(egress.proxy.as_deref(), egress.cdn)
    {
        downloads::emit_task(&app, &task);
    }
    Ok(enabled)
}

/// 设置页首屏状态：开关、当前最快节点、节点列表、缓存是否过期。
#[tauri::command]
pub fn cdn_status(state: State<'_, AppState>) -> AppResult<crate::cdn_ip::CdnStatus> {
    let settings = state.settings()?;
    Ok(crate::cdn_ip::status(&settings))
}

/// 手动发起一轮测速（「重新测速」按钮）。
#[tauri::command]
pub fn cdn_measure_start(app: AppHandle) -> AppResult<crate::cdn_ip::CdnJobState> {
    crate::cdn_ip::start(&app)
}

/// 拉一次当前测速进度：订阅事件晚了两帧时，界面靠它兜底。
#[tauri::command]
pub fn cdn_measure_state(state: State<'_, AppState>) -> Option<crate::cdn_ip::CdnJobState> {
    state.cdn.snapshot()
}

#[tauri::command]
pub fn cdn_measure_cancel(state: State<'_, AppState>) -> bool {
    state.cdn.cancel()
}

/// 手动指定节点。空串 / 非法值 = 清除（回到自动选优）。
#[tauri::command]
pub fn cdn_custom_ip_set(
    state: State<'_, AppState>,
    ip: Option<String>,
) -> AppResult<Option<String>> {
    let value = ip.as_deref().and_then(crate::cdn_ip::normalize_ip);
    let saved = value.clone();
    state.mutate_settings(move |s| s.download_cdn_ip = saved)?;
    // 换节点就得重建池：旧池还钉在原来的 IP 上
    crate::cdn_ip::drop_pool();
    logs::cmd(
        "settings",
        match &value {
            Some(ip) => format!("CDN 节点改为手动指定 {ip}"),
            None => "CDN 节点回到自动选优".to_string(),
        },
    );
    Ok(value)
}

// ---------------------------------------------------------------------------
// 网络统计 / 节流模式
// ---------------------------------------------------------------------------

/// 三份流量账：本次运行 / 今天 / 累计。
///
/// 前端在设置页可见时轮询它，所以这里不做事件推送——一份几十字节的快照，
/// 两秒拉一次比维持一条事件通道省事。
#[tauri::command]
pub fn net_stats() -> crate::netstat::Snapshot {
    crate::netstat::snapshot()
}

/// 清零流量账（会话 + 今日 + 累计）。
#[tauri::command]
pub fn net_stats_reset() -> bool {
    crate::netstat::reset();
    logs::cmd("settings", "网络流量统计已清零");
    true
}

/// 查当前网络是不是计费网络。设置页显示状态、下载前拦截都用它。
#[tauri::command]
pub fn net_cost() -> crate::net_cost::NetCost {
    crate::net_cost::current()
}

/// 打开 / 关闭节流模式。
#[tauri::command]
pub fn metered_guard_set(state: State<'_, AppState>, enabled: bool) -> AppResult<bool> {
    state.mutate_settings(|s| s.metered_guard = enabled)?;
    logs::cmd(
        "settings",
        if enabled {
            "已开启节流模式：计费网络下下载前会确认"
        } else {
            "已关闭节流模式"
        },
    );
    Ok(enabled)
}

/// 把主窗口从托盘 / 最小化状态叫回来。
///
/// 前端目前没直接用它；留着是因为「关闭即隐藏」之后总会有人问
/// 「怎么把它调出来」，命令行 / 脚本也能用。
#[tauri::command]
pub fn window_reveal(app: tauri::AppHandle) {
    crate::tray::reveal(&app);
}

/// 选择请求模式（匿名 / 自带 Key），一次性把 Key 与首启标记一起落盘。
///
/// 前端从首启弹窗和设置页都走这里；返回整份新 Settings，省一次 `settings()` 往返。
/// `own_key` 时 `key` 可以不传（沿用已存的那把），但必须最终有一把合法 Key——
/// 「自带 Key 模式却没有 Key」是个不该存在的状态。匿名模式会清掉残留的 Key。
/// Key 只做格式校验，有效性由 `steam_key_verify` 联网验证；这里不记 Key 本身。
#[tauri::command]
pub fn request_mode_set(
    state: State<'_, AppState>,
    mode: String,
    key: Option<String>,
) -> AppResult<Settings> {
    let mode = match mode.trim() {
        REQUEST_MODE_ANONYMOUS => REQUEST_MODE_ANONYMOUS,
        REQUEST_MODE_OWN_KEY => REQUEST_MODE_OWN_KEY,
        _ => {
            return Err(AppError::other("访问模式只能是「匿名」或「API」"))
        }
    };

    // 闭包里不能再调 state.settings()（Mutex 不可重入），先取一份快照。
    let current = state.settings()?;
    let saved_key = if mode == REQUEST_MODE_OWN_KEY {
        let raw = key
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .map(str::to_string)
            .or_else(|| current.steam_api_key())
            .ok_or_else(|| {
                AppError::other("API 模式需要 32 位十六进制的 Steam Web API Key")
            })?;
        Some(Settings::check_steam_key(&raw).ok_or_else(|| {
            AppError::other("API 模式需要 32 位十六进制的 Steam Web API Key")
        })?)
    } else {
        None
    };

    let next = state.mutate_settings(move |s| {
        s.request_mode = mode.to_string();
        s.steam_api_key = saved_key;
        s.first_run_done = true;
    })?;
    crate::logs::info(
        "workshop",
        format!("访问模式已切换为 {mode}（Key 有效性未在本命令中验证）"),
    );
    Ok(next)
}

/// 保存 Steam Web API Key。空串表示清除，之后当前模式自动切回匿名。
///
/// 只在这里做格式校验，不联网——点「验证」才会真的打一次官方接口。
/// 返回的是「有没有配」，不回传 key 本身，免得它出现在调试窗口的命令追踪里。
#[tauri::command]
pub fn steam_key_set(state: State<'_, AppState>, key: String) -> AppResult<bool> {
    let saved = if key.trim().is_empty() {
        None
    } else {
        Some(Settings::check_steam_key(&key).ok_or_else(|| {
            AppError::other("Steam Web API Key 应该是 32 位十六进制字符串（可在 steamcommunity.com/dev/apikey 申请）")
        })?)
    };
    let configured = saved.is_some();
    let next = state.mutate_settings(move |s| {
        s.steam_api_key = saved;
        // 自带 Key 模式没了 Key 就是坏状态：直接切回匿名，别让请求拿着 None 报错
        if !configured {
            s.request_mode = REQUEST_MODE_ANONYMOUS.to_string();
        }
    })?;
    crate::logs::info(
        "workshop",
        if configured {
            format!(
                "Steam Web API Key 已保存，当前模式：{}",
                next.request_mode()
            )
        } else {
            "已清除 Steam Web API Key，访问模式切回匿名".to_string()
        },
    );
    Ok(configured)
}

/// 保存工坊浏览的中转地址（Cloudflare Worker）。
///
/// **UI 已不暴露这个设置，命令保留只为兼容老脚本/配置导入**：模式开关决定走
/// 中转还是自带 Key 直连，`direct` 哨兵在匿名模式下按内置中转处理。
///
/// 空串 = 用内置中转（`DEFAULT_WORKSHOP_RELAY`），`direct` = 直连 Steam。
/// 只校验「像不像一个 http(s) 地址」，不联网：地址写错时浏览页会给出中转返回的
/// 具体错误，比在这里猜更准。返回规范化之后的地址（去掉了末尾斜杠）。
#[tauri::command]
pub fn workshop_relay_set(state: State<'_, AppState>, relay: String) -> AppResult<String> {
    let trimmed = relay.trim().trim_end_matches('/').to_string();
    let direct = trimmed.eq_ignore_ascii_case(crate::settings::WORKSHOP_RELAY_DIRECT);
    if !trimmed.is_empty() && !direct {
        let lower = trimmed.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return Err(AppError::other(
                "中转地址要以 http:// 或 https:// 开头，例如 https://queryfile.xxx.workers.dev",
            ));
        }
    }
    // 直连统一存小写哨兵，界面上比较大小写就不会漏判
    let saved = if direct {
        crate::settings::WORKSHOP_RELAY_DIRECT.to_string()
    } else {
        trimmed.clone()
    };
    let log = if direct {
        "已切换工坊浏览为直连 Steam（需要 Web API Key）".to_string()
    } else if saved.is_empty() {
        format!(
            "工坊浏览中转地址已清空，改用内置中转 {}",
            crate::settings::DEFAULT_WORKSHOP_RELAY
        )
    } else {
        format!("工坊浏览中转已设置：{saved}")
    };
    state.mutate_settings(|s| s.workshop_relay = saved.clone())?;
    crate::logs::info("workshop", log);
    Ok(if direct {
        crate::settings::WORKSHOP_RELAY_DIRECT.to_string()
    } else {
        trimmed
    })
}

/// 用官方接口验证 key（不保存）。传空串时验证设置里已存的那把。
///
/// 这里必须 async + `spawn_blocking`：同步命令跑在主线程上，ureq 一卡就是
/// 最长 8 秒，整窗（连「验证中…」）都画不出来，用户看到的就是假死。
#[tauri::command]
pub async fn steam_key_verify(
    state: State<'_, AppState>,
    key: Option<String>,
) -> AppResult<crate::workshop::ProbeResult> {
    let (candidate, settings) = {
        let settings = state.settings()?;
        let candidate = match key {
            Some(raw) if !raw.trim().is_empty() => Settings::check_steam_key(&raw)
                .ok_or_else(|| AppError::other("Steam Web API Key 应该是 32 位十六进制字符串"))?,
            _ => settings
                .steam_api_key()
                .ok_or_else(|| AppError::other("还没配置 Steam Web API Key"))?,
        };
        (candidate, settings)
    };
    tauri::async_runtime::spawn_blocking(move || workshop::verify_key(&candidate, &settings))
        .await
        .map_err(|e| AppError::other(format!("验证任务异常: {e}")))?
}

/// 设置访问 Steam 接口的代理（空字符串表示直连）。
#[tauri::command]
pub fn proxy_set(state: State<'_, AppState>, proxy: String) -> AppResult<Option<String>> {
    let trimmed = proxy.trim().to_string();
    if trimmed.is_empty() {
        state.mutate_settings(|s| s.proxy = None)?;
        return Ok(None);
    }
    // 粘进来的地址可能自带 `user:pass@`：拆成两个字段，地址只留 host。
    // 否则界面上一路显示着密码，日志和 downloads.json 也容易把它带出去。
    let (clean, creds) = workshop::split_proxy_credentials(&trimmed);
    workshop::check_proxy(&clean)?;
    if let Some((user, pass)) = creds.as_ref() {
        workshop::check_proxy_auth(&clean, Some(user), Some(pass))?;
    }
    state.mutate_settings(|s| {
        s.proxy = Some(clean.clone());
        if let Some((user, pass)) = creds.as_ref() {
            s.proxy_username = Some(user.clone());
            s.proxy_password = Some(pass.clone());
        }
    })?;
    Ok(Some(clean))
}

/// 保存代理的 HTTP Basic 账号密码（用户名留空表示不需要认证）。
///
/// 只动这两个字段，地址原样留着；保存前拿「地址 + 账号」真的拼一遍，
/// 拼不出来当场报错，省得等到解析工坊时才收到 407。
#[tauri::command]
pub fn proxy_auth_set(
    state: State<'_, AppState>,
    username: Option<String>,
    password: Option<String>,
) -> AppResult<bool> {
    let settings = state.settings()?;
    let user = username
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let pass = password.unwrap_or_default();
    if let (Some(url), Some(user)) = (settings.proxy.as_deref(), user.as_deref()) {
        workshop::check_proxy_auth(url, Some(user), Some(&pass))?;
    }
    state.mutate_settings(|s| {
        s.proxy_username = user.clone();
        // 没有用户名就没有认证，密码留着没意义
        s.proxy_password = if user.is_some() { Some(pass.clone()) } else { None };
    })?;
    Ok(user.is_some())
}

/// 探测 Windows 系统代理（Clash / v2rayN 开了「系统代理」时就是这条）。
///
/// 应用在用户没手填代理时会自动用它，界面把它显示出来，省得用户以为在直连。
#[tauri::command]
pub fn proxy_detect() -> Option<String> {
    workshop::system_proxy()
}

/* ---------------- MOD 版本 / 检查更新 ---------------- */

/// 一个 MOD 的更新检查结果
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdate {
    pub file: String,
    pub workshop_id: String,
    pub title: String,
    /// 本地记录的上次已知更新时间（毫秒）。null = 还没建立基线
    pub known_updated: Option<u64>,
    /// 工坊侧现在的更新时间（毫秒）
    pub remote_updated: u64,
    /// 工坊侧文件大小（字节）
    pub remote_size: u64,
    /// vpk 里 addoninfo 写的版本号（作者不一定填，只作参考）
    pub local_version: Option<String>,
    /// 是否确认有更新
    pub newer: bool,
    /// 检查失败的原因
    pub error: Option<String>,
}

/// 检查库里工坊来源的 MOD 有没有新版。
///
/// 判据是工坊的 `time_updated` 比本地记的那份新。**不用 sha1 比**：要拿远端
/// 哈希就得先把文件整个下回来，那也不用「检查」了。sha1 管的是另一件事——
/// 两个本地文件是不是同一份内容（改过名、`_v1` 后缀都绕不过它）。
///
/// 老库第一次检查时本地没有基线，这一轮只把基线记下来（`newer=false`），
/// 否则所有工坊 MOD 都会在第一次检查时集体报「有更新」。
///
/// 传 `files` 就只查这几个（列表里勾中的）：勾了三个 MOD 却把整库几千个
/// 都拿去问一遍 Steam，是白等半分钟外加给自己刷限流。
#[tauri::command]
pub async fn mods_check_updates(
    state: State<'_, AppState>,
    library_id: Option<String>,
    // 只查这几个文件（列表里勾中的 MOD）；`None` = 整个库
    files: Option<Vec<String>>,
) -> AppResult<Vec<ModUpdate>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;

    // 勾选检测：只留勾中的那几个。用 HashSet 而不是 `contains` 比对，
    // 几千个 MOD 时逐个线性找是白烧 CPU
    let picked: Option<std::collections::HashSet<String>> =
        files.map(|v| v.into_iter().collect());

    // 只查工坊来源的：本地导入的 MOD 没有「上游」可比
    let targets: Vec<(String, String, String, Option<String>, Option<u64>)> = {
        let (mods, _) = scan_library(&ctx);
        mods.into_iter()
            .filter_map(|m| {
                if let Some(p) = &picked {
                    if !p.contains(&m.file_name) {
                        return None;
                    }
                }
                let id = m.workshop_id.clone()?;
                Some((
                    m.file_name.clone(),
                    id,
                    m.custom_title
                        .or(m.workshop_title)
                        .unwrap_or_else(|| m.title.clone()),
                    m.version.clone(),
                    m.workshop_updated,
                ))
            })
            .collect()
    };

    if targets.is_empty() {
        return Ok(Vec::new());
    }

    // 接口一物品一次请求，串行几十个要半分钟。分几条线程各跑一段，
    // 每条内部仍是串行——Steam 那边也不喜欢一次涌上来几十个请求。
    const WORKERS: usize = 6;
    let chunk = targets.len().div_ceil(WORKERS).max(1);
    let mut handles = Vec::new();
    for part in targets.chunks(chunk) {
        let part = part.to_vec();
        let settings = settings.clone();
        handles.push(std::thread::spawn(move || {
            let mut out = Vec::with_capacity(part.len());
            for (file, id, title, version, known) in part {
                let row = match workshop::remote_stamp(&id, &settings) {
                    Ok((remote, size)) => {
                        let newer = matches!(known, Some(k) if k > 0 && remote > k);
                        ModUpdate {
                            file,
                            workshop_id: id,
                            title,
                            known_updated: known,
                            remote_updated: remote,
                            remote_size: size,
                            local_version: version,
                            newer,
                            error: None,
                        }
                    }
                    Err(err) => ModUpdate {
                        file,
                        workshop_id: id,
                        title,
                        known_updated: known,
                        remote_updated: 0,
                        remote_size: 0,
                        local_version: version,
                        newer: false,
                        error: Some(err.to_string()),
                    },
                };
                out.push(row);
            }
            out
        }));
    }

    let mut rows = Vec::new();
    for handle in handles {
        match handle.join() {
            Ok(part) => rows.extend(part),
            Err(_) => continue,
        }
    }
    // 有更新的排前面，其次按标题
    rows.sort_by(|a, b| {
        b.newer
            .cmp(&a.newer)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });

    // 第一次检查到的工坊 MOD：把基线记下来，下次才比得出来
    for row in rows
        .iter()
        .filter(|r| r.error.is_none() && r.remote_updated > 0)
    {
        if row.known_updated.unwrap_or(0) == 0 {
            save_workshop_baseline(&ctx.mods_dir, &row.file, Some(row.remote_updated));
        }
    }

    let newer = rows.iter().filter(|r| r.newer).count();
    let failed = rows.iter().filter(|r| r.error.is_some()).count();
    let scope = if picked.is_some() { "选中" } else { "全库" };
    logs::cmd(
        "mods",
        format!(
            "检查更新（{scope}）：{} 个工坊 MOD，{newer} 个有新版，{failed} 个查询失败",
            rows.len()
        ),
    );
    Ok(rows)
}

/// 下载某个 MOD 的新版，并**保留旧版**（旧文件改名成 `<id>_v1.vpk`）。
///
/// 旧版默认禁用：同一张地图两份 vpk 同时启用，游戏里会各加载一次，冲突起来
/// 是「地图错乱」这种最难查的问题。想回退的时候在库里把新版关掉、旧版打开就行。
#[tauri::command]
pub async fn mod_update_download(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
    workshop_id: String,
    title: Option<String>,
    thumb: Option<String>,
) -> AppResult<downloads::EnqueueResult> {
    let settings = state.settings()?;
    let (library_id, library_name) = {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        (ctx.entry.id.clone(), ctx.entry.name.clone())
    };
    let mut task = downloads::DownloadTask::new(&workshop_id, &library_id, &library_name);
    task.keep_old = true;
    if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
        task.title = title;
    }
    if let Some(thumb) = thumb.filter(|t| !t.is_empty()) {
        task.thumb = Some(thumb);
    }
    downloads::enqueue(&app, task)
}

/* ---------------- MOD 库「合集」（几个 VPK 合起来才算一个 MOD） ---------------- */

/// 合集是**连续加载**的：成员在库内顺序里必须挨着。
///
/// 建合集 / 加成员时成员是按各自老位置散在库里的（一个排第 3、一个排第 40），
/// 不并拢的话写进 `addonlist.txt` 就是「这张地图的 part1 和 part2 之间隔着十几个
/// 武器 MOD」。这里把成员收拢到合集里第一个成员的位置，块内顺序以 `groups.json`
/// 为准（那才是用户调的合集内顺序）。
fn coalesce_group_order(ctx: &libraries::LibraryContext) {
    // 游戏库不存库级顺序：合集在那边靠 `addonlist.txt` 的条目顺序生效，
    // 这里只处理自建库的顺序表。
    if ctx.is_game() {
        return;
    }
    let blocks = group_blocks(&ctx.mods_dir);
    if blocks.is_empty() {
        return;
    }
    let mut order = ctx.order_store();
    if order.coalesce_blocks(&blocks) {
        // 顺序只是「摆法」，写盘失败不该让建合集失败
        let _ = order.save();
    }
}

/// 每个合集的成员列表（`groups.json` 里的顺序，也就是合集内加载顺序）。
fn group_blocks(mods_dir: &std::path::Path) -> Vec<Vec<String>> {
    groups::GroupStore::load(mods_dir)
        .snapshot()
        .groups
        .into_iter()
        .map(|g| g.members)
        .collect()
}

/// 读取库里的合集。
#[tauri::command]
pub fn groups_load(
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    Ok(groups::GroupStore::load(&ctx.mods_dir).snapshot())
}

/// 建合集。`files` 里已在别的合集的会自动被摘走（一个 VPK 只属于一个合集）。
#[tauri::command]
pub fn group_create(
    state: State<'_, AppState>,
    library_id: Option<String>,
    name: String,
    files: Vec<String>,
    source: Option<String>,
    collection_id: Option<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    let created = store.create(&name, &files, source.as_deref(), collection_id.as_deref())?;
    store.save()?;
    coalesce_group_order(&ctx);
    logs::cmd(
        "groups",
        format!("新建合集《{}》· {} 个文件", created.name, created.members.len()),
    );
    Ok(store.snapshot())
}

#[tauri::command]
pub fn group_rename(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    name: String,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    store.rename(&id, &name)?;
    store.save()?;
    Ok(store.snapshot())
}

/// 解散合集：只删记录，库里的 vpk 一个都不动。
#[tauri::command]
pub fn group_delete(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    let released = store.remove(&id)?;
    store.save()?;
    logs::cmd(
        "groups",
        format!("解散合集 {id}，{released} 个文件恢复独立（文件未删除）"),
    );
    Ok(store.snapshot())
}

/// 往合集里加成员（已在合集里的跳过）。
#[tauri::command]
pub fn group_add_members(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    let added = store.add_members(&id, &files)?;
    if added > 0 {
        store.save()?;
        coalesce_group_order(&ctx);
        logs::cmd("groups", format!("合集 {id} 加入 {added} 个文件"));
    }
    Ok(store.snapshot())
}

/// 把成员移出合集（合集空了会自动解散）。
#[tauri::command]
pub fn group_remove_members(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    store.remove_members(&id, &files)?;
    store.save()?;
    Ok(store.snapshot())
}

/// 整体替换成员（顺序即加载顺序，界面拖拽排序用）。
#[tauri::command]
pub fn group_set_members(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<groups::GroupsFile> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内（见 groups::write_guard）
    let _write = groups::write_guard();
    let mut store = groups::GroupStore::load(&ctx.mods_dir);
    store.set_members(&id, &files)?;
    store.save()?;
    coalesce_group_order(&ctx);
    Ok(store.snapshot())
}

/// 算 sha1 并写进 `<MOD 目录>/meta.json` 缓存。
///
/// 全库扫描时不算哈希（读整份 VPK 太慢，几百毫秒的扫描会变成几秒），
/// 只有真的要展示时才补：打开合集详情、检查更新、比对两份文件是不是同一内容。
#[tauri::command]
pub async fn mods_sha1(
    state: State<'_, AppState>,
    library_id: Option<String>,
    files: Vec<String>,
) -> AppResult<Vec<Sha1Result>> {
    let settings = state.settings()?;
    // 必须扔到阻塞线程池：算 sha1 要读完整个 VPK，几 GB 的整合包能读好几秒，
    // 同步命令跑在主线程上就是「点开合集、界面直接僵住」
    tauri::async_runtime::spawn_blocking(move || -> AppResult<Vec<Sha1Result>> {
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let mut out = Vec::with_capacity(files.len());
    for file in files {
        let path = match addons::resolve_inside(&ctx.mods_dir, &file) {
            Ok(path) => path,
            Err(err) => {
                out.push(Sha1Result {
                    file,
                    sha1: None,
                    error: Some(err.to_string()),
                });
                continue;
            }
        };
        // 先看 meta.json 里的缓存：下载时已经算过一遍（`docs` 见 downloads.rs 收尾那段），
        // 大小和修改时间都对得上就直接用——合集详情一展开就显示，不用再读一遍整个 vpk。
        //
        // 平铺在共用目录（游戏库）的 vpk 不读也不写这份缓存：那里的 `meta.json` 是
        // 全库共用一份，读到的 sha1 可能是别的 MOD 的，宁可每次重算。
        let own_folder = path
            .parent()
            .is_some_and(|dir| !addons::is_shared_addons_dir(dir, &ctx.mods_dir));
        let (cached_size, cached_mtime) = addons::file_stamp(&path);
        let cached = if own_folder {
            addons::read_folder_meta(&path).and_then(|m| match (m.sha1, m.sha1_size, m.sha1_mtime) {
                (Some(hash), Some(size), Some(mtime))
                    if !hash.is_empty() && size == cached_size && mtime == cached_mtime =>
                {
                    Some(hash)
                }
                _ => None,
            })
        } else {
            None
        };
        let outcome = match cached {
            Some(hash) => Ok(hash),
            None => addons::file_sha1(&path).and_then(|sha1| {
                // 顺手把缓存写回去，下次直接用
                if own_folder {
                    let bytes = std::fs::metadata(&path).ok();
                    let size = bytes.as_ref().map(|m| m.len());
                    let mtime = bytes
                        .as_ref()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as u64);
                    let mut meta = addons::read_folder_meta(&path).unwrap_or_default();
                    meta.sha1 = Some(sha1.clone());
                    meta.sha1_size = size;
                    meta.sha1_mtime = mtime;
                    addons::write_folder_meta(&path, &meta)?;
                }
                Ok(sha1)
            }),
        };
        match outcome {
            Ok(sha1) => out.push(Sha1Result {
                file,
                sha1: Some(sha1),
                error: None,
            }),
            Err(err) => out.push(Sha1Result {
                file,
                sha1: None,
                error: Some(err.to_string()),
            }),
        }
    }
    Ok(out)
    })
    .await
    .map_err(|e| AppError::other(format!("计算 sha1 异常: {e}")))?
}

/// 一条 sha1 计算结果
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sha1Result {
    pub file: String,
    pub sha1: Option<String>,
    /// 算不出来时的原因（文件被删、读不了）
    pub error: Option<String>,
}

/* ---------------- 从系统拖入 VPK 导入 ---------------- */

/// 拖进来之后先「看一眼」：展开文件夹、过滤非 vpk，返回候选清单（不落盘）。
#[tauri::command]
pub async fn import_probe(
    state: State<'_, AppState>,
    library_id: Option<String>,
    paths: Vec<String>,
) -> AppResult<Vec<import::DroppedFile>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let mods_dir = ctx.mods_dir.clone();
    // 拖进来的可能是一整个文件夹：展开 + 逐个 stat 也是磁盘活，别占主线程。
    tauri::async_runtime::spawn_blocking(move || import::probe(&paths, &mods_dir))
        .await
        .map_err(|e| AppError::other(format!("导入探测异常: {e}")))?
}

/// 取消 / 完成导入后清掉压缩包解出来的临时 vpk（原压缩包不受影响）。
#[tauri::command]
pub fn import_discard() -> AppResult<()> {
    crate::import_archive::discard_sessions();
    Ok(())
}

/// 弹窗一露头就开始核对拖进来的那批 vpk：文件名主干是不是工坊 id、内容对不对得上。
///
/// 不在这里等结果：一个 190 MB 的包要问接口 + 读盘算 sha1，跑完才返回的话
/// 界面就卡在「调用中」。改成起线程，结论按文件通过 `import://verify` 推给界面，
/// 顺带把结论缓存下来给真正的入库用 —— 用户点「复制入库」时不必再核一遍。
#[tauri::command]
pub fn import_verify(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
    paths: Vec<String>,
) -> AppResult<()> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    if ctx.is_game() {
        // 游戏库是平铺的：所有 vpk 都在 addons 根目录，建 `<id>/` 子目录游戏不扫，
        // 那边不做工坊识别，直接回「普通文件」让界面收尾。
        import::verify_none(&app, &paths);
        return Ok(());
    }
    import::verify_in_background(app, paths, settings, ctx.mods_dir.clone());
    Ok(())
}

/// 真正把选中的文件搬进库根目录，并打上「本地导入」标签。
#[tauri::command]
pub async fn import_vpks(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
    paths: Vec<String>,
    mode: String,
) -> AppResult<import::ImportReport> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let picking = import::ImportMode::parse(&mode);

    if state.downloads.has_active_in(&ctx.entry.id) {
        // 下载会往里写 `*.part`，这时批量搬文件容易和清扫撞上
        logs::warn("import", "库里有下载任务在进行，导入仍继续（目标文件名带后缀避让）");
    }

    // 复制 / 移动几百 MB、还要算 sha1、问接口认工坊物品，全在主线程上会把窗口钉死。
    tauri::async_runtime::spawn_blocking(move || {
        import_vpks_blocking(app, settings, ctx, paths, picking)
    })
    .await
    .map_err(|e| AppError::other(format!("导入任务异常: {e}")))?
}

fn import_vpks_blocking(
    app: AppHandle,
    settings: Settings,
    ctx: libraries::LibraryContext,
    paths: Vec<String>,
    picking: import::ImportMode,
) -> AppResult<import::ImportReport> {
    // 复制/移动一个几百 MB 的包要十几秒，中途界面得看得见进展：总体积按选中的
    // 文件先算好，进度条从 0 走到 100%（认成工坊物品的和平铺导入共用这一个 meter）。
    let total_bytes: u64 = paths
        .iter()
        .take(import::MAX_FILES)
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    let files = paths.len().min(import::MAX_FILES);
    let mut meter = import::ImportMeter::new(Some(&app), picking, total_bytes, files);

    // 文件名就是工坊 id 的（`3606059466.vpk`）先按工坊物品认一遍：
    // 拿 id 去问接口、算本地 sha1 和直链指纹比，对上了就以工坊 MOD 的身份入库
    // （文件夹 + 封面 + meta.json 一次补齐，不用重下）。没对上的照旧平铺导入。
    let mut report = import::ImportReport {
        mode: picking.as_str().to_string(),
        ..import::ImportReport::default()
    };
    let rest = if ctx.is_game() {
        // 游戏库是平铺的：所有 vpk 都在 addons 根目录，建 `<id>/` 子目录游戏根本不扫。
        // 那边不做工坊识别，照旧平铺导入。
        paths.clone()
    } else {
        import::adopt_workshop_items(
            &paths,
            picking,
            &settings,
            &ctx.mods_dir,
            &mut report,
            &mut meter,
        )
    };
    let flat = import::import_into(&rest, picking, &ctx.mods_dir, &mut meter);
    report.imported.extend(flat.imported);
    report.skipped.extend(flat.skipped);
    report.errors.extend(flat.errors);

    // 库级只存加载顺序了：导入的标记不再落盘。列表靠「有没有工坊 id /
    // addoninfo 来源」区分是不是本地文件，`IMPORT_TAG` 只留给老数据。

    logs::cmd(
        "import",
        format!(
            "导入 {} 个 VPK（{}，认成工坊物品 {} 个，跳过 {}，失败 {}）",
            report.imported.len(),
            report.mode,
            report.recognized.len(),
            report.skipped.len(),
            report.errors.len()
        ),
    );
    Ok(report)
}

/* ---------------- MOD 清单 ---------------- */

/// 读取某个库的全部清单。
#[tauri::command]
pub fn lists_load(
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    Ok(lists::ListStore::load(&ctx.mods_dir).all().to_vec())
}

/// 新建清单，返回建好的那一个（前端据此直接进入编辑态）。
#[tauri::command]
pub fn list_create(
    state: State<'_, AppState>,
    library_id: Option<String>,
    name: String,
) -> AppResult<lists::ModList> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let created = store.create(&name)?;
    store.save()?;
    logs::cmd("lists", format!("新建清单《{}》", created.name));
    Ok(created)
}

#[tauri::command]
pub fn list_rename(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    name: String,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    store.rename(&id, &name)?;
    store.save()?;
    Ok(store.all().to_vec())
}

#[tauri::command]
pub fn list_delete(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    store.remove(&id)?;
    store.save()?;
    // 只是删掉「引用」，库里的 vpk 不动，日志里说清楚免得用户担心
    logs::cmd("lists", format!("删除清单 {id}（库内文件未删除）"));
    Ok(store.all().to_vec())
}

/// 往清单里加 MOD（`mods` 是库内文件名）。
#[tauri::command]
pub fn list_add_mods(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    mods: Vec<lists::ListItem>,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let added = store.add_mods(&id, mods)?;
    store.save()?;
    logs::cmd("lists", format!("清单 {id} 新增 {added} 个 MOD"));
    Ok(store.all().to_vec())
}

#[tauri::command]
pub fn list_remove_mod(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    file: String,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    store.remove_mod(&id, &file)?;
    store.save()?;
    Ok(store.all().to_vec())
}

/// 一次从清单里摘掉多个文件（整块移除一个合集）。
#[tauri::command]
pub fn list_remove_mods(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let removed = store.remove_mods(&id, &files)?;
    store.save()?;
    logs::cmd("lists", format!("清单 {id} 移除 {removed} 个 MOD"));
    Ok(store.all().to_vec())
}

/// 用分享码导入清单：前端解码出名字和条目，这里只负责落盘。
#[tauri::command]
pub fn list_import(
    state: State<'_, AppState>,
    library_id: Option<String>,
    name: String,
    mods: Vec<lists::ListItem>,
) -> AppResult<lists::ModList> {
    // 前端解码时已经挡过一道，这里再校验：命令可以被直接调用，
    // 而且导入失败不该留下半份清单。
    if mods.is_empty() {
        return Err(AppError::other("分享码里没有 MOD 条目"));
    }
    if mods.len() > lists::MAX_MODS_PER_LIST {
        return Err(AppError::other(format!(
            "这份清单有 {} 个 MOD，超过单份清单上限 {} 个；请让对方拆成两份再分享",
            mods.len(),
            lists::MAX_MODS_PER_LIST
        )));
    }
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let mut created = store.create(&name)?;
    store.add_mods(&created.id, mods)?;
    store.save()?;
    created = store.get(&created.id).cloned().unwrap_or(created);
    logs::cmd(
        "lists",
        format!("从分享码导入清单《{}》，{} 个 MOD", created.name, created.mods.len()),
    );
    Ok(created)
}

/// 把清单里的文件引用换成库内真实存在的文件名（防止改了名字后对不上）。
#[tauri::command]
pub fn list_prune(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    let existing: std::collections::BTreeSet<String> = addons::list_vpks(&ctx.mods_dir)
        .into_iter()
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    if let Some(target) = store.get(&id).cloned() {
        let kept: Vec<lists::ListItem> = target
            .mods
            .into_iter()
            .filter(|m| existing.contains(&m.file.replace('\\', "/").to_ascii_lowercase()))
            .collect();
        store.set_mods(&id, kept)?;
        store.save()?;
    }
    Ok(store.all().to_vec())
}

/// 调整清单内条目的顺序（分享时会按这个顺序恢复）。
#[tauri::command]
pub fn list_reorder(
    state: State<'_, AppState>,
    library_id: Option<String>,
    id: String,
    files: Vec<String>,
) -> AppResult<Vec<lists::ModList>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    // 整个「读-改-写」都在闸口内：两个清单命令同时跑会互相覆盖（见 lists::write_guard）
    let _write = lists::write_guard();
    let mut store = lists::ListStore::load(&ctx.mods_dir);
    store.reorder(&id, &files)?;
    store.save()?;
    Ok(store.all().to_vec())
}

/// 删除某个 MOD。
///
/// 文件丢进**系统回收站**（可恢复），同时清掉：启停状态（`addonlist.txt` / `.saferoom/state.json`）、
/// 加载顺序（`.saferoom/order.json`）、合集归属。**清单不动** —— 清单是用户自己
/// 排的「这一套一起进游戏」的配置，删个文件不代表想改它。返回删除后的最新 MOD 列表。
#[tauri::command]
pub async fn mod_delete(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<Vec<ModEntry>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;

    // 别在下载进行中删文件：并发删除容易误伤正在写入的临时文件
    if state.downloads.has_active_in(&ctx.entry.id) {
        return Err(AppError::other(format!(
            "「{}」里还有 MOD 正在下载，请等下载完成后再删除",
            ctx.entry.name
        )));
    }

    // 丢回收站（大包要真搬一份）和删完后的整库重扫都在这儿，必须离开主线程。
    tauri::async_runtime::spawn_blocking(move || delete_mod(settings, ctx, file_name))
        .await
        .map_err(|e| AppError::other(format!("删除任务异常: {e}")))?
}

fn delete_mod(
    settings: Settings,
    mut ctx: libraries::LibraryContext,
    file_name: String,
) -> AppResult<Vec<ModEntry>> {
    let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
    if !path.exists() {
        return Err(AppError::InvalidPath(format!("文件不存在: {file_name}")));
    }

    // 第一步：把文件丢进回收站。这一步成功才算数，失败就整体失败、不动其它元数据。
    trash::delete(&path).map_err(|e| {
        AppError::other(format!(
            "无法删除文件（已尝试移入回收站）：{e}。可手动删除：{}",
            path.display()
        ))
    })?;

    // 第二步：清启停状态（游戏库改写 addonlist.txt，自建库改写 .saferoom/state.json）
    ctx.enabled.remove(&file_name);
    if let Err(e) = ctx.enabled.save() {
        // 文件已经进回收站了，这里失败只告警，不再回滚（用户能在回收站找回）
        logs::error("mods", format!("删除 MOD 后清理启停状态失败：{e}"));
    }

    // 第三步：清掉它在顺序表里的位置（标题等信息跟着文件一起没了）
    let mut order = ctx.order_store();
    order.remove(&file_name);
    order.save()?;

    // 第三点五步：addons 里那份副本也撤掉。不撤的话文件从列表里消失了、游戏却还在
    // 加载它，用户再也看不到、也关不掉，只能去 addons 目录里手动找。
    library_toggle::detach(&settings, &ctx, std::slice::from_ref(&file_name));

    // 第四步：清单**不动**。删 MOD 只动库，不替用户改清单——清单是「这一套要
    // 一起进游戏」的配置，少一个文件由用户在清单页自己看着办。真正应用清单时
    // 找不到的文件会自动跳过（`list_apply_push` 里的 missing），不会报错。
    // 合集归属照旧要摘：合集是库内结构，成员没了还挂着只会变成多余的占位。
    // 这一段拿闸口，避免和「加入合集」互相覆盖；作用域内没有 await，不会卡住异步任务。
    {
        let _write = groups::write_guard();
        let mut groups = groups::GroupStore::load(&ctx.mods_dir);
        groups.forget(&file_name);
        if let Err(e) = groups.save() {
            logs::warn("groups", format!("删除 MOD 后清理合集归属失败：{e}"));
        }
    }

    logs::cmd(
        "mods",
        format!("删除 MOD {file_name}（已移入回收站，清单未改动）"),
    );

    let (mut mods, _) = scan_library(&ctx);
    ctx.order_store().apply(&mut mods);
    Ok(mods)
}

/// 批量删除的结果：删完的库列表 + 哪些没删掉（以及原因）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteManyResult {
    /// 删除后重新扫出来的库列表，前端直接拿去替换
    pub mods: Vec<ModEntry>,
    pub deleted: usize,
    /// 没删掉的，一条一句「文件名：原因」
    pub failed: Vec<String>,
    /// 这轮是彻底删除（`false` = 移入回收站）
    pub permanent: bool,
}

/// 批量删除 MOD。
///
/// `permanent` 为真时**不进回收站**，直接删文件，删掉就找不回来了（界面上必须
/// 二次确认）；为假时和单个删除一样丢进系统回收站。
///
/// 删不掉的（文件被别的程序占着、路径不合法）收集进 `failed` 里，**不回滚整批**：
/// 勾了 20 个，删掉 19 个也比一个都不动强。元数据（启停状态 / order.json /
/// 合集归属）最后统一收尾一次，不用每个文件都落一遍盘。清单不动。
#[tauri::command]
pub async fn mod_delete_many(
    state: State<'_, AppState>,
    library_id: Option<String>,
    files: Vec<String>,
    permanent: bool,
) -> AppResult<DeleteManyResult> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;

    if state.downloads.has_active_in(&ctx.entry.id) {
        return Err(AppError::other(format!(
            "「{}」里还有 MOD 正在下载，请等下载完成后再删除",
            ctx.entry.name
        )));
    }

    // 一条一条丢回收站 + 收尾整库重扫，几十个大包能动几十秒，别占主线程。
    tauri::async_runtime::spawn_blocking(move || delete_mods(settings, ctx, files, permanent))
        .await
        .map_err(|e| AppError::other(format!("批量删除任务异常: {e}")))?
}

fn delete_mods(
    settings: Settings,
    mut ctx: libraries::LibraryContext,
    files: Vec<String>,
    permanent: bool,
) -> AppResult<DeleteManyResult> {
    let mut deleted: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for file in &files {
        let path = match addons::resolve_inside(&ctx.mods_dir, file) {
            Ok(path) => path,
            Err(err) => {
                failed.push(format!("{file}：{err}"));
                continue;
            }
        };
        if !path.exists() {
            failed.push(format!("{file}：文件不存在"));
            continue;
        }
        let outcome = if permanent {
            std::fs::remove_file(&path).map_err(|e| e.to_string())
        } else {
            trash::delete(&path).map_err(|e| e.to_string())
        };
        match outcome {
            Ok(()) => {
                if permanent {
                    // 彻底删除才顺带清空那个 MOD 自己的文件夹（封面、meta.json）：
                    // 回收站模式下这些东西用户可能还想找回，不动
                    tidy_mod_dir(&ctx.mods_dir, &path);
                }
                deleted.push(file.clone());
            }
            Err(err) => failed.push(format!(
                "{file}：{err}{}",
                if permanent {
                    ""
                } else {
                    "（可以改用「彻底删除」再试）"
                }
            )),
        }
    }

    if !deleted.is_empty() {
        for file in &deleted {
            ctx.enabled.remove(file);
        }
        if let Err(e) = ctx.enabled.save() {
            logs::warn("mods", format!("批量删除后清理启停状态失败：{e}"));
        }

        let mut order = ctx.order_store();
        {
            let _write = groups::write_guard();
            let mut groups = groups::GroupStore::load(&ctx.mods_dir);
            for file in &deleted {
                order.remove(file);
                groups.forget(file);
            }
            order.save()?;
            // 清单不动：批量删除也只清库内结构，清单里的引用留给用户自己处理
            // （应用清单时找不到的文件会自动跳过，见 `list_apply_push`）
            if let Err(e) = groups.save() {
                logs::warn("groups", format!("批量删除后清理合集归属失败：{e}"));
            }
        }

        // addons 里那些副本一起撤掉（和单个删除同一套）
        library_toggle::detach(&settings, &ctx, &deleted);

        logs::cmd(
            "mods",
            format!(
                "批量删除 {} 个 MOD（{}，{} 个失败，清单未改动）",
                deleted.len(),
                if permanent { "彻底删除" } else { "已移入回收站" },
                failed.len()
            ),
        );
    }

    let (mut mods, _) = scan_library(&ctx);
    ctx.order_store().apply(&mut mods);
    Ok(DeleteManyResult {
        mods,
        deleted: deleted.len(),
        failed,
        permanent,
    })
}

/// 彻底删除后，把该 MOD 独占的文件夹里剩下的封面 / meta.json 一并清掉。
///
/// 只在「目录里剩下的都是它自己的东西」时才动手：用户往 MOD 文件夹里放了
/// 别的东西（截图、补丁）就整目录保留，绝不连带删除。
fn tidy_mod_dir(mods_dir: &Path, vpk: &Path) {
    let Some(dir) = vpk.parent() else { return };
    if dir == mods_dir {
        // 平铺布局（游戏库 / 早期自建库）：目录就是库根，绝不动
        return;
    }
    let Some(name) = dir.file_name() else { return };
    let id = name.to_string_lossy().to_string();
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let entries: Vec<_> = entries.flatten().collect();
    let owned = |name: &str| {
        name.eq_ignore_ascii_case("meta.json")
            || name.to_ascii_lowercase().starts_with(&format!("{}.", id.to_ascii_lowercase()))
            || name.to_ascii_lowercase().starts_with("addonimage.")
    };
    if !entries
        .iter()
        .all(|e| owned(&e.file_name().to_string_lossy()))
    {
        return;
    }
    for entry in entries {
        let _ = std::fs::remove_file(entry.path());
    }
    let _ = std::fs::remove_dir(dir);
}

/* ---------------- 在线更新 ---------------- */

/// 更新相关的设置（前端改完直接拿这个对象回填界面）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePrefs {
    pub channel: String,
    pub auto_check: bool,
    pub url: String,
}

fn update_prefs(settings: &Settings) -> UpdatePrefs {
    UpdatePrefs {
        channel: settings.update_channel().to_string(),
        auto_check: settings.auto_check_update,
        url: settings.update_url(),
    }
}

/// 保存更新设置：三个字段都是可选的，只传改动的那个。
#[tauri::command]
pub fn update_settings_set(
    state: State<'_, AppState>,
    channel: Option<String>,
    auto: Option<bool>,
    url: Option<String>,
) -> AppResult<UpdatePrefs> {
    let channel = channel.map(|raw| match raw.trim().to_ascii_lowercase().as_str() {
        "beta" => "beta".to_string(),
        _ => "stable".to_string(),
    });
    let url = url.map(|raw| {
        let trimmed = raw.trim().to_string();
        // 只收 http(s)：别让配置里塞进 file:// 之类的东西
        if trimmed.is_empty() || trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed
        } else {
            String::new()
        }
    });
    state.mutate_settings(|s| {
        if let Some(channel) = channel.clone() {
            s.update_channel = channel;
        }
        if let Some(auto) = auto {
            s.auto_check_update = auto;
        }
        if let Some(url) = url.clone() {
            s.update_url = url;
        }
    })?;
    let settings = state.settings()?;
    Ok(update_prefs(&settings))
}

/// 查一次更新。没新版本时返回的 `newer` 是 false，前端据此决定要不要弹窗。
#[tauri::command]
pub async fn update_check(app: AppHandle, state: State<'_, AppState>) -> AppResult<update::UpdateCheck> {
    let settings = state.settings()?;
    let url = settings.update_url();
    let channel = settings.update_channel().to_string();
    let proxy = settings.proxy_url();
    let current = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        update::check(&url, &channel, proxy.as_deref(), &current)
    })
    .await
    .map_err(|e| AppError::other(format!("检查更新任务异常: {e}")))?
}

/// 下载安装包，进度走 `update://progress` 事件；返回落盘路径。
#[tauri::command]
pub async fn update_download(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    sha256: Option<String>,
) -> AppResult<String> {
    let settings = state.settings()?;
    let proxy = settings.proxy_url();
    let config_dir = state
        .config_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let out_dir = config_dir.join("updates");
    let handle = app.clone();
    let path = tauri::async_runtime::spawn_blocking(move || {
        update::download(&url, sha256.as_deref(), &out_dir, proxy.as_deref(), |phase, done, total| {
            let _ = handle.emit(
                "update://progress",
                update::UpdateProgress {
                    phase: phase.to_string(),
                    done,
                    total,
                    path: None,
                },
            );
        })
    })
    .await
    .map_err(|e| AppError::other(format!("下载安装包任务异常: {e}")))??;
    let path = path.to_string_lossy().to_string();
    let _ = app.emit(
        "update://progress",
        update::UpdateProgress {
            phase: "done".to_string(),
            done: 0,
            total: 0,
            path: Some(path.clone()),
        },
    );
    Ok(path)
}

/// 运行已经下载好的安装包，然后退出本程序（不然安装程序会提示「程序正在运行」）。
///
/// 只允许运行配置目录 `updates/` 下的文件：这个命令的参数来自前端，
/// 不设限的话等于给了一个「运行任意 exe」的入口。
#[tauri::command]
pub async fn update_install(app: AppHandle, state: State<'_, AppState>, path: String) -> AppResult<()> {
    let root = state
        .config_path()
        .parent()
        .map(|p| p.join("updates"))
        .unwrap_or_else(|| std::path::PathBuf::from("updates"));
    let target = std::path::PathBuf::from(&path);
    let canonical_root = root.canonicalize().unwrap_or(root);
    let canonical = target
        .canonicalize()
        .map_err(|_| AppError::other("安装包不见了，请重新下载"))?;
    if !canonical.starts_with(&canonical_root) {
        return Err(AppError::other("安装包不在更新目录里，已拒绝执行"));
    }
    let ext = canonical
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext != "exe" && ext != "msi" {
        return Err(AppError::other("只支持 exe / msi 安装包"));
    }

    logs::cmd("update", format!("启动安装程序：{}", canonical.display()));
    std::process::Command::new(&canonical)
        .spawn()
        .map_err(|err| AppError::other(format!("启动安装程序失败：{err}")))?;
    // 给安装程序一点时间起来，再退出自己
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio_sleep().await;
        handle.exit(0);
    });
    Ok(())
}

/// 小睡一下再退出：直接 exit 有可能在安装器还没完全起来时就把句柄全收了
async fn tokio_sleep() {
    tauri::async_runtime::spawn_blocking(|| {
        std::thread::sleep(std::time::Duration::from_millis(1200));
    })
    .await
    .ok();
}

/* ---------------- 调试模式 ---------------- */

/// 开关调试模式：同时决定后台日志是否收集、日志窗口是否打开。
///
/// 必须是 **async**：同步命令跑在主线程上，而创建窗口需要主线程继续泵消息，
/// 在同步命令里 `build()` 会把窗口卡死在 `about:blank`（踩过一次）。
#[tauri::command]
pub async fn debug_mode_set(
    app: AppHandle,
    state: State<'_, AppState>,
    on: bool,
) -> AppResult<bool> {
    let config_path = state.config_path().display().to_string();
    state.mutate_settings(|s| s.debug_mode = on)?;
    logs::set_enabled(on);

    if on {
        logs::info("debug", "调试模式已开启，开始记录后台日志");
        logs::info("debug", format!("配置目录：{config_path}"));
        let handle = app.clone();
        let opened = tauri::async_runtime::spawn_blocking(move || debug_window::open(&handle))
            .await
            .map_err(|e| AppError::other(format!("日志窗口任务异常: {e}")))?;
        if let Err(err) = opened {
            // 窗口没开出来就别让配置留在 true：否则界面是关的、下次启动却会
            // 又试着弹一个注定失败的窗口。日志收集也跟着退回关闭。
            let _ = state.mutate_settings(|s| s.debug_mode = false);
            logs::set_enabled(false);
            return Err(AppError::other(err));
        }
    } else {
        // 先关窗口再停收集：关窗事件里不会再补一条日志
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || debug_window::close(&handle))
            .await
            .map_err(|e| AppError::other(format!("关闭日志窗口异常: {e}")))?;
        logs::info("debug", "调试模式已关闭");
        logs::set_enabled(false);
    }
    Ok(on)
}

/// 改调试窗口的快捷键（存规范化之后的写法）。
///
/// 校验放后端：前端录制的组合不一定合法（比如只按了 F12），
/// 这里统一拒绝并把规范写法回传，前端直接显示返回值即可。
#[tauri::command]
pub fn debug_shortcut_set(state: State<'_, AppState>, shortcut: String) -> AppResult<String> {
    let normalized = crate::settings::normalize_shortcut(&shortcut).ok_or_else(|| {
        AppError::other("快捷键至少要带 Ctrl / Alt / Shift 中的一个，再加一个按键，例如 Ctrl+F12")
    })?;
    state.mutate_settings(|s| s.debug_shortcut = normalized.clone())?;
    logs::cmd("debug", format!("调试窗口快捷键改为 {normalized}"));
    Ok(normalized)
}

/// 日志窗口首次打开时回填最近的历史。
#[tauri::command]
pub fn debug_logs(limit: Option<usize>) -> Vec<logs::LogLine> {    logs::snapshot(limit.unwrap_or(800))
}

#[tauri::command]
pub fn debug_clear() {
    logs::clear();
}

/// 前端把自己的调用记录也送进来，这样网络错误能和「用户点了哪个操作」对上号。
#[tauri::command]
pub fn debug_log(level: String, message: String) {
    if !logs::is_enabled() {
        return;
    }
    logs::push(&level, "ui", message);
}

#[tauri::command]
pub fn debug_window_state(app: AppHandle) -> bool {
    debug_window::is_open(&app)
}

/// 把日志导出成文件，落在配置目录的 `logs/` 下（不弹保存框，少一步点击）。
///
/// 内容由前端拼好传进来，这样导出的就是「当前筛选看到的那几条」，
/// 和「复制」按钮的行为一致。
#[tauri::command]
pub fn debug_export(app: AppHandle, file_name: String, content: String) -> AppResult<String> {
    // 走 portable::config_dir：便携版要导出到 exe 旁边的 data\logs，不能写到 %APPDATA%
    let dir = crate::portable::config_dir(&app).join("logs");
    std::fs::create_dir_all(&dir)?;

    // 只留安全字符：文件名来自前端，不能让它带路径分隔符跑出去
    let safe: String = file_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' })
        .collect();
    let target = dir.join(if safe.is_empty() { "debug.log".to_string() } else { safe });

    std::fs::write(&target, content)?;
    logs::info("debug", format!("日志已导出：{}", target.display()));
    Ok(target.to_string_lossy().to_string())
}

/// 把前端生成的图片写到用户选的路径（清单分享二维码的「保存图片」）。
///
/// 路径来自系统保存对话框，但这条命令前端可以任意调，所以仍然只放行图片后缀——
/// 别让它变成「往任意位置写任意内容」的后门。
#[tauri::command]
pub fn save_image(path: String, data: Vec<u8>) -> AppResult<String> {
    let target = std::path::PathBuf::from(&path);
    let ext = target
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "svg" | "jpg" | "jpeg" | "webp") {
        return Err(AppError::other("只能保存为图片文件（png / svg）"));
    }
    if data.is_empty() {
        return Err(AppError::other("图片内容是空的，没有写入"));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&target, &data)?;
    logs::info("cmd", format!("图片已保存：{}", target.display()));
    Ok(path)
}

/// 把前端拼好的文本写到用户选的路径（黑名单导出的 JSON 走这条）。
///
/// 和 `save_image` 同一套约束：路径来自系统保存对话框，但命令前端随时能调，
/// 所以只放行文本后缀，别让它变成「往任意位置写任意内容」的后门。
#[tauri::command]
pub fn save_text(path: String, content: String) -> AppResult<String> {
    let target = std::path::PathBuf::from(&path);
    let ext = target
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "json" | "txt" | "cfg" | "vdf" | "ini" | "csv") {
        return Err(AppError::other(
            "只能保存为文本文件（json / txt / cfg / vdf / ini / csv）",
        ));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&target, content)?;
    logs::info("cmd", format!("文本已导出：{}", target.display()));
    Ok(path)
}

/* ---------------- 调试：所有缓存 ---------------- */

/// 「全部缓存」面板里的一行。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheItem {
    /// 稳定标识（前端排序、定位用）
    pub key: String,
    pub label: String,
    /// 这份缓存是干什么的
    pub note: String,
    pub path: String,
    pub exists: bool,
    pub size: u64,
    /// 修改时间（毫秒，0 = 文件不存在）
    pub mtime: u64,
    /// 条目数；没有「条」这个概念的给 null
    pub entries: Option<u64>,
    /// 额外信息，目前是内置的版本号（`v8` 之类）
    pub extra: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCache {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheReport {
    pub library: String,
    pub library_dir: String,
    pub config_dir: String,
    /// 所有缓存文件加起来占多少字节
    pub total_size: u64,
    pub items: Vec<CacheItem>,
    /// 只在内存里的那几份（进程退出就没了）
    pub memory: Vec<MemoryCache>,
}

/// 数一份 JSON 的条目：依次试几个键（对象取键数、数组取长度），都没有就按顶层对象算。
fn json_len(value: &serde_json::Value, keys: &[&str]) -> Option<u64> {
    for key in keys {
        match value.get(*key) {
            Some(serde_json::Value::Object(map)) => return Some(map.len() as u64),
            Some(serde_json::Value::Array(list)) => return Some(list.len() as u64),
            _ => {}
        }
    }
    value.as_object().map(|m| m.len() as u64)
}

/// 把程序里所有落盘的状态 / 缓存摊开给调试窗口看。
///
/// 排查「为什么列表里没有作者」「为什么标签不对」这类问题时，第一件事就是确认
/// 到底是哪个文件在起作用、它多大、多久没更新了。这些都是本地文件，读一遍几百毫秒。
#[tauri::command]
pub fn debug_caches(app: AppHandle, state: State<'_, AppState>) -> AppResult<CacheReport> {
    let settings = state.settings()?;
    let config_dir = crate::portable::config_dir(&app);
    let ctx = libraries::open(&settings, None).ok();
    let lib_state = ctx.as_ref().map(|c| crate::mods_meta::state_dir(&c.mods_dir));

    let mut items: Vec<CacheItem> = Vec::new();
    let mut probe = |key: &str,
                     label: &str,
                     note: &str,
                     path: Option<PathBuf>,
                     keys: &[&str]| {
        let Some(path) = path else { return };
        let meta = std::fs::metadata(&path).ok();
        let exists = meta.is_some();
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let mtime = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        let parsed = if exists && !keys.is_empty() {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| {
                    serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).ok()
                })
        } else {
            None
        };
        let entries = parsed.as_ref().and_then(|v| json_len(v, keys));
        // 带 `version` 字段的文件（扫描缓存）顺手把版本号报出来：它决定老缓存整不整体作废
        let extra = parsed
            .as_ref()
            .and_then(|v| v.get("version"))
            .and_then(|v| v.as_u64())
            .map(|v| format!("v{v}"))
            .unwrap_or_default();

        items.push(CacheItem {
            key: key.to_string(),
            label: label.to_string(),
            note: note.to_string(),
            path: path.display().to_string(),
            exists,
            size,
            mtime,
            entries,
            extra,
        });
    };

    probe(
        "settings",
        "设置",
        "外观、安装方式、代理、库列表——这个丢了才是真的丢",
        Some(config_dir.join("settings.json")),
        &[],
    );
    probe(
        "downloads",
        "下载记录",
        "任务列表与历史（进度不写盘，重启未完成的标记为已取消）",
        Some(config_dir.join("downloads.json")),
        &["tasks"],
    );
    probe(
        "authors",
        "作者昵称",
        "作者 SteamID64 → 昵称，工坊网页抓到后存这里",
        lib_state.as_ref().map(|d| d.join("author-cache.json")),
        &["authors"],
    );
    probe(
        "folder-state",
        "启用状态",
        "自建库的「哪个 MOD 勾上了」，游戏库看 addonlist.txt",
        lib_state.as_ref().map(|d| d.join("state.json")),
        &["enabled"],
    );
    probe(
        "order",
        "加载顺序",
        "每个 MOD 排第几位（越靠前越优先）；其余元数据都在各 MOD 自己的 meta.json 里",
        lib_state.as_ref().map(|d| d.join("order.json")),
        &["order"],
    );
    probe(
        "scan",
        "扫描缓存",
        "每个 vpk 的解析结果（文件数、addoninfo、内容标签），文件没变就直接复用",
        lib_state.as_ref().map(|d| d.join("scan-cache.json")),
        &["entries"],
    );
    probe(
        "path-index",
        "路径冲突索引",
        "包内路径 → 占用它的 MOD，用来算覆盖关系",
        lib_state.as_ref().map(|d| d.join("path-index.json")),
        &["mods"],
    );
    probe(
        "lists",
        "应用清单",
        "清单本身和清单里的条目",
        lib_state.as_ref().map(|d| d.join("lists.json")),
        &["lists"],
    );
    probe(
        "groups",
        "多版本合集",
        "同一个 MOD 的不同版本之间的从属关系",
        lib_state.as_ref().map(|d| d.join("groups.json")),
        &["groups"],
    );

    let memory = vec![
        MemoryCache {
            label: "作者昵称表".into(),
            value: format!("{} 条（上面那个文件的常驻副本）", crate::authors::all().len()),
        },
        MemoryCache {
            label: "工坊网页简介".into(),
            value: format!("{} 条（10 分钟过期，最多 64 条）", workshop::desc_cache_len()),
        },
        MemoryCache {
            label: "后台日志".into(),
            value: format!("{} / {} 条（环形缓冲）", logs::count(), logs::capacity()),
        },
    ];

    let total_size = items.iter().filter(|i| i.exists).map(|i| i.size).sum();
    Ok(CacheReport {
        library: ctx
            .as_ref()
            .map(|c| c.entry.name.clone())
            .unwrap_or_else(|| "（还没有库）".to_string()),
        library_dir: ctx
            .as_ref()
            .map(|c| c.mods_dir.display().to_string())
            .unwrap_or_default(),
        config_dir: config_dir.display().to_string(),
        total_size,
        items,
        memory,
    })
}

/// 测试 Steam 接口连通性（用于验证代理是否生效）。
#[tauri::command]
pub async fn network_probe(state: State<'_, AppState>) -> AppResult<workshop::ProbeResult> {
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || workshop::probe(&settings))
        .await
        .map_err(|e| AppError::other(format!("探测任务异常: {e}")))
}

#[tauri::command]
pub fn app_info(app: AppHandle) -> AppResult<serde_json::Value> {
    let cfg = app.config();
    Ok(serde_json::json!({
        "name": cfg.product_name.clone(),
        "version": app.package_info().version.to_string(),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
    }))
}

/* ---------------- 窗口与退出 ---------------- */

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

/// 用户在「还有下载没跑完」的确认框里选了「仍然退出」。
///
/// 直接退，不再问第二次：能走到这个命令，说明前端已经确认过一遍。
#[tauri::command]
pub fn app_quit(app: AppHandle) {
    crate::tray::exit(&app);
}

/* ---------------- 界面偏好 ---------------- */

/// 保存界面偏好（标签语言 / 标签来源 / 正文语言 / 服务器区域 / 服务器分页大小）。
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
    })
}

/// 「补全工坊信息」的中止开关：几千条的长循环里每处理一条看一次。
///
/// 只置位不杀线程——手上那条 `workshop::fetch` 有 12 秒超时，等它自己回来
/// 比强行打断安全（半截写进 meta.json 才是麻烦）。
static BACKFILL_CANCEL: AtomicBool = AtomicBool::new(false);

/// 给「已经下载、但没存标题」的工坊 MOD 补一次标题。
///
/// 早期版本只记了 workshop_id，列表里只能显示 `2396847377.vpk`。
/// 启动后补一遍，之后标题就留在各自 `meta.json` 里了（网络失败就下次再说）。
#[tauri::command]
pub async fn mods_backfill_titles(
    state: State<'_, AppState>,
    library_id: Option<String>,
) -> AppResult<usize> {
    let settings = state.settings()?;
    // 界面选「原文」时不必为了中文标题把整库网页再抓一遍
    let want_cn = settings.mod_text_lang != "original";
    tauri::async_runtime::spawn_blocking(move || -> AppResult<usize> {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        // 待补清单直接从各自 `meta.json` 判断：库级那份只剩加载顺序了。
        // 平铺的 vpk 没有自己的 meta.json（写下去等于全库共用一份），补了也没处存。
        let (mods, _) = scan_library(&ctx);
        let pending: Vec<(String, String)> = mods
            .into_iter()
            .filter_map(|m| {
                let id = m.workshop_id.clone()?;
                let abs = ctx.mods_dir.join(&m.file_name);
                if abs
                    .parent()
                    .is_some_and(|dir| addons::is_shared_addons_dir(dir, &ctx.mods_dir))
                {
                    return None;
                }
                let meta = addons::read_folder_meta(&abs).unwrap_or_default();
                let missing = meta.title.is_none()
                    || meta.published_at.unwrap_or(0) == 0
                    || meta.description.is_none()
                    || meta.tags.is_empty()
                    // 空串表示「抓过、页面确实没有中文标题」，不算缺
                    || (want_cn && meta.cn_title.is_none());
                missing.then_some((m.file_name, id))
            })
            .collect();
        if pending.is_empty() {
            return Ok(0);
        }
        // 新一轮开始，清掉上次留下的中止标记
        BACKFILL_CANCEL.store(false, Ordering::Relaxed);
        logs::info("mods", format!("{} 个工坊 MOD 缺标题/发布时间，开始补", pending.len()));
        let mut filled = 0usize;
        let mut touched = 0usize;
        for (name, id) in pending {
            // 一条要打两三次网络，几千条就是几小时：每处理一条看一眼要不要收手。
            // 中止时已经写进 meta.json 的那部分不受影响，只跳过剩下的。
            if BACKFILL_CANCEL.load(Ordering::Relaxed) {
                logs::info(
                    "mods",
                    format!("补全已中止：本轮处理 {touched} 个，剩下的下次启动再补"),
                );
                break;
            }
            match workshop::fetch(&id, &settings, None) {
                Ok(item) => {
                    if !item.title.trim().is_empty() {
                        filled += 1;
                    }
                    // 全部写进 MOD 自己的 meta.json：作者存 SteamID64，其余接口字段
                    // （filename / file_size / file_url / preview_url / 订阅收藏浏览数）
                    // 一并补上
                    let abs = ctx.mods_dir.join(&name);
                    let mut folder = addons::read_folder_meta(&abs).unwrap_or_default();
                    folder.fill_workshop(&item);
                    // 「抓过、页面没有中文标题」也记一笔（空串），省得下次
                    // 打开详情又抓一次网页——`finish_entry` 不把空串当标题。
                    if want_cn && item.page_ok && folder.cn_title.is_none() {
                        folder.cn_title = Some(String::new());
                    }
                    if let Err(err) = addons::write_folder_meta(&abs, &folder) {
                        logs::warn("mods", format!("写 {name} 的 meta.json 失败：{err}"));
                    }
                    touched += 1;
                }
                // 没网/被限流就跳过，不影响其它 MOD
                Err(err) => logs::warn("mods", format!("补标题失败 {name} · {err}")),
            }
        }
        if touched > 0 {
            logs::info(
                "mods",
                format!("已补 {touched} 个 MOD 的工坊信息（其中 {filled} 个补到标题）"),
            );
        }
        // 返回「补到内容的条数」而不是只算标题：早期版本最常缺的是标签，
        // 只报标题数会让前端以为什么都没补、连重扫都不做。
        Ok(touched)
    })
    .await
    .map_err(|e| AppError::other(format!("补工坊信息任务异常: {e}")))?
}

/// 中止正在跑的「补全工坊信息」任务（当前这一条处理完就停）。
///
/// 关掉「启动时自动补全」时前端顺手调一次，否则用户得等这一趟跑完才生效。
#[tauri::command]
pub fn mods_backfill_stop() -> bool {
    BACKFILL_CANCEL.store(true, Ordering::Relaxed);
    logs::info("mods", "收到中止请求：当前这条处理完就停");
    true
}

/// 展开合集时按需补成员的中文标题。
///
/// 老版本下载只存了原文标题，`meta.json` 里 `cnTitle` 是 `null`，列表切到
/// 「中文」时同一个合集里只有补过的那几个显示中文，看着就像坏了。
///
/// 这里只抓**工坊网页**（`page_desc`，固定简体中文页）拿标题和简介，
/// 不打接口、不解析评分截图，比整套 `item_meta` 轻；补过的（`cn_title`
/// 有值，包括「抓过但页面没有中文」的空串）直接跳过，不会每次展开都联网。
#[tauri::command]
pub async fn mods_cn_titles_fill(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_names: Vec<String>,
) -> AppResult<usize> {
    let settings = state.settings()?;
    // 界面选「原文」时这份中文标题用不上，别白白去抓
    if settings.mod_text_lang == "original" {
        return Ok(0);
    }
    tauri::async_runtime::spawn_blocking(move || -> AppResult<usize> {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        let mut filled = 0usize;
        for file in &file_names {
            let Ok(abs) = addons::resolve_inside(&ctx.mods_dir, file) else {
                continue;
            };
            // 平铺的 vpk 没有自己的 meta.json，中文标题没处存，跳过
            if abs
                .parent()
                .is_some_and(|dir| addons::is_shared_addons_dir(dir, &ctx.mods_dir))
            {
                continue;
            }
            let mut folder = addons::read_folder_meta(&abs).unwrap_or_default();
            // 记过就不再联网（空串 = 抓过、页面没有中文标题）
            if folder.cn_title.is_some() {
                continue;
            }
            let Some(id) = folder
                .workshop_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
            else {
                continue;
            };
            // 抓不到页面（断网 / 代理不通）就跳过，不写标记，下次展开再试
            let Some(page) = workshop::page_desc(&id, &settings) else {
                continue;
            };
            folder.cn_title = Some(page.title.as_deref().unwrap_or("").trim().to_string());
            // 顺手把中文简介也留下：同一页带回来的，不额外花一次请求
            if folder.desc.as_deref().unwrap_or("").trim().is_empty()
                && !page.description.trim().is_empty()
            {
                folder.desc = Some(page.description.clone());
                folder.desc_segs = page.segments.clone();
                folder.desc_at = Some(addons::now_millis());
            }
            if let Err(err) = addons::write_folder_meta(&abs, &folder) {
                logs::warn("mods", format!("写 {file} 的 meta.json 失败：{err}"));
            }
            filled += 1;
        }
        if filled > 0 {
            logs::info("mods", format!("已补 {filled} 个 MOD 的中文标题"));
        }
        Ok(filled)
    })
    .await
    .map_err(|e| AppError::other(format!("补中文标题任务异常: {e}")))?
}

/* ---------------- 单个 MOD 的工坊元数据 ---------------- */
/// 重新解析某个已入库的工坊 MOD，把接口原样字段写回它自己的 `meta.json`。
///
/// 详情面板打开时静默调一次。**已经补过就不再联网**（`filename` / `file_size` /
/// `subscriptions` 都有值直接返回 `None`），所以不会每开一次面板打一次接口。
///
/// 只处理「放在自己文件夹里」的 MOD：游戏库是平铺的，写进去会让所有 MOD 共用一个
/// `meta.json`。
#[tauri::command]
pub async fn mod_workshop_refresh(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<Option<addons::FolderMeta>> {
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || -> AppResult<Option<addons::FolderMeta>> {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        let abs = ctx.mods_dir.join(&file_name);
        // `workshop/` 是所有工坊物品共用的，也别往里写
        let own_folder = abs
            .parent()
            .is_some_and(|dir| !addons::is_shared_addons_dir(dir, &ctx.mods_dir));
        if !own_folder {
            return Ok(None);
        }
        let mut meta = addons::read_folder_meta(&abs).unwrap_or_default();
        let Some(id) = meta.workshop_id.clone().filter(|s| !s.trim().is_empty()) else {
            return Ok(None);
        };
        // 一套齐全就说明补过了；缺任何一项才去请求（旧版本写下的 meta.json 都没有）。
        // 中文标题也算一项：老 MOD 的 meta.json 里那一项是 `null`，不补的话列表
        // 切到「中文」也只有一半能显示中文。
        let want_cn = settings.mod_text_lang != "original";
        if meta.filename.is_some()
            && meta.file_size.is_some()
            && meta.subscriptions.is_some()
            && (!want_cn || meta.cn_title.is_some())
        {
            return Ok(None);
        }
        let item = workshop::item_meta(&id, &settings)?;
        meta.fill_workshop(&item);
        // 页面抓到了但没有中文标题：写个空串当「补过」的标记（`finish_entry` 只认
        // 非空值，不影响界面），否则每开一次详情面板都要再抓一次网页。
        if want_cn && item.page_ok && meta.cn_title.is_none() {
            meta.cn_title = Some(String::new());
        }
        addons::write_folder_meta(&abs, &meta)?;
        logs::info("mods", format!("已补 {file_name} 的工坊字段（作者 {id}）"));
        Ok(Some(meta))
    })
    .await
    .map_err(|e| AppError::other(format!("解析工坊元数据任务异常: {e}")))?
}

/* ---------------- 校验单个 MOD ---------------- */

/// 「校验」的结果：查工坊 → 检查更新 → 比对封面 → 解析包 → 算 sha1 → 写 meta.json。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyReport {
    pub file: String,
    /// 界面上该显示的名字（自定义名 > 工坊标题 > addoninfo 标题）
    pub title: String,
    pub workshop_id: Option<String>,
    /// 本地 vpk 的实际字节数
    pub local_size: u64,
    /// 这次重新算出来的 sha1
    pub sha1: Option<String>,
    /// 之前缓存的 sha1（内容被换过才有意义）
    pub prev_sha1: Option<String>,
    /// 本地内容和上次算哈希时不一样（被手动覆盖过 / 换了文件）
    pub content_changed: bool,
    /// 工坊最新 `time_updated`（毫秒），0 = 没查到
    pub remote_updated: u64,
    /// 之前记录的版本基线
    pub known_updated: Option<u64>,
    /// 工坊上有比本地新的版本
    pub newer: bool,
    /// 有新版并且**这次已经下完落盘**（后面的解析/sha1 都跑在新文件上）
    pub updated: bool,
    /// 新版已进下载队列（没能等到它下完时看这个）
    pub queued: bool,
    /// 本地 vpk 解析失败的原因
    pub parse_error: Option<String>,
    /// 这次解包记录下来的包内路径数（写进 meta.json 的 `files`）
    pub file_count: usize,
    /// 封面这次有变化（缺的补下了，或和工坊那张不一样换掉了）
    pub cover_filled: bool,
    /// 补充说明（跳过版本检查、基线已记录、下载没下成 …）
    pub note: Option<String>,
}

/// 「校验」时本地版本与工坊版本的四种结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VersionVerdict {
    /// 接口没查到（没网 / 不是工坊物品），版本无从判断
    Unknown,
    /// 第一次校验：只记基线，不算新版
    Baseline,
    /// 本地这份就是最新
    Latest,
    /// 工坊上有更新的版本
    Newer,
}

/// 比对「本地基线」和「工坊现值」。
///
/// 基线是**本地这份对应工坊哪一版**，不是「上次检查到哪一版」。所以：
/// - 没有基线 → 只记下来（没法判断本地新旧，宁可少报一次）；
/// - 工坊比基线新 → 有新版（此时**不能**把基线推进到现值，要等新版真落盘）；
/// - 工坊不比基线新 → 已是最新（作者回滚版本也算）。
fn version_verdict(known: Option<u64>, remote: u64) -> VersionVerdict {
    if remote == 0 {
        return VersionVerdict::Unknown;
    }
    match known.filter(|v| *v > 0) {
        None => VersionVerdict::Baseline,
        Some(base) if remote > base => VersionVerdict::Newer,
        _ => VersionVerdict::Latest,
    }
}

/// 等「有新版」那条下载任务收尾，返回它落盘的文件（相对库根）。
///
/// 校验后面几步必须跑在**更新后的文件**上：先算 sha1 再让下载器把文件换掉，
/// 记下来的指纹和包内路径当场就是过期的。所以这里一直等着，并把下载百分比接进
/// 这个阶段的进度——几十秒到几分钟的等待，条要是不动看起来就是卡死。
///
/// 失败/取消/超时都只返回原因，由调用方决定「按旧文件继续校验」：
/// 下载失败时库里那份旧文件是完好的，没有理由连它的 sha1 都不给。
fn wait_download(
    app: &AppHandle,
    key: &str,
    bar: &mut crate::one_verify::Tracker<'_>,
) -> Result<Vec<String>, String> {
    use std::time::{Duration, Instant};

    /// 队列里可能还排着别的任务，加上跨境线路慢，留足十分钟
    const LIMIT: Duration = Duration::from_secs(600);
    /// 轮询间隔：下载本身有 100ms 级的进度回调，这里只是隔一层队列读状态
    const POLL: Duration = Duration::from_millis(300);

    let state = app.state::<AppState>();
    let started = Instant::now();
    loop {
        let Some(task) = state.downloads.get(key) else {
            return Err("下载任务从队列里消失了".into());
        };
        match task.status.as_str() {
            "done" => return Ok(task.files),
            "error" => return Err(task.error.unwrap_or_else(|| "下载失败".into())),
            "canceled" => return Err("下载被取消".into()),
            _ => {}
        }
        if started.elapsed() >= LIMIT {
            return Err("等了十分钟还没下完（可以稍后在下载列表里看进度）".into());
        }
        bar.sub(task.percent / 100.0);
        // 暂停也继续等：用户可能马上点继续，这时把浮层撤掉反而让人以为校验完了
        bar.note(&if task.status == "paused" {
            "新版下载已暂停，等继续…".to_string()
        } else if task.message.trim().is_empty() {
            format!("新版下载中 {}%", task.percent.round() as i64)
        } else {
            format!("{}（{}%）", task.message.trim(), task.percent.round() as i64)
        });
        std::thread::sleep(POLL);
    }
}

/// 校验一个 MOD：查工坊 → 检查更新（要下新版就等下完）→ 比对封面 →
/// 解析包结构 → 算 sha1 → 全部成功后写 meta.json。
///
/// 顺序是**为了一致性**排的，不能随便调：解析包和算 sha1 必须排在检查更新之后，
/// 否则读的是马上要被下载器替换掉的旧文件，算出来的指纹隔一分钟就过期。
/// 每一步之间没有依赖的都并发了——工坊接口和网页简介同时发，封面下载和版本比对
/// 同时跑，整个流程的网络等待只花了「最慢那一条」的时间，而不是相加。
///
/// `steps` 决定这一次做哪几件事（全库校验的小窗口里勾的）；不传＝全做。
/// 关掉的项会退回「不动 meta 里对应字段」，而不是写空值——否则一次「只算 sha1」
/// 就会把标题、标签、内容标签全抹掉。
///
/// 和「检查更新」的区别：那个是全库批量、只打接口不落地；这个是一次一个，
/// 把「本地这份到底是什么」和「工坊上现在是什么」对齐到同一份记录里——
/// 文件坏了、被手动替换过、`meta.json` 缺字段，都能在这一步暴露出来。
#[tauri::command]
pub async fn mod_verify(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
    steps: Option<crate::verify_job::VerifySteps>,
) -> AppResult<VerifyReport> {
    let steps = steps.unwrap_or_default();
    let settings = state.settings()?;
    // 「是不是单独校验这一条」。全库校验（`verify_job`）会逐条调这个函数，
    // 那个场景下有两件事必须退化：
    // ① 浮层不推事件——那边已经在按条数报进度，这里再刷 4900 次纯属噪声；
    // ② **不等下载**——几千条里但凡有几条更新，挨个等下载会把整库校验拖成几小时，
    //    所以全库模式下只入队、校验仍跑本地现有文件（下载器随后替换）。
    let single = !state.verify.is_running();
    let progress_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> AppResult<VerifyReport> {
        let mut bar = crate::one_verify::Tracker::new(&progress_app, &file_name, "", single);
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        let mut path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
        if !path.is_file() {
            return Err(AppError::other(format!("找不到文件：{file_name}")));
        }

        // 有自己的文件夹才写 meta.json——游戏库是平铺的（`workshop/` 也是共用的），
        // 写进去会让所有 MOD 共用一个文件（和 `mod_workshop_refresh` 一个规矩）
        let own_folder = path
            .parent()
            .is_some_and(|dir| !addons::is_shared_addons_dir(dir, &ctx.mods_dir));
        let mut folder = if own_folder {
            addons::read_folder_meta(&path).unwrap_or_default()
        } else {
            addons::FolderMeta::default()
        };
        let mut notes: Vec<String> = Vec::new();

        // 工坊 id / 版本基线都在这一个 MOD 自己的 meta.json 里
        let workshop_id = folder
            .workshop_id
            .clone()
            .filter(|s| !s.trim().is_empty());
        let known = folder.workshop_updated.filter(|v| *v > 0);
        // 上次记录的预览图地址：③ 靠它判断「图有没有换」，省掉一次跨境请求。
        // 必须在 ② 之前读——`refresh_workshop` 会把 folder 里的地址刷成新值
        let known_preview = folder.preview_url.clone().filter(|u| !u.trim().is_empty());

        let mut report = VerifyReport {
            file: file_name.clone(),
            title: String::new(),
            workshop_id: workshop_id.clone(),
            local_size: 0,
            sha1: None,
            prev_sha1: None,
            content_changed: false,
            remote_updated: 0,
            known_updated: known,
            newer: false,
            updated: false,
            queued: false,
            parse_error: None,
            file_count: 0,
            cover_filled: false,
            note: None,
        };

        /* ① 查工坊：接口 + 网页中文简介，两条请求并发发出去 */
        bar.step("workshop");
        let mut desc = None;
        let mut item = if !steps.workshop {
            notes.push("跳过工坊数据（标题/标签/简介保持原样）".into());
            None
        } else {
            match workshop_id.as_deref() {
                None => {
                    notes.push("不是工坊来源，跳过版本检查".into());
                    None
                }
                Some(id) => {
                    // 一条打接口（版本/统计/直链），一条抓网页（中文标题简介）。
                    // 两个域名、互不依赖，串着发等于白等一个完整往返。
                    // `item_api` 不抓页面：昵称由下面网页那份补，别把同一页抓两遍
                    let (item, page) = std::thread::scope(|scope| {
                        let api = scope.spawn(|| workshop::item_api(id, &settings));
                        let page = scope.spawn(|| workshop::page_desc(id, &settings));
                        (
                            api.join()
                                .unwrap_or_else(|_| Err(AppError::other("工坊接口线程异常"))),
                            page.join().ok().flatten(),
                        )
                    });
                    desc = page;
                    match item {
                        Ok(it) => Some(it),
                        // 没网 / 被限流：后面几步照做，只是没有版本信息
                        Err(err) => {
                            notes.push(format!("工坊接口没查到：{err}"));
                            None
                        }
                    }
                }
            }
        };
        // 接口那份没带昵称（`item_api` 只查本地缓存），用网页抓到的补上
        if let (Some(it), Some(page)) = (item.as_mut(), desc.as_ref()) {
            if it.author_name.as_deref().unwrap_or("").trim().is_empty() {
                it.author_name = page.author_name.clone();
            }
        }

        /* ② 用工坊最新数据刷新 meta（标题、统计、直链、简介都跟着变） */
        if let Some(it) = &item {
            folder.refresh_workshop(it);
            report.remote_updated = it.time_updated;
        }
        // 网页那份是简体中文文案（接口给的是作者原文）。标题写 `cnTitle`，简介写
        // `desc`，接口原文继续留在 `description` / `workshopDescription` 里——两份
        // 并存，界面按设置挑。校验本来就要抓这一页，顺手补齐，省得用户再点
        // 「重新获取」；老 MOD 的这两个字段原本是 `null`。
        if let Some(page) = &desc {
            match page.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                Some(title) => folder.cn_title = Some(title.to_string()),
                // 页面抓到了但没有中文标题：记空串当「补过」标记，下次别再当成
                // 「没补过」重来一遍（`finish_entry` 不把空串当标题）
                None if folder.cn_title.is_none() => folder.cn_title = Some(String::new()),
                None => {}
            }
            let text = page.description.trim();
            if !text.is_empty() {
                folder.desc = Some(text.to_string());
                folder.desc_segs = page.segments.clone();
                folder.desc_at = Some(addons::now_millis());
            }
        }

        // 显示用的标题：自定义名最优先，其次工坊标题，最后才轮到 vpk 里的
        // （此时包还没解析，解析完会再用 addoninfo 里的标题更正一次）
        report.title = folder
            .custom_title
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                item.as_ref()
                    .map(|i| i.title.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| folder.title.clone().filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| file_name.clone());
        bar.rename(&report.title);

        /* ③ 版本比对（纯本地）+ 封面同步（网络）：互不依赖，并行跑 */
        let cover_url = item
            .as_ref()
            .and_then(|i| i.preview_url.clone())
            .or_else(|| folder.preview_url.clone())
            .filter(|u| !u.trim().is_empty());
        // 命名用的 id：工坊 id 最准，本地 MOD 就退回 vpk 文件名（库内也只有它算身份）
        let cover_stem = workshop_id
            .clone()
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let cover_dir = path
            .parent()
            .unwrap_or(ctx.mods_dir.as_path())
            .to_path_buf();

        let mut cover_sync: Option<workshop::CoverSync> = None;
        let mut updated_files: Option<Vec<String>> = None;
        let mut dl_error: Option<String> = None;
        // 全库校验模式下攒着，等这一条校验跑完再入队（见函数末尾）
        let mut deferred: Option<downloads::DownloadTask> = None;

        std::thread::scope(|scope| {
            // 封面抓原图要一次网络往返，版本比对只是两个数字比大小：
            // 把封面丢到旁边线程去，主线程该等下载等下载。
            // 地址没变时 `sync_cover` 直接返回，连请求都不发
            let cover_job = match (&cover_url, workshop_id.is_some(), steps.cover) {
                (Some(url), true, true) => {
                    let settings_ref: &Settings = &settings;
                    let dir_ref: &Path = cover_dir.as_path();
                    let stem_ref: &str = cover_stem.as_str();
                    let known_ref: Option<&str> = known_preview.as_deref();
                    Some(scope.spawn(move || {
                        workshop::sync_cover(settings_ref, url, known_ref, dir_ref, stem_ref)
                    }))
                }
                _ => None,
            };

            bar.step("version");
            // 基线是「本地这份对应工坊哪一版」，所以：
            // 第一次校验只记基线；发现新版**先不推进**——要等它真的落盘
            if !steps.version {
                notes.push("跳过版本比对（没勾这一项）".into());
            } else {
                match version_verdict(known, report.remote_updated) {
                    VersionVerdict::Unknown | VersionVerdict::Latest => {}
                    VersionVerdict::Baseline => {
                        folder.workshop_updated = Some(report.remote_updated);
                        notes.push("第一次校验，已把当前版本记为基线".into());
                    }
                    VersionVerdict::Newer => {
                        report.newer = true;
                        if let Some(id) = workshop_id.clone() {
                            let mut next =
                                downloads::DownloadTask::new(&id, &ctx.entry.id, &ctx.entry.name);
                            // 旧版留档：下载器落盘前会把 `<id>.vpk` 改名成 `<id>_v1.vpk`
                            next.keep_old = true;
                            next.title = report.title.clone();
                            if let Some(thumb) = item.as_ref().and_then(|i| i.preview_url.clone()) {
                                next.thumb = Some(thumb);
                            }
                            // 全库校验：先攒着，等这一条校验完再入队。边校验边让下载器
                            // 换文件，Windows 上删除被占用的 vpk 会直接失败
                            if !single {
                                deferred = Some(next);
                            } else {
                                match downloads::enqueue(&progress_app, next) {
                                    Ok(res) => {
                                        report.queued = true;
                                        // 就地等它下完：④⑤ 两步读的必须是新文件
                                        match wait_download(&progress_app, &res.task.key, &mut bar)
                                        {
                                            Ok(files) => updated_files = Some(files),
                                            Err(msg) => dl_error = Some(msg),
                                        }
                                    }
                                    Err(err) => dl_error = Some(format!("加入下载失败：{err}")),
                                }
                            }
                        }
                    }
                }
            }

            // 封面线程从进 scope 就在跑了；这里才开始报阶段名，是因为等它的时间
            // 该算在「比对封面」上——算在「检查更新」上会让人以为是工坊接口卡了
            bar.step("cover");
            if let Some(job) = cover_job {
                cover_sync = job.join().ok();
            }
        });

        // 新版真落了盘：基线跟着推进（本地这份**就是**新版了），旧的分析缓存作废
        if let Some(files) = &updated_files {
            report.updated = true;
            folder.workshop_updated = Some(report.remote_updated);
            // `folder` 马上要写进 meta.json：旧分析是按上一版内容算的，别带过去
            folder.analysis = None;
            folder.analysis_size = None;
            folder.analysis_mtime = None;
            if let Some(rel) = files.first() {
                // 自建库按 `<id>/` 存放，换版本后落盘位置可能和原来那份不一样
                if rel != &file_name {
                    if let Ok(next) = addons::resolve_inside(&ctx.mods_dir, rel) {
                        if next.is_file() {
                            notes.push(format!("新版落盘为 {rel}"));
                            path = next;
                        }
                    }
                }
            }
        }
        if let Some(err) = dl_error {
            notes.push(format!("新版没下成：{err}；这次仍按本地现有文件校验"));
        }

        /* ④ 封面：地址变过才真去比字节，一样就沿用本地那张 */
        if !steps.cover {
            // 不碰 `folder.cover`：一次「只算 sha1」不该把已经记下的封面文件名抹掉
            notes.push("跳过封面（保持 meta 里原来的记录）".into());
        } else {
            match cover_sync {
                Some(workshop::CoverSync::Kept(name)) => folder.cover = Some(name),
                Some(workshop::CoverSync::Updated(name)) => {
                    notes.push(format!("封面已换成工坊原图：{name}"));
                    folder.cover = Some(name);
                    report.cover_filled = true;
                }
                Some(workshop::CoverSync::Missing) => {
                    // 本地本来就没有、这次也没下到：封面保持空着，别凭空写个文件名进去
                    folder.cover = None;
                    notes.push("封面没下下来（可能没预览图或网络不通）".into());
                }
                // 不是工坊来源 / 没有预览图地址：只校准 meta 里记的文件名，不联网
                Some(workshop::CoverSync::Unavailable) | None => {
                    match addons::cover_path(&path)
                        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    {
                        Some(name) => folder.cover = Some(name),
                        None => {
                            folder.cover = None;
                            if workshop_id.is_some() {
                                notes.push("封面缺失，也没有可用的预览图地址".into());
                            }
                        }
                    }
                }
            }
        }

        /* ⑤ 解析包结构 + 整理包内路径：只开一次 vpk，两样都从这棵树里拿 */
        bar.step("open");
        report.prev_sha1 = folder.sha1.clone().filter(|s| !s.is_empty());
        let entry = if !steps.paths {
            // 不解析包：体积和修改时间还是要有（sha1 的失效基线靠它），
            // 但 `folder.files` / `file_count` / 内容标签一律不碰
            let entry = addons::load_mod(&file_name, &path, &ctx.enabled);
            report.local_size = entry.size_bytes;
            bar.rename(&entry.title);
            bar.step("files");
            notes.push("跳过包结构解析（包内路径、内容标签保持原样）".into());
            entry
        } else {
            match crate::l4d2::vpk::VpkArchive::open(&path) {
                Ok(vpk) => {
                    let entry = addons::load_mod_with_vpk(&file_name, &path, &ctx.enabled, &vpk);
                    report.parse_error = entry.parse_error.clone();
                    report.local_size = entry.size_bytes;
                    bar.rename(&entry.title);

                    bar.step("files");
                    let mut files: Vec<String> =
                        vpk.entries.iter().map(|e| e.path.clone()).collect();
                    files.sort_unstable();
                    files.dedup();
                    report.file_count = files.len();
                    folder.file_count = Some(files.len());
                    folder.files = files;
                    entry
                }
                Err(err) => {
                    // 打不开也要把体积/修改时间拿到，报告得说清「这份文件坏了」
                    let entry = addons::load_mod(&file_name, &path, &ctx.enabled);
                    report.parse_error = Some(err.to_string());
                    report.local_size = entry.size_bytes;
                    bar.step("files");
                    notes.push(format!("解包失败：{err}"));
                    entry
                }
            }
        };

        /* ⑥ 算 sha1：整份 vpk 读一遍，是唯一能给出真实逐字节进度的步骤 */
        bar.step("sha1");
        if !steps.sha1 {
            notes.push("跳过 sha1（沿用上次记录的指纹）".into());
        } else {
            match addons::file_sha1_with_progress(&path, |done, total| {
                bar.sub(done as f32 / total as f32);
            }) {
                Ok(hash) => {
                    // 刚更新过的话，「内容和上次不一样」是我们自己造成的，不算异常
                    report.content_changed = !report.updated
                        && matches!(
                            &report.prev_sha1,
                            Some(prev) if !prev.eq_ignore_ascii_case(&hash)
                        );
                    folder.sha1 = Some(hash.clone());
                    folder.sha1_size = Some(entry.size_bytes);
                    folder.sha1_mtime = Some(entry.modified_at);
                    report.sha1 = Some(hash);
                    if report.content_changed {
                        // 内容真换了：缓存的拆包分析属于上一版，留着会误导
                        // （下面统一写盘时那份也会被清掉）
                        folder.analysis = None;
                        folder.analysis_size = None;
                        folder.analysis_mtime = None;
                        notes.push("本地内容和上次记录的 sha1 不一致".into());
                    }
                }
                Err(err) => notes.push(format!("sha1 计算失败：{err}")),
            }
        }

        /* ⑦ 全部走完才落盘：中途哪一步失败，磁盘上还是上一次那份记录 */
        if own_folder {
            // 内容标签一并落盘：校验刚把 vpk 打开过，这里不写的话又得等下一个人来算。
            // 基线用**当前**文件的 size + mtime（第 ⑤ 步刚读过），对不上下次自然重算。
            // 没解析包就别动这几项——`entry.content_tags` 在那种情况下是空的，
            // 照写等于把整库算好的内容标签全抹掉
            if steps.paths {
                folder.content_tags = entry.content_tags.clone();
                folder.content_tags_v = Some(crate::content_tags::VERSION);
                folder.content_tags_size = Some(entry.size_bytes);
                folder.content_tags_mtime = Some(entry.modified_at);
            }
            if let Err(err) = addons::write_folder_meta(&path, &folder) {
                notes.push(format!("写 meta.json 失败：{err}"));
            }
        } else {
            notes.push("游戏库平铺存放，没有自己的 meta.json（sha1 不缓存）".into());
        }

        // 全库校验攒下的新版：到这里本地这份已经读完、meta 也写完了，可以放心交给
        // 下载器去替换文件（它会在落盘前把旧版改名成 `_v1`）
        if let Some(task) = deferred {
            match downloads::enqueue(&progress_app, task) {
                Ok(res) => report.queued = res.created,
                Err(err) => notes.push(format!("加入下载失败：{err}")),
            }
        }

        logs::info(
            "mods",
            format!(
                "校验 {file_name}：sha1 {}，{}",
                report
                    .sha1
                    .as_deref()
                    .map(|h| &h[..h.len().min(8)])
                    .unwrap_or("(未算出)"),
                if report.updated {
                    "已更新到新版"
                } else if report.newer && report.queued {
                    "工坊有新版，已加入下载"
                } else if report.newer {
                    "工坊有新版，没下成"
                } else if report.remote_updated > 0 {
                    "已是最新"
                } else {
                    "无版本信息"
                }
            ),
        );
        report.note = if notes.is_empty() {
            None
        } else {
            Some(notes.join("；"))
        };

        // 浮层关掉之前显示的那句话：只放能一眼看懂的结论，长明细还在 toast 里
        let mut bits: Vec<String> = Vec::new();
        if report.updated {
            bits.push("已更新到最新版".into());
        } else if report.newer {
            bits.push(if report.queued {
                "有新版本，下载没完成".into()
            } else {
                "有新版本".into()
            });
        }
        if let Some(hash) = report.sha1.as_deref() {
            bits.push(format!("sha1 {}", &hash[..hash.len().min(8)]));
        }
        if report.file_count > 0 {
            bits.push(format!("包内 {} 个路径", report.file_count));
        }
        if report.cover_filled {
            bits.push("换了封面".into());
        }
        bar.done(&bits.join(" · "));

        Ok(report)
    })
    .await
    .map_err(|e| AppError::other(format!("校验任务异常: {e}")))?
}

/* ---------------- 包内路径冲突检测（后台任务） ---------------- */

/// 开始一轮冲突检测。传 `list_name` + `files` 就只测这一个清单（按清单内顺序），
/// 都不传则测当前库里所有已启用的 MOD（按加载优先级）。
#[tauri::command]
pub fn conflict_start(
    app: AppHandle,
    library_id: Option<String>,
    list_name: Option<String>,
    files: Option<Vec<String>>,
    selected: Option<Vec<String>>,
) -> AppResult<crate::conflict_job::ConflictJobState> {
    let scope = match (selected, list_name, files) {
        // 列表里勾了几个：只测这几个（顺序由后端按加载优先级重排）
        (Some(picked), _, _) if !picked.is_empty() => {
            crate::conflict_job::Scope::Selection { files: picked }
        }
        (_, Some(name), Some(files)) => crate::conflict_job::Scope::List { name, files },
        _ => crate::conflict_job::Scope::Library,
    };
    crate::conflict_job::start(&app, library_id.as_deref(), scope)
}

/// 上一次（或正在跑的）冲突检测的状态。抽屉打开时先拉一次，补上事件订阅的空窗。
#[tauri::command]
pub fn conflict_state(
    state: State<'_, AppState>,
) -> Option<crate::conflict_job::ConflictJobState> {
    state.conflicts.snapshot()
}

/// 取消冲突检测：读路径的过程中随时停；没读全就不出结论（缺几个包必然少报）。
#[tauri::command]
pub fn conflict_cancel(app: AppHandle, state: State<'_, AppState>) -> bool {
    state.conflicts.cancel(Some(&app))
}

/* ---------------- 全库校验（后台任务） ---------------- */

/// 开始一轮全库校验。真正的循环在 `verify_job` 里跑，这里只负责起手：
/// 清点、逐条校验、逐条推进度，前端在「下载」页看那张卡片。
///
/// `steps` 是界面上那个小窗口里勾的几项；不传＝一整套（右键「校验」的行为）。
#[tauri::command]
pub fn verify_all_start(
    app: AppHandle,
    library_id: Option<String>,
    steps: Option<crate::verify_job::VerifySteps>,
) -> AppResult<crate::verify_job::VerifyJobState> {
    crate::verify_job::start(&app, library_id.as_deref(), steps.unwrap_or_default())
}

/// 上一次（或正在跑的）全库校验的状态。
/// 下载页打开时先拉一次：事件订阅可能晚两帧，光靠推的话首屏会空一块。
#[tauri::command]
pub fn verify_all_state(state: State<'_, AppState>) -> Option<crate::verify_job::VerifyJobState> {
    state.verify.snapshot()
}

/// 取消全库校验：当前这一条跑完就停（中途在读 vpk / 写 meta，硬打断会留半个文件）。
#[tauri::command]
pub fn verify_all_cancel(state: State<'_, AppState>) -> bool {
    state.verify.cancel()
}

/* ---------------- 读单个 MOD 的 meta.json（详情面板展示用） ---------------- */

/// 详情面板要看的「工坊数据」。
///
/// 单独开一个结构而不是直接把 `FolderMeta` 丢过去：那份里还有 `files`（校验时记下的
/// 包内路径清单，几千条），面板只需要条数，整份塞过来纯属浪费带宽。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModMetaView {
    pub workshop_id: Option<String>,
    /// 工坊原文标题（接口语言）
    pub title: Option<String>,
    /// 工坊网页的中文标题；抓不到为 `None`
    pub cn_title: Option<String>,
    /// 作者 SteamID64
    pub author: Option<String>,
    /// 抓取那一刻的昵称快照
    pub author_name: Option<String>,
    pub published_at: Option<u64>,
    pub added_at: Option<u64>,
    pub source_url: Option<String>,
    /// 工坊接口给的 vpk 文件名（可能带作者自己的子目录）
    pub filename: Option<String>,
    pub file_size: Option<u64>,
    pub file_url: Option<String>,
    pub preview_url: Option<String>,
    pub subscriptions: Option<u64>,
    pub favorited: Option<u64>,
    pub lifetime_subscriptions: Option<u64>,
    pub lifetime_favorited: Option<u64>,
    pub views: Option<u64>,
    pub workshop_updated: Option<u64>,
    /// 包内文件数（校验或拆包分析时数出来的；`None` = 这个包还没打开过）
    pub file_count: Option<usize>,
    /// 工坊接口的**原文**简介（作者写什么语言就是什么语言）。
    ///
    /// 和下面 `desc` 是两份不同的东西：这份是接口给的，`desc` 是工坊简体中文
    /// 网页上抓的。详情面板按「标题与简介语言」设置挑，缺一份就回落另一份。
    pub description: Option<String>,
    /// 工坊网页（简体中文）简介：面板直接显示这份，不联网
    pub desc: Option<String>,
    /// 简介的带链接分段版，空表示按 `desc` 平铺
    pub desc_segs: Vec<workshop::DescSeg>,
    /// 抓这份简介的时间（毫秒）
    pub desc_at: Option<u64>,
}

impl ModMetaView {
    fn from_meta(meta: addons::FolderMeta) -> Self {
        // 老数据没有 `fileCount`，但校验时写下的 `files` 清单条数一样准
        let file_count = meta
            .file_count
            .or_else(|| (!meta.files.is_empty()).then_some(meta.files.len()));
        Self {
            workshop_id: meta.workshop_id,
            title: meta.title,
            cn_title: meta.cn_title,
            author: meta.author,
            author_name: meta.author_name,
            published_at: meta.published_at,
            added_at: meta.added_at,
            source_url: meta.source_url,
            filename: meta.filename,
            file_size: meta.file_size,
            file_url: meta.file_url,
            preview_url: meta.preview_url,
            subscriptions: meta.subscriptions,
            favorited: meta.favorited,
            lifetime_subscriptions: meta.lifetime_subscriptions,
            lifetime_favorited: meta.lifetime_favorited,
            views: meta.views,
            workshop_updated: meta.workshop_updated,
            file_count,
            description: meta.description,
            desc: meta.desc,
            desc_segs: meta.desc_segs,
            desc_at: meta.desc_at,
        }
    }
}

/// 读某个 MOD 自己的 `meta.json`：不联网、不改盘，纯读。
///
/// 游戏库平铺的 MOD 没有自己的 meta.json（写进去会让整个库共用一份），返回 `None`。
#[tauri::command]
pub fn mod_meta_read(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<Option<ModMetaView>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
    let shared = path
        .parent()
        .is_some_and(|dir| addons::is_shared_addons_dir(dir, &ctx.mods_dir));
    if shared {
        // 平铺在库根或 `workshop/`（游戏库）：没有自己的 `meta.json`。
        // 游戏库连库级记录都不存了，这里如实返回「没有」。
        return Ok(None);
    }
    let Some(meta) = addons::read_folder_meta(&path) else {
        return Ok(None);
    };
    Ok(Some(ModMetaView::from_meta(meta)))
}

/// 重新去工坊网页抓一次简介，写进 MOD 自己的 `meta.json`，返回刷新后的视图。
///
/// 详情面板只在打开时读本地那份（跨国网络不该卡在每次开面板上），要更新得由用户
/// 点「重新获取」。**无视 10 分钟缓存**：点了这个按钮就是不信手上那份。
///
/// 失败分两种，都原样抛给前端提示：网络不通（多半是代理）、网页里没简介。
#[tauri::command]
pub async fn mod_desc_refresh(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<ModMetaView> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
    if path
        .parent()
        .is_some_and(|dir| addons::is_shared_addons_dir(dir, &ctx.mods_dir))
    {
        return Err(AppError::other(
            "这个 MOD 平铺在共用目录（游戏库），没有自己的 meta.json，简介没处存",
        ));
    }
    let mut meta = addons::read_folder_meta(&path).unwrap_or_default();
    let id = meta
        .workshop_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            // 兜底：下载回来的 vpk 名就是物品 id（`2927231410.vpk`），
            // meta.json 里没写 workshopId 的老数据靠它
            let stem = file_name.rsplit('/').next().unwrap_or(&file_name);
            let stem = stem.strip_suffix(".vpk").unwrap_or(stem).trim();
            (stem.len() >= 6 && stem.bytes().all(|b| b.is_ascii_digit()))
                .then(|| stem.to_string())
        })
        .ok_or_else(|| AppError::other("不是工坊来源的 MOD，网页上没有简介"))?;

    let page = tauri::async_runtime::spawn_blocking(move || workshop::page_desc_fresh(&id, &settings))
        .await
        .map_err(|e| AppError::other(format!("抓取简介的任务异常: {e}")))?
        .ok_or_else(|| AppError::other("网页里没读到简介（可能已下架，或代理不通）"))?;

    if page.description.trim().is_empty() {
        return Err(AppError::other("工坊页面上这段简介是空的"));
    }
    let at = addons::now_millis();
    meta.desc = Some(page.description.clone());
    meta.desc_segs = page.segments.clone();
    meta.desc_at = Some(at);
    // 网页标题写进 `cnTitle`：`title` 保留接口原文，两份各有各的用途
    if let Some(title) = page.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        if meta.cn_title.as_deref().map(str::trim) != Some(title) {
            meta.cn_title = Some(title.to_string());
        }
    }
    // 顺带把昵称补上：这次抓的就是作者那一栏，别再单独请求一遍
    if meta.author_name.as_deref().unwrap_or("").trim().is_empty() {
        if let Some(name) = page.author_name.as_deref().map(str::trim) {
            if !name.is_empty() {
                meta.author_name = Some(name.to_string());
            }
        }
    }
    addons::write_folder_meta(&path, &meta)?;
    Ok(ModMetaView::from_meta(meta))
}

/// 读某个 MOD 自己 `meta.json` 的**原文**。
///
/// 详情面板的「完整信息」要展示的就是这份文件本身：字段名、缺省字段、字段顺序
/// 都以磁盘上那份为准。走 [`mod_meta_read`] 只能拿到归一化后的结构，像
/// `sha1Size` / `sha1Mtime` / 老版本留下的未知键都会丢。
#[tauri::command]
pub fn mod_meta_raw(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<Option<String>> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
    // 平铺在库根的 MOD 没有自己的 meta.json（整个库共用一份，写它等于污染全库）
    if path.parent() == Some(ctx.mods_dir.as_path()) {
        return Ok(None);
    }
    let Some(dir) = path.parent() else {
        return Ok(None);
    };
    match std::fs::read(dir.join("meta.json")) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(_) => Ok(None),
    }
}

/* ---------------- 按最新标准重刷整个库的 meta.json ---------------- */

/// 刷一遍的结果：给用户看的数字，不返回一万条明细。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaNormalizeReport {
    /// 扫到的 MOD 文件夹数
    pub total: usize,
    /// 其中有工坊 id 的（能联网补齐）
    pub with_workshop: usize,
    /// 新建的 `meta.json`
    pub created: usize,
    /// 内容确实变了、重写的
    pub updated: usize,
    /// 本来就是新标准，没动
    pub unchanged: usize,
    /// `author` 从昵称改成 SteamID64 的条数
    pub authors_migrated: usize,
    /// 工坊上查不到（已删除 / 私有 / 没网）
    pub remote_missing: usize,
    /// 前几条失败原因
    pub failed: Vec<String>,
    pub note: Option<String>,
}

/// `author` 里放的是不是 SteamID64。老库里这一栏写的是昵称（`TOG | K1CHWA`）。
///
/// SteamID64 是 17 位，门槛放到 10 位足够区分昵称；但**不能拿它当工坊 id 的判据**——
/// 早期工坊 id 只有 9 位（`200202758`），按 10 位卡会把十几个老 MOD 漏过去。
fn looks_like_steam_id(value: &str) -> bool {
    let v = value.trim();
    v.len() >= 10 && v.chars().all(|c| c.is_ascii_digit())
}

/// 是不是工坊物品 id（纯数字，老 id 有 9 位，新的 10 位）。
fn looks_like_workshop_id(value: &str) -> bool {
    let v = value.trim();
    v.len() >= 6 && v.chars().all(|c| c.is_ascii_digit())
}

/// 把整个库的 `meta.json` 按当前字段标准重刷一遍。
///
/// 做三件事：
/// 1. **格式归一**——用现在的 `FolderMeta` 读进来再写出去，旧版本残留的字段名、
///    顺序、缺失项一次性对齐；
/// 2. **字段补齐**——批量请求工坊接口（一次 100 个，1300 多个 MOD 约 14 个请求），
///    把 `filename` / `fileSize` / 直链 / 订阅收藏访客数这些原样字段填满；
/// 3. **作者迁移**——`author` 改存 SteamID64，老的昵称挪进 `authorName`，
///    一个都不丢。
///
/// 不动本地事实：`cover` / `addedAt` / `sha1*` / `workshopUpdated`（版本基线）
/// 保持原样，缺的才补。内容没变化的不写盘，避免 1300 个文件白刷一遍
/// 让扫描缓存全部失效。
#[tauri::command]
pub async fn mods_meta_normalize(
    app: AppHandle,
    state: State<'_, AppState>,
    library_id: Option<String>,
    // 只处理前 N 个（自测用；正常调用传 null）
    limit: Option<usize>,
) -> AppResult<MetaNormalizeReport> {
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || -> AppResult<MetaNormalizeReport> {
        let started = std::time::Instant::now();
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        if ctx.is_game() {
            return Err(AppError::other(
                "游戏库的 MOD 平铺存放、没有各自的 meta.json，换到自建库再用",
            ));
        }

        // ① 找出「自己文件夹里有 vpk」的 MOD
        struct Target {
            dir: PathBuf,
            vpk: PathBuf,
            /// 文件夹里原有的 meta（没有就是 None）
            meta: Option<addons::FolderMeta>,
            /// 旧文件的原文，用来判断要不要重写
            old_text: String,
            id: Option<String>,
        }

        let mut targets: Vec<Target> = Vec::new();
        for entry in std::fs::read_dir(&ctx.mods_dir)?.flatten() {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let Some(dir_name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if dir_name.starts_with('.') {
                continue;
            }
            let dir = entry.path();
            let mut vpks: Vec<PathBuf> = std::fs::read_dir(&dir)?
                .flatten()
                .filter(|f| f.file_type().map(|t| t.is_file()).unwrap_or(false))
                .map(|f| f.path())
                .filter(|p| {
                    p.extension()
                        .map(|e| e.eq_ignore_ascii_case("vpk"))
                        .unwrap_or(false)
                })
                .collect();
            if vpks.is_empty() {
                continue;
            }
            vpks.sort();
            // 优先用和文件夹同名的那个：`<id>/<id>.vpk`，`_v1` 是旧版留档
            let vpk = vpks
                .iter()
                .find(|p| {
                    p.file_stem().map(|s| s.to_string_lossy().to_string()).as_deref()
                        == Some(dir_name.as_str())
                })
                .cloned()
                .unwrap_or_else(|| vpks[0].clone());

            let meta_path = dir.join("meta.json");
            let old_text = std::fs::read_to_string(&meta_path).unwrap_or_default();
            let meta = addons::read_folder_meta(&vpk);
            // id 来源：文件里的 > 文件夹名 > vpk 名（都是纯数字才算）
            let id = meta
                .as_ref()
                .and_then(|m| m.workshop_id.clone())
                .filter(|s| looks_like_workshop_id(s))
                .or_else(|| looks_like_workshop_id(&dir_name).then(|| dir_name.clone()))
                .or_else(|| {
                    let stem = vpk.file_stem()?.to_string_lossy().to_string();
                    looks_like_workshop_id(&stem).then_some(stem)
                });
            targets.push(Target {
                dir,
                vpk,
                meta,
                old_text,
                id,
            });
        }

        // 自测用：只处理前 N 个（正式调用传 null）。要放在取工坊数据之前，
        // 否则试 5 个也要把 14 批接口全跑一遍。
        let mut targets = targets;
        if let Some(n) = limit {
            targets.truncate(n);
        }

        let total = targets.len();
        let with_workshop = targets.iter().filter(|t| t.id.is_some()).count();
        let _ = app.emit(
            "meta://normalize",
            serde_json::json!({ "phase": "fetch", "done": 0, "total": with_workshop }),
        );

        // ② 批量取工坊数据（一批 100 个）
        let mut items: std::collections::HashMap<String, workshop::WorkshopItem> =
            std::collections::HashMap::new();
        let ids: Vec<String> = targets.iter().filter_map(|t| t.id.clone()).collect();
        let dedup: Vec<String> = {
            let mut seen = std::collections::HashSet::new();
            ids.into_iter().filter(|id| seen.insert(id.clone())).collect()
        };
        for (index, batch) in dedup.chunks(100).enumerate() {
            let list = workshop::items_meta(batch, &settings).map_err(|err| {
                // 第一批就失败说明根本没网（代理不通 / 被限流）。这时候继续刷 1300 个
                // 文件毫无意义——拿不到工坊字段，写下去只是把 schema 重排一遍，
                // 还会把扫描缓存全部作废。宁可整体报错，让用户修好网络再来。
                AppError::other(if index == 0 {
                    format!("工坊接口不通，什么都没改：{err}")
                } else {
                    format!("第 {} 批工坊数据没取到：{err}（已取到的部分照常写入）", index + 1)
                })
            })?;
            for item in list {
                items.insert(item.id.clone(), item);
            }
            let _ = app.emit(
                "meta://normalize",
                serde_json::json!({
                    "phase": "fetch",
                    "done": ((index + 1) * 100).min(dedup.len()),
                    "total": dedup.len(),
                }),
            );
        }
        logs::info(
            "mods",
            format!(
                "meta 重刷：工坊数据 {} 个，用时 {}ms",
                items.len(),
                started.elapsed().as_millis()
            ),
        );

        // ③ 逐个迁移 + 写盘
        let mut report = MetaNormalizeReport {
            total,
            with_workshop,
            created: 0,
            updated: 0,
            unchanged: 0,
            authors_migrated: 0,
            remote_missing: 0,
            failed: Vec::new(),
            note: None,
        };

        let write_total = targets.len();
        let write_started = std::time::Instant::now();

        // 作者昵称一次性抓成本地快照：`authors::name()` 每次要抢全局锁，而启动后的
        // 「补作者」任务也在抢同一把锁（它边抓网页边写盘，这盘写一次要一两秒），
        // 六个写盘线程一起等锁，整批就慢成两秒一个文件。
        let author_names: std::collections::HashMap<String, String> = crate::authors::all()
            .into_iter()
            .map(|entry| (entry.id, entry.name))
            .collect();

        // 一个文件算「一次迁移」，写盘单独拆出来方便丢进线程池
        struct OneResult {
            author_migrated: bool,
            remote_missing: bool,
            unchanged: bool,
            created: bool,
            error: Option<String>,
        }

        let normalize_one = |target: &Target| -> OneResult {
            let existed = !target.old_text.is_empty();
            let mut meta = target.meta.clone().unwrap_or_default();
            let id = target.id.clone();
            let mut author_migrated = false;
            let mut remote_missing = false;

            match id.as_deref().and_then(|id| items.get(id)) {
                Some(item) => {
                    // 老数据：author 里放的是昵称 → 挪进 authorName，空出来给 SteamID64
                    if let Some(old) = meta.author.clone() {
                        let old = old.trim().to_string();
                        if !old.is_empty() && !looks_like_steam_id(&old) {
                            if meta.author_name.as_deref().unwrap_or("").trim().is_empty() {
                                meta.author_name = Some(old);
                            }
                            meta.author = None;
                            author_migrated = true;
                        }
                    }
                    meta.refresh_workshop(item);
                }
                None => {
                    if id.is_some() {
                        remote_missing = true;
                    }
                }
            }

            // 本地兜底：只补空的，绝不覆盖已有值
            if meta.workshop_id.as_deref().unwrap_or("").trim().is_empty() {
                if let Some(id) = &id {
                    meta.workshop_id = Some(id.clone());
                }
            }
            if meta.author_name.as_deref().unwrap_or("").trim().is_empty() {
                if let Some(name) = id
                    .as_deref()
                    .and_then(|id| author_names.get(id))
                    .cloned()
                {
                    meta.author_name = Some(name);
                }
            }
            if meta.source_url.as_deref().unwrap_or("").trim().is_empty() {
                if let Some(id) = &id {
                    meta.source_url = Some(format!(
                        "https://steamcommunity.com/sharedfiles/filedetails/?id={id}"
                    ));
                }
            }
            if meta.cover.is_none() {
                meta.cover = addons::cover_path(&target.vpk)
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
            }
            if meta.added_at.is_none() {
                // 入库时间没有记录时用工龄最接近的替代：vpk 的修改时间
                meta.added_at = std::fs::metadata(&target.vpk)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64);
            }

            let text = match serde_json::to_string_pretty(&meta) {
                Ok(text) => text,
                Err(err) => {
                    return OneResult {
                        author_migrated,
                        remote_missing,
                        unchanged: false,
                        created: false,
                        error: Some(format!(
                            "{}：序列化失败 {err}",
                            target.dir.file_name().unwrap_or_default().to_string_lossy()
                        )),
                    }
                }
            };
            if text == target.old_text {
                return OneResult {
                    author_migrated,
                    remote_missing,
                    unchanged: true,
                    created: false,
                    error: None,
                };
            }
            let outcome = addons::write_folder_meta_in_place(&target.vpk, &meta);
            OneResult {
                author_migrated,
                remote_missing,
                unchanged: false,
                created: !existed,
                error: outcome.err().map(|err| {
                    format!(
                        "{}：{err}",
                        target.dir.file_name().unwrap_or_default().to_string_lossy()
                    )
                }),
            }
        };

        // 每写一个文件的延迟都在 1.5 秒上下（这块盘是 USB 机械盘，加上杀软逐个扫），
        // 1300 多个串行要 40 分钟。延迟为主、带宽为辅，所以多开几路就能成倍缩短。
        const WRITE_WORKERS: usize = 6;
        let cursor = std::sync::atomic::AtomicUsize::new(0);
        // 写盘这一段是六路并发、每个 1.5 秒上下，不报进度的话界面会一直停在 0/N，
        // 看着像卡死。每 50 个报一次，末位补齐一次。
        let written = std::sync::atomic::AtomicUsize::new(0);
        let mut all: Vec<OneResult> = Vec::with_capacity(write_total);
        let _ = app.emit(
            "meta://normalize",
            serde_json::json!({ "phase": "write", "done": 0, "total": write_total }),
        );
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..WRITE_WORKERS.min(write_total.max(1)) {
                handles.push(scope.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let index = cursor.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if index >= write_total {
                            break;
                        }
                        local.push(normalize_one(&targets[index]));
                        let done = written.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        if done % 50 == 0 || done == write_total {
                            let _ = app.emit(
                                "meta://normalize",
                                serde_json::json!({
                                    "phase": "write",
                                    "done": done,
                                    "total": write_total,
                                }),
                            );
                        }
                    }
                    local
                }));
            }
            for handle in handles {
                match handle.join() {
                    Ok(part) => all.extend(part),
                    Err(_) => {}
                }
            }
        });
        for one in all {
            if one.author_migrated {
                report.authors_migrated += 1;
            }
            if one.remote_missing {
                report.remote_missing += 1;
            }
            if let Some(err) = one.error {
                if report.failed.len() < 5 {
                    report.failed.push(err);
                }
            } else if one.unchanged {
                report.unchanged += 1;
            } else if one.created {
                report.created += 1;
            } else {
                report.updated += 1;
            }
        }
        let _ = app.emit(
            "meta://normalize",
            serde_json::json!({ "phase": "write", "done": write_total, "total": write_total }),
        );

        // 失败的前几条单独打出来，否则只剩一个数字，用户没法自己排查
        for line in &report.failed {
            logs::warn("mods", format!("meta 重刷失败：{line}"));
        }
        logs::info(
            "mods",
            format!(
                "meta 重刷：{} 个 MOD（工坊 {}），新建 {}、更新 {}、未变 {}、作者迁移 {}、查不到 {}；写盘 {}ms，总计 {}ms",
                report.total,
                report.with_workshop,
                report.created,
                report.updated,
                report.unchanged,
                report.authors_migrated,
                report.remote_missing,
                write_started.elapsed().as_millis(),
                started.elapsed().as_millis()
            ),
        );
        Ok(report)
    })
    .await
    .map_err(|e| AppError::other(format!("meta 重刷任务异常: {e}")))?
}

/* ---------------- 游戏启动参数 / 启动游戏 ---------------- */

/// 启动参数上限：Steam 那个启动选项框也就这么点地方，再长肯定是粘错了。
const MAX_LAUNCH_OPTIONS: usize = 400;

/// 规范化用户输入的启动参数：换行 / 制表符折成空格，连续空格压成一个，去掉首尾。
///
/// 只折叠空白、**不纠正参数拼写**——Steam 也是原样把这一串交给游戏的，
/// 这里擅自改写会让人误以为自己的参数生效了。
fn normalize_launch_options(raw: &str) -> AppResult<String> {
    let mut out = String::with_capacity(raw.len());
    let mut last_space = false;
    for ch in raw.chars() {
        let ch = if ch.is_whitespace() { ' ' } else { ch };
        if ch == ' ' {
            if last_space || out.is_empty() {
                continue;
            }
            last_space = true;
        } else {
            last_space = false;
        }
        out.push(ch);
    }
    let out = out.trim_end().to_string();
    if out.chars().count() > MAX_LAUNCH_OPTIONS {
        return Err(AppError::other(format!(
            "启动参数太长了（上限 {MAX_LAUNCH_OPTIONS} 个字符）"
        )));
    }
    Ok(out)
}

/// 把启动参数串切成一个个参数，支持用双引号（或单引号）包住带空格的值。
///
/// 和前端 `launch-options.ts::splitArgs` 是同一套规则：预览里看到几个参数，
/// 真正启动时就是几个，不会出现「预览对了、游戏没吃到」这种错位。
fn split_launch_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch.is_whitespace() {
                    if !current.is_empty() {
                        out.push(std::mem::take(&mut current));
                    }
                } else {
                    current.push(ch);
                }
            }
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// 保存游戏启动参数（设置页的输入框与常用参数按钮都落到这里）。空串表示清空。
#[tauri::command]
pub fn launch_options_set(state: State<'_, AppState>, options: String) -> AppResult<Settings> {
    let cleaned = normalize_launch_options(&options)?;
    let saved = state.mutate_settings(|s| s.launch_options = cleaned.clone())?;
    if cleaned.is_empty() {
        logs::info("steam", "已清空游戏启动参数");
    } else {
        logs::info("steam", format!("游戏启动参数已保存：{cleaned}"));
    }
    Ok(saved)
}

/// 把「启动选项」写进 Steam 账号配置（`localconfig.vdf`）。
///
/// 和 `launch_options_set` 不是一回事：那个只改本应用自己的设置文件，
/// 这个改的是 Steam 里那份，Effect 是「从 Steam 客户端启动也带同样的参数」。
/// Steam 必须完全退出，否则它退出时会把内存里的旧值写回去。
#[tauri::command]
pub async fn steam_launch_options_sync(
    options: String,
) -> AppResult<crate::steam_config::SyncReport> {
    // 读进来的是整个 localconfig.vdf（几 MB）再逐行改，别在主线程上做。
    tauri::async_runtime::spawn_blocking(move || crate::steam_config::sync_launch_options(&options))
        .await
        .map_err(|e| AppError::other(format!("同步启动选项异常: {e}")))?
}

/// 一次启动的结果，前端据此说明「走的是哪条路」。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchReport {
    /// `steam` = 走 Steam 协议；`exe` = 直接执行 left4dead2.exe
    pub via: String,
    pub args: Vec<String>,
    /// 退回 Steam 协议时的说明（比如 Steam 没在跑），正常为 `None`
    pub note: Option<String>,
}

/// 启动 L4D2。
///
/// **不管有没有参数，都优先直接执行 `left4dead2.exe`**：走 `steam://rungameid/550`
/// 时 Steam 会把它自己「启动选项」里那串塞进来，用户在应用里清空参数、期望的
/// 就是「一个参数都不带」，所以不能再借 Steam 的手。
///
/// 直接执行这条路要求 Steam 客户端已登录在跑。没填参数时可以退回 Steam 协议
/// （游戏照样能起来，但 Steam 里的启动选项会生效）；带了参数就只能报错，
/// 否则参数会被悄悄丢掉。
#[tauri::command]
pub fn game_launch(state: State<'_, AppState>, options: Option<String>) -> AppResult<LaunchReport> {
    let raw = options.unwrap_or_default();
    let args = split_launch_args(&raw);
    let with_args = !args.is_empty();
    let settings = state.settings()?;

    let Some(dir) = settings.game_dir.clone() else {
        return fallback_or_error(
            args,
            "还没设置游戏目录，没法带参数启动",
            "还没设置游戏目录",
        );
    };
    let exe = Path::new(&dir).join("left4dead2.exe");
    if !exe.is_file() {
        return fallback_or_error(
            args,
            &format!(
                "{} 下没找到 left4dead2.exe，请先在「游戏目录」里重新检测",
                dir
            ),
            "游戏目录里找不到 left4dead2.exe",
        );
    }
    if !steam_client_running() {
        return fallback_or_error(
            args,
            "Steam 客户端没在运行（游戏启动时要连它）。先打开 Steam 并登录，\
             或者改用「复制启动选项」粘贴进 Steam 的启动选项。",
            "Steam 客户端没在运行",
        );
    }

    let mut command = std::process::Command::new(&exe);
    command
        .args(&args)
        .current_dir(Path::new(&dir))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map_err(|err| AppError::other(format!("启动 left4dead2.exe 失败：{err}")))?;
    if with_args {
        logs::info("steam", format!("已带参数启动游戏：{}", args.join(" ")));
    } else {
        logs::info("steam", "已直接启动游戏（未附加参数）");
    }
    Ok(LaunchReport {
        via: "exe".to_string(),
        args,
        note: None,
    })
}

/// 直接执行走不通时的两条路：没参数就退回 Steam 协议（并说明原因），
/// 有参数就报错——**绝不能把参数悄悄吞掉**。
fn fallback_or_error(
    args: Vec<String>,
    error: &str,
    reason: &str,
) -> AppResult<LaunchReport> {
    if !args.is_empty() {
        return Err(AppError::other(error));
    }
    open_external(GAME_URL)?;
    logs::warn("steam", format!("{reason}，无参数启动退回 Steam 协议"));
    Ok(LaunchReport {
        via: "steam".to_string(),
        args,
        note: Some(format!(
            "{reason}，这次交给 Steam 启动：Steam 里配的启动选项会生效"
        )),
    })
}

/// Steam 客户端是否登录在跑（`ActiveProcess\ActiveUser` 是当前登录的账号 id）。
///
/// 读不到就当作「在跑」：这条检查只是为了把失败说明白，
/// 不该因为注册表布局变了反倒把带参数启动整条路堵死。
#[cfg(windows)]
fn steam_client_running() -> bool {
    use winreg::RegKey;

    let Ok(key) = RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam\ActiveProcess")
    else {
        return true;
    };
    match key.get_value::<u32, _>("ActiveUser") {
        Ok(user) => user != 0,
        Err(_) => true,
    }
}

#[cfg(not(windows))]
fn steam_client_running() -> bool {
    true
}

/// 直连某个服务器：`steam://connect/ip:port` 会同时完成「启动游戏 + 进服」。
#[tauri::command]
pub fn server_connect(addr: String) -> AppResult<()> {
    open_external(&connect_url(&addr)?)
}

/// L4D2 的 Steam AppID 是 550，`rungameid` 会先拉起 Steam 再进游戏。
const GAME_URL: &str = "steam://rungameid/550";

/// 把用户填的地址（`1.2.3.4` / `1.2.3.4:27015`）拼成 Steam 能吃的 connect 协议地址。
///
/// 单独拎出来是为了能测：这段逻辑一错，用户在界面上看到的就是「点了没反应」。
fn connect_url(raw: &str) -> AppResult<String> {
    Ok(format!("steam://connect/{}", servers::parse_addr(raw)?))
}

/* ---------------- 服务器搜索 ---------------- */

#[tauri::command]
pub async fn servers_browse(
    state: State<'_, AppState>,
    region: String,
) -> AppResult<Vec<ServerInfo>> {
    // 匿名模式从中转取（Key 在 Worker 那边）；自带 Key 模式直连官方接口。
    // 两个分支共用下面的屏蔽规则与 A2S 处理。条数不传：接口固定给满 10000
    // （Steam 单次上限），客户端只关心区域。
    let settings = state.settings()?;
    let via_proxy = settings.server_via_proxy;
    let proxy = settings.proxy_url();
    let api_key = if settings.is_own_key() {
        settings.steam_api_key()
    } else {
        None
    };
    let mode = settings.request_mode().to_string();
    // 黑名单和屏蔽规则分两份存，但判定是同一套：这里把黑名单临时拼成
    // kind = "black" 的规则一起交给 block_hit（black 优先级最高，命中即归「黑名单」）。
    let mut blocks = settings.server_blocks.clone();
    blocks.extend(
        settings
            .server_blacklist
            .iter()
            .map(|addr| crate::settings::ServerBlock {
                id: format!("black:{addr}"),
                kind: "black".to_string(),
                value: addr.clone(),
                enabled: true,
            }),
    );
    // 只记模式名，不记 Key（拼进 URL 的日志会把它带出去）
    logs::info(
        "servers",
        format!("servers_browse · region={region} · viaProxy={via_proxy} · mode={mode}"),
    );
    tauri::async_runtime::spawn_blocking(move || {
        servers::browse(
            &region,
            via_proxy,
            proxy.as_deref(),
            &blocks,
            api_key.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::other(format!("查询任务异常: {e}")))?
}

/// 整体替换屏蔽规则（界面增删改后一次性保存），返回清洗后的结果。
///
/// 用「整表替换」而不是 add/remove 三个命令：规则是一小串、改动都在界面上连着做，
/// 一次写盘比「先加后删」少一半失败机会（何况 mid-way 失败会留下半套规则）。
#[tauri::command]
pub fn server_blocks_set(
    state: State<'_, AppState>,
    blocks: Vec<crate::settings::ServerBlock>,
) -> AppResult<Vec<crate::settings::ServerBlock>> {
    // 清洗：去掉空值、按 (类型, 值) 去重、按 id 补齐、上限 200 条
    let mut out: Vec<crate::settings::ServerBlock> = Vec::new();
    for rule in blocks {
        let value = rule.value.trim().to_string();
        if value.is_empty() {
            continue;
        }
        let kind = rule.kind().to_string();
        // 拉黑已经独立成 server_blacklist：规则表不再收单台条目
        // （老配置的 black 规则在 settings::sanitize 里已经搬走）
        if kind == "black" {
            continue;
        }
        if out
            .iter()
            .any(|r| r.kind == kind && r.value.eq_ignore_ascii_case(&value))
        {
            continue;
        }
        if out.len() >= 200 {
            break;
        }
        out.push(crate::settings::ServerBlock {
            id: if rule.id.trim().is_empty() {
                format!("{kind}-{}", out.len() + 1)
            } else {
                rule.id
            },
            kind,
            value,
            enabled: rule.enabled,
        });
    }
    let saved = state.mutate_settings(|s| s.server_blocks = out.clone())?;
    logs::cmd(
        "settings",
        format!(
            "屏蔽规则已更新（{} 条，启用 {} 条）",
            saved.server_blocks.len(),
            saved.server_blocks.iter().filter(|r| r.enabled).count()
        ),
    );
    Ok(saved.server_blocks)
}

/// 整体替换黑名单（手动拉黑的单台服务器），返回清洗后的地址列表。
///
/// 和规则分开一份数据：进「黑名单」不会在「规则」弹窗里多出一条，
/// 撤销也是从这份列表里删掉，不碰任何规则。
#[tauri::command]
pub fn server_blacklist_set(
    state: State<'_, AppState>,
    addrs: Vec<String>,
) -> AppResult<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for addr in addrs {
        let value = addr.trim().to_string();
        if value.is_empty() {
            continue;
        }
        if out.iter().any(|saved| saved.eq_ignore_ascii_case(&value)) {
            continue;
        }
        if out.len() >= 2000 {
            break;
        }
        out.push(value);
    }
    let saved = state.mutate_settings(|s| s.server_blacklist = out.clone())?;
    logs::cmd(
        "settings",
        format!("黑名单已更新（{} 台）", saved.server_blacklist.len()),
    );
    Ok(saved.server_blacklist)
}

/// 搜服务器要不要经代理出去（列表来自中转接口，直连多数网络就够）。
#[tauri::command]
pub fn server_via_proxy_set(state: State<'_, AppState>, enabled: bool) -> AppResult<bool> {
    state.mutate_settings(|s| s.server_via_proxy = enabled)?;
    logs::cmd(
        "settings",
        if enabled {
            "搜服务器改为走代理"
        } else {
            "搜服务器改为直连"
        },
    );
    Ok(enabled)
}

/// 收藏 / 取消收藏某台服务器，返回最新的收藏列表。
#[tauri::command]
pub fn server_favorite_toggle(state: State<'_, AppState>, addr: String) -> AppResult<Vec<String>> {
    let trimmed = addr.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidPath("地址为空".to_string()));
    }
    let settings = state.mutate_settings(|s| {
        if let Some(pos) = s.favorite_servers.iter().position(|a| a == &trimmed) {
            s.favorite_servers.remove(pos);
        } else {
            s.favorite_servers.push(trimmed.clone());
        }
    })?;
    logs::info(
        "servers",
        format!(
            "收藏列表已更新（{} 台）：{}",
            settings.favorite_servers.len(),
            settings.favorite_servers.join(", ")
        ),
    );
    Ok(settings.favorite_servers)
}

/// 单台服务器的详情：基础信息 + 服内玩家。
///
/// 玩家列表拿不到不算失败（不少服务器直接不回应 A2S_PLAYER），
/// 用 `players_error` 把原因带回去，界面上仍然能看服务器信息。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDetail {
    pub info: ServerInfo,
    pub players: Vec<servers::PlayerInfo>,
    pub players_error: Option<String>,
    /// 服务器 cvar（游戏模式、难度、作弊开关…）
    pub rules: Vec<servers::ServerRule>,
    pub rules_error: Option<String>,
}

#[tauri::command]
pub async fn server_detail(addr: String) -> AppResult<ServerDetail> {
    logs::info("servers", format!("查询服务器详情 · {addr}"));
    tauri::async_runtime::spawn_blocking(move || -> AppResult<ServerDetail> {
        let info = servers::query(&addr, std::time::Duration::from_millis(1800))?;
        let (players, players_error) = match servers::query_players(
            &addr,
            std::time::Duration::from_millis(1800),
        ) {
            Ok(list) => (list, None),
            Err(err) => {
                logs::warn("servers", format!("玩家列表拿不到 · {err}"));
                (Vec::new(), Some(err.to_string()))
            }
        };
        let (rules, rules_error) =
            match servers::query_rules(&addr, std::time::Duration::from_millis(1800)) {
                Ok(list) => (list, None),
                Err(err) => {
                    logs::warn("servers", format!("服务器 cvar 拿不到 · {err}"));
                    (Vec::new(), Some(err.to_string()))
                }
            };
        Ok(ServerDetail {
            info,
            players,
            players_error,
            rules,
            rules_error,
        })
    })
    .await
    .map_err(|e| AppError::other(format!("查询任务异常: {e}")))?
}

#[tauri::command]
pub async fn servers_query(
    addrs: Vec<String>,
    // 并发线程数：单地址查询用默认 8，列表批量刷新可以传大一些（内部 clamp 到 32）
    concurrency: Option<usize>,
    // 全军覆没时是否当成正常结果返回空列表。
    // 单地址查询要报错（用户得知道这次没问到）；列表刷新则相反——「这一页都挂了」
    // 是有效结论，界面要把这些行标成「无响应」并沉底，报错反而丢了这份信息。
    allow_empty: Option<bool>,
) -> AppResult<Vec<ServerInfo>> {
    let lenient = allow_empty.unwrap_or(false);
    logs::info("servers", format!("查询服务器列表 · {}", addrs.join(", ")));
    let threads = concurrency.unwrap_or(8).clamp(1, 32);
    tauri::async_runtime::spawn_blocking(move || {
        let parsed: Vec<std::net::SocketAddr> = addrs
            .iter()
            .filter_map(|a| match servers::parse_addr(a) {
                Ok(addr) => Some(addr),
                Err(err) => {
                    logs::warn("servers", format!("跳过无效地址 {a} · {err}"));
                    None
                }
            })
            .collect();
        if parsed.is_empty() {
            return Err(AppError::InvalidPath("没有有效的服务器地址".to_string()));
        }
        let list = servers::query_many(&parsed, threads);
        if list.is_empty() {
            logs::warn("servers", "所有地址都没有回应");
            if lenient {
                return Ok(list);
            }
            return Err(AppError::other(
                "这些地址都没有回应（可能已关闭，或 UDP 27015 被防火墙拦了）",
            ));
        }
        Ok(list)
    })
    .await
    .map_err(|e| AppError::other(format!("查询任务异常: {e}")))?
}

/* ---------------- 工具箱：喷漆 ---------------- */

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayRequest {
    /// 贴图名（进 vmt 的 $basetexture），ASCII
    pub name: String,
    /// 显示名（写 addoninfo）
    pub title: String,
    #[serde(default)]
    pub author: String,
    pub width: u32,
    pub height: u32,
    /// RGBA 像素（前端 canvas 导出的原始数据），base64 编码后传过来：
    /// 512x512 是 1MB 的字节数组，直接走 JSON 数组会膨胀成几百 MB 的文本。
    pub rgba: String,
    #[serde(default)]
    pub format: String,
    /// VTF 文件格式版本（`"7.1"` / `"7.2"` / `"7.3"` / `"7.4"`，默认 7.2）
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub mipmaps: bool,
    #[serde(default)]
    pub shader: String,
    #[serde(default)]
    pub translucent: bool,
    #[serde(default)]
    pub ignore_z: bool,
    /// 动图喷漆：多帧 RGBA 像素（每帧 base64），仅在 animated 时有意义
    #[serde(default)]
    pub animated: bool,
    /// 帧率（fps），仅 animated 生效
    #[serde(default)]
    pub frame_rate: u32,
    /// 每帧 RGBA 像素的 base64（w*h*4），按帧顺序排列；为空则只用 `rgba` 单帧
    #[serde(default)]
    pub frames: Vec<String>,
    /// 替换指定 mip 级别的图像（每项是那一级分辨率的 RGBA base64）
    #[serde(default)]
    pub mip_overrides: Vec<MipOverrideRequest>,
    /// 可选封面图（JPEG 的 base64），写进 VPK 根的 addonimage.jpg；空串表示不生成
    #[serde(default)]
    pub cover: String,
    /// 是否生成材质 `.vmt`（默认生成；关掉只输出 .vtf，游戏不会自己加载）
    #[serde(default = "default_true")]
    pub vmt: bool,
    /// 输出方式：`"vpk"`（默认，打成 mod 进库）或 `"files"`（只写 VTF + VMT）
    #[serde(default)]
    pub mode: String,
    /// 导出目录（绝对路径）。`mode = "files"` 时必填；
    /// `mode = "vpk"` 时填了就把 .vpk 写到该目录、**不进库**，留空则写进库
    #[serde(default)]
    pub out_dir: Option<String>,
    #[serde(default)]
    pub library_id: Option<String>,
    /// 输出 vpk 文件名（不含扩展名），留空用 `name`
    #[serde(default)]
    pub file_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayResult {
    pub path: String,
    pub file_name: String,
    pub bytes: u64,
    pub texture_name: String,
    /// 这次打进去几张喷漆（单张路径恒为 1）
    pub count: usize,
}

#[tauri::command]
pub async fn spray_build(
    state: State<'_, AppState>,
    req: SprayRequest,
) -> AppResult<SprayResult> {
    let settings = state.settings()?;

    tauri::async_runtime::spawn_blocking(move || -> AppResult<SprayResult> {
        let texture = spray::sanitize_name(&req.name)?;
        let stem = if req.file_name.trim().is_empty() {
            texture.clone()
        } else {
            safe_stem(&req.file_name)?
        };

        let title = if req.title.trim().is_empty() {
            stem.clone()
        } else {
            req.title.trim().to_string()
        };

        // 输出方式：vpk（默认，进库）或 files（只写 VTF + VMT 到指定目录）
        let file_mode = req.mode.trim().eq_ignore_ascii_case("files");

        use base64::Engine;
        let cover = if req.cover.trim().is_empty() {
            None
        } else {
            Some(
                base64::engine::general_purpose::STANDARD
                    .decode(req.cover.trim())
                    .map_err(|e| AppError::other(format!("封面数据解码失败: {e}")))?,
            )
        };

        // 用户显式指定的目录（files 模式必填；vpk 模式给了就导到目录、不进库）
        let custom_dir = req
            .out_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from);
        let require_dir = |dir: Option<std::path::PathBuf>| -> AppResult<std::path::PathBuf> {
            let dir = dir.ok_or_else(|| AppError::other("请先选择导出目录"))?;
            if !dir.is_absolute() {
                return Err(AppError::other("导出目录必须是绝对路径"));
            }
            std::fs::create_dir_all(&dir)
                .map_err(|e| AppError::other(format!("创建导出目录失败：{e}")))?;
            Ok(dir)
        };

        // files：只写 VTF + VMT；vpk + 指定目录：写 .vpk 但不进库；vpk + 默认：进库
        let (out_path, _ctx) = if file_mode {
            (require_dir(custom_dir)?, None)
        } else if let Some(dir) = custom_dir {
            (
                require_dir(Some(dir))?.join(format!("{stem}.vpk")),
                None,
            )
        } else {
            let ctx = libraries::open(&settings, req.library_id.as_deref())?;
            let out = ctx.mods_dir.join(format!("{stem}.vpk"));
            (out, Some(ctx))
        };

        let opts = SprayOptions {
            name: texture.clone(),
            title: title.clone(),
            author: if req.author.trim().is_empty() {
                "安全屋 SafeRoom".to_string()
            } else {
                req.author.trim().to_string()
            },
            format: PixelFormat::parse(&req.format)?,
            version: spray::VtfVersion::parse(&req.version)?,
            mipmaps: req.mipmaps,
            shader: req.shader.clone(),
            translucent: req.translucent,
            ignore_z: req.ignore_z,
            animated: req.animated && !req.frames.is_empty(),
            frame_rate: if req.frame_rate == 0 { 10 } else { req.frame_rate },
            // 只有打进 vpk 才有封面这个文件，files 模式不写
            cover: if file_mode { None } else { cover },
            write_vmt: req.vmt,
            out_path: out_path.clone(),
        };

        let pixels = base64::engine::general_purpose::STANDARD
            .decode(req.rgba.trim())
            .map_err(|e| AppError::other(format!("图片数据解码失败: {e}")))?;
        // 动图：用 frames 里的多帧；否则退化成单帧
        let pixel_frames: Vec<Vec<u8>> = if req.animated && !req.frames.is_empty() {
            let mut v = Vec::with_capacity(req.frames.len());
            for (i, s) in req.frames.iter().enumerate() {
                let d = base64::engine::general_purpose::STANDARD
                    .decode(s.trim())
                    .map_err(|e| AppError::other(format!("第 {i} 帧图片数据解码失败: {e}")))?;
                v.push(d);
            }
            v
        } else {
            vec![pixels]
        };

        let mip_overrides = decode_mip_overrides(&req.mip_overrides)?;

        if file_mode {
            let bytes = spray::write_spray_files_with_mips(
                &opts,
                req.width,
                req.height,
                &pixel_frames,
                &mip_overrides,
                &out_path,
            )?;
            return Ok(SprayResult {
                path: out_path.to_string_lossy().to_string(),
                file_name: format!("{texture}.vtf"),
                bytes,
                texture_name: texture,
                count: 1,
            });
        }

        let bytes = spray::write_spray_with_mips(
            &opts,
            req.width,
            req.height,
            &pixel_frames,
            &mip_overrides,
        )?;
        let key = format!("{stem}.vpk");
        // 导出的 vpk 是平铺在库根的一个文件，没有自己的 meta.json；库级又只存
        // 加载顺序，所以标题就跟着 vpk 里的 addoninfo 走，不再单独记一份

        Ok(SprayResult {
            path: out_path.to_string_lossy().to_string(),
            file_name: key,
            bytes,
            texture_name: texture,
            count: 1,
        })
    })
    .await
    .map_err(|e| AppError::other(format!("喷漆生成异常: {e}")))?
}

/* ---------------- 工具箱：喷漆计划（预览用，无需像素） ---------------- */

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPlanRequest {
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub format: String,
    /// VTF 文件格式版本（`"7.1"` / `"7.2"` / `"7.3"` / `"7.4"`，默认 7.2）
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub mipmaps: bool,
    #[serde(default)]
    pub shader: String,
    #[serde(default)]
    pub translucent: bool,
    #[serde(default)]
    pub ignore_z: bool,
    #[serde(default)]
    pub animated: bool,
    #[serde(default)]
    pub frame_rate: u32,
    /// 动图帧数（不含真实像素，只用于估算体积）
    #[serde(default)]
    pub frame_count: u32,
    /// 封面（addonimage.jpg）字节数，0 表示不生成；前端知道 JPEG 的实际大小
    #[serde(default)]
    pub cover_bytes: usize,
    /// 是否生成材质 `.vmt`；关掉后预估里的 vmtBytes 为 0、VMT 预览为空
    #[serde(default = "default_true")]
    pub vmt: bool,
    /// 多张喷漆：每张的贴图名 / 显示名 / 帧数。给空数组时退回单张字段
    #[serde(default)]
    pub items: Vec<SprayPlanItemReq>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPlanItemReq {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub frame_count: u32,
    #[serde(default)]
    pub animated: bool,
    #[serde(default)]
    pub frame_rate: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPlanItemRes {
    pub name: String,
    pub label: String,
    pub vtf_bytes: usize,
    pub vmt_bytes: usize,
    pub frames: u32,
    pub over_limit: bool,
    /// 这张的 VMT 文本（关掉 VMT 时为空串）
    pub vmt: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPlanResult {
    pub vmt: String,
    pub vtf_bytes: usize,
    pub vmt_bytes: usize,
    pub addon_info_bytes: usize,
    /// `scripts/sprays_manifest.txt` 的字节数
    pub manifest_bytes: usize,
    pub vpk_bytes: usize,
    pub mip_count: u8,
    pub frames: u32,
    pub cover_bytes: usize,
    pub l4d2_limit: usize,
    /// 逐张明细（顺序同请求里的 items）
    pub items: Vec<SprayPlanItemRes>,
}

#[tauri::command]
pub async fn spray_plan(req: SprayPlanRequest) -> AppResult<SprayPlanResult> {
    let opts = SprayOptions {
        name: spray::sanitize_name(&req.name).unwrap_or_else(|_| "spray".to_string()),
        title: if req.title.trim().is_empty() {
            "spray".to_string()
        } else {
            req.title.trim().to_string()
        },
        author: if req.author.trim().is_empty() {
            "安全屋 SafeRoom".to_string()
        } else {
            req.author.trim().to_string()
        },
        format: PixelFormat::parse(&req.format)?,
        version: spray::VtfVersion::parse(&req.version)?,
        mipmaps: req.mipmaps,
        shader: req.shader.clone(),
        translucent: req.translucent,
        ignore_z: req.ignore_z,
        animated: req.animated && req.frame_count > 1,
        frame_rate: if req.frame_rate == 0 { 10 } else { req.frame_rate },
        // 预估只关心体积，用等长的占位数据即可
        cover: if req.cover_bytes > 0 {
            Some(vec![0u8; req.cover_bytes])
        } else {
            None
        },
        write_vmt: req.vmt,
        out_path: std::path::PathBuf::from("plan.vpk"),
    };
    // 预估也要校验尺寸，否则非法尺寸会先算出体积、点生成才报错
    spray::check_dimensions(
        req.width as usize,
        req.height as usize,
        opts.format,
        req.mipmaps,
    )?;
    let info = if req.items.is_empty() {
        spray::plan(&opts, req.width, req.height, req.frame_count, req.mipmaps)
    } else {
        let metas: Vec<spray::SprayItemMeta> = req
            .items
            .iter()
            .map(|it| spray::SprayItemMeta {
                name: spray::sanitize_name(&it.name).unwrap_or_else(|_| "spray".to_string()),
                label: it.label.trim().to_string(),
                frames: it.frame_count.max(1),
                animated: it.animated,
                frame_rate: if it.frame_rate == 0 { 10 } else { it.frame_rate },
            })
            .collect();
        spray::plan_pack(&opts, req.width, req.height, &metas, req.mipmaps)
    };
    Ok(SprayPlanResult {
        vmt: info.vmt,
        vtf_bytes: info.vtf_bytes,
        vmt_bytes: info.vmt_bytes,
        addon_info_bytes: info.addon_info_bytes,
        manifest_bytes: info.manifest_bytes,
        vpk_bytes: info.vpk_bytes,
        mip_count: info.mip_count,
        frames: info.frames,
        cover_bytes: info.cover_bytes,
        l4d2_limit: info.l4d2_limit,
        items: info
            .items
            .into_iter()
            .map(|it| SprayPlanItemRes {
                name: it.name,
                label: it.label,
                vtf_bytes: it.vtf_bytes,
                vmt_bytes: it.vmt_bytes,
                frames: it.frames,
                over_limit: it.over_limit,
                vmt: it.vmt,
            })
            .collect(),
    })
}

/* ---------------- 工具箱：多张喷漆（逐张暂存 → 一次成包） ---------------- */

/// 暂存根目录：`%TEMP%/saferoom-spray/<session>/items/<name>.vtf`。
///
/// 为什么不把 16 张的像素塞进一个请求：单张 512×512×30 帧 base64 就有 31 MB，
/// 16 张一次性过 IPC 会直接卡死。逐张暂存后，每次只传一张，失败也能只重试那一张。
fn spray_sessions_root() -> PathBuf {
    std::env::temp_dir().join("saferoom-spray")
}

/// session 名只允许 ASCII 字母数字与 `-`，杜绝 `..` 之类的路径穿越
fn spray_session_dir(session: &str) -> AppResult<PathBuf> {
    let ok = !session.is_empty()
        && session.len() <= 48
        && session
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !ok {
        return Err(AppError::other("暂存会话无效，请重新生成"));
    }
    Ok(spray_sessions_root().join(session))
}

fn new_spray_session() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}", nanos)
}

/// 清掉 12 小时前留下的暂存目录（程序被杀掉时来不及删的那种）
fn prune_spray_sessions() {
    let root = spray_sessions_root();
    let Ok(read) = std::fs::read_dir(&root) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in read.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d.as_secs() > 12 * 3600)
            .unwrap_or(false);
        if stale {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayStageRequest {
    /// 空串表示新建一个会话，返回值里带回
    #[serde(default)]
    pub session: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// 每帧 RGBA 的 base64（w*h*4）
    #[serde(default)]
    pub frames: Vec<String>,
    /// 替换指定 mip 级别的图像（每项是那一级分辨率的 RGBA base64）
    #[serde(default)]
    pub mip_overrides: Vec<MipOverrideRequest>,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub mipmaps: bool,
    #[serde(default)]
    pub shader: String,
    #[serde(default)]
    pub translucent: bool,
    #[serde(default)]
    pub ignore_z: bool,
    #[serde(default)]
    pub animated: bool,
    #[serde(default)]
    pub frame_rate: u32,
    #[serde(default = "default_true")]
    pub vmt: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayStageResult {
    pub session: String,
    pub name: String,
    pub vtf_bytes: usize,
    pub vmt_bytes: usize,
    pub frames: u32,
    pub over_limit: bool,
}

#[tauri::command]
pub async fn spray_stage_item(req: SprayStageRequest) -> AppResult<SprayStageResult> {
    tauri::async_runtime::spawn_blocking(move || -> AppResult<SprayStageResult> {
        use base64::Engine;

        let format = PixelFormat::parse(&req.format)?;
        let version = spray::VtfVersion::parse(&req.version)?;
        spray::check_dimensions(
            req.width as usize,
            req.height as usize,
            format,
            req.mipmaps,
        )?;

        let session = if req.session.trim().is_empty() {
            prune_spray_sessions();
            new_spray_session()
        } else {
            req.session.trim().to_string()
        };
        let dir = spray_session_dir(&session)?;
        let items_dir = dir.join("items");
        std::fs::create_dir_all(&items_dir)
            .map_err(|e| AppError::other(format!("创建暂存目录失败：{e}")))?;

        let expect = req.width as usize * req.height as usize * 4;
        let mut frames: Vec<Vec<u8>> = Vec::with_capacity(req.frames.len());
        for (i, s) in req.frames.iter().enumerate() {
            if s.trim().is_empty() {
                continue;
            }
            let d = base64::engine::general_purpose::STANDARD
                .decode(s.trim())
                .map_err(|e| AppError::other(format!("第 {} 帧数据解码失败：{e}", i + 1)))?;
            if d.len() != expect {
                return Err(AppError::other(format!(
                    "第 {} 帧的像素长度不对（{} 字节，应为 {}）",
                    i + 1,
                    d.len(),
                    expect
                )));
            }
            frames.push(d);
        }
        if frames.is_empty() {
            return Err(AppError::other("这张还没有图像数据"));
        }

        let name = spray::sanitize_name(&req.name)?;
        let opts = SprayOptions {
            name: name.clone(),
            title: String::new(),
            author: String::new(),
            format,
            version,
            mipmaps: req.mipmaps,
            shader: req.shader.clone(),
            translucent: req.translucent,
            ignore_z: req.ignore_z,
            // 只有一帧就按静态写，避免带代理却只有 1 帧的异常贴图
            animated: req.animated && frames.len() > 1,
            frame_rate: if req.frame_rate == 0 {
                10
            } else {
                req.frame_rate
            },
            cover: None,
            write_vmt: req.vmt,
            out_path: dir.join("stage.vpk"),
        };

        let frefs: Vec<&[u8]> = frames.iter().map(|f| f.as_slice()).collect();
        let mip_overrides = decode_mip_overrides(&req.mip_overrides)?;
        let vtf = spray::build_vtf_with_mip_overrides(
            req.width,
            req.height,
            &frefs,
            &mip_overrides,
            format,
            req.mipmaps,
            version,
        )?;
        std::fs::write(items_dir.join(format!("{name}.vtf")), &vtf)
            .map_err(|e| AppError::other(format!("写入暂存贴图失败：{e}")))?;

        let mut vmt_bytes = 0usize;
        if req.vmt {
            let vmt = spray::build_vmt(&opts).into_bytes();
            vmt_bytes = vmt.len();
            std::fs::write(items_dir.join(format!("{name}.vmt")), &vmt)
                .map_err(|e| AppError::other(format!("写入暂存材质失败：{e}")))?;
        }

        Ok(SprayStageResult {
            session,
            name,
            vtf_bytes: vtf.len(),
            vmt_bytes,
            frames: frames.len() as u32,
            over_limit: vtf.len() > spray::L4D2_SPRAY_LIMIT,
        })
    })
    .await
    .map_err(|e| AppError::other(format!("暂存喷漆异常: {e}")))?
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPackItem {
    pub name: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPackRequest {
    pub session: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: String,
    /// 顺序就是喷漆菜单顺序
    pub items: Vec<SprayPackItem>,
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub out_dir: Option<String>,
    #[serde(default)]
    pub library_id: Option<String>,
    #[serde(default)]
    pub file_name: String,
}

#[tauri::command]
pub async fn spray_pack_finish(
    state: State<'_, AppState>,
    req: SprayPackRequest,
) -> AppResult<SprayResult> {
    let settings = state.settings()?;

    tauri::async_runtime::spawn_blocking(move || -> AppResult<SprayResult> {
        use base64::Engine;

        if req.items.is_empty() {
            return Err(AppError::other("至少需要一张喷漆"));
        }
        if req.items.len() > spray::MAX_SPRAY_ITEMS {
            return Err(AppError::other(format!(
                "一个包最多 {} 张喷漆（现在 {} 张）",
                spray::MAX_SPRAY_ITEMS,
                req.items.len()
            )));
        }

        let dir = spray_session_dir(req.session.trim())?;
        let items_dir = dir.join("items");
        if !items_dir.is_dir() {
            return Err(AppError::other("暂存目录不见了，请重新生成"));
        }

        // 名字先去重：重名会在包里互相覆盖
        let mut names: Vec<String> = Vec::with_capacity(req.items.len());
        for (i, it) in req.items.iter().enumerate() {
            let name = spray::sanitize_name(&it.name).map_err(|e| {
                AppError::other(format!("第 {} 张的贴图名有问题：{e}", i + 1))
            })?;
            if names.iter().any(|n| *n == name) {
                return Err(AppError::other(format!(
                    "第 {} 张的贴图名「{name}」和前面重复了",
                    i + 1
                )));
            }
            names.push(name);
        }

        let mut entries: Vec<vpk_write::PackEntry> =
            Vec::with_capacity(req.items.len() * 2 + 3);
        let mut pairs: Vec<(String, String)> = Vec::with_capacity(req.items.len());
        for (i, it) in req.items.iter().enumerate() {
            let name = &names[i];
            let vtf_path = items_dir.join(format!("{name}.vtf"));
            let vtf = std::fs::read(&vtf_path).map_err(|_| {
                AppError::other(format!("第 {} 张（{name}）还没暂存好，请重新生成", i + 1))
            })?;
            entries.push(vpk_write::PackEntry {
                path: format!("materials/vgui/logos/{name}.vtf"),
                data: vtf,
            });
            // 材质在暂存时就写好了（是动图、帧率都在里面），有就读回来
            let vmt_path = items_dir.join(format!("{name}.vmt"));
            if vmt_path.is_file() {
                let vmt = std::fs::read(&vmt_path)
                    .map_err(|e| AppError::other(format!("读取暂存材质失败：{e}")))?;
                entries.push(vpk_write::PackEntry {
                    path: format!("materials/vgui/logos/{name}.vmt"),
                    data: vmt,
                });
            }
            let label = if it.label.trim().is_empty() {
                name.clone()
            } else {
                it.label.trim().to_string()
            };
            pairs.push((label, name.clone()));
        }

        let stem = if req.file_name.trim().is_empty() {
            names[0].clone()
        } else {
            safe_stem(&req.file_name)?
        };
        let title = if req.title.trim().is_empty() {
            stem.clone()
        } else {
            req.title.trim().to_string()
        };
        let cover = if req.cover.trim().is_empty() {
            None
        } else {
            Some(
                base64::engine::general_purpose::STANDARD
                    .decode(req.cover.trim())
                    .map_err(|e| AppError::other(format!("封面数据解码失败: {e}")))?,
            )
        };

        // 只用到 title / author / cover，格式类字段已在暂存阶段落盘
        let meta_opts = SprayOptions {
            name: names[0].clone(),
            title: title.clone(),
            author: if req.author.trim().is_empty() {
                "安全屋 SafeRoom".to_string()
            } else {
                req.author.trim().to_string()
            },
            format: PixelFormat::Dxt5,
            version: spray::VtfVersion::V7_2,
            mipmaps: true,
            shader: String::new(),
            translucent: false,
            ignore_z: false,
            animated: false,
            frame_rate: 10,
            cover,
            write_vmt: true,
            out_path: dir.join("pack.vpk"),
        };
        entries.extend(spray::build_pack_meta(&meta_opts, &pairs));

        let file_mode = req.mode.trim().eq_ignore_ascii_case("files");
        let custom_dir = req
            .out_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let require_dir = |dir: Option<PathBuf>| -> AppResult<PathBuf> {
            let dir = dir.ok_or_else(|| AppError::other("请先选择导出目录"))?;
            if !dir.is_absolute() {
                return Err(AppError::other("导出目录必须是绝对路径"));
            }
            std::fs::create_dir_all(&dir)
                .map_err(|e| AppError::other(format!("创建导出目录失败：{e}")))?;
            Ok(dir)
        };

        let (out_path, file_name, bytes) = if file_mode {
            let out = require_dir(custom_dir)?;
            let mut total = 0u64;
            for entry in &entries {
                // 只要贴图和材质，清单 / addoninfo / 封面属于「打成 mod」的范畴
                if !(entry.path.ends_with(".vtf") || entry.path.ends_with(".vmt")) {
                    continue;
                }
                // 只取文件名平铺写到目录根，不再建 materials/vgui/logos/ 子目录
                let name = std::path::Path::new(&entry.path)
                    .file_name()
                    .ok_or_else(|| AppError::other(format!("无效的导出文件名: {}", entry.path)))?;
                let dest = out.join(name);
                std::fs::write(&dest, &entry.data).map_err(|e| {
                    AppError::other(format!("写入失败 {}: {e}", dest.display()))
                })?;
                total += entry.data.len() as u64;
            }
            let label = if names.len() > 1 {
                format!("{} 张喷漆", names.len())
            } else {
                format!("{}.vtf", names[0])
            };
            (out, label, total)
        } else {
            let out = if let Some(dir) = custom_dir {
                require_dir(Some(dir))?.join(format!("{stem}.vpk"))
            } else {
                let ctx = libraries::open(&settings, req.library_id.as_deref())?;
                ctx.mods_dir.join(format!("{stem}.vpk"))
            };
            let written = vpk_write::write_vpk(&out, &entries)?;
            (out, format!("{stem}.vpk"), written)
        };

        // 成包就清掉暂存，失败也不留垃圾（下一次成功或 12 小时后自动清）
        let _ = std::fs::remove_dir_all(&dir);

        Ok(SprayResult {
            path: out_path.to_string_lossy().to_string(),
            file_name,
            bytes,
            texture_name: names[0].clone(),
            count: names.len(),
        })
    })
    .await
    .map_err(|e| AppError::other(format!("喷漆打包异常: {e}")))?
}

/// 放弃这次批量打包（用户关掉页面 / 清空列表时调用），删掉暂存目录
#[tauri::command]
pub async fn spray_abort(session: String) -> AppResult<()> {
    let dir = spray_session_dir(session.trim())?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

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

/* ---------------- 内部工具 ---------------- */

/// 打开外部协议（`steam://` 这类），只允许白名单协议。
fn open_external(target: &str) -> AppResult<()> {
    let allowed = ["steam://", "http://", "https://"];
    if !allowed.iter().any(|p| target.starts_with(p)) {
        return Err(AppError::InvalidPath(target.to_string()));
    }
    open_command(target)
}

fn safe_stem(raw: &str) -> AppResult<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else if c.is_whitespace() {
                '_'
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('_').to_string();
    if cleaned.is_empty() {
        return Err(AppError::Other("文件名不能为空".to_string()));
    }
    Ok(cleaned)
}

fn open_command(target: &str) -> AppResult<()> {
    #[cfg(windows)]
    {
        // 同一个理由：文件夹名里带 `&` 很常见，走 cmd 会被拆成两条命令
        shell_open(target)
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(target).spawn()?;
        Ok(())
    }

    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(target).spawn()?;
        Ok(())
    }
}

fn open_in_file_manager(path: &Path) -> AppResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let mut cmd = std::process::Command::new("explorer");
        if path.is_dir() {
            cmd.arg(path);
        } else {
            // explorer 只认 `/select,<带引号的路径>` 这一种写法。交给 Rust 拼参数的话，
            // 含空格的路径会被整串包成 `"/select,C:\A B\c.txt"`，explorer 把这一坨当成
            // 一个路径直接不认（点了没反应 / 打开「文档」），所以这里用 raw_arg 自己带引号。
            cmd.raw_arg(format!("/select,\"{}\"", path.display()));
        }
        cmd.creation_flags(CREATE_NO_WINDOW).spawn()?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("open");
        if path.is_dir() {
            cmd.arg(path);
        } else {
            cmd.arg("-R").arg(path);
        }
        cmd.spawn()?;
        Ok(())
    }

    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let target = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(|p| p.to_path_buf())
                .ok_or_else(|| AppError::InvalidPath(path.to_string_lossy().to_string()))?
        };
        std::process::Command::new("xdg-open").arg(target).spawn()?;
        Ok(())
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 点「连接」就是把这个字符串丢给系统；拼错一个斜杠，Steam 会静默无视。
    #[test]
    fn builds_steam_connect_url() {
        assert_eq!(
            connect_url("1.2.3.4:27015").unwrap(),
            "steam://connect/1.2.3.4:27015"
        );
        // 只填 ip 时补默认端口，否则 Steam 会解析不了
        assert_eq!(
            connect_url("  1.2.3.4  ").unwrap(),
            "steam://connect/1.2.3.4:27015"
        );
        assert!(connect_url("").is_err());
        assert!(connect_url("随便写的").is_err());
        // 白名单之外的目标不许下发到系统（这里只测拒绝分支，不会真的拉起进程）
        assert!(open_external("file:///C:/Windows/System32/calc.exe").is_err());
        assert!(open_external("ms-settings:privacy").is_err());
    }

    /// 「在 Steam 中打开」拼的是 `steam://url/CommunityFilePage/<id>`。
    ///
    /// 这条字符串会经 `cmd /C start` 交给系统，所以 id 必须是纯数字：
    /// 带 `&`、空格、引号的一律拒掉，别让用户粘进来的东西变成第二条命令。
    #[test]
    fn builds_steam_workshop_url() {
        assert_eq!(
            workshop_steam_url("2927231410").unwrap(),
            "steam://url/CommunityFilePage/2927231410"
        );
        // 首尾空白（从网页复制常带）容忍
        assert_eq!(
            workshop_steam_url("  2927231410  ").unwrap(),
            "steam://url/CommunityFilePage/2927231410"
        );
        assert!(workshop_steam_url("").is_err());
        assert!(workshop_steam_url("   ").is_err());
        assert!(workshop_steam_url("2927 231410").is_err());
        assert!(workshop_steam_url("2927231410&calc").is_err());
        assert!(workshop_steam_url("2927231410\" & calc & \"").is_err());
        assert!(workshop_steam_url("steam://url/CommunityFilePage/1").is_err());
        assert!(workshop_steam_url("合集").is_err());
    }

    /// 版本判定：基线是「本地这份对应工坊哪一版」。
    ///
    /// 最容易搞错的是 `Newer` 分支——它**不能**顺手把基线推进到现值，
    /// 否则下一轮校验就变成「已是最新」，新版提示被自己吞掉。
    #[test]
    fn compares_local_baseline_with_remote_version() {
        use VersionVerdict::*;
        // 接口没查到，什么都不判（别把 0 当基线写进去）
        assert!(matches!(version_verdict(Some(100), 0), Unknown));
        assert!(matches!(version_verdict(None, 0), Unknown));
        // 没有基线（老库、刚拖进来的包）：只记，不报新版
        assert!(matches!(version_verdict(None, 100), Baseline));
        // 基线是 0 等于没有（接口有时给 0）
        assert!(matches!(version_verdict(Some(0), 100), Baseline));
        assert!(matches!(version_verdict(Some(100), 200), Newer));
        assert!(matches!(version_verdict(Some(100), 100), Latest));
        // 作者回滚过：工坊比基线旧也算「已是最新」，不该提示下载
        assert!(matches!(version_verdict(Some(200), 100), Latest));
    }

    /// 启动参数：折叠空白别把引号里的空格吃掉，切分要认引号。
    #[test]
    fn normalizes_and_splits_launch_args() {
        assert_eq!(
            normalize_launch_options("  -novid   -console \n -windowed ").unwrap(),
            "-novid -console -windowed"
        );
        // 引号里的空格原样保留，否则半角空格一折叠，带空格的路径就废了
        assert_eq!(
            normalize_launch_options(r#"-language "schinese"  -novid"#).unwrap(),
            r#"-language "schinese" -novid"#
        );
        // 换行来自多行粘贴，必须折成空格而不是粘成一个词
        assert_eq!(
            normalize_launch_options("-novid\n-console").unwrap(),
            "-novid -console"
        );
        assert_eq!(normalize_launch_options("   ").unwrap(), "");
        assert!(normalize_launch_options(&"a".repeat(MAX_LAUNCH_OPTIONS + 1)).is_err());

        assert_eq!(
            split_launch_args("-novid -w 1920 -h 1080"),
            vec!["-novid", "-w", "1920", "-h", "1080"]
        );
        // 引号本身不进结果，包住的空格留在同一个参数里
        assert_eq!(
            split_launch_args(r#"+exec "my config.cfg" -console"#),
            vec!["+exec", "my config.cfg", "-console"]
        );
        // 引号没闭合时吃到结尾，不要整条丢掉
        assert_eq!(split_launch_args(r#"-x "abc"#), vec!["-x", "abc"]);
        assert!(split_launch_args("   ").is_empty());
    }
}
