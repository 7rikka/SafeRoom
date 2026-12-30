//! 设置页「网络测试」：把程序实际会打的每一条外部链路各探一次。
//!
//! 和 `workshop::probe` 的分工：那条只回答一个问题（Steam 接口通不通），
//! 这条回答「哪一条链路坏了、坏在哪一层」。判定沿用项目里的老口径——
//! **拿到 HTTP 响应就算通**（4xx / 5xx 只说明这次请求被拒，链路本身是通的），
//! 只有拿不到响应才判不通，并且把错误按「解析 / 连接 / TLS / 代理」分开报，
//! 因为这四层对应的处置方式完全不同：改 DNS、换出口、还是根本换不动。
//!
//! 七条链路全部并行探，每条 10 秒封顶。串行的话最坏情况要等一分钟，
//! 而用户点「开始测试」时想要的是一句话：现在能不能用。

use std::time::{Duration, Instant};

use serde::Serialize;

use crate::egress::Egress;
use crate::netstat::NetKind;
use crate::settings::{Settings, REQUEST_MODE_OWN_KEY};

/// 单条链路的结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// 通，且不算慢
    Ok,
    /// 通，但超过 [`SLOW_MS`]
    Slow,
    /// 通，但服务端给了 5xx（链路没问题，对面有问题）
    Warn,
    /// 拿不到响应
    Fail,
    /// 当前配置下这条链路不会被用到
    Skip,
}

impl State {
    /// 算不算「能用」。慢和 5xx 都算：链路本身是通的。
    fn is_pass(self) -> bool {
        matches!(self, Self::Ok | Self::Slow | Self::Warn)
    }
}

/// 超过这个耗时就算慢。Steam 接口国内正常在 200~800ms，
/// 3 秒以上基本是「能通但每次都要等」，值得单独标出来。
const SLOW_MS: u64 = 3_000;

/// 单条链路的预算。比 `workshop::agent` 的 15 秒短：这是「点一下看结果」，
/// 不是真的在等数据，等太久只会让人以为程序卡住。
const BUDGET: Duration = Duration::from_secs(10);

/// 单条链路的结果。字段全部给前端直接渲染，不再做二次加工。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// 稳定标识，前端用它做 key
    pub id: &'static str,
    /// 界面上的名字
    pub label: &'static str,
    /// 这条链路打到哪儿：域名或完整地址
    pub target: String,
    pub state: State,
    pub latency_ms: u64,
    /// 一句结论
    pub detail: String,
    /// 该怎么处理；没事就是 `None`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// 工坊解析这条路的出口（「直连」/「代理 127.0.0.1:7890」）
    pub egress: String,
    /// 实际生效的代理地址（已打码），没配就是 `None`
    pub proxy: Option<String>,
    /// 解析类链路是否经 Steam 浏览加速（下载是否走加速看 `egress`）
    pub accel: bool,
    pub items: Vec<Item>,
    /// 通的条数（含慢 / 5xx）
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub elapsed_ms: u64,
}

/// 七条链路共用的上下文。代理只解析一次：每条各解析一次会多问一遍注册表。
struct Ctx {
    settings: Settings,
    /// 工坊解析链路（接口 / 中转 / 网页 / 服务器 / 更新）用的代理
    proxy: Option<String>,
    /// 下载链路用的出口（可能钉了 IP，和上面那份不是一回事）
    egress: Egress,
}

impl Ctx {
    fn new(settings: &Settings) -> Self {
        Self {
            settings: settings.clone(),
            // 解析失败按直连处理：真正的坏配置会在接口那一条上报出来，
            // 不该让一页测试因为一个地址写错而全红
            proxy: crate::workshop::resolve_proxy(settings.proxy_url().as_deref())
                .ok()
                .flatten(),
            egress: crate::egress::of(settings),
        }
    }

