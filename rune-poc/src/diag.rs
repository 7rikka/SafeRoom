//! 设置页里几项「真动作」的后端：验证 Steam Key、网络测试、在线更新检查、
//! `saferoom://` 协议注册状态。全部用 ureq 同步实现，由调用方丢进后台线程。

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::data::SettingsFile;
use crate::netstat::{self, NetKind};

/// 没在设置里填地址时用的默认位置：GitHub 仓库根目录的 `latest.json`（原始线路）。
pub const DEFAULT_UPDATE_URL: &str =
    "https://raw.githubusercontent.com/7rikka/s/master/latest.json";
/// 旧版本的默认地址（内置 Worker）。老配置里存的如果还是这个值，视同「没填」，
/// 改走新的 GitHub 线路——否则老用户升级后会一直停在旧地址上，拿不到新清单。
pub const LEGACY_UPDATE_URL: &str = "https://server.l4d2game.workers.dev/latest.json";
/// 国内能用的 GitHub 中转（URL 前缀式：`https://<中转>/<原始完整地址>`）。
/// 只收录实测能通、同时支持仓库 raw 文件与 Release 附件的；中转没有 SLA，
/// 所以永远排在原始线路之后当兜底。只对公开仓库有效，不能带 token 用。
pub const GITHUB_MIRRORS: [&str; 4] = [
    "https://gh-proxy.com/",
    "https://gh-proxy.org/",
    "https://ghproxy.net/",
    "https://ghproxy.com/",
];

/// 一条更新线路：GitHub 原始地址、某个中转、jsDelivr 兜底或用户自填的自定义地址。
///
/// 前端的「更新线路」列表直接拿这个结构渲染；`id` 是稳定标识，设置里手工指定的
/// 线路就记它（`direct` / 中转域名 / `jsdelivr` / `custom`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateLine {
    pub id: String,
    pub label: String,
    /// `direct` / `mirror` / `jsdelivr` / `custom`
    pub kind: String,
    pub url: String,
}

/// 中转的前缀 → 线路 id：「https://gh-proxy.com/」→「gh-proxy.com」
fn mirror_id(mirror: &str) -> String {
    mirror
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string()
}

/// 给定一个 GitHub 原始地址，按优先级列出候选线路：原始线路 → 各中转 → jsDelivr。
///
/// - 不是 GitHub 的地址（用户在设置里填的自定义静态站）只有一条 `custom`，不套中转；
/// - 中转是「把完整 URL 拼在前面」的形式，`raw.githubusercontent.com` 的清单和
///   `github.com` 的 Release 附件都认；
/// - jsDelivr 只能取仓库文件、取不到 Release 附件，而且缓存较久，所以只给清单
///   地址追加一条当最后兜底。重复地址会去掉，保持首次出现的顺序。
pub fn candidate_lines(primary: &str) -> Vec<UpdateLine> {
    let primary = primary.trim();
    if !is_github_url(primary) {
        return vec![UpdateLine {
            id: "custom".to_string(),
            label: "自定义地址".to_string(),
            kind: "custom".to_string(),
            url: primary.to_string(),
        }];
    }
    let mut lines = vec![UpdateLine {
        id: "direct".to_string(),
        label: "GitHub 原始线路".to_string(),
        kind: "direct".to_string(),
        url: primary.to_string(),
    }];
    for mirror in GITHUB_MIRRORS {
        let wrapped = format!("{mirror}{primary}");
        if lines.iter().any(|l| l.url == wrapped) {
            continue;
        }
        let id = mirror_id(mirror);
        lines.push(UpdateLine {
            label: format!("{id} 中转"),
            id,
            kind: "mirror".to_string(),
            url: wrapped,
        });
    }
    if let Some(jsdelivr) = jsdelivr_url(primary) {
        if !lines.iter().any(|l| l.url == jsdelivr) {
            lines.push(UpdateLine {
                id: "jsdelivr".to_string(),
                label: "jsDelivr 加速（仅清单文件）".to_string(),
                kind: "jsdelivr".to_string(),
                url: jsdelivr,
            });
        }
    }
    lines
}

/// 候选线路的 URL 列表（`candidate_lines` 去掉元信息）。
pub fn candidate_urls(primary: &str) -> Vec<String> {
    candidate_lines(primary).into_iter().map(|l| l.url).collect()
}

