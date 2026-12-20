//! 本机 Steam 登录状态 + 正在玩 L4D2 的好友（首页右侧那张卡片）。
//!
//! - **登录状态**全部本地可读：`tasklist` 看 steam.exe 在不在跑、注册表
//!   `ActiveProcess\ActiveUser` 看当前登录账号、`config\loginusers.vdf` 取昵称、
//!   `config\avatarcache\<steamid64>.png` 取本机账号头像。不需要任何网络。
//! - **好友动态**（谁在玩 L4D2、服务器地址）有两路来源：
//!   - 配了 Web API Key（「API 模式」）就走 Steam Web API：
//!     `ISteamUser/GetFriendList` + `ISteamUser/GetPlayerSummaries`；
//!   - 没配 Key 就走本机 Steam 客户端组件（`steam_local`），不用申请 Key。
//!   两路都拿不到时 `error` 写明原因，由界面提示；`friends_source` 标明这次
//!   好友数据来自哪一边。
//! - 好友所在服务器：Web API 取 `gameserverip` 字段（对方不公开时是空串），
//!   本机来源取好友对局的服务器地址。拿到地址后由前端调已有的 `server_detail`
//!   （A2S_INFO）把服务器名、地图、人数这些查回来。

use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::settings::Settings;

const FRIEND_LIST_URL: &str = "https://api.steampowered.com/ISteamUser/GetFriendList/v1/";
const SUMMARIES_URL: &str = "https://api.steampowered.com/ISteamUser/GetPlayerSummaries/v2/";
/// L4D2 的 AppID（`GetPlayerSummaries` 的 `gameid` 字段）。
pub const L4D2_APP_ID: &str = "550";
/// `GetPlayerSummaries` 一次最多 100 个 steamid。
const SUMMARIES_BATCH: usize = 100;
/// 好友列表不会秒变：缓存 10 分钟，省得每次刷新首页都把它重拉一遍。
const FRIEND_LIST_TTL: Duration = Duration::from_secs(600);
/// 头像只用来画一枚小圆图，超过这个大小就放弃（正常 64px 图几 KB）。
const MAX_AVATAR_BYTES: u64 = 256 * 1024;

/// 当前登录的本机 Steam 账号。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SteamAccount {
    pub steamid: String,
    pub persona: String,
    /// 本地头像缓存转成的 data URL；没有缓存时为 `None`
    pub avatar: Option<String>,
}

/// 正在玩 L4D2 的一位好友。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlayingFriend {
    pub steamid: String,
    pub name: String,
    pub avatar: Option<String>,
    /// `gameextrainfo`，例如 `Left 4 Dead 2`
    pub game_name: Option<String>,
    /// 好友当前所在服务器（`ip:端口`）；对方未公开时是 `None`
    pub server_ip: Option<String>,
}

/// 首页卡片要的全部信息，一次调用拿完。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamPresence {
    /// steam.exe 是否在运行（tasklist 判定）
    pub running: bool,
    /// 运行中且注册表里有非零 ActiveUser 才算已登录
    pub logged_in: bool,
    pub account: Option<SteamAccount>,
    /// 当前请求模式配了可用的 Web API Key（配了就走 Web API，否则走本机客户端）
    pub api_ready: bool,
    /// 好友数据来源：`local` = 本机 Steam 客户端，`webapi` = 带 Key 请求，`None` = 没取到
    pub friends_source: Option<&'static str>,
    pub friends: Vec<PlayingFriend>,
    /// 本次查询的毫秒时间戳
    pub updated_at: u64,
    /// 好友动态查询失败的原因；本地登录状态不受影响
    pub error: Option<String>,
}

/* ---------------- 对外入口 ---------------- */