    /// 工坊解析链路的 agent。
    ///
    /// `http_status_as_error(false)` 是关键：默认行为会把 4xx/5xx 变成 `Err`，
    /// 于是「被服务端拒绝」和「根本连不上」落进同一个分支，分不出来。
    fn agent(&self) -> Result<ureq::Agent, String> {
        let mut builder = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(BUDGET))
            .http_status_as_error(false)
            .user_agent(crate::ua::USER_AGENT);
        // Steam 浏览加速开启且运行中：所有请求交给本机加速代理（白名单 Steam 域名按
        // 优选 IP 转发，非 Steam 域名由加速代理按全局 HTTP 代理 / 直连做透明隧道）
        if let Some(a) = crate::accel::ureq_accel() {
            let parsed = ureq::Proxy::new(&a.proxy_url)
                .map_err(|e| format!("Steam 浏览加速代理地址无效（{}）：{e}", a.proxy_url))?;
            let config = builder.tls_config(a.tls).proxy(Some(parsed)).build();
            return Ok(ureq::Agent::new_with_config(config));
        }
        builder = match self.proxy.as_deref() {
            Some(url) => builder.proxy(Some(
                ureq::Proxy::new(url).map_err(|e| format!("代理地址无效（{url}）：{e}"))?,
            )),
            // 显式关掉：不关的话 ureq 会读环境变量里的代理，
            // 和「设置里选直连」对不上（同 `workshop::agent_timed` 的理由）
            None => builder.proxy(None),
        };
        Ok(ureq::Agent::new_with_config(builder.build()))
    }
}

// ---------------------------------------------------------------------------
// 单条链路的实现
// ---------------------------------------------------------------------------

/// 一次调用的结果，压成一条 `Item`。
///
/// 成功分支不读响应体：判断「链路通不通」不需要内容，读体只会把封面、列表这种
/// 大响应的字节算进流量账（用户点一下测试，流量账不该跳一大截）。
///
/// `StatusCode` 这种「错误」要按成功处理：它证明 TCP、TLS、HTTP 全都走通了，
/// 只是这条请求被服务端拒了。下载链路用的 agent 没关 `http_status_as_error`，
/// 不这样兜的话，`cdn.steamusercontent.com/`（根路径本来就 404）会被判成不通。
fn finish(
    id: &'static str,
    label: &'static str,
    target: String,
    started: Instant,
    outcome: Result<u16, ureq::Error>,
    ok_detail: String,
) -> Item {
    let latency_ms = started.elapsed().as_millis() as u64;
    let code = match outcome {
        Ok(code) => code,
        Err(ureq::Error::StatusCode(code)) => code,
        Err(err) => {
            let (detail, hint) = classify(&err);
            return Item {
                id,
                label,
                target,
                state: State::Fail,
                latency_ms,
                detail,
                hint,
            };
        }
    };

    // 5xx 是对方的问题，链路没问题；4xx 多半是这次请求本身被拒
    //（缺 key、限流、路径不对），也仍然证明「能连上、TLS 通了」
    let state = if code >= 500 {
        State::Warn
    } else if latency_ms > SLOW_MS {
        State::Slow
    } else {
        State::Ok
    };
    Item {
        id,
        label,
        target,
        state,
        latency_ms,
        detail: if code >= 400 {
            // 4xx 对「探根路径」来说是正常结果：握手成功，只是这次请求被拒。
            // 三种常见码分开说，用户才知道「是被限流」还是「地址写错了」
            let why = match code {
                429 => "链路已通，但被限流",
                401 | 403 => "链路已通，这条请求没权限",
                404 => "链路已通，但这个地址没内容",
                _ => "链路已通，这条请求被拒",
            };
            format!("HTTP {code} · {why} · {ok_detail}")
        } else {
            format!("HTTP {code} · {ok_detail}")
        },
        hint: if code >= 500 {
            Some("链路是通的，是对方服务出错；隔一会儿再试")
        } else {
            None
        },
    }
}

