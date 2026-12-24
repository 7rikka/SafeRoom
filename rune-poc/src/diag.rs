//! 设置页里几项「真动作」的后端：验证 Steam Key、网络测试、在线更新检查、
//! `saferoom://` 协议注册状态。全部用 ureq 同步实现，由调用方丢进后台线程。

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::data::SettingsFile;
use crate::netstat::{self, NetKind};

pub const DEFAULT_UPDATE_URL: &str = "https://server.l4d2game.workers.dev/latest.json";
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
                            let url = trimmed(&settings.update_url)
                                .map(str::to_owned)
                                .unwrap_or_else(|| DEFAULT_UPDATE_URL.to_owned());
                            let out = probe_get(&a, &url);
                            finish(*id, label, url, started, out, "检查更新".into())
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
        latest,
        url,
    })
}

/// 查一次更新：读 `latest.json`、比版本号。
pub fn check_update(settings: &SettingsFile, current: &str) -> Result<UpdateCheck, String> {
    let channel = match settings.update_channel.as_deref() {
        Some("beta") => "beta",
        _ => "stable",
    };
    let url = trimmed(&settings.update_url)
        .map(str::to_owned)
        .unwrap_or_else(|| DEFAULT_UPDATE_URL.to_owned());
    if !url.to_ascii_lowercase().starts_with("http://") && !url.to_ascii_lowercase().starts_with("https://") {
        return Err("更新地址要以 http:// 或 https:// 开头".to_owned());
    }
    let a = agent(settings, Duration::from_secs(12), Duration::from_secs(5));
    let resp = a.get(&url).call().map_err(|e| format!("连不上更新服务器：{}", classify(&e)))?;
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

/* ---------------- saferoom:// 协议注册 ---------------- */

#[cfg(windows)]
fn reg_exe() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("reg.exe");
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}

/// 注册表里 `saferoom://` 的命令行（未注册返回 None）。
#[cfg(windows)]
pub fn protocol_command() -> Option<String> {
    let out = reg_exe()
        .args([
            "query",
            r"HKCU\Software\Classes\saferoom\shell\open\command",
            "/ve",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(pos) = line.find("REG_SZ") {
            let v = line[pos + "REG_SZ".len()..].trim();
            if !v.is_empty() {
                return Some(v.to_owned());
            }
        }
    }
    None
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

/// 把 `saferoom://` 写到当前用户注册表，指向当前 exe。
#[cfg(windows)]
pub fn register_protocol() -> Result<String, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("拿不到程序路径，无法注册协议：{e}"))?
        .to_string_lossy()
        .to_string();
    let command = format!("\"{exe}\" \"%1\"");
    let run = |args: &[&str]| -> Result<(), String> {
        let out = reg_exe()
            .args(args)
            .output()
            .map_err(|e| format!("无法调用 reg.exe：{e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "写注册表失败：{}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    };
    run(&[
        "add",
        r"HKCU\Software\Classes\saferoom",
        "/ve",
        "/d",
        "URL:saferoom Protocol",
        "/f",
    ])?;
    run(&[
        "add",
        r"HKCU\Software\Classes\saferoom",
        "/v",
        "URL Protocol",
        "/d",
        "",
        "/f",
    ])?;
    run(&[
        "add",
        r"HKCU\Software\Classes\saferoom\shell\open\command",
        "/ve",
        "/d",
        &command,
        "/f",
    ])?;
    let _ = run(&[
        "add",
        r"HKCU\Software\Classes\saferoom\DefaultIcon",
        "/ve",
        "/d",
        &format!("{exe},0"),
        "/f",
    ]);
    Ok(command)
}

#[cfg(not(windows))]
pub fn register_protocol() -> Result<String, String> {
    Err("只有 Windows 需要注册 saferoom:// 协议".to_owned())
}
