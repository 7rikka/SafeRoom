//! 代理、出口、CDN、流量账、请求模式。

use super::prelude::*;

/// 旧版「下载 MOD 本身是否走 HTTP 代理」开关：打开 = 跟随网络设置，关闭 = 直连。
///
/// 只影响拉文件那一段：解析直链、读物品信息、工坊页始终只看「网络设置」。
/// 新界面不再直接调它，保留给旧前端 / 深链兼容。
#[tauri::command]
pub fn download_proxy_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<bool> {
    let target = if enabled {
        DOWNLOAD_EGRESS_FOLLOW
    } else {
        DOWNLOAD_EGRESS_DIRECT
    };
    let settings = state.mutate_settings(|s| {
        s.set_download_egress(target);
    })?;
    logs::cmd(
        "settings",
        if enabled {
            "下载出口：跟随网络设置"
        } else {
            "下载出口：直连"
        },
    );
    sync_download_egress_side_effects(&app, &settings);
    Ok(enabled)
}

/// 切换下载出口 / IP 优选后，优选池的建/清与排队任务徽标同步。
fn sync_download_egress_side_effects(app: &AppHandle, settings: &Settings) {
    // 需要 IP 优选（或 Steam 浏览加速）时先把池子建起来（缓存为空就顺手测一轮），
    // 否则线程切过去也没有节点可用；都不需要时才把池清掉。
    if crate::cdn_ip::pool_needed(settings) {
        crate::cdn_ip::ensure_pool(settings);
        crate::cdn_ip::start_if_stale(app);
    } else {
        crate::cdn_ip::drop_pool();
    }
    let egress = crate::egress::of(settings);
    if let Some(state) = app.try_state::<AppState>() {
        for task in state
            .downloads
            .refresh_pending_egress(egress.proxy.as_deref(), egress.cdn)
        {
            downloads::emit_task(app, &task);
        }
    }
}

/// 下载出口四档：跟随网络设置 / 直连 / 代理 / IP 优选。
///
/// 下载文件（`cdn.steamusercontent.com`）走哪条路，只作用于拉 MOD 文件这一段；
/// 解析直链、工坊页、列表、更新仍然只看全局「网络设置」。四档一次只有一个成立：
/// - `follow`：跟随网络设置（Steam 浏览加速运行中 → 加速，否则 HTTP 代理 → 同一代理，否则直连）
/// - `direct`：直连，不走代理也不用 Steam 浏览加速
/// - `proxy`：固定走「网络设置」里保存的 HTTP 代理地址（不经过 Steam 浏览加速）
/// - `cdn`：IP 优选，直连并把 CDN 域名钉到测速最快的节点（自动打开 IP 优选开关）
///
/// 正在下载的任务也会换：下载线程每取一块前看一眼全局出口（见 `egress` 模块），
/// 变了就重建连接，不用整轮重来，也不用用户手动暂停再开始。
#[tauri::command]
pub fn download_egress_set(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: String,
) -> AppResult<String> {
    let mode = mode.trim().to_ascii_lowercase();
    let canonical = mode.as_str();
    if ![
        DOWNLOAD_EGRESS_FOLLOW,
        DOWNLOAD_EGRESS_DIRECT,
        DOWNLOAD_EGRESS_PROXY,
        DOWNLOAD_EGRESS_CDN,
    ]
    .contains(&canonical)
    {
        return Err(AppError::other(format!("未知的下载出口：{mode}")));
    }
    let settings = state.mutate_settings(|s| {
        s.set_download_egress(canonical);
    })?;
    logs::cmd(
        "settings",
        match canonical {
            DOWNLOAD_EGRESS_FOLLOW => "下载出口：跟随网络设置",
            DOWNLOAD_EGRESS_DIRECT => "下载出口：直连",
            DOWNLOAD_EGRESS_PROXY => "下载出口：代理",
            _ => "下载出口：IP 优选",
        },
    );
    sync_download_egress_side_effects(&app, &settings);
    Ok(canonical.to_string())
}

// ---------------------------------------------------------------------------
// IP 优选 / CDN 节点优选
// ---------------------------------------------------------------------------