/// 按用户在「更新线路」里手工指定的 id 挑线路。
///
/// 指定的线路存在就只用那一条（不再偷偷回退到别的线路，用户选了哪条就是哪条，
/// 失败时错误信息里能看到具体原因）；没指定、id 认不出、或这条线路不适用于
/// 当前资源（例如安装包下载没有 jsDelivr）时退回全部线路，按原有顺序自动回退。
pub fn select_lines(lines: Vec<UpdateLine>, selected: Option<&str>) -> Vec<UpdateLine> {
    let wanted = selected
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if wanted.is_empty() {
        return lines;
    }
    let picked: Vec<UpdateLine> = lines.iter().filter(|l| l.id == wanted).cloned().collect();
    if picked.is_empty() {
        lines
    } else {
        picked
    }
}

/// 手工指定的更新线路 id；没指定或值不合法（非法字符 / 过长）时返回 None → 自动
pub fn update_line(settings: &SettingsFile) -> Option<String> {
    let raw = settings.update_line.as_deref()?.trim().to_ascii_lowercase();
    if raw.is_empty()
        || raw.len() > 64
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(raw)
}

/// 只有 GitHub 的地址才派生中转：仓库文件（raw）或 Release 附件（github.com）。
fn is_github_url(url: &str) -> bool {
    url.starts_with("https://raw.githubusercontent.com/")
        || url.starts_with("https://github.com/")
}

/// `https://raw.githubusercontent.com/<owner>/<repo>/<branch>/<path>`
/// → `https://cdn.jsdelivr.net/gh/<owner>/<repo>@<branch>/<path>`
fn jsdelivr_url(raw: &str) -> Option<String> {
    let rest = raw.strip_prefix("https://raw.githubusercontent.com/")?;
    let mut parts = rest.splitn(4, '/');
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let repo = parts.next().filter(|s| !s.is_empty())?;
    let branch = parts.next().filter(|s| !s.is_empty())?;
    let path = parts.next().filter(|s| !s.is_empty())?;
    Some(format!(
        "https://cdn.jsdelivr.net/gh/{owner}/{repo}@{branch}/{path}"
    ))
}

/// 实际要请求的清单地址：没填、或还留着旧版内置 Worker 地址时用默认的 GitHub 原始线路。
pub fn configured_update_url(settings: &SettingsFile) -> String {
    let raw = trimmed(&settings.update_url).unwrap_or("");
    if raw.is_empty() || raw == LEGACY_UPDATE_URL {
        DEFAULT_UPDATE_URL.to_owned()
    } else {
        raw.to_owned()
    }
}

/// 设置页里显示的更新地址：旧版内置地址不当成用户填的，显示成空（占位符即默认）。
pub fn editable_update_url(settings: &SettingsFile) -> String {
    match trimmed(&settings.update_url) {
        Some(raw) if raw != LEGACY_UPDATE_URL => raw.to_owned(),
        _ => String::new(),
    }
}

/// Rune 版读 latest.json 里自己的频道：设置里的「稳定版 / 测试版」映射到
/// `rune` / `rune-beta`（主线读 `stable` / `beta`，两套安装包分开发）。
fn rune_channel(settings: &SettingsFile) -> &'static str {
    match settings.update_channel.as_deref() {
        Some("beta") => "rune-beta",
        _ => "rune",
    }
}
const API_URL: &str = "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";
const QUERY_API_URL: &str = "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/";
const RELAY_DEFAULT: &str = "https://queryfile.l4d2game.workers.dev";
const SERVER_RELAY: &str = "https://server.l4d2game.workers.dev/servers";
const SERVER_API_URL: &str = "https://api.steampowered.com/IGameServersService/GetServerList/v1/";
const PROBE_ITEM_ID: &str = "3727233094";
const CDN_HOST: &str = "cdn.steamusercontent.com";
const DOH_URL: &str = "https://dns.alidns.com/resolve?name=cdn.steamusercontent.com&type=A";