/// 失败归因。
///
/// 这张表是这一页真正的价值：文案如果只有「连接失败」，用户唯一能做的动作是
/// 「再点一次」。分开之后，每种失败都对应一个动作。
///
/// 证书错误不额外引 rustls 依赖去 match 变体（ureq 把它包在 `Rustls(..)` 里，
/// 那个变体受 ureq 的 feature 开关控制，直接 match 会和依赖配置绑死），
/// 改为看 Display 文案——这句话是 rustls 自己给的，足以区分两种情况。
fn classify(err: &ureq::Error) -> (String, Option<&'static str>) {
    use ureq::Error as E;

    // 「证书不对」和「握手被中断」要分开：前者是被替换成拦截页或代理在解密，
    // 后者多半是 SNI 被识别——换 IP 解决不了，换出口才行
    let tls = |text: String| {
        if text.to_ascii_lowercase().contains("certificate") {
            (
                format!("证书校验失败（{text}）"),
                Some("对面的证书不是真站点签的：可能是拦截页，或代理在解密 HTTPS"),
            )
        } else {
            (
                format!("TLS 握手失败（{text}）"),
                Some("握手阶段被中断：通常是 SNI 被识别，换 IP 解决不了"),
            )
        }
    };

    match err {
        E::HostNotFound => (
            "域名解析失败".into(),
            Some("DNS 大概率被污染。配一个可用代理，或换个 DNS 再试"),
        ),
        E::Timeout(_) => (
            "等待超时".into(),
            Some("连上了但不回包。换成直连 / 代理再各试一次"),
        ),
        E::Io(io) => {
            use std::io::ErrorKind as K;
            let (msg, hint) = match io.kind() {
                K::TimedOut => (
                    "连接超时",
                    "地址不可达。这类失败换 IP 通常无效，换条出口更实际",
                ),
                K::NetworkUnreachable => (
                    "网络不可达",
                    "地址不可达。这类失败换 IP 通常无效，换条出口更实际",
                ),
                K::ConnectionRefused => ("连接被拒绝", "目标端口没开，或代理没在监听"),
                K::ConnectionReset | K::ConnectionAborted => (
                    "连接被重置",
                    "连接被中途掐断，很像被中间设备中断；换节点或走代理",
                ),
                K::PermissionDenied => ("被系统拒绝", "检查防火墙 / 安全软件"),
                _ => ("连接失败", "换成直连 / 代理再试一次"),
            };
            // 认得出的类型只给结论：Windows 的原始文案是「由于目标计算机积极拒绝…」，
            // 跟在「连接被拒绝」后面只是把同一句话说了两遍
            let detail = match io.kind() {
                K::Other => format!("{msg}（{io}）"),
                _ => msg.to_string(),
            };
            (detail, Some(hint))
        }
        E::Tls(msg) => tls((*msg).to_string()),
        E::Rustls(inner) => tls(inner.to_string()),
        E::ConnectionFailed => (
            "连接建立失败".into(),
            Some("换成直连 / 代理再试一次"),
        ),
        other => (format!("{other}"), None),
    }
}

/// 代理本身配错时，整页不必全红：这一条把原因说清就够了。
fn agent_failed(err: String) -> Item {
    Item {
        id: "agent",
        label: "代理配置",
        target: String::new(),
        state: State::Fail,
        latency_ms: 0,
        detail: err,
        hint: Some("检查「设置 → 网络设置」里的全局代理地址格式：要带端口，例如 127.0.0.1:7890"),
    }
}

/// 工坊接口：详情 / 依赖 / 合集都走这一条（也是「能不能解析 MOD」的总开关）。
fn check_api(ctx: &Ctx) -> Item {
    const ID: &str = "steam-api";
    const LABEL: &str = "工坊接口";
    let target = crate::workshop::API_URL.to_string();
    let started = Instant::now();
    let agent = match ctx.agent() {
        Ok(a) => a,
        Err(e) => return agent_failed(e),
    };

    // 问一个真实存在的物品：能拿到 result 就说明「接口活着、物品也查得到」
    let form = [
        ("itemcount", "1"),
        ("publishedfileids[0]", crate::workshop::PROBE_ITEM_ID),
    ];
    let resp = match agent.post(&target).send_form(form) {
        Ok(r) => r,
        Err(e) => return finish(ID, LABEL, target, started, Err(e), String::new()),
    };
    let code = crate::netstat::status_code(&resp);
    // 只有这一条值得读完响应体：里面的 result 能区分「接口活着」和「接口活着但查不到东西」
    let text = crate::netstat::read_text(resp, NetKind::Probe);
    let detail = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| {
            v.pointer("/response/publishedfiledetails/0/result")
                .and_then(|r| r.as_i64())
        })
        .map(|result| {
            if result == 1 {
                "物品查询可用".to_string()
            } else {
                format!("接口可达，但物品返回 result={result}")
            }
        })
        .unwrap_or_else(|| "接口可达（返回不是预期结构）".to_string());
    finish(ID, LABEL, target, started, Ok(code), detail)
}

