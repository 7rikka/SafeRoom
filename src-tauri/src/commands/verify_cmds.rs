//! MOD 校验、冲突检测、批量校验。

use super::prelude::*;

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
    /// 这次顺手算出来的质检结论（勾了「解析 vpk」才有；和 `mod_qc` 同一套判定）
    pub qc: Option<crate::qc::QcSummary>,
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
pub(super) fn wait_download(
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
            // 浮层右侧已经有一个总进度百分比，这里再把阶段内百分比拼进来会把这行
            // 撑成两行（「校验中 145 MB / 195 MB」后面接「（74%）」）。字节数更具体，留它。
            task.message.trim().to_string()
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

        // 工坊 id / 版本基线都在这一个 MOD 自己的 meta.json 里。
        // 缺 `workshopId` 的老数据按 `<id>/<id>.vpk` 的存放形状认回来（和扫描
        // 那边同一口径）：不然列表标着「创意工坊」、校验却说「不是工坊来源」。
        let workshop_id = addons::workshop_id_or_path(&folder, &file_name);
        // 认回来的 id 顺手写回 meta（第 ⑦ 步统一落盘），下次不用再靠目录名猜
        if workshop_id.is_some()
            && folder
                .workshop_id
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
        {
            folder.workshop_id = workshop_id.clone();
        }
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
            qc: None,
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
                // 中文页标题的版本号可能还停在旧版（作者只改了原文标题）：按原文同步
                Some(title) => {
                    folder.cn_title = Some(addons::sync_cn_title_version(
                        folder.title.as_deref().unwrap_or(""),
                        title,
                    ))
                }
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
            // 前置 MOD（工坊页「必需物品」）就在这同一份 HTML 里，校验既然抓了
            // 这一页就顺手存进 meta.json；空列表不覆盖已有值，免得某次网页结构
            // 变动 / 限流没抓到就把之前存好的依赖洗掉。
            if !page.required_items.is_empty() {
                folder.required_items = page.required_items.clone();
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
                            // 按设置决定是否留档：下载器落盘前会把 `<id>.vpk` 改名成
                            // `<id>_v1.vpk`，关闭时新版直接覆盖旧版
                            next.keep_old = settings.keep_old_version_on_update;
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
        report.prev_sha1 = folder.recorded_sha1(&file_name).map(str::to_string);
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
                    // 按文件路由：当前版本写顶层，旧版写它自己那条 `oldVersions`
                    folder.store_files(&file_name, files, entry.size_bytes, entry.modified_at);

                    // 质检：判据就是刚读出来的这棵树，只多走一遍内存里的条目表，
                    // 不额外读盘——开了包却不判「装进去会不会生效」，等于白开一次。
                    // 走作用域版（`qc::inspect_for`）：同合集的分包并成一张引用图再
                    // 投影回本包，跨包引用不算缺失、只被兄弟包引用的文件不算冗余；
                    // 不在这里写兄弟分包的 meta（全库校验是 4 路并发，各自写各自的）。
                    // 不在合集里时就是原来的单包质检，结论与 `mod_qc` 完全同源。
                    let qc = crate::qc::inspect_for(&ctx.mods_dir, &file_name, addons::now_millis());
                    report.qc = Some(qc.summary());
                    folder.store_qc(&file_name, &qc, entry.size_bytes, entry.modified_at);
                    if qc.invalid() {
                        notes.push(format!(
                            "质检判定装了不生效：{}",
                            qc.issues
                                .first()
                                .map(|i| i.title.as_str())
                                .unwrap_or("原因见详情里的质检")
                        ));
                    }
                    entry
                }
                Err(err) => {
                    // 打不开也要把体积/修改时间拿到，报告得说清「这份文件坏了」
                    let entry = addons::load_mod(&file_name, &path, &ctx.enabled);
                    report.parse_error = Some(err.to_string());
                    report.local_size = entry.size_bytes;
                    bar.step("files");
                    // 打不开的包对游戏同样打不开：直接按 `invalid` 记下来，
                    // 列表的红标和「无效」筛选立刻能看到（和 `mod_qc` 一条路）
                    let qc = crate::qc::QcReport::broken(&err.to_string(), addons::now_millis());
                    report.qc = Some(qc.summary());
                    folder.store_qc(&file_name, &qc, entry.size_bytes, entry.modified_at);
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
                    folder.store_sha1(&file_name, &hash, entry.size_bytes, entry.modified_at);
                    report.sha1 = Some(hash);
                    if report.content_changed {
                        // 内容真换了：缓存的拆包分析属于上一版，留着会误导
                        // （下面统一写盘时那份也会被清掉）
                        folder.forget_analysis(&file_name);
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
                folder.store_content_tags(
                    &file_name,
                    &entry.content_tags,
                    entry.size_bytes,
                    entry.modified_at,
                );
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
                "校验 {file_name}：sha1 {}，{}，质检 {}",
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
                },
                report
                    .qc
                    .as_ref()
                    .map(|q| q.verdict.as_str())
                    .unwrap_or("未跑")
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
        // 质检结论只在「有问题」时才占一行：正常的那句说了也没人看，
        // 而「装了不生效」必须当场讲，不然用户还以为这趟校验把它修好了
        match report.qc.as_ref().map(|q| q.verdict.as_str()) {
            Some("invalid") => bits.push("装了不生效".into()),
            Some("warn") => bits.push("能用但有毛病".into()),
            _ => {}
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
/// `files` 传了就只校验这几个（列表里勾选的 MOD）；不传＝全库。
#[tauri::command]
pub fn verify_all_start(
    app: AppHandle,
    library_id: Option<String>,
    steps: Option<crate::verify_job::VerifySteps>,
    files: Option<Vec<String>>,
) -> AppResult<crate::verify_job::VerifyJobState> {
    crate::verify_job::start(&app, library_id.as_deref(), steps.unwrap_or_default(), files)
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
