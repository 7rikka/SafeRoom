//! SteamID 换算（纯函数，不联网），与前端 `src/steamid.ts` 同一套口径。

const BASE: u64 = 76_561_197_960_265_728;
const MAX_ACCOUNT: u64 = 4_294_967_295;

pub struct SteamId {
    pub id64: String,
    pub account_id: String,
    pub legacy: String,
    pub legacy0: String,
    pub steam3: String,
    pub profile_url: String,
    pub workshop_url: String,
    pub from: String,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct SteamIdResult {
    pub ok: bool,
    pub id: Option<SteamId>,
    pub error: Option<String>,
    pub hint: Option<String>,
}

fn err(error: impl Into<String>, hint: Option<&str>) -> SteamIdResult {
    SteamIdResult {
        ok: false,
        id: None,
        error: Some(error.into()),
        hint: hint.map(str::to_owned),
    }
}

fn from_account(account: u64, from: &str) -> SteamIdResult {
    if account > MAX_ACCOUNT {
        return err("账户 ID 超出 32 位范围（> 4294967295）", None);
    }
    let id64 = (BASE + account).to_string();
    let y = account & 1;
    let z = account >> 1;
    SteamIdResult {
        ok: true,
        id: Some(SteamId {
            id64: id64.clone(),
            account_id: account.to_string(),
            legacy: format!("STEAM_1:{y}:{z}"),
            legacy0: format!("STEAM_0:{y}:{z}"),
            steam3: format!("[U:1:{account}]"),
            profile_url: format!("https://steamcommunity.com/profiles/{id64}"),
            workshop_url: format!(
                "https://steamcommunity.com/profiles/{id64}/myworkshopfiles/?appid=550"
            ),
            from: from.to_owned(),
        }),
        error: None,
        hint: None,
    }
}

fn from_id64(text: &str, from: &str) -> SteamIdResult {
    let Ok(id) = text.parse::<u64>() else {
        return err("不是有效的 SteamID64 数字", None);
    };
    if id < BASE {
        return err(
            "这个数字比个人账号的基值还小，不可能是 SteamID64",
            Some("个人 SteamID64 一定大于 76561197960265728（基值 + 账户 ID）。是不是把账户 ID 或好友代码粘进来了？"),
        );
    }
    from_account(id - BASE, from)
}

fn find_digits_after(text: &str, key: &str, max_len: usize) -> Option<String> {
    let pos = text.find(key)?;
    let rest = &text[pos + key.len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).take(max_len).collect();
    (!digits.is_empty()).then_some(digits)
}

pub fn parse(raw: &str) -> SteamIdResult {
    let text = raw.trim().trim_matches(|c: char| c == '<' || c == '>' || c == '"' || c == '\'' || c == '`' || c.is_whitespace());
    if text.is_empty() {
        return err("先粘一个 Steam ID、主页链接或好友代码", None);
    }
    let lower = text.to_lowercase();

    // 自定义主页后缀
    if let Some(pos) = lower.find("steamcommunity.com/id/") {
        let rest = &text[pos + "steamcommunity.com/id/".len()..];
        let name: String = rest.chars().take_while(|c| !matches!(c, '/' | '?' | '#' ) && !c.is_whitespace()).collect();
        if !name.is_empty() {
            return err(
                format!("「{name}」是自定义主页后缀，离线算不出 SteamID64"),
                Some("在浏览器打开这个主页，地址会变成 /profiles/7656… 的纯数字形式，把那串数字粘回来就行。"),
            );
        }
    }
    // 主页链接
    if let Some(pos) = lower.find("steamcommunity.com/profiles/") {
        let rest = &text[pos + "steamcommunity.com/profiles/".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 16 {
            return from_id64(&digits, "主页链接");
        }
    }
    // steam:// 深链
    if lower.contains("steam://url/steamidpage/") {
        if let Some(d) = find_digits_after(&lower, "steam://url/steamidpage/", 20) {
            return match d.parse::<u64>() {
                Ok(v) => from_account(v, "steam:// 深链"),
                Err(_) => err("深链里的账户 ID 无法解析", None),
            };
        }
    }
    // 旧版 STEAM_X:Y:Z
    if lower.starts_with("steam_") {
        let parts: Vec<&str> = text.split(':').collect();
        if parts.len() == 3 {
            let universe = parts[0].trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '_');
            let y = parts[1];
            let z = parts[2];
            if universe.len() == 1
                && universe.chars().all(|c| c.is_ascii_digit())
                && (y == "0" || y == "1")
                && !z.is_empty()
                && z.chars().all(|c| c.is_ascii_digit())
                && z.len() <= 10
            {
                if let Ok(zv) = z.parse::<u64>() {
                    let account = zv * 2 + y.parse::<u64>().unwrap_or(0);
                    return from_account(account, &format!("旧版 SteamID（STEAM_{universe}）"));
                }
            }
        }
    }
    // Steam3：[U:1:123]
    let s3 = text.trim_matches(|c| c == '[' || c == ']');
    let s3_parts: Vec<&str> = s3.split(':').collect();
    if s3_parts.len() == 3 {
        let kind = s3_parts[0].trim();
        let inst = s3_parts[1];
        let acc = s3_parts[2];
        if kind.len() == 1
            && kind.chars().all(|c| c.is_ascii_alphabetic())
            && inst.len() == 1
            && inst.chars().all(|c| c.is_ascii_digit())
            && !acc.is_empty()
            && acc.len() <= 10
            && acc.chars().all(|c| c.is_ascii_digit())
        {
            let k = kind.to_uppercase();
            if k != "U" {
                return err(
                    format!("Steam3 里的「{k}:」不是个人账号"),
                    Some("只有 U（个人用户）能换算成 SteamID64；G 是组、c 是群聊、T 是聊天室。"),
                );
            }
            if let Ok(v) = acc.parse::<u64>() {
                return from_account(v, "Steam3（[U:1:…]）");
            }
        }
    }
    // 纯数字
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) && text.len() <= 20 {
        if text.len() >= 16 {
            return from_id64(text, "SteamID64");
        }
        return match text.parse::<u64>() {
            Ok(v) => from_account(v, "账户 ID／好友代码"),
            Err(_) => err("数字无法解析", None),
        };
    }
    // 兜底：正文里的 7656…
    if let Some(pos) = text.find("7656") {
        let rest = &text[pos..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 17 {
            return from_id64(&digits[..17], "正文里的 SteamID64");
        }
    }
    err(
        "认不出这个格式",
        Some("支持 SteamID64、STEAM_1:0:123、[U:1:123]、好友代码、主页链接。"),
    )
}
