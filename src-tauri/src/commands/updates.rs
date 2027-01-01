//! 工坊更新检查与本应用自动更新。

use super::prelude::*;
use super::*;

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
    /// 同一个工坊物品在库里的**其它份**（更新时留档的 `<id>_v1.vpk` 之类）。
    ///
    /// 它们和这一行是同一份 MOD 的不同版本，带的是同一个工坊 id，所以不单独占一行：
    /// 查一次就够了，更新也只该入队一次。留着这份清单是为了在界面上说一句
    /// 「库里还有几份旧版」，以及写基线时一起记上。
    pub siblings: Vec<String>,
}

/// `mods_check_updates` 的待查项：**一个工坊物品**，不是一个文件。
///
/// 同一个物品在库里常常有两份（`<id>.vpk` + `<id>_v1.vpk`），按文件各查一遍的话，
/// 弹窗里会出现两行标题、时间、版本完全一样的「有新版」，计数也虚高一倍；而下载
/// 队列按工坊 id 去重，点第二行只会回一句「已经在队列里了」，那行的「有新版」
/// 还挂着不消。
///
/// 五元组拆开写会把「哪个 String 是 id、哪个是标题」埋进位置里，加字段时
/// 还得同步改元组两侧。
#[derive(Clone)]
struct UpdateTarget {
    /// 代表这一行的文件：优先当前版本（文件名不带 `_vN`）
    file: String,
    id: String,
    title: String,
    version: Option<String>,
    known: Option<u64>,
    /// 同组的其它份（旧版留档），不单独占行
    siblings: Vec<String>,
}

/// 检查更新的进度事件（`mods://updates-progress`）。
///
/// 前端只留最新一条，画一条和扫描/启用共用样式的细进度条；发失败也不影响检查本身。
fn emit_check_progress(app: &AppHandle, done: usize, total: usize) {
    let _ = app.emit(
        "mods://updates-progress",
        serde_json::json!({ "done": done, "total": total }),
    );
}

/// 归并前的「一项」：库里的一个文件。
///
/// 单独拆出来是为了让 `group_by_item` 能当纯函数测——命令体里带着扫描和网络，
/// 想验「两份文件只出一行」只能真跑一遍。
struct UpdateFile {
    file: String,
    id: String,
    title: String,
    version: Option<String>,
    known: Option<u64>,
}