/// 采集一次首页卡片要的全部数据。同步阻塞（网络请求），命令层放 `spawn_blocking`。
pub fn presence(settings: &Settings) -> SteamPresence {
    let mut out = SteamPresence {
        running: crate::steam_config::steam_running(),
        logged_in: false,
        account: None,
        api_ready: settings.is_own_key() && settings.steam_api_key().is_some(),
        friends_source: None,
        friends: Vec::new(),
        updated_at: crate::libraries::now_millis(),
        error: None,
    };
    if !out.running {
        return out;
    }
    let Some(root) = crate::steam_config::steam_root() else {
        return out;
    };
    let Some(account_id) = crate::steam_config::registry_active_user()
        .and_then(|raw| raw.trim().parse::<u32>().ok())
    else {
        return out;
    };

    out.logged_in = true;
    let steamid = steamid64_of(account_id);
    let users = std::fs::read_to_string(root.join("config").join("loginusers.vdf"))
        .map(|text| parse_login_users(&text))
        .unwrap_or_default();
    let persona = users
        .iter()
        .find(|u| u.steamid == steamid)
        .map(|u| u.persona.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| format!("账号 {steamid}"));
    let avatar = local_avatar(&root.join("config").join("avatarcache"), &steamid);
    out.account = Some(SteamAccount {
        steamid: steamid.clone(),
        persona,
        avatar,
    });

    // 配了 Key 就用 Web API；没配 Key 才走本机 Steam 客户端（免申请 Key）
    if out.api_ready {
        out.friends_source = Some("webapi");
        match friends_playing_l4d2(&steamid, settings) {
            Ok(friends) => out.friends = friends,
            Err(err) => out.error = Some(err.to_string()),
        }
    } else {
        match crate::steam_local::playing_friends() {
            Ok(friends) => {
                out.friends = friends;
                out.friends_source = Some("local");
            }
            Err(err) => out.error = Some(err.to_string()),
        }
    }
    out
}

/* ---------------- 本地：账号 / 昵称 / 头像 ---------------- */

/// 32 位账号 id（userdata 目录名 / ActiveUser）→ 个人 SteamID64。
///
/// 个人账号的 SteamID64 恒为 `76561197960265728 + 账号 id`（Steam 的固定基数）。
pub fn steamid64_of(account_id: u32) -> String {
    (76_561_197_960_265_728u64 + u64::from(account_id)).to_string()
}

/// `loginusers.vdf` 里的一个账号。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginUser {
    pub steamid: String,
    pub persona: String,
    pub account_name: Option<String>,
    pub most_recent: bool,
}

/// 解析 `config/loginusers.vdf` 的 `users` 块。
///
/// 文件结构是 Valve 的 KeyValues 文本：
/// ```text
/// "users" { "76561198085723701" { "AccountName" "_seventh7" "PersonaName" "MitaKind" ... } }
/// ```
/// 这里只读不写，解析失败一律返回空表（卡片退回显示 SteamID），不抛错。
pub fn parse_login_users(text: &str) -> Vec<LoginUser> {
    let Ok(tokens) = vdf_tokens(text) else {
        return Vec::new();
    };
    let mut i = 0;
    while i < tokens.len() {
        if matches!(&tokens[i], Tok::Str(key) if key.eq_ignore_ascii_case("users"))
            && matches!(tokens.get(i + 1), Some(Tok::Open))
        {
            i += 2;
            return parse_users_block(&tokens, &mut i);
        }
        i += 1;
    }
    Vec::new()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Str(String),
    Open,
    Close,
}