/// 开启 / 关闭 IP 优选（独立开关）。
///
/// - 开启：打开开关并自动建池；缓存为空 / 过期时启动一轮测速。
/// - 关闭：关掉开关并清空节点池；依赖它的 Steam 浏览加速一并关闭，
///   下载出口若是「IP 优选」则切回「跟随网络设置」。
///
/// 返回整份新设置，界面一次同步 ipOptimize / steamAccel / downloadEgress 等字段。
#[tauri::command]
pub async fn ip_optimize_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<Settings> {
    if enabled {
        state.mutate_settings(|s| s.ip_optimize = true)?;
        logs::info("settings", "IP 优选已开启");
        let settings = state.settings()?;
        crate::cdn_ip::ensure_pool(&settings);
        crate::cdn_ip::start_if_stale(&app);
        return Ok(settings);
    }

    let previous = state.settings()?;
    let was_accel = previous.steam_accel;
    let settings = state.mutate_settings(|s| {
        s.ip_optimize = false;
        // 依赖 IP 优选的出口 / 加速不能留在「开着却没有节点」的状态
        if s.effective_download_egress() == DOWNLOAD_EGRESS_CDN {
            s.set_download_egress(DOWNLOAD_EGRESS_FOLLOW);
        }
        s.steam_accel = false;
    })?;
    if was_accel {
        let _ = crate::accel::stop(&state).await;
    }
    crate::cdn_ip::drop_pool();
    logs::info("settings", "IP 优选已关闭");
    // mutate 返回的快照可能早于 stop() 内部的 egress::sync，重新取一份最新的
    state.settings().or(Ok(settings))
}

/// 旧版「打开 / 关闭 CDN 节点优选」开关：保留给旧前端 / 深链兼容，
/// 等价于开启 / 关闭独立的 IP 优选开关。
#[tauri::command]
pub async fn cdn_optimize_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<bool> {
    ip_optimize_set(app, state, enabled).await?;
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
    let next = state.mutate_settings(move |s| s.download_cdn_ip = saved)?;
    // 换节点就得重建池：旧池还钉在原来的 IP 上；Steam 浏览加速 / IP 优选还开着就按新值重建
    crate::cdn_ip::drop_pool();
    if crate::cdn_ip::pool_needed(&next) {
        crate::cdn_ip::ensure_pool(&next);
    }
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

/// 保存全局 HTTP 代理地址（空字符串表示清空并退回无代理）。
///
/// 非空保存会把全局代理切到「HTTP 代理」；清空则回到「无代理」。
/// 全局代理与 Steam 浏览加速相互独立：这里不再停掉正在运行的 Steam 浏览加速，
/// 新地址会同步给加速代理作为非 Steam 隧道与兜底上游。
#[tauri::command]
pub async fn proxy_set(
    state: State<'_, AppState>,
    proxy: String,
) -> AppResult<Option<String>> {
    let trimmed = proxy.trim().to_string();
    if trimmed.is_empty() {
        state.mutate_settings(|s| {
            s.proxy = None;
            if s.effective_proxy_mode() == PROXY_MODE_HTTP {
                s.proxy_mode = PROXY_MODE_NONE.to_string();
            }
        })?;
        logs::cmd("settings", "全局代理：无代理（直连）");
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
        s.proxy_mode = PROXY_MODE_HTTP.to_string();
        if let Some((user, pass)) = creds.as_ref() {
            s.proxy_username = Some(user.clone());
            s.proxy_password = Some(pass.clone());
        }
    })?;
    logs::cmd("settings", "全局代理：HTTP 代理");
    Ok(Some(clean))
}

