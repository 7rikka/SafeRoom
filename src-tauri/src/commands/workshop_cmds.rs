//! 工坊查询与下载队列。

use super::prelude::*;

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
// 参数即前端查询条件，收进结构体反而要多维护一层 DTO，与 ipc 契约也不再一一对应。
#[allow(clippy::too_many_arguments)]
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

/// 全部重试：把所有失败 / 已取消的历史任务重新放回队列（合集只重下没成的文件）。
/// 返回重试的顶层任务数。
#[tauri::command]
pub fn download_retry_all(app: AppHandle, state: State<'_, AppState>) -> AppResult<usize> {
    let n = state.downloads.retry_all();
    if n > 0 {
        // 同单条重试：立刻按当前设置补上出口标记，卡片不用等到 worker 取到才从「直连」跳成「代理」
        if let Ok(settings) = state.settings() {
            let egress = crate::egress::of(&settings);
            for task in state.downloads.list() {
                if task.status == "queued" {
                    state
                        .downloads
                        .mark_egress(&task.key, egress.proxy.as_deref(), egress.cdn);
                }
            }
        }
        emit_all_tasks(&app, &state);
        downloads::ensure_worker(&app);
    }
    Ok(n)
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
