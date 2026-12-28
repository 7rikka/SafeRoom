//! 当前 Steam 账号在 L4D2 下订阅的创意工坊 MOD：列表 / 订阅 / 取消订阅。
//!
//! 与主线 `src-tauri/src/steam_subs.rs` 对齐，全部走 Steam Web API：
//! - 列表：`IPublishedFileService/GetUserFiles/v1`，`type=mysubscriptions`，分页取；
//! - 订阅 / 取消订阅：`IPublishedFileService/Subscribe|Unsubscribe/v1`，
//!   成败看响应头 `X-eresult`（`1` 才算成功；HTTP 200 不代表成功）。
//!
//! Key 只放在请求参数里，错误文本与界面一律不带 Key。

use serde_json::Value;

use crate::data::SettingsFile;
use crate::{net, netstat, steamcfg};

const GET_FILES_URL: &str = "https://api.steampowered.com/IPublishedFileService/GetUserFiles/v1/";
const SUBSCRIBE_URL: &str = "https://api.steampowered.com/IPublishedFileService/Subscribe/v1/";
const UNSUBSCRIBE_URL: &str = "https://api.steampowered.com/IPublishedFileService/Unsubscribe/v1/";
const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 10;
const L4D2_APP_ID: &str = "550";

pub const NEED_KEY: &str =
    "管理已订阅的 L4D2 MOD 需要 Steam Web API Key：请到「设置 → 访问模式」选择自带 Key 并填入 Key";

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
#[derive(Debug, Clone)]
pub struct SubscribedItem {
    pub id: String,
    pub title: String,
    pub preview_url: Option<String>,
    pub short_description: Option<String>,
    pub file_size: u64,
    pub subscriptions: u64,
    pub favorited: u64,
    pub time_updated: u64,
    pub banned: bool,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
#[derive(Debug, Clone)]
pub struct SubscriptionsPayload {
    pub steamid: String,
    pub items: Vec<SubscribedItem>,
    pub updated_at: u64,
}

fn require_key(settings: &SettingsFile) -> Result<String, String> {
    // 与主线 Settings::is_own_key() / steam_api_key() 同口径：
    // 自带 Key 模式 + 32 位十六进制 Key 才算就绪；匿名模式一律报错，不静默退回匿名接口。
    let own_key = match settings.request_mode.as_deref() {
        Some("anonymous") => false,
        Some("own_key") => true,
        _ => true,
    };
    if !own_key {
        return Err(NEED_KEY.to_owned());
    }
    crate::steam_friends::steam_api_key(settings).ok_or_else(|| NEED_KEY.to_owned())
}

fn current_steamid() -> Result<String, String> {
    // 与主线 steam_config::registry_active_user() 同口径（已改为直读 Win32 注册表，不 spawn reg.exe）
    let account = steamcfg::registry_active_user()
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .filter(|id| *id != 0)
        .ok_or_else(|| "读不到当前登录的 Steam 账号：请先启动并登录 Steam，再刷新订阅列表".to_owned())?;
    Ok((76_561_197_960_265_728u64 + u64::from(account)).to_string())
}

fn str_field(obj: &Value, key: &str) -> Option<String> {
    match obj.get(key)? {
        Value::String(s) => {
            let s = s.trim();
            (!s.is_empty()).then(|| s.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn u64_field(obj: &Value, key: &str) -> u64 {
    match obj.get(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

fn bool_field(obj: &Value, key: &str) -> bool {
    match obj.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0) != 0,
        _ => false,
    }
}

pub fn parse_user_files(text: &str) -> Result<Vec<SubscribedItem>, String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|e| format!("订阅列表返回格式异常：{e}"))?;
    if let Some(message) = value.pointer("/response/error_message").and_then(|v| v.as_str()) {
        if !message.trim().is_empty() {
            return Err(format!("订阅列表拿不到：{message}"));
        }
    }
    let Some(list) = value
        .pointer("/response/publishedfiledetails")
        .and_then(|v| v.as_array())
    else {
        return Err("订阅列表返回里没有 publishedfiledetails 字段".to_owned());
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
                time_updated: u64_field(obj, "time_updated"),
                banned: bool_field(obj, "banned"),
                id,
            })
        })
        .collect())
}

