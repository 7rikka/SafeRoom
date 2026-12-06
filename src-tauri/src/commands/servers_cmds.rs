//! 服务器列表、收藏与探测。

use super::prelude::*;
use super::*;

/// 直连某个服务器：`steam://connect/ip:port` 会同时完成「启动游戏 + 进服」。
#[tauri::command]
pub fn server_connect(addr: String) -> AppResult<()> {
    open_external(&connect_url(&addr)?)
}

/// L4D2 的 Steam AppID 是 550，`rungameid` 会先拉起 Steam 再进游戏。
pub(super) const GAME_URL: &str = "steam://rungameid/550";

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
    }
}
