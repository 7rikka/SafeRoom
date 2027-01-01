//! 网络访问（Steam 工坊接口 / 封面 / 下载）与工坊链接解析。

use std::time::Duration;

use serde_json::Value;

use crate::data::SettingsFile;

const API_URL: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";
const COLLECTION_URL: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/";

/// 从用户输入里提取工坊物品 id：纯数字、`?id=123`、`CommunityFilePage/123`、末尾数字段。
pub fn parse_id(input: &str) -> Option<String> {
    let raw = input.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.chars().all(|c| c.is_ascii_digit()) {
        return Some(raw.to_owned());
    }
    for key in ["?id=", "&id="] {
        if let Some(pos) = raw.find(key) {
            let rest = &raw[pos + key.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                return Some(digits);
            }
        }
    }
    if let Some(pos) = raw.find("CommunityFilePage/") {
        let rest = &raw[pos + "CommunityFilePage/".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    let tail: String = raw
        .rsplit('/')
        .next()
        .unwrap_or("")
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    (!tail.is_empty()).then_some(tail)
}

/// 按设置里的全局代理构造 ureq Agent；「无代理」或没填地址就直连（不读系统环境变量）。
/// 只有 `proxyMode == "http"`（或旧配置未写 proxyMode）且填了地址才走代理，
/// 用户名/密码以 `user:pass@host:port` 拼进代理地址（HTTP Basic）。
pub fn agent(settings: &SettingsFile) -> ureq::Agent {
    build_agent(
        settings,
        Duration::from_secs(20),
        false,
        true,
    )
}

/// 更新包下载专用 agent：全局超时放宽到 10 分钟（几十兆走代理可能很慢），
/// 且按全局代理 / 直连走、不经过 Steam 浏览加速（本机加速代理只放行 Steam 域名）。
pub fn download_agent(settings: &SettingsFile) -> ureq::Agent {
    build_agent(
        settings,
        Duration::from_secs(600),
        true,
        false,
    )
}

fn build_agent(
    settings: &SettingsFile,
    timeout_global: Duration,
    relax_status: bool,
    use_accel: bool,
) -> ureq::Agent {
    agent_with_timeouts(
        settings,
        timeout_global,
        Duration::from_secs(6),
        relax_status,
        use_accel,
    )
}

/// 自定义连接/全局超时的 agent 构造（更新线路探测用更短的 4s/8s）。
pub(crate) fn agent_with_timeouts(
    settings: &SettingsFile,
    timeout_global: Duration,
    timeout_connect: Duration,
    relax_status: bool,
    use_accel: bool,
) -> ureq::Agent {
    let mut b = ureq::Agent::config_builder()
        .timeout_global(Some(timeout_global))
        .user_agent("SafeRoom/0.0.1 (Rune prototype)");
    if relax_status {
        // 4xx / 5xx 交给调用方按状态码处理（读响应体里的错误说明），不直接当 Err 抛出
        b = b
            .http_status_as_error(false)
            .timeout_connect(Some(timeout_connect));
    }
    let disabled = settings.proxy_mode.as_deref() == Some("none");
    // Steam 浏览加速开启时，所有本程序的请求先过本机回环代理，由其按白名单转发；
    // 否则按全局 HTTP 代理设置走。
    let accel = if use_accel && settings.steam_accel == Some(true) {
        // 加速代理还没起来（或独立调用）时退回用户已配的本机代理，避免 Steam 接口直连超时
        crate::accel::proxy_url().or_else(|| {
            settings
                .proxy
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
        })
    } else {
        None
    };
    let proxy = accel.or_else(|| {
        settings
            .proxy
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !disabled)
            .map(str::to_owned)
    });
    match proxy {
        Some(p) => {
            let base = if p.starts_with("http://") || p.starts_with("https://") {
                p.to_owned()
            } else {
                format!("http://{p}")
            };
            let auth = settings
                .proxy_username
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .map(|u| {
                    let pass = settings.proxy_password.as_deref().unwrap_or("");
                    format!("{u}:{pass}@")
                });
            let url = match auth {
                Some(a) => match base.find("://") {
                    Some(pos) => format!("{}{}{}", &base[..pos + 3], a, &base[pos + 3..]),
                    None => base.clone(),
                },
                None => base,
            };
            match ureq::Proxy::new(&url) {
                Ok(px) => b = b.proxy(Some(px)),
                Err(_) => b = b.proxy(None),
            }
        }
        None => b = b.proxy(None),
    }
    ureq::Agent::new_with_config(b.build())
}

#[derive(Default, Clone)]
pub struct WorkshopChild {
    pub id: String,
    pub title: String,
    pub size: u64,
    pub file_url: String,
    pub preview_url: String,
}

/// 「必需物品」：作者标了先装这些才能用的前置依赖（来自工坊网页 RequiredItems 容器）
#[derive(Clone, Debug, Default)]
pub struct RequiredItem {
    pub id: String,
    pub title: String,
    pub preview_url: Option<String>,
}

/// 工坊网页的标签分组（「游戏内容 / 游戏模式」这层归类接口不提供，只能从网页补）
#[derive(Clone, Debug, Default)]
pub struct TagGroup {
    /// 分组标题，已去掉结尾的冒号
    pub label: String,
    pub tags: Vec<String>,
}

#[derive(Default, Clone)]
pub struct WorkshopItem {
    pub id: String,
    pub title: String,
    pub description: String,
    pub creator: String,
    pub preview_url: String,
    pub preview: Option<Vec<u8>>,
    pub file_size: u64,
    pub time_updated: u64,
    /// 工坊发表时间（Unix 秒）
    pub time_created: u64,
    pub file_url: String,
    pub tags: Vec<String>,
    pub is_collection: bool,
    pub children: Vec<WorkshopChild>,
    /// 统计栏：订阅数 / 当前收藏 / 不重复收藏总计 / 不重复访客
    pub subscriptions: u64,
    pub favorited: u64,
    pub lifetime_favorited: u64,
    pub views: u64,
    pub banned: bool,
    /// 工坊网页（简体中文）抓到的标题 / 简介；抓不到为 None，界面退回接口文本
    pub cn_title: Option<String>,
    pub cn_description: Option<String>,
    /// 工坊网页轮播截图（去掉查询串的原图地址）
    pub screenshots: Vec<String>,
    /// 网页评分：1–5 的整数（Steam 不支持半星）+ 评价人数
    pub rating: Option<u8>,
    pub rating_count: Option<u64>,
    /// 网页标签分组（内容 / 模式等）；抓不到时界面退回扁平 tags
    pub tag_groups: Vec<TagGroup>,
    /// 必需物品（前置依赖），由工坊网页解析
    pub required_items: Vec<RequiredItem>,
    /// 合集里 filetype=2 的「已链接的合集」
    pub linked_collections: Vec<WorkshopChild>,
}

fn get_bytes(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("请求失败：{e}"))?;
    crate::netstat::read_bytes(resp, crate::netstat::NetKind::Image, limit)
        .map_err(|e| format!("读取响应失败：{e}"))
}