/// 把 KeyValues 文本切成词法单元：带引号字符串（处理转义）、`{`、`}`、裸词。
///
/// 条件标签 `[!$WIN32]` 这类在 loginusers.vdf 里不会出现，遇到时整段跳过，
/// 免得把里面的 `[` `]` 当成账号内容。
fn vdf_tokens(src: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut chars = src.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            c if c.is_whitespace() => {
                chars.next();
            }
            '{' => {
                chars.next();
                out.push(Tok::Open);
            }
            '}' => {
                chars.next();
                out.push(Tok::Close);
            }
            '[' => {
                chars.next();
                for n in chars.by_ref() {
                    if n == ']' {
                        break;
                    }
                }
            }
            '"' => {
                chars.next();
                let mut s = String::new();
                let mut closed = false;
                while let Some(n) = chars.next() {
                    match n {
                        '\\' => match chars.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some('"') => s.push('"'),
                            Some('\\') => s.push('\\'),
                            Some(other) => {
                                s.push('\\');
                                s.push(other);
                            }
                            None => break,
                        },
                        '"' => {
                            closed = true;
                            break;
                        }
                        other => s.push(other),
                    }
                }
                if !closed {
                    return Err("字符串没闭合".to_string());
                }
                out.push(Tok::Str(s));
            }
            _ => {
                let mut s = String::new();
                while let Some(&n) = chars.peek() {
                    if n.is_whitespace() || matches!(n, '"' | '{' | '}' | '[') {
                        break;
                    }
                    s.push(n);
                    chars.next();
                }
                if s.is_empty() {
                    chars.next();
                } else {
                    out.push(Tok::Str(s));
                }
            }
        }
    }
    Ok(out)
}

fn parse_users_block(toks: &[Tok], i: &mut usize) -> Vec<LoginUser> {
    let mut out = Vec::new();
    while *i < toks.len() {
        match &toks[*i] {
            Tok::Close => {
                *i += 1;
                break;
            }
            Tok::Str(id) if crate::authors::is_steam_id64(id) => {
                let id = id.clone();
                *i += 1;
                if !matches!(toks.get(*i), Some(Tok::Open)) {
                    continue;
                }
                *i += 1;
                let mut user = LoginUser {
                    steamid: id,
                    persona: String::new(),
                    account_name: None,
                    most_recent: false,
                };
                while *i < toks.len() {
                    match &toks[*i] {
                        Tok::Close => {
                            *i += 1;
                            break;
                        }
                        Tok::Open => {
                            skip_block(toks, i);
                        }
                        Tok::Str(key) => {
                            let key = key.to_ascii_lowercase();
                            *i += 1;
                            let value = match toks.get(*i) {
                                Some(Tok::Str(v)) => {
                                    *i += 1;
                                    Some(v.clone())
                                }
                                _ => None,
                            };
                            if let Some(v) = value {
                                match key.as_str() {
                                    "personaname" => user.persona = v,
                                    "accountname" => user.account_name = Some(v),
                                    "mostrecent" => user.most_recent = v.trim() == "1",
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                out.push(user);
            }
            _ => {
                *i += 1;
            }
        }
    }
    out
}

/// 跳过从当前位置开始的整个 `{ … }` 块（当前位置是 `Open`）。
fn skip_block(toks: &[Tok], i: &mut usize) {
    let mut depth = 0usize;
    while *i < toks.len() {
        match &toks[*i] {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Str(_) => {}
        }
        *i += 1;
        if depth == 0 {
            break;
        }
    }
}

/// 本机账号头像：Steam 把当前账号的头像缓存在 `config\avatarcache\<steamid64>.png`。
fn local_avatar(dir: &Path, steamid: &str) -> Option<String> {
    for (ext, mime) in [("png", "image/png"), ("jpg", "image/jpeg")] {
        let path = dir.join(format!("{steamid}.{ext}"));
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if bytes.is_empty() || bytes.len() as u64 > MAX_AVATAR_BYTES {
            continue;
        }
        let mime = sniff_image_mime(&bytes).unwrap_or(mime);
        return Some(data_url(&bytes, mime));
    }
    None
}

fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

pub(crate) fn data_url(bytes: &[u8], mime: &str) -> String {
    use base64::Engine;
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/* ---------------- Steam Web API：好友 / 玩家摘要 ---------------- */

/// 带 Key 请求一个 JSON 接口。Key 走 query 参数，日志只记状态与耗时，不打 URL。
pub(crate) fn get_json(
    agent: &ureq::Agent,
    url: &str,
    query: &[(&str, &str)],
    key: &str,
    op: &str,
) -> AppResult<String> {
    let started = Instant::now();
    let mut req = agent.get(url);
    for (name, value) in query {
        req = req.query(name, value);
    }
    let resp = req
        .call()
        .map_err(|err| crate::workshop::steam_http_error(err, key, op))?;
    let status = crate::netstat::status_code(&resp);
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop);
    crate::logs::net(
        "http",
        format!(
            "← {op} {status} · {}ms · {} 字节（key 已隐藏）",
            started.elapsed().as_millis(),
            text.len()
        ),
    );
    Ok(text)
}

/// `ISteamUser/GetFriendList` 的响应：取 `friendslist.friends[].steamid`。
pub(crate) fn parse_friend_ids(text: &str) -> AppResult<Vec<String>> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| AppError::other(format!("好友列表返回格式异常：{e}")))?;
    if let Some(message) = value.pointer("/response/message").and_then(|v| v.as_str()) {
        let success = value
            .pointer("/response/success")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if success != 1 {
            return Err(AppError::other(format!(
                "好友列表拿不到：{message}（Steam 隐私设置里的「好友列表」需要公开）"
            )));
        }
    }
    let Some(list) = value.pointer("/friendslist/friends").and_then(|v| v.as_array()) else {
        if value.pointer("/friendslist").is_some() {
            return Ok(Vec::new());
        }
        return Err(AppError::other("好友列表返回里没有 friends 字段"));
    };
    Ok(list
        .iter()
        .filter_map(|f| f.get("steamid").and_then(|v| v.as_str()))
        .filter(|id| crate::authors::is_steam_id64(id))
        .map(str::to_string)
        .collect())
}

/// `ISteamUser/GetPlayerSummaries` 里我们关心的字段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerSummary {
    pub steamid: String,
    pub name: String,
    /// `avatarmedium`（64px），失败时依次退到 full / 原图
    pub avatar_url: Option<String>,
    pub game_id: Option<String>,
    pub game_name: Option<String>,
    pub server_ip: Option<String>,
}

fn str_field(obj: &serde_json::Value, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) fn parse_player_summaries(text: &str) -> AppResult<Vec<PlayerSummary>> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| AppError::other(format!("好友状态返回格式异常：{e}")))?;
    let players = value
        .pointer("/response/players")
        .and_then(|v| v.as_array())
        .ok_or_else(|| AppError::other("好友状态返回里没有 players 字段"))?;
    Ok(players
        .iter()
        .map(|p| PlayerSummary {
            steamid: str_field(p, "steamid").unwrap_or_default(),
            name: str_field(p, "personaname").unwrap_or_default(),
            avatar_url: str_field(p, "avatarmedium")
                .or_else(|| str_field(p, "avatarfull"))
                .or_else(|| str_field(p, "avatar")),
            game_id: str_field(p, "gameid"),
            game_name: str_field(p, "gameextrainfo"),
            server_ip: str_field(p, "gameserverip"),
        })
        .collect())
}