/// 工坊浏览列表：匿名走内置中转，自带 Key 走官方 QueryFiles 直连。
fn check_browse(ctx: &Ctx) -> Item {
    const ID: &str = "browse";
    const LABEL: &str = "工坊浏览列表";
    let started = Instant::now();
    let agent = match ctx.agent() {
        Ok(a) => a,
        Err(e) => return agent_failed(e),
    };

    if ctx.settings.request_mode == REQUEST_MODE_OWN_KEY {
        let target = "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/".to_string();
        // 不带 key 也会先过鉴权：401/403 说明链路通，只是这次没带钥匙
        let outcome = agent
            .get(&target)
            .query("query_type", "21")
            .query("numperpage", "1")
            .call();
        return finish(ID, LABEL, target, started, outcome_status(outcome), "API 模式直连".into());
    }

    let base = ctx.settings.effective_relay();
    let target = format!("{base}/query");
    let outcome = agent
        .get(&target)
        .query("page", "1")
        .query("sort", "trend")
        .query("filetype", "0")
        .call();
    finish(ID, LABEL, target, started, outcome_status(outcome), "内置中转".into())
}

/// 工坊网页：标签分组和作者昵称只能从 HTML 里抓，接口不给。
fn check_page(ctx: &Ctx) -> Item {
    const ID: &str = "page";
    const LABEL: &str = "工坊网页（标签 / 作者）";
    let target = format!(
        "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
        crate::workshop::PROBE_ITEM_ID
    );
    let started = Instant::now();
    let agent = match ctx.agent() {
        Ok(a) => a,
        Err(e) => return agent_failed(e),
    };
    let outcome = agent.get(&target).call();
    finish(ID, LABEL, target, started, outcome_status(outcome), "页面可达".into())
}

/// 封面与 MOD 下载：都落在 `cdn.steamusercontent.com`（Akamai）。
///
/// 这一条刻意走下载链路自己的 agent：开了「IP 优选」时它会把域名钉到测速最快的
/// 节点上，代理模式下则走代理。用接口那套 agent 测出来的结论和真实下载不是一回事。
fn check_cdn(ctx: &Ctx) -> Item {
    const ID: &str = "cdn";
    const LABEL: &str = "封面与 MOD 下载";
    let target = format!("https://{}/", crate::cdn_ip::CDN_HOST);
    let started = Instant::now();

    let pool = crate::cdn_ip::pool(&ctx.settings);
    let node = pool.as_ref().and_then(|p| p.current());
    let pinned = node.as_ref().map(|(_, t)| t);

    let agent = match crate::workshop::download_agent_for(
        ctx.egress.proxy.as_deref(),
        pinned,
        ctx.egress.accel,
    ) {
        Ok(a) => a,
        Err(e) => return agent_failed(e.to_string()),
    };
    let outcome = agent.get(&target).call();

    // 结论里带上「这条路现在是哪条」：直连 / 代理 / Steam 浏览加速 / 钉在哪个节点
    let mut detail = if ctx.egress.accel {
        "经 Steam 浏览加速（本机回环代理 + 优选 IP）".to_string()
    } else {
        match (&ctx.egress.proxy, pinned) {
            (Some(p), _) => format!("经代理 {}", crate::workshop::mask_proxy(p)),
            (None, Some(t)) => format!("经优选节点 {}", t.ip),
            (None, None) => "直连（系统 DNS）".to_string(),
        }
    };
    if node.is_none() && ctx.egress.cdn {
        detail.push_str("；优选池为空，先跑一轮测速");
    }
    finish(ID, LABEL, target, started, outcome_status(outcome), detail)
}