fn trimmed(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// `proxyMode == "http"`（或旧配置没写 mode）且填了地址时才返回代理地址。
pub fn proxy_of(settings: &SettingsFile) -> Option<String> {
    if settings.proxy_mode.as_deref() == Some("none") {
        return None;
    }
    trimmed(&settings.proxy).map(|p| {
        if p.starts_with("http://") || p.starts_with("https://") {
            p.to_owned()
        } else {
            format!("http://{p}")
        }
    })
}

fn agent(settings: &SettingsFile, timeout: Duration, connect: Duration) -> ureq::Agent {
    let mut b = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .timeout_connect(Some(connect))
        .http_status_as_error(false)
        .user_agent("SafeRoom/0.0.1 (Rune prototype)");
    b = match proxy_of(settings) {
        Some(p) => match ureq::Proxy::new(&p) {
            Ok(px) => b.proxy(Some(px)),
            Err(_) => b.proxy(None),
        },
        None => b.proxy(None),
    };
    ureq::Agent::new_with_config(b.build())
}

/* ---------------- 验证 Steam Web API Key ---------------- */

pub struct ProbeResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub message: String,
}

pub fn check_key_format(key: &str) -> Option<String> {
    let v = key.trim();
    (v.len() == 32 && v.chars().all(|c| c.is_ascii_hexdigit())).then(|| v.to_owned())
}

/// 用官方接口验证 key（不保存）。失败时把原因压成一句人话。
pub fn verify_key(key: &str, settings: &SettingsFile) -> ProbeResult {
    let started = Instant::now();
    let Some(key) = check_key_format(key) else {
        return ProbeResult {
            ok: false,
            latency_ms: 0,
            message: "Steam Web API Key 应该是 32 位十六进制字符串（可在 steamcommunity.com/dev/apikey 申请）"
                .to_owned(),
        };
    };
    let agent = agent(settings, Duration::from_secs(8), Duration::from_secs(5));
    let form = [
        ("itemcount", "1"),
        ("publishedfileids[0]", PROBE_ITEM_ID),
        ("key", &key),
    ];
    let resp = match agent.post(API_URL).send_form(form) {
        Ok(r) => r,
        Err(e) => {
            return ProbeResult {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                message: format!("验证未通过：{}", classify(&e)),
            };
        }
    };
    let code = resp.status().as_u16();
    let text = netstat::read_text(resp, NetKind::Probe, 1024 * 1024).unwrap_or_default();
    let latency_ms = started.elapsed().as_millis() as u64;
    if code != 200 {
        let message = match code {
            401 | 403 => "验证未通过：Key 无效或没有权限（HTTP 403）。检查是否复制完整，或重新申请一把。".to_owned(),
            429 => "验证未通过：请求过于频繁（HTTP 429），等一会儿再试。".to_owned(),
            _ => format!("验证未通过：官方接口返回 HTTP {code}"),
        };
        return ProbeResult { ok: false, latency_ms, message };
    }
    let ok = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.pointer("/response/publishedfiledetails/0/result").and_then(|r| r.as_i64()))
        .map(|r| r == 1)
        .unwrap_or(false);
    ProbeResult {
        ok,
        latency_ms,
        message: if ok {
            "Key 可用，工坊与服务器请求都会带上它".to_owned()
        } else {
            "接口有响应，但物品查询结果异常（result != 1），Key 可能受限于其它服务".to_owned()
        },
    }
}

/* ---------------- 网络测试 ---------------- */

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Ok,
    Slow,
    Warn,
    Fail,
    Skip,
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct CheckItem {
    pub id: &'static str,
    pub label: &'static str,
    pub target: String,
    pub state: CheckState,
    pub latency_ms: u64,
    pub detail: String,
    pub hint: Option<&'static str>,
}

pub struct NetReport {
    pub egress: String,
    pub items: Vec<CheckItem>,
    pub passed: usize,
    pub failed: usize,
    pub elapsed_ms: u64,
}

const SLOW_MS: u64 = 3_000;

fn classify(err: &ureq::Error) -> String {
    let raw = err.to_string();
    let lower = raw.to_ascii_lowercase();
    if lower.contains("timed out") || lower.contains("timeout") {
        "连接超时".to_owned()
    } else if lower.contains("resolve") || lower.contains("dns") || lower.contains("lookup") {
        "DNS 解析失败".to_owned()
    } else if lower.contains("tls") || lower.contains("certificate") || lower.contains("handshake") {
        "TLS 握手失败".to_owned()
    } else if lower.contains("proxy") {
        format!("代理连接失败（{raw}）")
    } else if lower.contains("refused") {
        "连接被拒绝".to_owned()
    } else {
        format!("连接失败（{raw}）")
    }
}