/// 只留下正在玩 L4D2 的（`gameid == 550`）。
pub(crate) fn filter_playing_l4d2(players: &[PlayerSummary]) -> Vec<PlayerSummary> {
    players
        .iter()
        .filter(|p| p.game_id.as_deref() == Some(L4D2_APP_ID))
        .cloned()
        .collect()
}

/// `gameserverip` 的规范化：只认 `IPv4:端口` 或 `[IPv6]:端口`。
///
/// 接口给的是空串或标准地址，但不拿它直接去发 UDP——先框死格式，避免把
/// 奇怪的返回值（或带协议头）原样交给 A2S 查询。
pub fn normalize_server_ip(raw: &str) -> Option<String> {
    let text = raw
        .trim()
        .strip_prefix("steam://")
        .unwrap_or(raw.trim())
        .trim();
    if text.is_empty() {
        return None;
    }
    // 交给标准库的地址解析器验一遍：端口范围、IPv4 每段 ≤255、IPv6 括号格式都在里面
    if text.starts_with('[') {
        text.parse::<std::net::SocketAddr>().ok()?;
    } else {
        // 只收 IP:端口；`SocketAddrV4` 不接受域名，顺手挡住把域名当服务器地址的情况
        text.parse::<std::net::SocketAddrV4>().ok()?;
    }
    Some(text.to_string())
}