fn details_json(agent: &ureq::Agent, ids: &[String]) -> Result<Vec<Value>, String> {
    let mut form: Vec<(String, String)> = Vec::with_capacity(ids.len() + 1);
    form.push(("itemcount".to_owned(), ids.len().to_string()));
    for (i, id) in ids.iter().enumerate() {
        form.push((format!("publishedfileids[{i}]"), id.clone()));
    }
    let pairs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let resp = agent
        .post(API_URL)
        .send_form(pairs)
        .map_err(|e| format!("请求 Steam 接口失败：{e}"))?;
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop, 4 * 1024 * 1024)
        .map_err(|e| format!("读取响应失败：{e}"))?;
    let json: Value = serde_json::from_str(&text).map_err(|e| format!("解析接口响应失败：{e}"))?;
    let arr = json
        .pointer("/response/publishedfiledetails")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(arr)
}

fn collection_children(agent: &ureq::Agent, id: &str) -> Option<Vec<(String, i64)>> {
    let resp = agent
        .post(COLLECTION_URL)
        .send_form([("collectioncount", "1"), ("publishedfileids[0]", id)])
        .ok()?;
    let text = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop, 1024 * 1024).ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
    let entry = json.pointer("/response/collectiondetails/0")?;
    if entry.get("result").and_then(|v| v.as_i64()) != Some(1) {
        return None;
    }
    let mut out = Vec::new();
    for child in entry
        .get("children")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        if let Some(id) = child.get("publishedfileid").and_then(|v| v.as_str()) {
            let ft = child.get("filetype").and_then(|v| v.as_i64()).unwrap_or(0);
            out.push((id.to_owned(), ft));
        }
    }
    Some(out)
}