/// DoH 解析：只有开了「CDN 节点优选」才会用到，其余时候跳过。
fn check_doh(ctx: &Ctx) -> Item {
    const ID: &str = "doh";
    const LABEL: &str = "DNS 解析（DoH）";
    let (name, url) = crate::cdn_ip::DOH_ENDPOINTS[0];
    let target = url.to_string();
    let started = Instant::now();

    if !crate::cdn_ip::pool_needed(&ctx.settings) {
        return Item {
            id: ID,
            label: LABEL,
            target,
            state: State::Skip,
            latency_ms: 0,
            detail: "未开启「IP 优选」或「Steam 浏览加速」，下载走系统 DNS".into(),
            hint: None,
        };
    }
    let agent = match ctx.agent() {
        Ok(a) => a,
        Err(e) => return agent_failed(e),
    };
    let outcome = agent.get(&target).call();
    finish(
        ID,
        LABEL,
        target,
        started,
        outcome_status(outcome),
        format!("{name}（优选候选来源）"),
    )
}

/// 服务器列表：自带 Key 走官方接口，否则走自建中转。
fn check_servers(ctx: &Ctx) -> Item {
    const ID: &str = "servers";
    const LABEL: &str = "服务器列表";
    let started = Instant::now();
    let agent = match ctx.agent() {
        Ok(a) => a,
        Err(e) => return agent_failed(e),
    };

    let (target, ok_detail) = if ctx.settings.steam_api_key().is_some() {
        (
            crate::servers::SERVER_API_URL.to_string(),
            "API 模式直连".to_string(),
        )
    } else {
        (
            format!("{}?region=0", crate::servers::SERVER_RELAY),
            "内置中转".to_string(),
        )
    };
    let outcome = agent.get(&target).call();
    finish(ID, LABEL, target, started, outcome_status(outcome), ok_detail)
}

/// 在线更新：`latest.json` 所在的地址（可被用户改成自己的静态站）。
///
/// 默认地址是 GitHub 原始线路，国内可能直连不通——所以和真正的「检查更新」
/// 一样按 `update::candidate_urls` 逐条试，哪条通就报哪条，免得更新明明能用、
/// 这里却报红。
fn check_update(ctx: &Ctx) -> Item {
    const ID: &str = "update";
    const LABEL: &str = "在线更新";
    let started = Instant::now();
    let agent = match ctx.agent() {
        Ok(a) => a,
        Err(e) => return agent_failed(e),
    };
    let primary = ctx.settings.update_url();
    let candidates = crate::update::candidate_urls(&primary);
    let mut first_failure: Option<(String, ureq::Error)> = None;
    for (index, candidate) in candidates.iter().enumerate() {
        match agent.get(candidate).call() {
            Ok(resp) => {
                let detail = if index == 0 {
                    "检查更新（原始线路）".to_string()
                } else {
                    "检查更新（中转线路）".to_string()
                };
                return finish(
                    ID,
                    LABEL,
                    candidate.clone(),
                    started,
                    Ok(crate::netstat::status_code(&resp)),
                    detail,
                );
            }
            Err(err) => {
                if first_failure.is_none() {
                    first_failure = Some((candidate.clone(), err));
                }
            }
        }
    }
    match first_failure {
        // 全部失败时把第一条（原始线路）的失败原因报出去，和只填一条地址时口径一致
        Some((target, err)) => finish(ID, LABEL, target, started, Err(err), "检查更新".to_string()),
        None => unreachable!("candidate_urls 至少返回一条线路"),
    }
}