/// 只抓 Steam 头像 CDN 的图，其他域名的 URL 一律不请求。
fn fetch_avatar(agent: &ureq::Agent, url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split('/').next()?;
    if !host.ends_with(".steamstatic.com") && host != "steamstatic.com" {
        return None;
    }
    let resp = agent.get(url).call().ok()?;
    let bytes = crate::netstat::read_bytes(resp, crate::netstat::NetKind::Image, MAX_AVATAR_BYTES).ok()?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_AVATAR_BYTES {
        return None;
    }
    Some(data_url(&bytes, sniff_image_mime(&bytes).unwrap_or("image/jpeg")))
}

/* ---------------- 好友列表缓存 ---------------- */

struct FriendCache {
    steamid: String,
    ids: Vec<String>,
    at: Instant,
}

static FRIEND_CACHE: OnceLock<Mutex<Option<FriendCache>>> = OnceLock::new();

fn cache_get(steamid: &str) -> Option<Vec<String>> {
    let guard = FRIEND_CACHE.get_or_init(|| Mutex::new(None)).lock().ok()?;
    let entry = guard.as_ref()?;
    (entry.steamid == steamid && entry.at.elapsed() < FRIEND_LIST_TTL).then(|| entry.ids.clone())
}

fn cache_put(steamid: &str, ids: &[String]) {
    if let Ok(mut guard) = FRIEND_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        *guard = Some(FriendCache {
            steamid: steamid.to_string(),
            ids: ids.to_vec(),
            at: Instant::now(),
        });
    }
}

fn friend_ids(agent: &ureq::Agent, steamid: &str, key: &str) -> AppResult<Vec<String>> {
    if let Some(ids) = cache_get(steamid) {
        return Ok(ids);
    }
    let text = get_json(
        agent,
        FRIEND_LIST_URL,
        &[("key", key), ("steamid", steamid), ("relationship", "friend")],
        key,
        "好友列表",
    )?;
    let ids = parse_friend_ids(&text)?;
    cache_put(steamid, &ids);
    Ok(ids)
}