fn parse_detail(v: &Value, id: &str) -> WorkshopItem {
    let s = |key: &str| {
        v.get(key)
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned()
    };
    let u = |key: &str| -> u64 {
        match v.get(key) {
            Some(Value::String(s)) => s.parse().unwrap_or(0),
            Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
            _ => 0,
        }
    };
    let tags: Vec<String> = v
        .get("tags")
        .and_then(|t| t.as_array())
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("tag").and_then(|x| x.as_str()).map(str::to_owned))
        .collect();
    WorkshopItem {
        id: id.to_owned(),
        title: s("title"),
        description: s("description"),
        creator: s("creator"),
        preview_url: s("preview_url"),
        preview: None,
        file_size: u("file_size"),
        time_updated: u("time_updated"),
        time_created: u("time_created"),
        file_url: s("file_url"),
        tags,
        is_collection: false,
        children: Vec::new(),
        subscriptions: u("subscriptions"),
        favorited: u("favorited"),
        lifetime_favorited: u("lifetime_favorited"),
        views: u("views"),
        // 匿名接口给 0/1，官方接口给 true/false，两种都认
        banned: v
            .get("banned")
            .and_then(|x| x.as_bool())
            .unwrap_or_else(|| u("banned") == 1),
        cn_title: None,
        cn_description: None,
        screenshots: Vec::new(),
        rating: None,
        rating_count: None,
        tag_groups: Vec::new(),
        required_items: Vec::new(),
        linked_collections: Vec::new(),
    }
}

/// 批量查询工坊物品的更新信息（不下载封面与网页简介，供「检查更新」用）。阻塞调用。
pub fn fetch_remote_infos(
    ids: &[String],
    settings: &SettingsFile,
) -> std::collections::HashMap<String, Result<WorkshopItem, String>> {
    let agent = agent(settings);
    let mut out = std::collections::HashMap::new();
    for chunk in ids.chunks(50) {
        match details_json(&agent, chunk) {
            Ok(list) => {
                for (ci, id) in chunk.iter().enumerate() {
                    let hit = list
                        .iter()
                        .find(|v| {
                            v.get("publishedfileid").and_then(|x| x.as_str()) == Some(id.as_str())
                        })
                        .or_else(|| {
                            // 少数响应不带 publishedfileid：条目数与请求一致时按顺序对
                            if list.len() == chunk.len() {
                                list.get(ci)
                            } else {
                                None
                            }
                        });
                    match hit {
                        Some(v) => {
                            let result = v.get("result").and_then(|x| x.as_i64()).unwrap_or(1);
                            if result == 1 {
                                out.insert(id.clone(), Ok(parse_detail(v, id)));
                            } else {
                                out.insert(
                                    id.clone(),
                                    Err("工坊里找不到这个物品（可能已删除或设为私有）".to_owned()),
                                );
                            }
                        }
                        None => {
                            out.insert(id.clone(), Err("Steam 没有返回这个物品的信息".to_owned()));
                        }
                    }
                }
            }
            Err(e) => {
                for id in chunk {
                    out.insert(id.clone(), Err(e.clone()));
                }
            }
        }
    }
    out
}

