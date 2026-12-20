//! 当前 Steam 账号在 L4D2 下订阅的创意工坊 MOD：列表 / 订阅 / 取消订阅。
//!
//! **只能走 Steam Web API（自带 Key）**：本机 Steam 客户端的 `ISteamUGC`
//! 只在完整走完客户端初始化注册（`SteamAPI_Init`）的进程里才会创建，
//! 外部进程直接 `CreateInterface` + `CreateSteamPipe` 拿到的 `GetISteamUGC`
//! 恒为空指针（实测 `SteamUGC021/020/019` 全是 NULL）。所以这里的三个操作
//! 全部落到 Web API：
//!
//! - 列表：`IPublishedFileService/GetUserFiles/v1`，`type=mysubscriptions`，分页取；
//! - 订阅 / 取消订阅：`IPublishedFileService/Subscribe|Unsubscribe/v1`，
//!   成败看响应头 `X-eresult`（`1` 才算成功；HTTP 200 不代表成功）。
//!
//! Key 只放请求里，日志与错误文本一律不带 Key。

use std::time::Instant;

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::settings::Settings;

const GET_FILES_URL: &str = "https://api.steampowered.com/IPublishedFileService/GetUserFiles/v1/";
const SUBSCRIBE_URL: &str = "https://api.steampowered.com/IPublishedFileService/Subscribe/v1/";
const UNSUBSCRIBE_URL: &str = "https://api.steampowered.com/IPublishedFileService/Unsubscribe/v1/";
/// `GetUserFiles` 一页最多 100 条
const PAGE_SIZE: usize = 100;
/// 翻页上限：防接口异常时停不下来（1000 个订阅已经远超正常玩家的量）
const MAX_PAGES: usize = 10;
/// 没有 Key 时统一的提示，卡片与弹窗共用这一句
pub const NEED_KEY: &str =
    "管理已订阅的 L4D2 MOD 需要 Steam Web API Key：请到「设置 → 访问模式」选择自带 Key 并填入 Key";

/// 订阅列表里的一个工坊物品。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubscribedItem {
    pub id: String,
    pub title: String,
    pub preview_url: Option<String>,
    pub short_description: Option<String>,
    pub file_size: u64,
    pub subscriptions: u64,
    pub favorited: u64,
    pub time_created: u64,
    pub time_updated: u64,
    pub banned: bool,
}

/// `GetUserFiles(type=mysubscriptions)` 的整理结果。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionsPayload {
    pub steamid: String,
    pub items: Vec<SubscribedItem>,
    pub updated_at: u64,
}

/* ---------------- 对外入口 ---------------- */

/// 当前账号在 L4D2 下的订阅列表（自动翻页）。
pub fn subscriptions(settings: &Settings) -> AppResult<SubscriptionsPayload> {
    let key = require_key(settings)?;
    let steamid = current_steamid()?;
    let agent = crate::workshop::http_agent(settings.proxy_url().as_deref())?;
    let mut items: Vec<SubscribedItem> = Vec::new();
    for page in 1..=MAX_PAGES {
        let page_text = page.to_string();
        let size_text = PAGE_SIZE.to_string();
        let text = crate::steam_friends::get_json(
            &agent,
            GET_FILES_URL,
            &[
                ("key", key.as_str()),
                ("steamid", steamid.as_str()),
                ("appid", crate::steam_friends::L4D2_APP_ID),
                ("type", "mysubscriptions"),
                ("page", page_text.as_str()),
                ("numperpage", size_text.as_str()),
                ("return_short_description", "1"),
                ("return_previews", "1"),
            ],
            &key,
            "已订阅 MOD 列表",
        )?;
        let batch = parse_user_files(&text)?;
        let count = batch.len();
        items.extend(batch);
        if count < PAGE_SIZE {
            break;
        }
    }
    Ok(SubscriptionsPayload {
        steamid,
        items,
        updated_at: crate::libraries::now_millis(),
    })
}