/// 拉好友列表 + 分批摘要，筛出正在玩 L4D2 的并带上头像。
fn friends_playing_l4d2(steamid: &str, settings: &Settings) -> AppResult<Vec<PlayingFriend>> {
    let key = settings
        .steam_api_key()
        .ok_or_else(|| AppError::other("还没配置 Steam Web API Key（设置 → 访问模式）"))?;
    let agent = crate::workshop::http_agent(settings.proxy_url().as_deref())?;
    let ids = friend_ids(&agent, steamid, &key)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut players = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(SUMMARIES_BATCH) {
        let joined = chunk.join(",");
        let text = get_json(
            &agent,
            SUMMARIES_URL,
            &[("key", &key), ("steamids", &joined)],
            &key,
            "好友状态",
        )?;
        players.extend(parse_player_summaries(&text)?);
    }

    Ok(filter_playing_l4d2(&players)
        .into_iter()
        .map(|p| PlayingFriend {
            avatar: p
                .avatar_url
                .as_deref()
                .and_then(|url| fetch_avatar(&agent, url)),
            name: if p.name.is_empty() {
                format!("好友 {}", p.steamid)
            } else {
                p.name
            },
            steamid: p.steamid,
            game_name: p.game_name,
            server_ip: p.server_ip.as_deref().and_then(normalize_server_ip),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_id_maps_to_steamid64() {
        assert_eq!(steamid64_of(125_457_973), "76561198085723701");
        assert_eq!(steamid64_of(0), "76561197960265728");
    }

    #[test]
    fn login_users_vdf_parses_persona() {
        let text = r#"
"users"
{
	"76561198085723701"
	{
		"AccountName"		"_seventh7"
		"PersonaName"		"MitaKind"
		"RememberPassword"		"1"
		"MostRecent"		"1"
	}
	"76561198258169716"
	{
		"AccountName"		"7rikka"
		"PersonaName"		"\"666\""
		"MostRecent"		"0"
	}
}
"#;
        let users = parse_login_users(text);
        assert_eq!(users.len(), 2);
        assert_eq!(users[0].steamid, "76561198085723701");
        assert_eq!(users[0].persona, "MitaKind");
        assert_eq!(users[0].account_name.as_deref(), Some("_seventh7"));
        assert!(users[0].most_recent);
        assert_eq!(users[1].persona, "\"666\"");
        assert!(!users[1].most_recent);
    }

    #[test]
    fn broken_vdf_returns_empty() {
        assert!(parse_login_users("\"users\" { \"76561198085723701\" { \"PersonaName\" \"x").is_empty());
        assert!(parse_login_users("").is_empty());
    }

    #[test]
    fn friend_list_reads_ids_and_reports_private() {
        let ok = r#"{"friendslist":{"friends":[{"steamid":"76561198085723701","relationship":"friend","friend_since":1},{"steamid":"not-an-id"},{"steamid":"76561198258169716","relationship":"friend","friend_since":2}]}}"#;
        assert_eq!(
            parse_friend_ids(ok).unwrap(),
            vec!["76561198085723701".to_string(), "76561198258169716".to_string()]
        );
        let empty = r#"{"friendslist":{"friends":[]}}"#;
        assert!(parse_friend_ids(empty).unwrap().is_empty());
        let denied = r#"{"response":{"success":2,"message":"Access Denied"}}"#;
        assert!(parse_friend_ids(denied).unwrap_err().to_string().contains("Access Denied"));
    }

    #[test]
    fn player_summaries_filter_l4d2() {
        let text = r#"{"response":{"players":[
            {"steamid":"76561198085723701","personaname":"MitaKind","avatarmedium":"https://avatars.steamstatic.com/a.jpg","gameid":"550","gameextrainfo":"Left 4 Dead 2","gameserverip":"203.0.113.9:27015"},
            {"steamid":"76561198258169716","personaname":"666","avatar":"https://avatars.steamstatic.com/b.jpg","gameid":"730","gameextrainfo":"Counter-Strike 2","gameserverip":""},
            {"steamid":"76561198000000000","personaname":"idle"}
        ]}}"#;
        let players = parse_player_summaries(text).unwrap();
        assert_eq!(players.len(), 3);
        let playing = filter_playing_l4d2(&players);
        assert_eq!(playing.len(), 1);
        assert_eq!(playing[0].name, "MitaKind");
        assert_eq!(playing[0].avatar_url.as_deref(), Some("https://avatars.steamstatic.com/a.jpg"));
        assert_eq!(normalize_server_ip(playing[0].server_ip.as_deref().unwrap()).as_deref(), Some("203.0.113.9:27015"));
        assert!(players[1].server_ip.is_none(), "空串按没给处理");
        assert!(players[2].game_id.is_none());
    }

    #[test]
    fn server_ip_is_normalized_strictly() {
        assert_eq!(normalize_server_ip(" 1.2.3.4:27015 ").as_deref(), Some("1.2.3.4:27015"));
        assert_eq!(normalize_server_ip("steam://5.6.7.8:27016").as_deref(), Some("5.6.7.8:27016"));
        assert_eq!(normalize_server_ip("[2001:db8::1]:27015").as_deref(), Some("[2001:db8::1]:27015"));
        assert_eq!(normalize_server_ip(""), None);
        assert_eq!(normalize_server_ip("1.2.3.4"), None, "没有端口不认");
        assert_eq!(normalize_server_ip("1.2.3.4:abc"), None);
        assert_eq!(normalize_server_ip("example.com:27015"), None, "只认 IP，别被域名引流");
        assert_eq!(normalize_server_ip("1.2.3.999:27015").as_deref(), None, "四段齐全才 IPv4");
        assert_eq!(normalize_server_ip("1.2.3.4:70000"), None, "端口越界不认");
        assert_eq!(normalize_server_ip("[2001:db8::1]"), None, "IPv6 没端口不认");
    }
}