/// 切换全局代理：`none` 无代理 / `http` HTTP 代理。
///
/// 全局代理是兜底方案：非 Steam 请求走它；Steam 相关请求在 Steam 浏览加速不可用时
/// 也回退到它。与 Steam 浏览加速互不影响，不会停掉正在运行的 Steam 浏览加速。
/// `http` 需要已经保存过代理地址，没填就报错让界面先把地址填好。
///
/// 旧值 `accel` 保留兼容：等价于开启 Steam 浏览加速（全局代理保持不变）。
/// 返回整份新设置，界面一次同步 proxyMode / proxy / steamAccel 等字段。
#[tauri::command]
pub async fn proxy_mode_set(app: AppHandle, state: State<'_, AppState>, mode: String) -> AppResult<Settings> {
    let wanted = match mode.trim().to_ascii_lowercase().as_str() {
        PROXY_MODE_NONE => PROXY_MODE_NONE,
        PROXY_MODE_HTTP => PROXY_MODE_HTTP,
        PROXY_MODE_ACCEL => PROXY_MODE_ACCEL,
        _ => return Err(AppError::other("未知的全局代理模式")),
    };
    if wanted == PROXY_MODE_ACCEL {
        return steam_accel_set(app, state, true).await;
    }
    let current = state.settings()?;
    if wanted == PROXY_MODE_HTTP
        && current.proxy.as_deref().map(str::trim).unwrap_or("").is_empty()
    {
        return Err(AppError::other("请先填写 HTTP 代理地址"));
    }
    state.mutate_settings(|s| s.proxy_mode = wanted.to_string())?;
    logs::info(
        "settings",
        if wanted == PROXY_MODE_HTTP {
            "全局代理切换为 HTTP 代理"
        } else {
            "全局代理切换为无代理（直连）"
        },
    );
    state.settings()
}

/// 开启 / 关闭 Steam 浏览加速（原「本地加速」）。
///
/// - 开启：先写配置再拉起本机加速代理（起不来就回滚开关、把错误抛给界面）；
///   成功后自动拉取可用优选 IP（复用 CDN 优选的测速缓存，过期或为空才重测）。
/// - 关闭：先关开关再停掉本机加速代理；下载出口不是「IP 优选」时顺手清掉优选池。
///
/// 返回整份新设置，界面一次同步 steamAccel 等字段。
#[tauri::command]
pub async fn steam_accel_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<Settings> {
    if enabled {
        let previous = state.settings()?;
        // 启用 Steam 浏览加速时自动打开 IP 优选，加速代理的上游直接从节点池取 IP
        state.mutate_settings(|s| {
            s.steam_accel = true;
            s.ip_optimize = true;
        })?;
        if let Err(err) = crate::accel::start(&state).await {
            // 起不来就回滚，别让界面显示「已启用」实际却不可用
            if !previous.steam_accel && !previous.ip_optimize {
                let _ = state.mutate_settings(|s| {
                    s.steam_accel = false;
                    s.ip_optimize = false;
                });
            } else if !previous.steam_accel {
                let _ = state.mutate_settings(|s| s.steam_accel = false);
            }
            return Err(err);
        }
        logs::info("settings", "Steam 浏览加速已开启（自动启用 IP 优选）");
        let settings = state.settings()?;
        // 自动从 IP 优选获取 IP：先按现有缓存建池，缓存为空 / 过期再触发一轮测速
        crate::cdn_ip::ensure_pool(&settings);
        crate::cdn_ip::start_if_stale(&app);
        state.settings()
    } else {
        state.mutate_settings(|s| s.steam_accel = false)?;
        crate::accel::stop(&state).await?;
        logs::info("settings", "Steam 浏览加速已关闭");
        let settings = state.settings()?;
        // IP 优选是独立开关：只有它和下载出口都不需要节点池时才清池
        if !crate::cdn_ip::pool_needed(&settings) {
            crate::cdn_ip::drop_pool();
        }
        Ok(settings)
    }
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

/// 设置页「网络测试」：把程序实际会打的七条链路各探一次。
///
/// 必须 async + `spawn_blocking`：七条并行也要等最慢的那条（最长 10 秒），
/// 同步命令跑在主线程上会把整窗连同「测试中…」一起冻住。
#[tauri::command]
pub async fn net_check(state: State<'_, AppState>) -> AppResult<crate::netcheck::Report> {
    let settings = state.settings()?;
    tauri::async_runtime::spawn_blocking(move || crate::netcheck::run(&settings))
        .await
        .map_err(|e| AppError::other(format!("网络测试任务异常: {e}")))
}
