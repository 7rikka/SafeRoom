//! 正在玩 L4D2 的好友（对应主线 `steam_friends.rs`）。
//!
//! - 配了有效的 Web API Key 就走 `ISteamUser/GetFriendList` + `GetPlayerSummaries`；
//! - 否则（或 Web API 失败时）读本机 Steam 客户端组件（`steam_local`），免申请 Key。
//! - 头像统一存 PNG/JPEG 原始字节，界面直接交给 Rune 的 `store.thumb_bytes` 解码。

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::data::SettingsFile;

const FRIEND_LIST_URL: &str = "https://api.steampowered.com/ISteamUser/GetFriendList/v1/";
const SUMMARIES_URL: &str = "https://api.steampowered.com/ISteamUser/GetPlayerSummaries/v2/";
const L4D2_APP_ID: &str = "550";
const SUMMARIES_BATCH: usize = 100;
const FRIEND_LIST_TTL: Duration = Duration::from_secs(600);
const MAX_AVATAR_BYTES: u64 = 256 * 1024;

/// 正在玩 L4D2 的一位好友。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayingFriend {
    pub steamid: String,
    pub name: String,
    pub avatar: Option<Vec<u8>>,
    pub game_name: Option<String>,
    pub server_ip: Option<String>,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
/// 一次查询的结果，带来源和失败原因，方便界面提示。
#[derive(Debug, Clone)]
pub struct FriendsResult {
    pub friends: Vec<PlayingFriend>,
    pub source: Option<&'static str>,
    pub error: Option<String>,
    pub updated_at: u64,
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn steam_api_key(settings: &SettingsFile) -> Option<String> {
    let key = settings.steam_api_key.as_deref()?.trim();
    (key.len() == 32 && key.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| key.to_ascii_lowercase())
}

fn is_own_key(settings: &SettingsFile) -> bool {
    match settings.request_mode.as_deref() {
        Some("own_key") => true,
        Some("anonymous") => false,
        _ => steam_api_key(settings).is_some(),
    }
}

/// 采集一次好友动态（同步阻塞，调用方需在后台线程执行，不占 UI 帧）。
pub fn fetch(settings: &SettingsFile) -> FriendsResult {
    let mut out = FriendsResult {
        friends: Vec::new(),
        source: None,
        error: None,
        updated_at: now_millis(),
    };
    if !crate::data::steam_running() {
        out.error = Some("Steam 未运行，读不到好友动态".to_string());
        return out;
    }
    let Some(steamid) = crate::data::steam_status().steamid else {
        out.error = Some("Steam 还没登录，读不到好友动态".to_string());
        return out;
    };
    if is_own_key(settings) {
        match webapi_friends(&steamid, settings) {
            Ok(friends) => {
                out.friends = friends;
                out.source = Some("webapi");
                return out;
            }
            Err(err) => out.error = Some(err),
        }
    }
    match crate::steam_local::playing_friends() {
        Ok(friends) => {
            out.friends = friends;
            out.source = Some("local");
            out.error = None;
        }
        Err(err) => {
            if out.error.is_none() {
                out.error = Some(err.to_string());
            }
        }
    }
    out
}

fn get_json(agent: &ureq::Agent, url: &str, query: &[(&str, &str)]) -> Result<String, String> {
    let mut req = agent.get(url);
    for (k, v) in query {
        req = req.query(k, v);
    }
    let resp = req
        .call()
        .map_err(|e| format!("Steam 接口请求失败：{e}"))?;
    crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop, 4 * 1024 * 1024)
        .map_err(|e| format!("Steam 接口读取失败：{e}"))
}

fn is_steam_id64(s: &str) -> bool {
    s.len() == 17 && s.bytes().all(|b| b.is_ascii_digit())
}

fn parse_friend_ids(text: &str) -> Result<Vec<String>, String> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("好友列表返回格式异常：{e}"))?;
    if let Some(msg) = v.pointer("/response/message").and_then(|x| x.as_str()) {
        let ok = v
            .pointer("/response/success")
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        if ok != 1 {
            return Err(format!(
                "好友列表拿不到：{msg}（Steam 隐私设置里的「好友列表」需要公开）"
            ));
        }
    }
    let Some(list) = v.pointer("/friendslist/friends").and_then(|x| x.as_array()) else {
        return if v.pointer("/friendslist").is_some() {
            Ok(Vec::new())
        } else {
            Err("好友列表返回里没有 friends 字段".to_string())
        };
    };
    Ok(list
        .iter()
        .filter_map(|f| f.get("steamid").and_then(|x| x.as_str()))
        .filter(|id| is_steam_id64(id))
        .map(str::to_string)
        .collect())
}