fn finish(
    id: &'static str,
    label: &'static str,
    target: String,
    started: Instant,
    outcome: Result<u16, ureq::Error>,
    ok_detail: String,
) -> CheckItem {
    let latency_ms = started.elapsed().as_millis() as u64;
    let code = match outcome {
        Ok(c) => c,
        Err(e) => {
            return CheckItem {
                id,
                label,
                target,
                state: CheckState::Fail,
                latency_ms,
                detail: classify(&e),
                hint: Some("检查「网络设置」里的出口，或换成直连 / 代理再试一次"),
            };
        }
    };
    let state = if code >= 500 {
        CheckState::Warn
    } else if latency_ms > SLOW_MS {
        CheckState::Slow
    } else {
        CheckState::Ok
    };
    let detail = if code >= 400 {
        match code {
            429 => "链路已通，但被限流（HTTP 429）",
            401 | 403 => "链路已通，这条请求没权限",
            404 => "链路已通，但这个地址没内容",
            _ => "链路已通，这条请求被拒",
        }
        .to_owned()
    } else if code >= 500 {
        format!("链路已通，但服务端出错（HTTP {code}）")
    } else {
        ok_detail
    };
    CheckItem {
        id,
        label,
        target,
        state,
        latency_ms,
        detail,
        hint: if code >= 500 { Some("链路本身是通的，是对方服务暂时不可用") } else { None },
    }
}

fn probe_get(agent: &ureq::Agent, url: &str) -> Result<u16, ureq::Error> {
    netstat::count(NetKind::Probe);
    agent.get(url).call().map(|r| r.status().as_u16())
}