/// 订阅（`subscribe = true`）或取消订阅一个工坊物品。
///
/// 取消订阅对「本来就没订阅」的物品也会返回成功（幂等），所以界面不用先查列表。
pub fn set_subscription(settings: &Settings, id: &str, subscribe: bool) -> AppResult<()> {
    let id = id.trim();
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::other("工坊 ID 必须是一串数字（例如 3482847628）"));
    }
    let key = require_key(settings)?;
    let agent = crate::workshop::http_agent(settings.proxy_url().as_deref())?;
    let (url, op) = if subscribe {
        (SUBSCRIBE_URL, "订阅 MOD")
    } else {
        (UNSUBSCRIBE_URL, "取消订阅 MOD")
    };
    let mut form: Vec<(&str, &str)> = vec![
        ("key", key.as_str()),
        ("publishedfileid", id),
        ("list_type", "mysubscriptions"),
        ("appid", crate::steam_friends::L4D2_APP_ID),
        ("notify_client", "0"),
    ];
    if subscribe {
        // 带上前置依赖：和客户端里点「订阅」的效果一致
        form.push(("include_dependencies", "1"));
    }
    crate::logs::net("http", format!("→ {op} POST（id={id}，key 已隐藏）"));
    let started = Instant::now();
    let resp = agent
        .post(url)
        .send_form(form)
        .map_err(|err| crate::workshop::steam_http_error(err, &key, op))?;
    let status = crate::netstat::status_code(&resp);
    let eresult = crate::netstat::header_str(&resp, "x-eresult").map(str::to_string);
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop);
    crate::logs::net(
        "http",
        format!(
            "← {op} {status} · x-eresult={} · {}ms · {} 字节",
            eresult.as_deref().unwrap_or("-"),
            started.elapsed().as_millis(),
            text.len()
        ),
    );
    match eresult.as_deref() {
        Some("1") => Ok(()),
        Some(code) => Err(AppError::other(format!(
            "{op}失败：{}（Steam 结果码 {code}）",
            eresult_hint(code)
        ))),
        // 没带 X-eresult 头：只认 HTTP 200，并希望响应体里没有报错
        None if status == 200 => Ok(()),
        None => Err(AppError::other(format!("{op}失败：Steam 返回 HTTP {status}"))),
    }
}

/* ---------------- 内部 ---------------- */

fn require_key(settings: &Settings) -> AppResult<String> {
    if !settings.is_own_key() {
        return Err(AppError::other(NEED_KEY));
    }
    settings
        .steam_api_key()
        .ok_or_else(|| AppError::other(NEED_KEY))
}

/// 当前登录账号的 SteamID64（注册表里 `ActiveUser` 的账号 id 换算）。
///
/// 订阅归属由 Key 决定，这里只用于查列表；读不到账号就没法按账号查订阅。
fn current_steamid() -> AppResult<String> {
    crate::steam_config::registry_active_user()
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .map(crate::steam_friends::steamid64_of)
        .ok_or_else(|| {
            AppError::other("读不到当前登录的 Steam 账号：请先启动并登录 Steam，再刷新订阅列表")
        })
}

fn eresult_hint(code: &str) -> &'static str {
    match code {
        "2" => "Steam 操作失败",
        "8" => "参数不对",
        "9" => "找不到这个工坊物品（可能已被删除或 ID 填错了）",
        "15" => "没有权限操作这个物品（可能已下架或被封禁）",
        "21" => "Key 对应的 Steam 账号未登录",
        "25" => "操作太频繁，请稍后再试",
        "42" => "没有匹配的物品",
        _ => "Steam 拒绝了这次操作",
    }
}