/// 批量取工坊物品的原始 JSON（按 id 索引；供「按最新标准重刷 meta.json」补齐字段用）。
pub fn fetch_raw_details(
    ids: &[String],
    settings: &SettingsFile,
) -> std::collections::HashMap<String, Value> {
    let agent = agent(settings);
    let mut out = std::collections::HashMap::new();
    for chunk in ids.chunks(100) {
        let Ok(list) = details_json(&agent, chunk) else {
            continue;
        };
        for (i, v) in list.iter().enumerate() {
            let id = v
                .get("publishedfileid")
                .and_then(|x| x.as_str())
                .map(str::to_owned)
                .or_else(|| chunk.get(i).cloned());
            if let Some(id) = id {
                out.insert(id, v.clone());
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 工坊网页抓取（中文标题 / 简介 / 截图）：与主线 `scrape_page` 对齐
// ---------------------------------------------------------------------------

/// 从 `at` 往后最多取 `max_bytes` 字节的一段，回退到字符边界（页面是中文时不能硬切）。
fn window_from(s: &str, at: usize, max_bytes: usize) -> &str {
    if at >= s.len() {
        return "";
    }
    let mut end = (at + max_bytes).min(s.len());
    while end > at && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[at..end]
}

/// 极简 HTML → 纯文本：`<br>` 换行、去标签、解常见实体（保留首尾空白交给调用方 trim）。
fn html_to_text_raw(html: &str) -> String {
    let br = html
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n");
    let p = br.replace("</p>", "\n").replace("<p>", "");
    let mut out = String::with_capacity(p.len());
    let mut in_tag = false;
    for c in p.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    // 折叠多余空白行
    let mut cleaned = String::with_capacity(decoded.len());
    let mut last_nl = false;
    for c in decoded.chars() {
        if c == '\n' {
            if !last_nl {
                cleaned.push('\n');
            }
            last_nl = true;
        } else {
            cleaned.push(c);
            last_nl = false;
        }
    }
    cleaned
}

fn html_to_text(html: &str) -> String {
    html_to_text_raw(html).trim().to_owned()
}

/// 取 `<div class="<marker>">…</div>` 的内部 HTML，按 div 深度配平。
fn description_inner<'a>(html: &'a str, marker: &str) -> Option<&'a str> {
    // 必须匹配完整 class：`workshopItemDescription` 与 `workshopItemDescriptionTitle` 前缀相同
    let needle = format!("class=\"{marker}\"");
    let class_at = html.find(&needle)?;
    let start = html[..class_at].rfind("<div")?;
    let after_tag = html[start..].find('>')? + start + 1;
    let mut depth: i32 = 1;
    let mut pos = after_tag;
    let bytes = html.as_bytes();
    let mut end = None;
    while pos + 1 < bytes.len() {
        if bytes[pos] == b'<' {
            if bytes[pos..].starts_with(b"<div") {
                depth += 1;
                pos += 4;
                continue;
            }
            if bytes[pos..].starts_with(b"</div") {
                depth -= 1;
                if depth == 0 {
                    end = Some(pos);
                    break;
                }
                pos += 5;
                continue;
            }
        }
        pos += 1;
    }
    Some(&html[after_tag..end?])
}

fn extract_div_text(html: &str, marker: &str) -> Option<String> {
    description_inner(html, marker).map(html_to_text)
}

/// 封面大图：`<img id="workshopItemPreviewImageMain" src="...">`，老版页面写在
/// `style="background-image:url(...)"`，两种都认。去掉查询串（只是缩略尺寸参数）。
fn parse_preview_image(html: &str) -> Option<String> {
    const MARKS: [&str; 2] = [
        "id=\"workshopItemPreviewImageMain\"",
        "class=\"workshopItemPreviewImage",
    ];
    for mark in MARKS {
        let Some(at) = html.find(mark) else { continue };
        let seg = window_from(html, at, 1200);
        for attr in ["src=\"", "url(", "url('"] {
            let Some(p) = seg.find(attr) else { continue };
            let rest = &seg[p + attr.len()..];
            let end = rest
                .find(if attr == "src=\"" { '"' } else { ')' })
                .unwrap_or(rest.len());
            let raw = rest[..end].trim().trim_matches('\'');
            let base = raw.split('?').next().unwrap_or(raw);
            if base.starts_with("http") {
                return Some(base.to_owned());
            }
        }
    }
    None
}

/// 轮播图地址：网页把真图藏在 `rgFullScreenshotURLs` 数组里（顺序即轮播顺序）。
/// 返回去掉查询串的地址，界面按显示尺寸再拼 `?imw=&imh=`。
fn parse_screenshots(html: &str) -> Vec<String> {
    const MAX: usize = 24;
    let block = if let Some(i) = html.find("rgFullScreenshotURLs") {
        let end = html[i..].find("];").map(|e| i + e).unwrap_or(html.len());
        &html[i..end]
    } else if let Some(i) = html.find("rgScreenshotURLs") {
        let end = html[i..].find("};").map(|e| i + e).unwrap_or(html.len());
        &html[i..end]
    } else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = block[pos..].find("https://images.steamusercontent.com/ugc/") {
        let start = pos + rel;
        let end = block[start..]
            .find('\'')
            .map(|e| start + e)
            .unwrap_or(block.len());
        let raw = &block[start..end];
        let base = raw.split('?').next().unwrap_or(raw).trim_end_matches('\\');
        if base.len() > 40 && !out.iter().any(|u| u == base) {
            out.push(base.to_owned());
            if out.len() >= MAX {
                break;
            }
        }
        pos = end.max(start + 1);
    }
    out
}

/// 网页评分：`<div class="fileRatingDetails"><img src="…/5-star_large.png">`。
/// 星级只可能是 1–5 的整数，从图片文件名里取；评价数在 `numRatings` 里。
fn parse_rating(html: &str) -> (Option<u8>, Option<u64>) {
    let rating = html.find("fileRatingDetails").and_then(|at| {
        // 只看这一段，避免误伤页面别处的 `-star_` 图片
        let seg = window_from(html, at, 400);
        let star = seg.find("-star")?;
        let head = &seg[..star];
        let digits: String = head
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        digits.parse::<u8>().ok().filter(|v| (1..=5).contains(v))
    });

    let rating_count = extract_div_text(html, "numRatings").and_then(|text| {
        let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
        digits.parse::<u64>().ok()
    });

    (rating, rating_count)
}

/// 网页 tag 分组：每个 `<div class="workshopTags">` 里有一个
/// `<span class="workshopTagsTitle">Game Content:&nbsp;</span>` 加若干 `<a>标签</a>`。
/// 接口给的 tag 是扁平的，丢了「内容 / 模式」这层归类，只能从这里补。
fn parse_tag_groups(html: &str) -> Vec<TagGroup> {
    let mut groups = Vec::new();
    let mut pos = 0;
    while let Some(rel) = html[pos..].find("class=\"workshopTags\"") {
        let at = pos + rel;
        // 整块到下一个 `</div>` 就够：这块本身不嵌套，标签都在 `<a>` 里
        let end = html[at..]
            .find("</div>")
            .map(|e| at + e)
            .unwrap_or(html.len());
        let block = &html[at..end];
        pos = end;

        let label = block
            .find("workshopTagsTitle")
            .and_then(|t| {
                let after = &block[t..];
                let open = after.find('>')? + t + 1;
                let close = block[open..].find("</span>")? + open;
                Some(html_to_text(&block[open..close]))
            })
            .map(|t| {
                t.trim()
                    .trim_end_matches([':', '：'])
                    .trim()
                    .to_owned()
            })
            .unwrap_or_default();
        if label.is_empty() {
            continue;
        }

        let mut tags = Vec::new();
        let mut cursor = 0;
        while let Some(open) = block[cursor..].find("<a ") {
            let start = cursor + open;
            let Some(gt) = block[start..].find('>') else {
                break;
            };
            let content_at = start + gt + 1;
            let Some(close) = block[content_at..].find("</a>") else {
                break;
            };
            let text = html_to_text(&block[content_at..content_at + close]);
            if !text.is_empty() {
                tags.push(text);
            }
            cursor = content_at + close + 4;
        }
        if !tags.is_empty() {
            groups.push(TagGroup { label, tags });
        }
    }
    groups
}

/// 必需物品：只在 `requiredItemsContainer` 容器里找，别把页面别处的推荐链接算成依赖。
fn parse_required_items(html: &str) -> Vec<RequiredItem> {
    let Some(start) = html
        .find("class=\"requiredItemsContainer\"")
        .or_else(|| html.find("id=\"RequiredItems\""))
        .or_else(|| html.find("id=\"requiredItems\""))
    else {
        return Vec::new();
    };
    let region = window_from(html, start, 40_000);
    const MARK: &str = "class=\"requiredItem\"";
    let mut out: Vec<RequiredItem> = Vec::new();
    let mut pos = 0;
    while let Some(rel) = region[pos..].find(MARK) {
        let at = pos + rel;
        let end = region[at + MARK.len()..]
            .find(MARK)
            .map(|e| at + MARK.len() + e)
            .unwrap_or(region.len());
        let block = &region[at..end];
        pos = end.max(at + MARK.len());
        let item_end = block
            .find("</a>")
            .map(|i| i + 4)
            .or_else(|| block.find("</div>").map(|i| i + 6))
            .unwrap_or_else(|| window_from(block, 0, 600).len());
        let item = &block[..item_end];
        let take_id = |text: &str, at: usize| -> Option<String> {
            let digits: String = text[at + "filedetails/?id=".len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            (!digits.is_empty()).then_some(digits)
        };
        let id = item
            .find("filedetails/?id=")
            .and_then(|i| take_id(item, i))
            .or_else(|| {
                region[..at]
                    .rfind("filedetails/?id=")
                    .and_then(|i| take_id(&region[..at], i))
            });
        let Some(id) = id else { continue };
        let title = extract_div_text(block, "requiredItemTitle")
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .or_else(|| {
                let body = &block[MARK.len()..];
                let from = body.find('>')? + 1;
                let to = body[from..].find("</div>")? + from;
                let text = html_to_text(&body[from..to]).trim().to_owned();
                (!text.is_empty()).then_some(text)
            })
            .unwrap_or_default();
        if title.is_empty() || out.iter().any(|r: &RequiredItem| r.id == id) {
            continue;
        }
        let preview_url = item.find("<img").and_then(|i| {
            let seg = &item[i..];
            let src = seg.find("src=\"")? + 5;
            let rest = &seg[src..];
            let e = rest.find('"')?;
            Some(rest[..e].to_owned())
        });
        out.push(RequiredItem {
            id,
            title,
            preview_url,
        });
    }
    out
}

#[derive(Default)]
struct PageScrape {
    cn_title: Option<String>,
    cn_description: Option<String>,
    preview_url: Option<String>,
    screenshots: Vec<String>,
    rating: Option<u8>,
    rating_count: Option<u64>,
    tag_groups: Vec<TagGroup>,
    required_items: Vec<RequiredItem>,
}

impl PageScrape {
    fn is_empty(&self) -> bool {
        self.cn_title.is_none()
            && self.cn_description.is_none()
            && self.preview_url.is_none()
            && self.screenshots.is_empty()
            && self.rating.is_none()
            && self.rating_count.is_none()
            && self.tag_groups.is_empty()
            && self.required_items.is_empty()
    }
}

/// 抓工坊网页的简体中文页（标题 / 简介 / 截图）。失败返回 None，不影响主流程。
fn fetch_page(agent: &ureq::Agent, id: &str) -> Option<PageScrape> {
    let url = format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}&l=schinese");
    let resp = agent
        .get(&url)
        .header("Accept-Language", "zh-CN,zh;q=0.9")
        .call()
        .ok()?;
    let html = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop, 6 * 1024 * 1024).ok()?;
    if html.is_empty() {
        return None;
    }
    let title = extract_div_text(&html, "workshopItemTitle")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let desc = description_inner(&html, "workshopItemDescription")
        .map(html_to_text)
        .unwrap_or_default();
    let (rating, rating_count) = parse_rating(&html);
    let page = PageScrape {
        cn_title: (!title.is_empty()).then_some(title),
        cn_description: (!desc.is_empty()).then_some(desc),
        preview_url: parse_preview_image(&html),
        screenshots: parse_screenshots(&html),
        rating,
        rating_count,
        tag_groups: parse_tag_groups(&html),
        required_items: parse_required_items(&html),
    };
    (!page.is_empty()).then_some(page)
}

/// 工坊图床按显示尺寸拼地址：去掉自带查询串，再拼 `?imw=&imh=...`。
/// 同一张图原图有 5000px / 637×358 / 116×65 三种写法，只差查询参数，按需现拼即可。
pub fn shot_url(url: &str, w: u32, h: u32) -> String {
    if !url.contains("steamusercontent.com") {
        return url.to_owned();
    }
    let base = url.split('?').next().unwrap_or(url);
    format!("{base}?imw={w}&imh={h}&ima=fit&impolicy=Letterbox&letterbox=false")
}

/// 取一张远程图片的原始字节（工坊截图 / 大图）。阻塞调用，放后台线程里跑。
pub fn fetch_image_bytes(url: &str, settings: &SettingsFile, limit: u64) -> Result<Vec<u8>, String> {
    let agent = agent(settings);
    get_bytes(&agent, url, limit)
}

/// 解析一个工坊物品（含合集子项与封面图片字节）。阻塞调用，放到后台线程里跑。
pub fn fetch_item(id: &str, settings: &SettingsFile) -> Result<WorkshopItem, String> {
    let agent = agent(settings);
    let details = details_json(&agent, &[id.to_owned()])?;
    let detail = details
        .first()
        .ok_or_else(|| format!("Steam 没有返回这个物品的信息（id={id}）"))?;
    let result = detail.get("result").and_then(|v| v.as_i64()).unwrap_or(0);
    if result != 1 {
        return Err(format!(
            "找不到这个工坊物品（id={id}），可能已被删除或设为私有"
        ));
    }
    let mut item = parse_detail(detail, id);
    if let Some(children) = collection_children(&agent, id) {
        item.is_collection = true;
        let ids: Vec<String> = children
            .iter()
            .filter(|(_, ft)| *ft != 2)
            .map(|(id, _)| id.clone())
            .collect();
        let linked_ids: Vec<String> = children
            .iter()
            .filter(|(_, ft)| *ft == 2)
            .map(|(id, _)| id.clone())
            .collect();
        if !linked_ids.is_empty() {
            if let Ok(list) = details_json(&agent, &linked_ids) {
                for v in list {
                    let cid = v.get("publishedfileid").and_then(|x| x.as_str()).unwrap_or("");
                    if cid.is_empty() {
                        continue;
                    }
                    let d = parse_detail(&v, cid);
                    item.linked_collections.push(WorkshopChild {
                        id: d.id,
                        title: d.title,
                        size: d.file_size,
                        file_url: d.file_url,
                        preview_url: d.preview_url,
                    });
                }
            }
        }
        if !ids.is_empty() {
            if let Ok(list) = details_json(&agent, &ids) {
                let mut by_id: std::collections::HashMap<String, WorkshopItem> = list
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (ids.get(i).cloned().unwrap_or_default(), parse_detail(v, &ids[i])))
                    .collect();
                for cid in ids {
                    if let Some(c) = by_id.remove(&cid) {
                        item.children.push(WorkshopChild {
                            id: c.id,
                            title: c.title,
                            size: c.file_size,
                            file_url: c.file_url,
                            preview_url: c.preview_url,
                        });
                    }
                }
            }
        }
    }
    // 工坊网页：中文标题 / 简介 / 轮播截图（直连不通时静默退回接口数据）
    if let Some(page) = fetch_page(&agent, id) {
        item.cn_title = page.cn_title;
        item.cn_description = page.cn_description;
        if item.preview_url.is_empty() {
            if let Some(p) = page.preview_url {
                item.preview_url = p;
            }
        }
        item.screenshots = page.screenshots;
        item.rating = page.rating;
        item.rating_count = page.rating_count;
        item.tag_groups = page.tag_groups;
        item.required_items = page.required_items;
    }
    if !item.preview_url.is_empty() {
        item.preview = get_bytes(&agent, &item.preview_url, 8 * 1024 * 1024).ok();
    }
    Ok(item)
}