fn run_checks(settings: &SettingsFile) -> Vec<CheckItem> {
    let own = settings.request_mode.as_deref() == Some("own_key");
    let checks: [(&'static str, &'static str); 7] = [
        ("steam-api", "工坊接口"),
        ("browse", "工坊浏览列表"),
        ("page", "工坊网页（标签 / 作者）"),
        ("cdn", "封面与 MOD 下载"),
        ("doh", "DNS 解析（DoH）"),
        ("servers", "服务器列表"),
        ("update", "在线更新"),
    ];
    std::thread::scope(|scope| {
        let handles: Vec<_> = checks
            .iter()
            .map(|(id, label)| {
                scope.spawn(move || -> CheckItem {
                    let a = agent(settings, Duration::from_secs(10), Duration::from_secs(5));
                    let started = Instant::now();
                    match *id {
                        "steam-api" => {
                            let form = [
                                ("itemcount", "1"),
                                ("publishedfileids[0]", PROBE_ITEM_ID),
                            ];
                            netstat::count(NetKind::Probe);
                            match a.post(API_URL).send_form(form) {
                                Ok(resp) => {
                                    let code = resp.status().as_u16();
                                    let text = netstat::read_text(resp, NetKind::Probe, 512 * 1024)
                                        .unwrap_or_default();
                                    let detail = serde_json::from_str::<Value>(&text)
                                        .ok()
                                        .and_then(|v| {
                                            v.pointer("/response/publishedfiledetails/0/result")
                                                .and_then(|r| r.as_i64())
                                        })
                                        .map(|r| {
                                            if r == 1 {
                                                "物品查询可用".to_owned()
                                            } else {
                                                format!("接口可达，但物品返回 result={r}")
                                            }
                                        })
                                        .unwrap_or_else(|| "接口可达（返回不是预期结构）".to_owned());
                                    finish(*id, label, API_URL.to_owned(), started, Ok(code), detail)
                                }
                                Err(e) => finish(*id, label, API_URL.to_owned(), started, Err(e), String::new()),
                            }
                        }
                        "browse" => {
                            if own {
                                let url = format!("{QUERY_API_URL}?query_type=21&numperpage=1");
                                let out = probe_get(&a, &url);
                                finish(*id, label, QUERY_API_URL.to_owned(), started, out, "API 模式直连".into())
                            } else {
                                let base = trimmed(&settings.workshop_relay)
                                    .filter(|s| !s.eq_ignore_ascii_case("direct"))
                                    .unwrap_or(RELAY_DEFAULT)
                                    .trim_end_matches('/')
                                    .to_owned();
                                let url = format!("{base}/query?page=1&sort=trend&filetype=0");
                                let out = probe_get(&a, &url);
                                finish(*id, label, format!("{base}/query"), started, out, "内置中转".into())
                            }
                        }
                        "page" => {
                            let url = format!(
                                "https://steamcommunity.com/sharedfiles/filedetails/?id={PROBE_ITEM_ID}"
                            );
                            let out = probe_get(&a, &url);
                            finish(*id, label, url, started, out, "页面可达".into())
                        }
                        "cdn" => {
                            let url = format!("https://{CDN_HOST}/");
                            let out = probe_get(&a, &url);
                            let detail = match trimmed(&settings.download_cdn_ip) {
                                Some(ip) if settings.download_egress.as_deref() == Some("cdn") => {
                                    format!("经优选节点 {ip}")
                                }
                                _ => "直连（系统 DNS）".to_owned(),
                            };
                            finish(*id, label, url, started, out, detail)
                        }
                        "doh" => {
                            let needed = settings.ip_optimize.unwrap_or(false)
                                || settings.download_cdn_optimize.unwrap_or(false)
                                || settings.steam_accel.unwrap_or(false)
                                || settings.download_egress.as_deref() == Some("cdn");
                            if !needed {
                                return CheckItem {
                                    id,
                                    label,
                                    target: DOH_URL.to_owned(),
                                    state: CheckState::Skip,
                                    latency_ms: 0,
                                    detail: "未开启「IP 优选」或「Steam 浏览加速」，下载走系统 DNS".into(),
                                    hint: None,
                                };
                            }
                            let out = probe_get(&a, DOH_URL);
                            finish(*id, label, DOH_URL.to_owned(), started, out, "alidns（优选候选来源）".into())
                        }
                        "servers" => {
                            let key = trimmed(&settings.steam_api_key);
                            if own && key.is_some() {
                                netstat::count(NetKind::Probe);
                                let out = probe_get(&a, SERVER_API_URL);
                                finish(*id, label, SERVER_API_URL.to_owned(), started, out, "API 模式直连".into())
                            } else {
                                let url = format!("{SERVER_RELAY}?region=0");
                                let out = probe_get(&a, &url);
                                finish(*id, label, SERVER_RELAY.to_owned(), started, out, "内置中转".into())
                            }
                        }
                        _ => {
                            let primary = configured_update_url(settings);
                            let candidates = candidate_urls(&primary);
                            let mut first_failure: Option<(String, ureq::Error)> = None;
                            for (index, candidate) in candidates.iter().enumerate() {
                                match a.get(candidate).call() {
                                    Ok(resp) => {
                                        let code = resp.status().as_u16();
                                        let detail = if index == 0 {
                                            "检查更新（原始线路）"
                                        } else {
                                            "检查更新（中转线路）"
                                        };
                                        return finish(
                                            *id,
                                            label,
                                            candidate.clone(),
                                            started,
                                            Ok(code),
                                            detail.into(),
                                        );
                                    }
                                    Err(e) => {
                                        if first_failure.is_none() {
                                            first_failure = Some((candidate.clone(), e));
                                        }
                                    }
                                }
                            }
                            match first_failure {
                                // 全部失败时把第一条（原始线路）的失败原因报出去
                                Some((target, err)) => {
                                    finish(*id, label, target, started, Err(err), String::new())
                                }
                                None => finish(
                                    *id,
                                    label,
                                    primary,
                                    started,
                                    Ok(0),
                                    String::new(),
                                ),
                            }
                        }
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join().unwrap_or_else(|_| CheckItem {
                    id: "panic",
                    label: "探测线程异常",
                    target: String::new(),
                    state: CheckState::Fail,
                    latency_ms: 0,
                    detail: "探测过程中出现内部错误".to_owned(),
                    hint: None,
                })
            })
            .collect()
    })
}

/// 跑一轮完整网络测试：七条链路并行，每条 10 秒封顶。
pub fn netcheck(settings: &SettingsFile) -> NetReport {
    let started = Instant::now();
    let items = run_checks(settings);
    let passed = items
        .iter()
        .filter(|i| matches!(i.state, CheckState::Ok | CheckState::Slow | CheckState::Warn))
        .count();
    let failed = items.iter().filter(|i| i.state == CheckState::Fail).count();
    let egress = match proxy_of(settings) {
        Some(p) => format!("代理 {p}"),
        None => "直连".to_owned(),
    };
    NetReport {
        egress,
        items,
        passed,
        failed,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

/* ---------------- 在线更新 ---------------- */

pub struct UpdateCheck {
    pub current: String,
    pub channel: String,
    pub latest: String,
    pub newer: bool,
    pub notes: Option<String>,
    pub published_at: Option<String>,
    pub url: String,
    /// 安装包 SHA-256（64 位小写十六进制）。缺了下载时直接拒绝。
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

/// 版本号比较：按 `.` 拆数字比，段数不齐补 0；`-beta` 后缀忽略。
pub fn is_newer(latest: &str, current: &str) -> bool {
    let parse = |raw: &str| -> Vec<u64> {
        raw.trim()
            .trim_start_matches('v')
            .split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.trim().parse::<u64>().unwrap_or(0))
            .collect()
    };
    let a = parse(latest);
    let b = parse(current);
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn parse_latest(text: &str, channel: &str, current: &str) -> Result<UpdateCheck, String> {
    let file: Value = serde_json::from_str(text).map_err(|e| format!("latest.json 格式不对：{e}"))?;
    let ver = file.get("version").and_then(|v| v.as_u64()).unwrap_or(0);
    if ver != 0 && ver != 1 {
        return Err(format!("latest.json 协议版本 {ver} 不认识（本程序只认 1）"));
    }
    let entry = file
        .pointer(&format!("/channels/{channel}"))
        .ok_or_else(|| format!("latest.json 里没有「{channel}」频道"))?;
    let latest = entry
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "latest.json 的频道条目缺 version".to_owned())?
        .to_owned();
    let platform = if cfg!(target_arch = "aarch64") { "windows-aarch64" } else { "windows-x86_64" };
    let asset = entry.get("platforms").and_then(|p| p.get(platform));
    let url = asset
        .and_then(|a| a.get("url"))
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("「{channel}」频道里没有当前平台的安装包（{platform}）"))?;
    Ok(UpdateCheck {
        current: current.to_owned(),
        channel: channel.to_owned(),
        newer: is_newer(&latest, current),
        notes: entry.get("notes").and_then(|v| v.as_str()).map(str::to_owned),
        published_at: entry.get("pubDate").and_then(|v| v.as_str()).map(str::to_owned),
        size: asset.and_then(|a| a.get("size")).and_then(|v| v.as_u64()),
        sha256: asset
            .and_then(|a| a.get("sha256"))
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        latest,
        url,
    })
}

/// 从单条线路拉 `latest.json` 并解析。
fn fetch_latest(a: &ureq::Agent, url: &str, channel: &str, current: &str) -> Result<UpdateCheck, String> {
    let resp = a.get(url).call().map_err(|e| format!("连不上更新服务器：{}", classify(&e)))?;
    let code = resp.status().as_u16();
    if code == 404 {
        return Err("更新地址上没有 latest.json（404）：检查「设置 → 更新」里的地址".to_owned());
    }
    if code >= 400 {
        return Err(format!("更新服务器返回 HTTP {code}"));
    }
    let text = netstat::read_text(resp, NetKind::Update, 1024 * 1024)
        .map_err(|e| format!("读更新信息失败：{e}"))?;
    parse_latest(&text, channel, current)
}

/// 按设置里的「更新线路」算出本次要尝试的候选 URL（手工指定时只走那一条）。
pub fn selected_candidate_urls(url: &str, settings: &SettingsFile) -> Vec<String> {
    select_lines(candidate_lines(url), update_line(settings).as_deref())
        .into_iter()
        .map(|l| l.url)
        .collect()
}

/// 查一次更新：默认按 `candidate_lines` 的顺序逐条尝试（原始 GitHub 线路先试，失败再依次走
/// 中转），`update_line` 是用户在设置里手工指定的线路 id，给了就只用那一条。
pub fn check_update(settings: &SettingsFile, current: &str) -> Result<UpdateCheck, String> {
    let channel = rune_channel(settings);
    let url = configured_update_url(settings);
    if !url.to_ascii_lowercase().starts_with("http://") && !url.to_ascii_lowercase().starts_with("https://") {
        return Err("更新地址要以 http:// 或 https:// 开头".to_owned());
    }
    let a = agent(settings, Duration::from_secs(12), Duration::from_secs(5));
    let candidates = selected_candidate_urls(&url, settings);
    if candidates.len() == 1 {
        return fetch_latest(&a, &candidates[0], channel, current);
    }
    let mut failures = Vec::new();
    for candidate in &candidates {
        match fetch_latest(&a, candidate, channel, current) {
            Ok(info) => return Ok(info),
            Err(err) => failures.push(format!("  {candidate}\n    {err}")),
        }
    }
    Err(format!(
        "所有更新线路都没拿到 latest.json：\n{}",
        failures.join("\n")
    ))
}

/* ---------------- 更新线路探测（设置页「更新线路」列表） ---------------- */

/// 一条线路的探测结果。
#[derive(Debug, Clone)]
pub struct LineProbe {
    pub id: String,
    pub label: String,
    #[allow(dead_code)] // 与主线 LineProbe 结构保持一致，界面暂不按类型区分样式
    pub kind: String,
    pub url: String,
    /// 能不能拿到并解析出合法的最新清单
    pub ok: bool,
    /// HTTP 状态码；连不上（超时 / DNS 失败等）时没有
    pub status: Option<u16>,
    /// 耗时（毫秒）
    pub ms: u64,
    /// 失败原因（给界面直接显示）
    pub error: Option<String>,
}

/// 并行探测每条线路能不能拿到 `latest.json`，返回顺序与 `candidate_lines` 一致。
/// 每条线路各起一个线程、超时压到 4s/8s：全部失败时最坏也就等一个超时周期。
/// 探测本身不改任何设置，失败也不影响之后的检查/下载。
pub fn probe(settings: &SettingsFile) -> Vec<LineProbe> {
    let primary = configured_update_url(settings);
    let lines = candidate_lines(&primary);
    let agent = crate::net::agent_with_timeouts(
        settings,
        Duration::from_secs(8),
        Duration::from_secs(4),
        true,
        false,
    );
    std::thread::scope(|scope| {
        let handles: Vec<_> = lines
            .iter()
            .cloned()
            .map(|line| {
                let a = agent.clone();
                scope.spawn(move || probe_one(&a, &line))
            })
            .collect();
        handles
            .into_iter()
            .zip(lines)
            .map(|(handle, line)| match handle.join() {
                Ok(result) => result,
                Err(_) => LineProbe {
                    id: line.id,
                    label: line.label,
                    kind: line.kind,
                    url: line.url,
                    ok: false,
                    status: None,
                    ms: 0,
                    error: Some("探测线程异常".to_string()),
                },
            })
            .collect()
    })
}

/// 探测单条线路：GET 一次清单，要求 HTTP 2xx 且内容能按 `latest.json` 解析。
fn probe_one(agent: &ureq::Agent, line: &UpdateLine) -> LineProbe {
    use std::io::Read;
    let started = Instant::now();
    let mut out = LineProbe {
        id: line.id.clone(),
        label: line.label.clone(),
        kind: line.kind.clone(),
        url: line.url.clone(),
        ok: false,
        status: None,
        ms: 0,
        error: None,
    };
    match agent.get(&line.url).call() {
        Ok(response) => {
            out.status = Some(response.status().as_u16());
            let mut body = String::new();
            // 只读前 2 MiB：清单就几 KB，异常的大响应不该把内存撑爆
            let read = response
                .into_body()
                .into_reader()
                .take(2 * 1024 * 1024)
                .read_to_string(&mut body);
            match read {
                Ok(_) => match serde_json::from_str::<Value>(&body) {
                    Ok(v) if v.is_object() => out.ok = true,
                    _ => out.error = Some("返回的内容不是有效的 latest.json".to_string()),
                },
                Err(err) => out.error = Some(format!("读响应失败：{err}")),
            }
        }
        Err(err) => {
            let code = match &err {
                ureq::Error::StatusCode(c) => Some(*c),
                _ => None,
            };
            out.status = code;
            out.error = Some(match code {
                Some(404) => "404 找不到 latest.json".to_string(),
                Some(c) => format!("HTTP {c}"),
                None => format!("连不上：{err}"),
            });
        }
    }
    out.ms = started.elapsed().as_millis() as u64;
    out
}

/* ---------------- saferoom:// 协议注册 ---------------- */

/// 注册表里 `saferoom://` 的命令行（未注册返回 None）。
/// 和主线一样直接走 Win32 RegKey，不 spawn `reg.exe`（会被安全策略/沙箱拦下）。
#[cfg(windows)]
pub fn protocol_command() -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let cmd = hkcu
        .open_subkey(r"Software\Classes\saferoom\shell\open\command")
        .ok()?;
    let v: String = cmd.get_value("").ok()?;
    (!v.trim().is_empty()).then_some(v)
}

#[cfg(not(windows))]
pub fn protocol_command() -> Option<String> {
    None
}

/// 当前注册状态：`(已注册, 是否指向当前 exe, 命令行)`。
pub fn protocol_status() -> (bool, bool, Option<String>) {
    let cmd = protocol_command();
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let matches = cmd
        .as_deref()
        .map(|c| !exe.is_empty() && c.to_lowercase().contains(&exe))
        .unwrap_or(false);
    (cmd.is_some(), matches, cmd)
}

/// 把 `saferoom://` 写到当前用户注册表，指向当前 exe（与主线 `deeplink::register_protocol` 同源）。
#[cfg(windows)]
pub fn register_protocol() -> Result<String, String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let exe = std::env::current_exe()
        .map_err(|e| format!("拿不到程序路径，无法注册协议：{e}"))?
        .to_string_lossy()
        .to_string();
    let command = format!("\"{exe}\" \"%1\"");
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let map = |e: std::io::Error| format!("写注册表失败：{e}");

    let (root, _) = hkcu
        .create_subkey(r"Software\Classes\saferoom")
        .map_err(map)?;
    root.set_value("", &"URL:saferoom Protocol").map_err(map)?;
    // 有这个空值项，系统才会把它当协议而不是普通文件类型
    root.set_value("URL Protocol", &"").map_err(map)?;

    let (cmd, _) = hkcu
        .create_subkey(r"Software\Classes\saferoom\shell\open\command")
        .map_err(map)?;
    cmd.set_value("", &command).map_err(map)?;

    // 「打开 SafeRoom?」对话框里显示的是这个图标，不写就是一张白纸
    if let Ok((icon, _)) = hkcu.create_subkey(r"Software\Classes\saferoom\DefaultIcon") {
        let _ = icon.set_value("", &format!("{exe},0"));
    }
    Ok(command)
}

#[cfg(not(windows))]
pub fn register_protocol() -> Result<String, String> {
    Err("只有 Windows 需要注册 saferoom:// 协议".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_lines_have_stable_ids_matching_urls() {
        let raw = "https://raw.githubusercontent.com/7rikka/s/master/latest.json";
        let lines = candidate_lines(raw);
        let urls: Vec<String> = lines.iter().map(|l| l.url.clone()).collect();
        assert_eq!(urls, candidate_urls(raw));
        assert_eq!(lines[0].id, "direct");
        assert_eq!(lines[0].kind, "direct");
        assert_eq!(lines[1].id, "gh-proxy.com");
        assert_eq!(lines[1].kind, "mirror");
        assert_eq!(lines.last().unwrap().id, "jsdelivr");
        assert_eq!(lines.last().unwrap().kind, "jsdelivr");
        let mut ids: Vec<&str> = lines.iter().map(|l| l.id.as_str()).collect();
        let total = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), total);

        let custom = candidate_lines("https://example.com/a.json");
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].id, "custom");
        assert_eq!(custom[0].kind, "custom");
    }

    #[test]
    fn select_lines_respects_manual_choice_and_falls_back() {
        let raw = "https://raw.githubusercontent.com/7rikka/s/master/latest.json";
        let lines = candidate_lines(raw);
        let picked = select_lines(lines.clone(), Some("ghproxy.net"));
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].id, "ghproxy.net");
        let picked = select_lines(lines.clone(), Some("  DIRECT "));
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].id, "direct");
        assert_eq!(select_lines(lines.clone(), None).len(), lines.len());
        assert_eq!(select_lines(lines.clone(), Some("")).len(), lines.len());
        assert_eq!(select_lines(lines.clone(), Some("no-such-line")).len(), lines.len());

        let asset = "https://github.com/7rikka/s/releases/download/v0.1.0/x.exe";
        let asset_lines = candidate_lines(asset);
        assert!(asset_lines.iter().all(|l| l.id != "jsdelivr"));
        let picked = select_lines(asset_lines.clone(), Some("jsdelivr"));
        assert_eq!(picked.len(), asset_lines.len());
    }
}
