//! 扫描、开关、封面、详情、排序、校验和。

use super::prelude::*;
use super::*;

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

/// 只刷新这几个文件所在的版本组（校验 / 更新后调用）。
///
/// 整库重扫一次要 `read_dir` 几千个包、再读几 MB 扫描缓存；而一次校验只动一两个
/// 文件（更新时还会多出 `_vN`）。返回的条目由前端按 `fileName` 就地替换，列表其余
/// 行的对象引用不变 —— 滚动位置和已经加载的缩略图都不白费。
#[tauri::command]
pub async fn mods_refresh(
    state: State<'_, AppState>,
    library_id: Option<String>,
    files: Vec<String>,
) -> AppResult<Vec<ModEntry>> {
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || -> AppResult<Vec<ModEntry>> {
        let ctx = libraries::open(&settings, library_id.as_deref())?;
        let mut cache = addons::ScanCache::load(&ctx.mods_dir);
        let mut entries = addons::refresh_groups(&ctx.mods_dir, ctx.source(), &mut cache, &files);
        if entries.is_empty() {
            return Ok(entries);
        }
        logs::info(
            "scan",
            format!(
                "局部刷新：{} 个文件 → {} 条（含同版本组）",
                files.len(),
                entries.len()
            ),
        );
        // 加载顺序：更新出来的 `_vN` 得补一条，否则界面上那一列是空的
        let mut order = ctx.order_store();
        if order.reconcile(&addons::file_names(&ctx.mods_dir)) {
            let _ = order.save();
        }
        order.apply(&mut entries);
        // 合集归属：校验不改合集，但新出来的文件要和原来那份归在一起
        let groups = groups::GroupStore::load(&ctx.mods_dir).snapshot();
        for entry in entries.iter_mut() {
            entry.group_id = groups.group_of(&entry.file_name).map(|s| s.to_string());
        }
        if let Err(e) = cache.save() {
            logs::warn("scan", format!("写扫描缓存失败：{e}"));
        }
        Ok(entries)
    })
    .await
    .map_err(|e| AppError::other(format!("刷新任务异常: {e}")))?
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

        if enabled {
            let archives: Vec<String> = files
                .iter()
                .filter(|f| {
                    addons::resolve_inside(&ctx.mods_dir, f)
                        .is_ok_and(|p| crate::archive::detect(&p).is_some())
                })
                .cloned()
                .collect();
            if !archives.is_empty() {
                return Err(AppError::other(format!(
                    "不能启用 / 推送压缩包：{}。压缩包仅作为下载存档展示，不支持推送到游戏；\
                     解压后请先检查内容，不要随意运行压缩包中的可执行文件。",
                    archives.join("、")
                )));
            }
        }

        if ctx.is_game() {
            return library_toggle::toggle_in_game(&mut ctx, &files, enabled);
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
pub(super) fn save_workshop_baseline(mods_dir: &Path, rel_name: &str, remote_updated: Option<u64>) {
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

            // 压缩包：不按 VPK 拆包，只把扫描条目 + meta.json 里的工坊信息交给详情面板
            if let Some(kind) = crate::archive::detect(&path) {
                let meta = addons::read_folder_meta(&path);
                let mut entry = addons::load_mod(&key, &path, &ctx.enabled);
                if entry.archive.is_none() {
                    entry.archive = Some(kind.ext().to_string());
                }
                let desc = meta.as_ref().and_then(|m| m.description.clone());
                let order = ctx.order_store();
                return Ok((
                    ModDetail {
                        entry,
                        description: desc.unwrap_or_default(),
                        addon_info_raw: String::new(),
                        vpk_version: None,
                        file_count: 0,
                        analysis: None,
                        map_info: None,
                        qc: None,
                    },
                    order,
                ));
            }

            // 质检按合集作用域校验：目标是合集成员、而名单里有分包变了 / 还是旧的单包报告
            // （规则版本升级等），先把整组联检一遍并写回各自 meta.json，下面读缓存才能
            // 直接命中新报告；否则会沿用只算了自己那一份的旧结论（跨包引用全算缺失）。
            let qc_plan = crate::qc::plan(&ctx.mods_dir, &key);
            if qc_plan.is_group() && !crate::qc::scope_cached(&qc_plan) {
                crate::qc::refresh_scope(&ctx.mods_dir, &qc_plan);
            }

            // 三份缓存都按「算它时看到的 size + mtime」和现在比对，全对得上才走
            // 快路径：一次 vpk 都不开，也不写盘。缺任一份（老数据 / 文件刚换过）
            // 就重算一遍，顺手把三份都补齐，下次打开就能命中。
            //
            // 这几份数据都在同一个 meta.json 里，大 MOD 那份文件好几 MB；只读一次，
            // 缺的缓存也把已经读到的那几份带进回退路径，避免重复解析。
            let caches = addons::detail_caches_fresh_from(&path, size, mtime);
            let had_analysis = caches
                .as_ref()
                .and_then(|c| c.analysis.as_ref())
                .is_some();
            let (detail, fresh_detail) =
                addons::read_detail_cached(&path, &ctx.enabled, &key, caches)?;

            if !had_analysis {
                if let Some(analysis) = detail.analysis.as_ref() {
                    save_analysis(&ctx.mods_dir, &path, &key, analysis.clone(), size, mtime);
                }
            }
            // 只有这次真重算了才写盘。命中缓存时这几项一字未变，写一遍纯属
            // 机械盘 + 杀软下每次 ~110ms 的无谓开销。
            if fresh_detail.is_some() {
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
                    addons::persist_file_count(&path, &ctx.mods_dir, analysis.file_count, size, mtime);
                }
                // 质检结论：判定是这次遍历目录树顺带做的，写下去列表就能立刻按「无效」筛。
                if let Some(report) = detail.qc.as_ref() {
                    addons::store_qc(&path, &ctx.mods_dir, report, size, mtime);
                }
                // addoninfo / 地图信息也一并落盘，下次开详情就完全不用碰 vpk。
                if let Some(cache) = fresh_detail.as_ref() {
                    addons::store_detail_cache(&path, &ctx.mods_dir, cache, size, mtime);
                }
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
            settings.game_dir.as_deref().is_some_and(|dir| {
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

/// 算 sha1 并写进 `<MOD 目录>/meta.json` 缓存。
///
/// 全库扫描时不算哈希（读整份 VPK 太慢，几百毫秒的扫描会变成几秒），
/// 只有真的要展示时才补：打开合集详情、检查更新、比对两份文件是不是同一内容。
/// 默认命中缓存就返回；`force = true`（界面上的「重算 sha1」）一律重新读盘并回写缓存。
#[tauri::command]
pub async fn mods_sha1(
    state: State<'_, AppState>,
    library_id: Option<String>,
    files: Vec<String>,
    // 用户显式点「重算 sha1」时为 true：跳过 meta.json 里的缓存，真读一遍 VPK
    force: Option<bool>,
) -> AppResult<Vec<Sha1Result>> {
    let settings = state.settings()?;
    let force = force.unwrap_or(false);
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
        let cached = if !force && own_folder {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            addons::read_folder_meta(&path)
                .and_then(|m| m.cached_sha1(name, cached_size, cached_mtime))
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
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    // 大小 / 时间读不到就别写：写一条没有基线的记录等于下次也用不上
                    if let (Some(size), Some(mtime)) = (size, mtime) {
                        meta.store_sha1(name, &sha1, size, mtime);
                        addons::write_folder_meta(&path, &meta)?;
                    }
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

/// 多版本里「选中」哪一份（写 `<库>/.saferoom/versions.json`）。
///
/// 选中 = **启用时推给游戏的那一份**。同一份 MOD 新旧版并存时，游戏里只该有一份，
/// 到底用哪一版是用户的决定，所以记在库旁边跟着库走。
///
/// 这个命令只记选择、不动文件：真在游戏里的那份由随后的 `setEnabledMany` 换掉
/// （后端会把同组的其余版本一起撤掉），所以前端点「选中」时如果这份 MOD 正启着，
/// 得接连发两条。
#[tauri::command]
pub fn mods_version_pick(
    state: State<'_, AppState>,
    library_id: Option<String>,
    file_name: String,
) -> AppResult<String> {
    let settings = state.settings()?;
    let ctx = libraries::open(&settings, library_id.as_deref())?;
    let path = addons::resolve_inside(&ctx.mods_dir, &file_name)?;
    if !path.is_file() {
        return Err(AppError::other(
            "这一版的文件已经不在了（可能刚被删掉或改名）",
        ));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| AppError::other("文件名无法识别"))?;
    let base = addons::version_base(&file_name);
    let (_, picked) = crate::mods_meta::write_pick(&ctx.mods_dir, &base, name)?;
    Ok(picked)
}
