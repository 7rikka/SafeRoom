//! meta.json 读写、标题回填与规范化。

use super::prelude::*;
use super::*;

use std::time::Duration;

/// 「补全工坊信息」的中止开关：几千条的长循环里每处理一条看一次。
///
/// 只置位不杀线程——手上那条 `workshop::fetch` 有 12 秒超时，等它自己回来
/// 比强行打断安全（半截写进 meta.json 才是麻烦）。
pub(super) static BACKFILL_CANCEL: AtomicBool = AtomicBool::new(false);

/// 被限流后第一次等多久，之后每次翻倍，封顶 [`RATE_WAIT_MAX`]。
const RATE_WAIT_START: Duration = Duration::from_secs(5);
const RATE_WAIT_MAX: Duration = Duration::from_secs(60);
/// 退避之后还是连着被限流这么多次，就认定「这一轮没戏了」，收手。
const RATE_GIVE_UP: u32 = 3;
/// 两条之间至少隔这么久。接口本身没限我们的时候，一秒十几条也算在刷。
const ITEM_PACE: Duration = Duration::from_millis(250);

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
        // 第三项是「只差中文标题」：那种条目除了工坊网页没别的可抓，网页一旦被限流
        // 就该整批跳过，否则下次启动还是要为它们各打一次接口（接口给了也没用）。
        let pending: Vec<(String, String, bool)> = mods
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
                // 接口能给的这几样（标题 / 发布时间 / 简介）。
                // 标签不再算「缺」：不少物品接口本来就返回空 tags（登录墙物品尤其），
                // 拿它当待补条件会让这类物品每次启动都重抓一遍网页、刷两条警告。
                let core_missing = meta.title.is_none()
                    || meta.published_at.unwrap_or(0) == 0
                    || meta.description.is_none();
                // 空串表示「抓过、页面确实没有中文标题」，不算缺
                let cn_missing = want_cn && meta.cn_title.is_none();
                if !core_missing && !cn_missing {
                    return None;
                }
                (core_missing || cn_missing).then_some((m.file_name, id, !core_missing))
            })
            .collect();
        if pending.is_empty() {
            return Ok(0);
        }
        // 新一轮开始，清掉上次留下的中止标记
        BACKFILL_CANCEL.store(false, Ordering::Relaxed);
        logs::info(
            "mods",
            format!("{} 个工坊 MOD 缺标题/发布时间，开始补", pending.len()),
        );
        let mut filled = 0usize;
        let mut touched = 0usize;
        let mut skipped = 0usize;
        // 连续被限流的次数 / 下一次退避要等多久
        let mut limited_streak = 0u32;
        let mut wait = RATE_WAIT_START;
        for (name, id, page_only) in pending {
            // 一条要打两三次网络，几千条就是几小时：每处理一条看一眼要不要收手。
            // 中止时已经写进 meta.json 的那部分不受影响，只跳过剩下的。
            if BACKFILL_CANCEL.load(Ordering::Relaxed) {
                logs::info(
                    "mods",
                    format!("补全已中止：本轮处理 {touched} 个，剩下的下次启动再补"),
                );
                break;
            }
            // 网页正在限流冷却、这条又只差中文标题：这一轮对它做不了任何事，跳过
            if page_only && workshop::page_cooling_down() {
                skipped += 1;
                continue;
            }
            match workshop::fetch(&id, &settings, None) {
                Ok(item) => {
                    limited_streak = 0;
                    wait = RATE_WAIT_START;
                    if !item.title.trim().is_empty() {
                        filled += 1;
                    }
                    // 全部写进 MOD 自己的 meta.json：作者存 SteamID64，其余接口字段
                    // （filename / file_size / file_url / preview_url / 订阅收藏浏览数）
                    // 一并补上
                    let abs = ctx.mods_dir.join(&name);
                    let mut folder = addons::read_folder_meta(&abs).unwrap_or_default();
                    folder.fill_workshop(&item);
                    // 「抓过、页面没有中文标题 / 页面压根抓不到」都记一笔（空串），
                    // 省得下次启动又抓一次网页、又刷两条警告——`finish_entry` 不把
                    // 空串当标题，界面照旧回退到原文标题。
                    // 登录墙物品网页返回 HTTP 200 错误页，`page_ok` 是 false，以前
                    // 就因为这里不写哨兵，每启动都把它当待补重抓一遍。
                    // 但网页正在限流冷却时不写：那只是暂时抓不到，留着下次重试。
                    if want_cn && folder.cn_title.is_none() && !workshop::page_cooling_down() {
                        folder.cn_title = Some(String::new());
                    }
                    if let Err(err) = addons::write_folder_meta(&abs, &folder) {
                        logs::warn("mods", format!("写 {name} 的 meta.json 失败：{err}"));
                    }
                    touched += 1;
                }
                // 没网/被限流就跳过，不影响其它 MOD
                Err(err) => {
                    logs::warn("mods", format!("补标题失败 {name} · {err}"));
                    if err.is_rate_limited() {
                        limited_streak += 1;
                        // 退避之后还是限流，就别再一条条试了：这几千条一轮下来
                        // 只会把限流时间越拖越长，剩下的留给下次启动。
                        if limited_streak >= RATE_GIVE_UP {
                            logs::warn(
                                "mods",
                                format!(
                                    "连续 {limited_streak} 条被工坊限流，本轮停下\
                                     （已补 {touched} 个，剩下的下次启动再补）"
                                ),
                            );
                            break;
                        }
                        logs::info("mods", format!("被限流，等 {} 秒再继续", wait.as_secs()));
                        std::thread::sleep(wait);
                        wait = (wait * 2).min(RATE_WAIT_MAX);
                    }
                }
            }
            // 两条之间留一点间隔：接口没限我们的时候，一秒十几条也算在刷
            std::thread::sleep(ITEM_PACE);
        }
        if skipped > 0 {
            logs::info(
                "mods",
                format!("{skipped} 条只差中文标题，工坊网页正在限流冷却，本轮跳过"),
            );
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
            // 中文页标题的版本号可能落后于原文标题：写回前按原文同步末尾版本号
            let page_title = page.title.as_deref().unwrap_or("").trim();
            folder.cn_title = Some(addons::sync_cn_title_version(
                folder.title.as_deref().unwrap_or(""),
                page_title,
            ));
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
        // 和扫描同一口径：meta 缺 workshopId 的老数据按 `<id>/<id>.vpk` 认回来，
        // 不然这里直接返回 None，详情面板打开时永远不补标题/标签/简介
        let Some(id) = addons::workshop_id_or_path(&meta, &file_name) else {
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
    /// 工坊星级 1–5（来自工坊网页；没抓到或没评分是 `None`）
    pub rating: Option<u8>,
    /// 工坊评价条数
    pub rating_count: Option<u64>,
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
        // 中文标题末尾的版本号跟原文标题对齐（老 meta.json 可能还留着旧版本号）
        let cn_title = meta.cn_title.as_deref().map(|cn| {
            addons::sync_cn_title_version(meta.title.as_deref().unwrap_or(""), cn)
        });
        Self {
            workshop_id: meta.workshop_id,
            title: meta.title,
            cn_title,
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
            rating: meta.rating,
            rating_count: meta.rating_count,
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
            (stem.len() >= 6 && stem.bytes().all(|b| b.is_ascii_digit())).then(|| stem.to_string())
        })
        .ok_or_else(|| AppError::other("不是工坊来源的 MOD，网页上没有简介"))?;

    let page =
        tauri::async_runtime::spawn_blocking(move || workshop::page_desc_fresh(&id, &settings))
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
    if let Some(title) = page
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        // 中文页标题的版本号可能落后于原文标题：按原文同步末尾版本号
        let synced = addons::sync_cn_title_version(meta.title.as_deref().unwrap_or(""), title);
        if meta.cn_title.as_deref().map(str::trim) != Some(synced.as_str()) {
            meta.cn_title = Some(synced);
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
    // 「必需物品」也在这一页里，顺手更新前置列表；抓不到（空）就不动已有值
    if !page.required_items.is_empty() {
        meta.required_items = page.required_items.clone();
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
                if let Ok(part) = handle.join() { all.extend(part) }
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