/* ---------------- 工坊浏览（QueryFiles） ---------------- */

const QUERY_API_URL: &str = "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/";
const DEFAULT_WORKSHOP_RELAY: &str = "https://queryfile.l4d2game.workers.dev";
pub const BROWSE_PER_PAGE: u32 = 100;

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
#[derive(Clone)]
pub struct BrowseItem {
    pub id: String,
    pub title: String,
    pub preview_url: Option<String>,
    pub file_size: u64,
    pub time_created: u64,
    pub time_updated: u64,
    pub subscriptions: u64,
    pub favorited: u64,
    pub views: u64,
    pub tags: Vec<String>,
    pub votes_up: u64,
    pub votes_down: u64,
    pub banned: bool,
    pub is_collection: bool,
    pub short_description: String,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct BrowsePage {
    pub total: u64,
    pub page: u32,
    pub items: Vec<BrowseItem>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Default)]
pub struct BrowseQuery {
    pub page: u32,
    pub sort: String,
    pub search: String,
    pub tags: Vec<String>,
    pub match_all: bool,
    pub excluded_tags: Vec<String>,
    pub recent_votes: bool,
    pub filetype: u8,
    pub cursor: Option<String>,
}

fn browse_sort_key(sort: &str) -> &'static str {
    match sort.trim().to_ascii_lowercase().as_str() {
        "trend" => "trend",
        "newest" => "newest",
        "top_rated" => "top_rated",
        "most_subscribed" => "most_subscribed",
        _ => "recent_updated",
    }
}