/// 当前账号的订阅列表（自动翻页）。
pub fn subscriptions(settings: &SettingsFile) -> Result<SubscriptionsPayload, String> {
    let key = require_key(settings)?;
    let steamid = current_steamid()?;
    let agent = net::agent(settings);
    let mut items = Vec::new();
    for page in 1..=MAX_PAGES {
        let url = format!(
            "{GET_FILES_URL}?key={key}&steamid={steamid}&appid={L4D2_APP_ID}&type=mysubscriptions&page={page}&numperpage={PAGE_SIZE}&return_short_description=1&return_previews=1"
        );
        let resp = agent
            .get(&url)
            .call()
            .map_err(|e| http_err(e, &key, "读取已订阅 MOD 列表"))?;
        let text = netstat::read_text(resp, netstat::NetKind::Workshop, 4 * 1024 * 1024)
            .map_err(|e| format!("读取订阅列表失败：{e}"))?;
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
        updated_at: crate::data::now_millis(),
    })
}

/// 把 ureq 的失败转成不包含 Key 的中文提示（非 2xx 在 ureq 3 里走 Err(StatusCode)）。
fn http_err(e: ureq::Error, key: &str, op: &str) -> String {
    let raw = e.to_string();
    let clean = raw.replace(key, "<key>");
    match e {
        ureq::Error::StatusCode(429) => format!("{op}过于频繁（HTTP 429），请稍后再试"),
        ureq::Error::StatusCode(403) => format!("{op}被拒绝（HTTP 403），检查 Steam API Key 是否有效"),
        ureq::Error::StatusCode(401) => format!("{op}未授权（HTTP 401），检查 Steam API Key"),
        _ => format!("{op}失败：{clean}"),
    }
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

/// 订阅（`subscribe = true`）或取消订阅一个工坊物品。
pub fn set_subscription(settings: &SettingsFile, id: &str, subscribe: bool) -> Result<(), String> {
    let id = id.trim();
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("工坊 ID 必须是一串数字（例如 3482847628）".to_owned());
    }
    let key = require_key(settings)?;
    let agent = net::agent(settings);
    let (url, op) = if subscribe {
        (SUBSCRIBE_URL, "订阅 MOD")
    } else {
        (UNSUBSCRIBE_URL, "取消订阅 MOD")
    };
    let mut form: Vec<(&str, &str)> = vec![
        ("key", key.as_str()),
        ("publishedfileid", id),
        ("list_type", "mysubscriptions"),
        ("appid", L4D2_APP_ID),
        ("notify_client", "0"),
    ];
    if subscribe {
        form.push(("include_dependencies", "1"));
    }
    let resp = agent
        .post(url)
        .send_form(form)
        .map_err(|e| http_err(e, &key, op))?;
    let status = resp.status().as_u16();
    let eresult = resp
        .headers()
        .get("x-eresult")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let _ = netstat::read_text(resp, netstat::NetKind::Workshop, 1024 * 1024);
    match eresult.as_deref() {
        Some("1") => Ok(()),
        Some(code) => Err(format!("{op}失败：{}（Steam 结果码 {code}）", eresult_hint(code))),
        None if status == 200 => Ok(()),
        None => Err(format!("{op}失败：Steam 返回 HTTP {status}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_items() {
        let text = r#"{"response":{"publishedfiledetails":[
            {"publishedfileid":"3482847628","title":"Test","file_size":"24501388","subscriptions":82368,"banned":false}
        ],"total":1}}"#;
        let items = parse_user_files(text).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "3482847628");
        assert_eq!(items[0].file_size, 24_501_388);
        assert_eq!(items[0].subscriptions, 82_368);
    }
}

#[cfg(test)]
mod diag_tests {
    #[test]
    #[ignore = "需要本机 Steam 已登录并配置了 Web API Key"]
    fn real_subscriptions() {
        let path = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
            .join("com.saferoom.app")
            .join("settings.json");
        let cfg: super::SettingsFile =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        eprintln!("request_mode={:?} key_len={}", cfg.request_mode, cfg.steam_api_key.as_deref().map_or(0, str::len));
        eprintln!("steamid={:?}", super::current_steamid());
        match super::subscriptions(&cfg) {
            Ok(p) => eprintln!("items={}", p.items.len()),
            Err(e) => eprintln!("ERR={e}"),
        }
    }
}
