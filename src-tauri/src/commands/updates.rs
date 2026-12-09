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
}

/// `mods_check_updates` 的待查项。
///
/// 五元组拆开写会把「哪个 String 是 id、哪个是标题」埋进位置里，加字段时
/// 还得同步改元组两侧。
#[derive(Clone)]
struct UpdateTarget {
    file: String,
    id: String,
    title: String,
    version: Option<String>,
    known: Option<u64>,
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

    // 只查工坊来源的：本地导入的 MOD 没有「上游」可比
    let targets: Vec<UpdateTarget> = {
        let (mods, _) = scan_library(&ctx);
        mods.into_iter()
            .filter_map(|m| {
                if let Some(p) = &picked {
                    if !p.contains(&m.file_name) {
                        return None;
                    }
                }
                let id = m.workshop_id.clone()?;
                Some(UpdateTarget {
                    file: m.file_name.clone(),
                    id,
                    title: m
                        .custom_title
                        .or(m.workshop_title)
                        .unwrap_or_else(|| m.title.clone()),
                    version: m.version.clone(),
                    known: m.workshop_updated,
                })
            })
            .collect()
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