/// 只需状态码的调用：统一把 `Response` 折成 `Result<u16, Error>`。
fn outcome_status(
    outcome: Result<crate::netstat::Resp, ureq::Error>,
) -> Result<u16, ureq::Error> {
    outcome.map(|resp| crate::netstat::status_code(&resp))
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

/// 跑一轮完整测试。七条并行，最慢的那条决定总耗时。
pub fn run(settings: &Settings) -> Report {
    let ctx = Ctx::new(settings);
    let started = Instant::now();

    const CHECKS: [fn(&Ctx) -> Item; 7] = [
        check_api,
        check_browse,
        check_page,
        check_cdn,
        check_doh,
        check_servers,
        check_update,
    ];

    // 按 CHECKS 的顺序 join：结果顺序稳定，界面上永远是同一套排序。
    // `ctx` 只借不搬（scope 结束后还要读它的 egress），所以先取一份引用。
    let ctx_ref = &ctx;
    let items: Vec<Item> = std::thread::scope(|scope| {
        let handles: Vec<_> = CHECKS
            .iter()
            .map(|f| scope.spawn(|| f(ctx_ref)))
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join().unwrap_or_else(|_| Item {
                    id: "panic",
                    label: "探测线程异常",
                    target: String::new(),
                    state: State::Fail,
                    latency_ms: 0,
                    detail: "探测线程崩溃，这一条没测出来".into(),
                    hint: Some("重测一次；反复出现请附上调试日志反馈"),
                })
            })
            .collect()
    });

    let passed = items.iter().filter(|i| i.state.is_pass()).count();
    let failed = items.iter().filter(|i| i.state == State::Fail).count();
    let skipped = items.iter().filter(|i| i.state == State::Skip).count();

    Report {
        egress: ctx.egress.describe(),
        proxy: ctx.proxy.as_deref().map(crate::workshop::mask_proxy),
        // 解析链路：Steam 浏览加速优先（运行中），不可用时回退全局代理 / 直连
        accel: settings.steam_accel && crate::accel::is_running(),
        items,
        passed,
        failed,
        skipped,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item_of(state: State) -> &'static str {
        match state {
            State::Ok | State::Slow | State::Warn => "pass",
            State::Fail => "fail",
            State::Skip => "skip",
        }
    }

    #[test]
    fn failure_classification_names_the_layer() {
        // 解析失败 / 超时 / 重置 三种最典型的失败要给出不同结论，
        // 否则这一页和一句「连接失败」没区别
        let host = classify(&ureq::Error::HostNotFound);
        let timeout = classify(&ureq::Error::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timed out",
        )));
        let reset = classify(&ureq::Error::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "reset",
        )));
        assert!(host.0.contains("解析"), "{}", host.0);
        assert!(timeout.0.contains("超时"), "{}", timeout.0);
        assert!(reset.0.contains("重置"), "{}", reset.0);
        assert!(host.1.is_some() && timeout.1.is_some() && reset.1.is_some());
    }

    #[test]
    fn tls_errors_split_certificate_from_handshake() {
        let cert = classify(&ureq::Error::Tls("invalid peer certificate: bad signature"));
        let hs = classify(&ureq::Error::Tls("peer closed connection during handshake"));
        assert!(cert.0.contains("证书"), "{}", cert.0);
        assert!(hs.0.contains("握手"), "{}", hs.0);
        assert_ne!(cert.1, hs.1);
    }

    #[test]
    fn five_hundred_is_link_up() {
        // 5xx 不该判成「不通」：能收到 5xx 就说明 TCP + TLS + HTTP 全通了
        let item = finish(
            "x",
            "x",
            "https://example.invalid/".into(),
            Instant::now(),
            Ok(503),
            String::new(),
        );
        assert_eq!(item.state, State::Warn);
        assert_eq!(item_of(item.state), "pass");
    }

    #[test]
    fn four_hundred_is_ok() {
        let item = finish(
            "x",
            "x",
            "https://example.invalid/".into(),
            Instant::now(),
            Ok(403),
            String::new(),
        );
        assert_eq!(item.state, State::Ok);
        assert_eq!(item_of(item.state), "pass");
    }

    #[test]
    fn doh_skips_when_cdn_optimize_is_off() {
        let settings = Settings::default();
        assert!(!settings.download_cdn_optimize, "默认不该开优选");
        let ctx = Ctx::new(&settings);
        let item = check_doh(&ctx);
        assert_eq!(item.state, State::Skip);
        assert!(item.detail.contains("系统 DNS"), "{}", item.detail);
    }
}