fn browse_query_type(sort: &str) -> u32 {
    match sort {
        "trend" => 3,
        "newest" => 1,
        "top_rated" => 0,
        "most_subscribed" => 9,
        _ => 21,
    }
}

fn parse_browse_page(json: &Value, page: u32) -> Result<BrowsePage, String> {
    let response = json
        .get("response")
        .ok_or_else(|| "浏览结果里没有 response 字段".to_string())?;
    let total = response.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
    let items = response
        .get("publishedfiledetails")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().map(browse_item_from).collect::<Vec<_>>())
        .unwrap_or_default();
    let next_cursor = response
        .get("next_cursor")
        .and_then(|v| v.as_str())
        .filter(|c| !c.is_empty())
        .map(str::to_string);
    Ok(BrowsePage {
        total,
        page,
        items,
        next_cursor,
    })
}

fn browse_item_from(value: &Value) -> BrowseItem {
    let text = |key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let num = |key: &str| value.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
    BrowseItem {
        id: text("publishedfileid"),
        title: text("title"),
        preview_url: Some(text("preview_url")).filter(|s| !s.is_empty()),
        file_size: num("file_size"),
        time_created: num("time_created"),
        time_updated: num("time_updated"),
        subscriptions: num("subscriptions"),
        favorited: num("favorited"),
        views: num("views"),
        tags: value
            .get("tags")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t.get("tag").and_then(|v| v.as_str()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        votes_up: value
            .pointer("/vote_data/votes_up")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        votes_down: value
            .pointer("/vote_data/votes_down")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        banned: value
            .get("banned")
            .map(|v| v.as_bool().unwrap_or_else(|| v.as_u64().unwrap_or(0) != 0))
            .unwrap_or(false),
        is_collection: num("file_type") == 2,
        short_description: text("short_description"),
    }
}

/// 拉一页工坊列表：匿名走内置中转，自带 Key 走官方 QueryFiles 直连。
pub fn browse(query: &BrowseQuery, settings: &SettingsFile) -> Result<BrowsePage, String> {
    let search: String = query
        .search
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect();
    let clean_tags = |raw: &[String]| -> Vec<String> {
        raw.iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty() && t.chars().count() <= 40)
            .take(8)
            .collect()
    };
    let tags = clean_tags(&query.tags);
    let excluded_tags: Vec<String> = clean_tags(&query.excluded_tags)
        .into_iter()
        .filter(|t| !tags.contains(t))
        .collect();
    let cursor = query
        .cursor
        .as_ref()
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty() && c.len() <= 64);
    let recent_votes = query.recent_votes && search.is_empty();
    let sort = if recent_votes {
        "trend"
    } else {
        browse_sort_key(&query.sort)
    };
    let query_type = if recent_votes {
        3
    } else if search.is_empty() {
        browse_query_type(sort)
    } else {
        12
    };
    let page = if cursor.is_some() {
        query.page.clamp(1, 1000)
    } else {
        query.page.clamp(1, 501)
    };
    let match_all = query.match_all && !tags.is_empty();
    let filetype: u8 = if query.filetype == 0 { 0 } else { 1 };
    let agent = agent(settings);

    let key = settings
        .steam_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let own = settings.request_mode.as_deref() == Some("own_key");
    if own && key.is_none() {
        return Err("API 模式下没有可用的 Steam Web API Key，请到「设置 → 访问模式」填写".into());
    }

    let text = if own {
        let mut input = serde_json::json!({
            "appid": 550,
            "creator_appid": 550,
            "query_type": query_type,
            "numperpage": BROWSE_PER_PAGE,
            "filetype": filetype,
            "cache_max_age_seconds": 120,
            "return_vote_data": true,
            "return_tags": true,
            "return_previews": true,
            "return_short_description": true,
        });
        if let Some(c) = &cursor {
            input["cursor"] = Value::String(c.clone());
        } else {
            input["page"] = serde_json::json!(page);
        }
        if !search.is_empty() {
            input["search_text"] = Value::String(search.clone());
        }
        if !tags.is_empty() {
            input["requiredtags"] = serde_json::json!(tags);
            input["match_all_tags"] = Value::Bool(match_all);
        }
        if !excluded_tags.is_empty() {
            input["excludedtags"] = serde_json::json!(excluded_tags);
        }
        if recent_votes {
            input["include_recent_votes_only"] = Value::Bool(true);
            input["days"] = serde_json::json!(7);
        }
        let resp = agent
            .get(QUERY_API_URL)
            .query("key", key.unwrap())
            .query("input_json", &input.to_string())
            .call()
            .map_err(|e| format!("工坊浏览失败：{e}"))?;
        crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop, 8 * 1024 * 1024)
            .map_err(|e| format!("读取响应失败：{e}"))?
    } else {
        let relay = settings
            .workshop_relay
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "direct")
            .unwrap_or(DEFAULT_WORKSHOP_RELAY);
        let url = format!("{}/query", relay.trim_end_matches('/'));
        let mut req = agent
            .get(&url)
            .query("page", page.to_string())
            .query("sort", sort)
            .query("filetype", filetype.to_string());
        if !search.is_empty() {
            req = req.query("search", &search);
        }
        if !tags.is_empty() {
            req = req.query("tags", &tags.join(","));
            req = req.query("matchAll", if match_all { "1" } else { "0" });
        }
        if !excluded_tags.is_empty() {
            req = req.query("excludeTags", &excluded_tags.join(","));
        }
        if recent_votes {
            req = req.query("recentVotes", "1");
        }
        if let Some(c) = &cursor {
            req = req.query("cursor", c);
        }
        let resp = req
            .config()
            .http_status_as_error(false)
            .build()
            .call()
            .map_err(|e| format!("工坊列表请求失败：{e}"))?;
        let status = resp.status().as_u16();
        let body = crate::netstat::read_text(resp, crate::netstat::NetKind::Workshop, 8 * 1024 * 1024)
            .map_err(|e| format!("读取响应失败：{e}"))?;
        if !(200..300).contains(&status) {
            let preview: String = body.chars().take(160).collect();
            return Err(if status == 429 {
                "工坊列表请求过于频繁（HTTP 429）。等十几秒再翻页，别连着点下一页。".to_string()
            } else {
                format!("中转返回 HTTP {status}：{preview}")
            });
        }
        body
    };

    let json: Value = serde_json::from_str(&text).map_err(|e| format!("工坊列表返回格式异常：{e}"))?;
    parse_browse_page(&json, page)
}

/// 抓取一张图片（工坊封面等）的原始字节
pub fn fetch_url_bytes(url: &str, settings: &SettingsFile, limit: u64) -> Result<Vec<u8>, String> {
    let agent = agent(settings);
    get_bytes(&agent, url, limit)
}