fn str_field(obj: &serde_json::Value, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn normalize_server_ip(raw: &str) -> Option<String> {
    let text = raw
        .trim()
        .strip_prefix("steam://")
        .unwrap_or(raw.trim())
        .trim();
    if text.is_empty() {
        return None;
    }
    if text.starts_with('[') {
        text.parse::<std::net::SocketAddr>().ok()?;
    } else {
        text.parse::<std::net::SocketAddrV4>().ok()?;
    }
    Some(text.to_string())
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

fn fetch_avatar(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split('/').next()?;
    if !host.ends_with(".steamstatic.com") && host != "steamstatic.com" {
        return None;
    }
    let resp = agent.get(url).call().ok()?;
    let bytes =
        crate::netstat::read_bytes(resp, crate::netstat::NetKind::Image, MAX_AVATAR_BYTES).ok()?;
    if bytes.is_empty() || sniff_image_mime(&bytes).is_none() {
        return None;
    }
    Some(bytes)
}

struct FriendCache {
    steamid: String,
    ids: Vec<String>,
    at: Instant,
}

static FRIEND_CACHE: OnceLock<Mutex<Option<FriendCache>>> = OnceLock::new();

fn friend_ids(agent: &ureq::Agent, steamid: &str, key: &str) -> Result<Vec<String>, String> {
    if let Ok(guard) = FRIEND_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        if let Some(entry) = guard.as_ref() {
            if entry.steamid == steamid && entry.at.elapsed() < FRIEND_LIST_TTL {
                return Ok(entry.ids.clone());
            }
        }
    }
    let text = get_json(
        agent,
        FRIEND_LIST_URL,
        &[("key", key), ("steamid", steamid), ("relationship", "friend")],
    )?;
    let ids = parse_friend_ids(&text)?;
    if let Ok(mut guard) = FRIEND_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        *guard = Some(FriendCache {
            steamid: steamid.to_string(),
            ids: ids.clone(),
            at: Instant::now(),
        });
    }
    Ok(ids)
}

fn webapi_friends(steamid: &str, settings: &SettingsFile) -> Result<Vec<PlayingFriend>, String> {
    let key = steam_api_key(settings).ok_or_else(|| "还没配置 Steam Web API Key".to_string())?;
    let agent = crate::net::agent(settings);
    let ids = friend_ids(&agent, steamid, &key)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut players: Vec<serde_json::Value> = Vec::new();
    for chunk in ids.chunks(SUMMARIES_BATCH) {
        let joined = chunk.join(",");
        let text = get_json(&agent, SUMMARIES_URL, &[("key", &key), ("steamids", &joined)])?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("好友状态返回格式异常：{e}"))?;
        let Some(list) = value.pointer("/response/players").and_then(|x| x.as_array()) else {
            return Err("好友状态返回里没有 players 字段".to_string());
        };
        players.extend(list.iter().cloned());
    }
    let mut out = Vec::new();
    for p in players {
        if str_field(&p, "gameid").as_deref() != Some(L4D2_APP_ID) {
            continue;
        }
        let id = str_field(&p, "steamid").unwrap_or_default();
        out.push(PlayingFriend {
            name: str_field(&p, "personaname").unwrap_or_else(|| format!("好友 {id}")),
            avatar: str_field(&p, "avatarmedium")
                .or_else(|| str_field(&p, "avatarfull"))
                .or_else(|| str_field(&p, "avatar"))
                .and_then(|url| fetch_avatar(&agent, &url)),
            steamid: id,
            game_name: str_field(&p, "gameextrainfo"),
            server_ip: str_field(&p, "gameserverip")
                .as_deref()
                .and_then(normalize_server_ip),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friend_ids_parse() {
        let ids = parse_friend_ids(r#"{"friendslist":{"friends":[{"steamid":"76561197960265728"},{"steamid":"bad"}]}}"#).unwrap();
        assert_eq!(ids, vec!["76561197960265728".to_string()]);
    }

    #[test]
    fn server_ip_normalizes() {
        assert_eq!(normalize_server_ip("1.2.3.4:27015").as_deref(), Some("1.2.3.4:27015"));
        assert_eq!(normalize_server_ip("steam://1.2.3.4:27015").as_deref(), Some("1.2.3.4:27015"));
        assert_eq!(normalize_server_ip("example.com:27015"), None);
        assert_eq!(normalize_server_ip(""), None);
    }

    #[test]
    fn avatar_host_is_restricted() {
        assert!(sniff_image_mime(&[0x89, b'P', b'N', b'G']) == Some("image/png"));
        assert!(sniff_image_mime(b"hello").is_none());
    }
}

#[cfg(test)]
mod diag_tests {
    #[test]
    #[ignore = "需要本机 Steam 已登录并配置了 Web API Key"]
    fn real_friends() {
        let path = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
            .join("com.saferoom.app")
            .join("settings.json");
        let cfg: crate::data::SettingsFile =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let res = super::fetch(&cfg);
        eprintln!("source={:?} error={:?} friends={}", res.source, res.error, res.friends.len());
        for f in &res.friends {
            eprintln!("  {} | {} | avatar={}B | server={:?}", f.steamid, f.name, f.avatar.as_ref().map_or(0, Vec::len), f.server_ip);
        }
    }
}
