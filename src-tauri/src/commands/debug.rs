//! 调试台、日志缓冲、缓存统计。

use super::prelude::*;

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

/// 上次启动是不是崩过。
///
/// 返回一句摘要（`时间 · 位置` 换行 `内容`），没有返回 null。读到就清掉——
/// 同一次崩溃只提示一次，不然用户每次启动都被吓一跳。完整报告（含 backtrace）
/// 留在配置目录的 `logs/crash-<毫秒>.txt` 里，让用户反馈时带上。
#[tauri::command]
pub fn crash_last_report() -> Option<String> {
    crate::crash::take_last()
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