fn str_field(obj: &serde_json::Value, key: &str) -> Option<String> {
    match obj.get(key)? {
        serde_json::Value::String(s) => {
            let s = s.trim();
            (!s.is_empty()).then(|| s.to_string())
        }
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// 接口里的数字字段有时是数字、有时是字符串（如 `file_size`），两种都认。
fn u64_field(obj: &serde_json::Value, key: &str) -> u64 {
    match obj.get(key) {
        Some(serde_json::Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .unwrap_or(0),
        Some(serde_json::Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

fn bool_field(obj: &serde_json::Value, key: &str) -> bool {
    match obj.get(key) {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(0) != 0,
        _ => false,
    }
}

/// 解析 `response.publishedfiledetails` 数组；响应里没有这个字段就报错。
pub(crate) fn parse_user_files(text: &str) -> AppResult<Vec<SubscribedItem>> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| AppError::other(format!("订阅列表返回格式异常：{e}")))?;
    if let Some(message) = value.pointer("/response/error_message").and_then(|v| v.as_str()) {
        if !message.trim().is_empty() {
            return Err(AppError::other(format!("订阅列表拿不到：{message}")));
        }
    }
    let Some(list) = value
        .pointer("/response/publishedfiledetails")
        .and_then(|v| v.as_array())
    else {
        return Err(AppError::other("订阅列表返回里没有 publishedfiledetails 字段"));
    };
    Ok(list
        .iter()
        .filter_map(|obj| {
            let id = str_field(obj, "publishedfileid")?;
            Some(SubscribedItem {
                title: str_field(obj, "title").unwrap_or_else(|| format!("工坊物品 #{id}")),
                preview_url: str_field(obj, "preview_url"),
                short_description: str_field(obj, "short_description"),
                file_size: u64_field(obj, "file_size"),
                subscriptions: u64_field(obj, "subscriptions"),
                favorited: u64_field(obj, "favorited"),
                time_created: u64_field(obj, "time_created"),
                time_updated: u64_field(obj, "time_updated"),
                banned: bool_field(obj, "banned"),
                id,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_items_with_numbers_and_strings() {
        let text = r#"{"response":{"publishedfiledetails":[
            {"publishedfileid":"3482847628","title":"Miside Cappie Replaces Nick R-18","preview_url":"https://images.steamusercontent.com/ugc/a.jpg","file_size":"24501388","subscriptions":82368,"favorited":18621,"time_created":1747466282,"time_updated":1747466282,"banned":false,"short_description":"desc"},
            {"publishedfileid":"550","title":"  ","preview_url":"","file_size":12,"banned":1}
        ],"total":2}}"#;
        let items = parse_user_files(text).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "3482847628");
        assert_eq!(items[0].file_size, 24_501_388);
        assert_eq!(items[0].subscriptions, 82_368);
        assert_eq!(items[0].favorited, 18_621);
        assert_eq!(items[0].time_updated, 1_747_466_282);
        assert_eq!(items[0].preview_url.as_deref(), Some("https://images.steamusercontent.com/ugc/a.jpg"));
        assert!(!items[0].banned);
        assert_eq!(items[1].title, "工坊物品 #550", "空标题退回 ID");
        assert_eq!(items[1].preview_url, None, "空串当没有");
        assert!(items[1].banned);
    }

    #[test]
    fn empty_list_is_ok() {
        let text = r#"{"response":{"publishedfiledetails":[],"total":0}}"#;
        assert!(parse_user_files(text).unwrap().is_empty());
    }

    #[test]
    fn malformed_payload_is_an_error() {
        assert!(parse_user_files("not json").is_err());
        assert!(parse_user_files(r#"{"response":{}}"#).unwrap_err().to_string().contains("publishedfiledetails"));
        let err = parse_user_files(r#"{"response":{"error_message":"Access Denied"}}"#).unwrap_err();
        assert!(err.to_string().contains("Access Denied"));
    }

    #[test]
    fn rejects_non_numeric_ids() {
        // 校验在碰网络之前完成：随便拿一个 settings 也能测（不会发请求）
        let settings = Settings::default();
        for bad in ["", "abc", "12a", "12 34", "123456789012345678901"] {
            let err = set_subscription(&settings, bad, false).unwrap_err().to_string();
            assert!(err.contains("工坊 ID"), "输入 {bad:?} 应被拦下，实际：{err}");
        }
    }
}