/// 把同一工坊物品的多个文件归并成一项：代表当前版本，其余进 `siblings`。
///
/// 归并的键是工坊 id（不是文件名）：作者自己叫 `xxx_v2.vpk` 的文件没有 `_v1` 兄弟时
/// 就是独立的一份，而 `<id>_v1.vpk` 一定是我们自己留档出来的旧版。
fn group_by_item(files: Vec<UpdateFile>) -> Vec<UpdateTarget> {
    let mut groups: Vec<UpdateTarget> = Vec::new();
    // id → 在 groups 里的下标
    let mut slot: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for f in files {
        match slot.get(&f.id).copied() {
            Some(i) => {
                let group = &mut groups[i];
                // 谁当代表：当前版本（文件名不带 `_vN`）优先。已经在场的是当前版本，
                // 或者新来的这份也是旧版，那新来的就只是「同组的另一份」
                if addons::is_current_version(&group.file) || !addons::is_current_version(&f.file) {
                    group.siblings.push(f.file);
                } else {
                    let old = std::mem::replace(&mut group.file, f.file);
                    group.siblings.push(old);
                }
                // 基线是「这个物品上次在工坊是什么时间」，同组各份记的是同一件事；
                // 代表那份还没建立基线时借兄弟的用，别让用户又看一遍「第一次检查」
                if group.known.unwrap_or(0) == 0 {
                    group.known = f.known;
                }
                if group.version.is_none() {
                    group.version = f.version;
                }
            }
            None => {
                slot.insert(f.id.clone(), groups.len());
                groups.push(UpdateTarget {
                    file: f.file,
                    id: f.id,
                    title: f.title,
                    version: f.version,
                    known: f.known,
                    siblings: Vec::new(),
                });
            }
        }
    }
    groups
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
    app: AppHandle,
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

    // 只查工坊来源的：本地导入的 MOD 没有「上游」可比。
    //
    // 按工坊 id 归并成「物品」：同一份 MOD 的 `_v1` 兄弟是旧版留档，不是另一个 MOD。
    // 归并后发给 Steam 的请求也少了——多版本越多的库省得越多。
    let targets: Vec<UpdateTarget> = {
        let (mods, _) = scan_library(&ctx);
        let files: Vec<UpdateFile> = mods
            .into_iter()
            .filter(|m| match &picked {
                Some(p) => p.contains(&m.file_name),
                None => true,
            })
            .filter_map(|m| {
                Some(UpdateFile {
                    file: m.file_name.clone(),
                    id: m.workshop_id.clone()?,
                    title: m
                        .custom_title
                        .or(m.workshop_title)
                        .unwrap_or_else(|| m.title.clone()),
                    version: m.version.clone(),
                    known: m.workshop_updated,
                })
            })
            .collect();
        group_by_item(files)
    };

    if targets.is_empty() {
        return Ok(Vec::new());
    }

    // 接口一物品一次请求，串行几十个要半分钟。分几条线程各跑一段，
    // 每条内部仍是串行——Steam 那边也不喜欢一次涌上来几十个请求。
    //
    // 每个 MOD 都要往 Steam 打一次请求，整库一轮是十几秒到半分钟，只把按钮
    // 改成「检查中…」看不出还剩多少，所以每查完一个就报一次进度。
    let total = targets.len();
    let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    emit_check_progress(&app, 0, total);

    const WORKERS: usize = 6;
    let chunk = targets.len().div_ceil(WORKERS).max(1);
    let mut handles = Vec::new();
    for part in targets.chunks(chunk) {
        let part = part.to_vec();
        let settings = settings.clone();
        let app = app.clone();
        let done = done.clone();
        handles.push(std::thread::spawn(move || {
            let mut out = Vec::with_capacity(part.len());
            for target in part {
                let UpdateTarget {
                    file,
                    id,
                    title,
                    version,
                    known,
                    siblings,
                } = target;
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
                            siblings,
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
                        siblings,
                    },
                };
                out.push(row);
                // 失败的那条也算查完：进度条要走到头，别停在 5/6 让人以为卡住
                let finished = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                emit_check_progress(&app, finished, total);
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

    // 第一次检查到的工坊 MOD：把基线记下来，下次才比得出来。
    // 同组的旧版也一起记：哪天当前版本被删掉，`_v1` 就顶上来当代表，
    // 别让它退回去重新「第一次检查」。
    for row in rows
        .iter()
        .filter(|r| r.error.is_none() && r.remote_updated > 0)
    {
        if row.known_updated.unwrap_or(0) == 0 {
            save_workshop_baseline(&ctx.mods_dir, &row.file, Some(row.remote_updated));
            for sibling in &row.siblings {
                save_workshop_baseline(&ctx.mods_dir, sibling, Some(row.remote_updated));
            }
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

/// 下载某个 MOD 的新版。
///
/// 是否保留旧版由设置 `keep_old_version_on_update` 决定：开启时旧文件改名成
/// `<id>_v1.vpk` 留档，旧版默认禁用；关闭时新版直接覆盖旧版，不再保留副本。
/// 同一张地图两份 vpk 同时启用，游戏里会各加载一次，冲突起来是「地图错乱」
/// 这种最难查的问题，所以保留下来的旧版不会和新版一起启用。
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
    task.keep_old = settings.keep_old_version_on_update;
    if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
        task.title = title;
    }
    if let Some(thumb) = thumb.filter(|t| !t.is_empty()) {
        task.thumb = Some(thumb);
    }
    downloads::enqueue(&app, task)
}

/* ---------------- 在线更新 ---------------- */

/// 更新相关的设置（前端改完直接拿这个对象回填界面）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePrefs {
    pub channel: String,
    pub auto_check: bool,
    pub url: String,
    /// 手工指定的线路 id；空 = 自动选择
    pub line: String,
}

fn update_prefs(settings: &Settings) -> UpdatePrefs {
    UpdatePrefs {
        channel: settings.update_channel().to_string(),
        auto_check: settings.auto_check_update,
        url: settings.update_url(),
        line: settings.update_line().unwrap_or_default(),
    }
}

/// 保存更新设置：四个字段都是可选的，只传改动的那个。
#[tauri::command]
pub fn update_settings_set(
    state: State<'_, AppState>,
    channel: Option<String>,
    auto: Option<bool>,
    url: Option<String>,
    line: Option<String>,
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
    // 线路 id 只允许小写字母数字和 . - _：认不出 / 不合法的一律当自动（空）
    let line = line.map(|raw| {
        let trimmed = raw.trim().to_ascii_lowercase();
        let valid = !trimmed.is_empty()
            && trimmed.len() <= 64
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_');
        if valid {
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
        if let Some(line) = line.clone() {
            s.update_line = line;
        }
    })?;
    let settings = state.settings()?;
    Ok(update_prefs(&settings))
}

/// 逐条探测更新线路的可用性：返回每条线路是否可用、HTTP 状态、耗时和失败原因。
/// 后端并行请求（每条一个线程、超时 8 秒），不改设置，也不影响之后的检查/下载。
#[tauri::command]
pub async fn update_probe_lines(
    state: State<'_, AppState>,
) -> AppResult<Vec<update::LineProbe>> {
    let settings = state.settings()?;
    let url = settings.update_url();
    let proxy = settings.proxy_url();
    tauri::async_runtime::spawn_blocking(move || update::probe(&url, proxy.as_deref()))
        .await
        .map_err(|e| AppError::other(format!("探测更新线路任务异常: {e}")))
}

/// 查一次更新。没新版本时返回的 `newer` 是 false，前端据此决定要不要弹窗。
#[tauri::command]
pub async fn update_check(app: AppHandle, state: State<'_, AppState>) -> AppResult<update::UpdateCheck> {
    let settings = state.settings()?;
    let url = settings.update_url();
    let channel = settings.update_channel().to_string();
    let proxy = settings.proxy_url();
    let line = settings.update_line();
    let current = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        update::check(&url, &channel, proxy.as_deref(), &current, line.as_deref())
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
    let line = settings.update_line();
    let config_dir = state
        .config_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let out_dir = config_dir.join("updates");
    let handle = app.clone();
    let path = tauri::async_runtime::spawn_blocking(move || {
        update::download(&url, sha256.as_deref(), &out_dir, proxy.as_deref(), line.as_deref(), |phase, done, total| {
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
    if ext == "exe" {
        // 单文件 exe 更新包就是新版本的 SafeRoom 本身。以前直接从 updates 目录里跑，
        // 原位置那份旧 exe 永远不换，下次从快捷方式/协议启动还是旧版、又提示更新。
        // 现在把新 exe 当「替身」拉起来，由它等本进程退出后把新版本写回当前 exe 的
        // 位置并从那里启动（见 self_update 模块）；替身自己处理继承的环境变量。
        let current = std::env::current_exe().map_err(AppError::Io)?;
        crate::self_update::spawn_replacer(&canonical, &current)?;
    } else {
        // msi：照旧直接运行安装程序，由安装程序接管。
        // 1. 旧进程还要 1.2 秒才退出，新实例带着重启暗号去等单实例互斥量，
        //    不能当「二次启动」转发一下就把自己关掉（见 single_instance::acquire）；
        // 2. 旧进程设置过 WEBVIEW2_USER_DATA_FOLDER，环境变量会被子进程继承；
        //    不去掉的话新实例会抢占旧实例正在关闭的 WebView2 profile，窗口还没建出来就崩，
        //    只在配置目录留下 boot.pending。
        std::process::Command::new(&canonical)
            .env(crate::single_instance::RELAUNCH_ENV, "1")
            .env_remove("WEBVIEW2_USER_DATA_FOLDER")
            .spawn()
            .map_err(|err| AppError::other(format!("启动安装程序失败：{err}")))?;
    }
    // 给新进程一点时间起来，再退出自己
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

#[cfg(test)]
mod tests {
    use super::*;

    fn f(file: &str, id: &str) -> UpdateFile {
        UpdateFile {
            file: file.to_string(),
            id: id.to_string(),
            title: format!("MOD {id}"),
            version: Some("v3.71".to_string()),
            known: None,
        }
    }

    #[test]
    fn same_workshop_id_collapses_into_one_row() {
        // 库里同时有当前版本和留档旧版：检查更新只该出一行
        let out = group_by_item(vec![f("3847237298/3847237298_v1.vpk", "3847237298"), f("3847237298/3847237298.vpk", "3847237298")]);
        assert_eq!(out.len(), 1, "{:?}", out.len());
        // 代表是当前版本，旧版进 siblings
        assert_eq!(out[0].file, "3847237298/3847237298.vpk");
        assert_eq!(out[0].siblings, ["3847237298/3847237298_v1.vpk"]);
    }

    #[test]
    fn current_version_wins_regardless_of_scan_order() {
        let out = group_by_item(vec![f("123/123.vpk", "123"), f("123/123_v1.vpk", "123"), f("123/123_v2.vpk", "123")]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].file, "123/123.vpk");
        assert_eq!(out[0].siblings.len(), 2);
    }

    #[test]
    fn different_workshop_ids_stay_separate() {
        let out = group_by_item(vec![f("111/111.vpk", "111"), f("222/222.vpk", "222")]);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|t| t.siblings.is_empty()));
    }

    #[test]
    fn sibling_baseline_stands_in_for_missing_representative() {
        // 旧版记过基线、当前版本还没有：别让用户又看一遍「第一次检查」
        let mut old = f("9/9_v1.vpk", "9");
        old.known = Some(1_700_000_000_000);
        let out = group_by_item(vec![f("9/9.vpk", "9"), old]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].known, Some(1_700_000_000_000));
    }
}
