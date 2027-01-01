//! 设置页（对应原版 `src/views/SettingsView.vue`）：左侧 18 个分区目录，右侧一列设置卡片。
//! 改动会同步回 `settings.json`（与主线一致）。

use std::time::{Duration, Instant};

use rune::{Color, Drag, El, Icon, Phase, ScrollSpec, TextStyle, TextEdit, Tx, col, el, hex, icon, row, text};
use rune_kit::{Kit, TextArea, TextInput};

use crate::data::{format_date, format_relative};
use crate::icons::{
    BUG, CHECK, CHEVRON_DOWN, COPY, CROSSHAIR, DOWNLOAD, EYE, EYE_OFF, FILE, FILTER, FOLDER, GALLERY, GAMEPAD,
    GRID, IMPORT, INFO, LAYERS, LINK, LIST, MOON, PACKAGE, PALETTE, PENCIL, PLAY, PLUS, PROXY, REFRESH,
    SERVERS, SHIELD, STEAMID, SUN, TAG, TRASH, UPDATE, VERIFY, WRENCH, X,
};
use crate::icons::SEARCH;
use crate::theme::{BtnKind, button, neutral_chip};
use super::library::toggle_switch;
use crate::App;

const SECTIONS: [(&str, &str); 18] = [
    ("模式", "访问模式（匿名 / API）"),
    ("外观", "外观与字号"),
    ("显示", "显示与筛选"),
    ("MOD 库", "MOD 库"),
    ("校验", "MOD 校验"),
    ("网络", "网络设置（全局代理 / Steam 浏览加速）"),
    ("优选", "IP 优选（CDN 节点测速与手动指定）"),
    ("连通", "网络测试（连通性）"),
    ("服务器", "服务器搜索"),
    ("更新", "在线更新"),
    ("调试", "调试模式"),
    ("工坊下载", "工坊下载"),
    ("流量", "网络与流量"),
    ("扩展", "浏览器扩展联动"),
    ("目录", "游戏目录"),
    ("参数", "游戏启动参数"),
    ("文件", "文件与数据"),
    ("关于", "关于"),
];

const START_VIEWS: [(&str, &str); 13] = [
    ("home", "首页"),
    ("library", "MOD 库"),
    ("workshop", "工坊"),
    ("downloads", "下载"),
    ("toolbox:spray", "工具箱 · 喷漆制作"),
    ("toolbox:vpk", "工具箱 · VPK 工具"),
    ("toolbox:vtf", "工具箱 · VTF 解析"),
    ("toolbox:crosshair", "工具箱 · 自定义准星"),
    ("toolbox:steamid", "工具箱 · SteamID 转换"),
    ("toolbox:servers", "工具箱 · 服务器"),
    ("toolbox:vanilla", "工具箱 · 游戏路径"),
    ("toolbox:characters", "工具箱 · 人物资源"),
    ("toolbox:soundcache", "工具箱 · 音效缓存"),
];

const SERVER_REGIONS: [(&str, &str); 9] = [
    ("asia", "亚洲"),
    ("eu", "欧洲"),
    ("us-east", "美东"),
    ("us-west", "美西"),
    ("sa", "南美"),
    ("au", "澳洲"),
    ("me", "中东"),
    ("af", "非洲"),
    ("all", "全部"),
];

const VERIFY_STEPS: [(&str, &str); 5] = [
    (
        "查工坊数据",
        "接口取版本、订阅/收藏数、标签、直链，同时抓网页里的中文标题与简介；拿到后重写进 meta.json。",
    ),
    (
        "比对版本",
        "本地记的「这份对应工坊哪一版」和工坊现值比大小；有新版就加入下载队列，旧文件留成 _v1.vpk 备查。",
    ),
    (
        "同步封面",
        "只有预览图地址变过才真去比字节；本地缺图、工坊换了图时按 <MOD id>.jpg 补一张。",
    ),
    (
        "解析 vpk、记录包内路径并质检",
        "直接读文件、不走扫描缓存，只解目录树不解压；顺手算内容标签，并按同一棵树判质检（装进去会不会生效）。包坏了或被手动换过会当场报错，同时记成「装了不生效」。",
    ),
    (
        "重算 sha1",
        "整份 vpk 读一遍，和上次记的比；不一致说明文件被覆盖过，会一并清掉上一版的拆包分析缓存。",
    ),
];

/// 常用启动参数（对应主线 `src/launch-options.ts` 的 `LAUNCH_ARGS`）
#[derive(Clone, Copy)]
struct LaunchArg {
    insert: &'static str,
    name: &'static str,
    desc: &'static str,
    group: &'static str,
    caution: bool,
}

const LAUNCH_ARGS: [LaunchArg; 17] = [
    LaunchArg { insert: "-novid", name: "跳过片头", desc: "直接进主菜单，省掉每次启动那几秒 Valve 片头。", group: "boot", caution: false },
    LaunchArg { insert: "-console", name: "开控制台", desc: "启动即打开控制台，进游戏不用再按 ~；配合 -condebug 才会把输出写进文件。", group: "boot", caution: false },
    LaunchArg { insert: "-condebug", name: "控制台写日志", desc: "输出落到 left4dead2/console.log。崩溃、掉线、MOD 报错时翻它比看屏幕强。", group: "boot", caution: false },
    LaunchArg { insert: "-dev", name: "开发者模式", desc: "控制台多出诊断信息，部分调试命令需要它才可用；正常游玩不必开。", group: "boot", caution: false },
    LaunchArg { insert: "-windowed -noborder", name: "无边框窗口", desc: "窗口化但去掉标题栏，看起来像全屏、切出去又快。-noborder 必须和 -windowed 一起才有效。", group: "video", caution: false },
    LaunchArg { insert: "-w 1920 -h 1080", name: "分辨率", desc: "窗口模式下指定渲染分辨率，数字直接改（2K 就写 -w 2560 -h 1440）。全屏时游戏按显示器来，不用写。", group: "video", caution: false },
    LaunchArg { insert: "-fullscreen", name: "强制全屏", desc: "游戏里改成窗口模式后想强制回全屏时用；和 -windowed 同时写会互相打架。", group: "video", caution: false },
    LaunchArg { insert: "-novsync", name: "关垂直同步", desc: "降低输入延迟，代价是可能出现画面撕裂；开了显卡的 G-Sync/FreeSync 就别关。", group: "video", caution: false },
    LaunchArg { insert: "+fps_max 0", name: "解除帧率上限", desc: "默认最高 300。写 0 表示不限制（部分版本仍按 300 算）；想省电防过热就改成 120。", group: "video", caution: false },
    LaunchArg { insert: "+mat_queue_mode 2", name: "多核渲染", desc: "双核以上建议开，帧数更稳；个别老机器上会贴图闪烁，遇到就删掉这条。", group: "perf", caution: false },
    LaunchArg { insert: "-high", name: "高优先级", desc: "让游戏进程优先拿 CPU。后台还开着录屏、浏览器时能少卡几下，但会拖慢别的程序。", group: "perf", caution: false },
    LaunchArg { insert: "-tickrate 100", name: "本地服 100tick", desc: "自己开本地服务器时的 tickrate；进别人的服务器不起作用。", group: "net", caution: false },
    LaunchArg { insert: "+rate 100000", name: "放宽速率上限", desc: "高延迟、丢包时把客户端带宽上限调高；服务器本身限速的话改了也没用。", group: "net", caution: false },
    LaunchArg { insert: "-language schinese", name: "简体中文", desc: "强制界面语言，和 Steam 客户端语言不一致时用；可换成 english / tchinese。", group: "misc", caution: false },
    LaunchArg { insert: "+exec autoexec.cfg", name: "执行配置文件", desc: "一次套用一堆设置。把 autoexec.cfg 放到 left4dead2/cfg/ 下，参数里用引号包住带空格的文件名。", group: "misc", caution: false },
    LaunchArg { insert: "-insecure", name: "关闭 VAC", desc: "只用于连未开 VAC 的服务器；日常联机会被 VAC 服直接踢出，也不要在装了 MOD 的公开服里开。", group: "misc", caution: true },
    LaunchArg { insert: "-nosound", name: "静音启动", desc: "挂机、多开时用；开了之后游戏内的音量设置基本不起作用。", group: "misc", caution: true },
];

const LAUNCH_GROUPS: [(&str, &str); 5] = [
    ("boot", "启动"),
    ("video", "画面"),
    ("perf", "性能"),
    ("net", "联机"),
    ("misc", "进阶"),
];

fn quote_token(token: &str) -> String {
    if token.chars().any(|c| c.is_whitespace()) {
        format!("\"{token}\"")
    } else {
        token.to_owned()
    }
}

/// 把参数串切成一个个参数（与主线 `splitArgs` / 后端 `split_launch_args` 同规则）
pub fn split_args(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn join_args(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|t| quote_token(t))
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_flag(token: &str) -> bool {
    (token.starts_with('-') || token.starts_with('+')) && token.chars().count() > 1
}

fn tokens_of(entry: &LaunchArg) -> Vec<String> {
    split_args(entry.insert)
}

fn has_arg(tokens: &[String], entry: &LaunchArg) -> bool {
    let own = tokens_of(entry);
    tokens_of(entry).iter().all(|t| tokens.iter().any(|x| x == t)) && !own.is_empty()
}

fn toggle_arg(raw: &str, entry: &LaunchArg) -> String {
    let want = tokens_of(entry);
    let mut tokens = split_args(raw);
    if want.iter().all(|w| tokens.iter().any(|t| t == w)) {
        for w in &want {
            if let Some(at) = tokens.iter().position(|t| t == w) {
                tokens.remove(at);
            }
        }
        return join_args(&tokens);
    }
    for w in want {
        if !tokens.iter().any(|t| t == &w) {
            tokens.push(w);
        }
    }
    join_args(&tokens)
}

struct ArgRow {
    flag: String,
    values: Vec<String>,
    name: Option<&'static str>,
    desc: String,
    known: bool,
    secondary: bool,
}

fn resolve_row(flag: &str, values: &[String]) -> ArgRow {
    let base = ArgRow {
        flag: flag.to_owned(),
        values: values.to_vec(),
        name: None,
        desc: String::new(),
        known: false,
        secondary: false,
    };
    if flag.is_empty() {
        return ArgRow {
            desc: "单独的值，前面没有对应的参数：多半是漏写了一个 - 或 +。".to_owned(),
            ..base
        };
    }
    let wanted: Vec<String> = std::iter::once(flag.to_owned())
        .chain(values.iter().cloned())
        .map(|s| s.to_lowercase())
        .collect();
    let mut lead: Option<&LaunchArg> = None;
    for arg in LAUNCH_ARGS.iter() {
        let tokens: Vec<String> = tokens_of(arg).into_iter().map(|s| s.to_lowercase()).collect();
        if tokens.first().map(String::as_str) != wanted.first().map(String::as_str) {
            continue;
        }
        if lead.is_none() {
            lead = Some(arg);
        }
        if tokens.len() == wanted.len() && tokens.iter().zip(&wanted).all(|(a, b)| a == b) {
            return ArgRow {
                name: Some(arg.name),
                desc: arg.desc.to_owned(),
                known: true,
                ..base
            };
        }
    }
    if let Some(arg) = lead {
        return ArgRow {
            name: Some(arg.name),
            desc: arg.desc.to_owned(),
            known: true,
            ..base
        };
    }
    let head = wanted.first().cloned().unwrap_or_default();
    if let Some(partner) = LAUNCH_ARGS.iter().find(|arg| {
        tokens_of(arg)
            .iter()
            .any(|t| t.to_lowercase() == head)
    }) {
        return ArgRow {
            name: Some(partner.name),
            desc: format!("和 {} 一起用：{}", tokens_of(partner).first().cloned().unwrap_or_default(), partner.desc),
            known: true,
            secondary: true,
            ..base
        };
    }
    ArgRow {
        desc: "未收录的参数：会原样传给游戏，拼错时不会有任何提示。".to_owned(),
        ..base
    }
}

fn preview_args(tokens: &[String]) -> Vec<ArgRow> {
    let mut rows: Vec<ArgRow> = Vec::new();
    for token in tokens {
        if is_flag(token) {
            rows.push(resolve_row(token, &[]));
            continue;
        }
        if let Some(last) = rows.last() {
            if !last.flag.is_empty() {
                let mut vals = last.values.clone();
                vals.push(token.clone());
                let flag = last.flag.clone();
                let n = rows.len();
                rows[n - 1] = resolve_row(&flag, &vals);
                continue;
            }
        }
        rows.push(resolve_row("", std::slice::from_ref(token)));
    }
    rows
}

// ---------------------------------------------------------------------------
// 颜色与取值小工具
// ---------------------------------------------------------------------------

fn accent() -> Color {
    crate::theme::tok::accent()
}
fn accent_text() -> Color {
    crate::theme::tok::accent_text()
}
fn accent_soft() -> Color {
    crate::theme::tok::accent().alpha(0.08)
}
fn accent_line() -> Color {
    crate::theme::tok::accent().alpha(0.3)
}
fn ok_text() -> Color {
    crate::theme::tok::ok_text()
}
fn ok_soft() -> Color {
    crate::theme::tok::ok().alpha(0.10)
}
fn ok_line() -> Color {
    crate::theme::tok::ok().alpha(0.30)
}
fn danger_text() -> Color {
    // 主线的 --danger-text（雾璃是玫红 #b32744），不是主色文字：错误提示、
    // 「未定位」红标和初始化按钮都得是危险色，之前误用了 accent_text 变紫。
    crate::theme::tok::danger_text()
}
fn danger_soft() -> Color {
    crate::theme::tok::danger().alpha(0.09)
}
fn danger_line() -> Color {
    crate::theme::tok::danger().alpha(0.28)
}
fn warn_text() -> Color {
    crate::theme::tok::warn_text()
}

/// 盘符大写（对齐主线 `upperDrive`）：`d:\Steam...` → `D:\Steam...`
/// Steam 浏览加速接管的 24 个域名（对应主线 `src-tauri/src/accel/rules.rs::DOMAINS`）。
const ACCEL_DOMAINS: [&str; 23] = [
    "steamcommunity.com",
    "www.steamcommunity.com",
    "store.steampowered.com",
    "api.steampowered.com",
    "login.steampowered.com",
    "help.steampowered.com",
    "checkout.steampowered.com",
    "partner.steampowered.com",
    "media.steampowered.com",
    "community.akamai.steamstatic.com",
    "community.cloudflare.steamstatic.com",
    "store.akamai.steamstatic.com",
    "store.cloudflare.steamstatic.com",
    "cdn.cloudflare.steamstatic.com",
    "clan.cloudflare.steamstatic.com",
    "shared.cloudflare.steamstatic.com",
    "avatars.akamai.steamstatic.com",
    "avatars.steamstatic.com",
    "steamcommunity-a.akamaihd.net",
    "steamcdn-a.akamaihd.net",
    "steamuserimages-a.akamaihd.net",
    "images.steamusercontent.com",
    "cdn.steamusercontent.com",
];

const VERIFY_ALWAYS: &str =
    "全部走完才写 `meta.json`；中途哪一步出错，磁盘上还是上一份记录，不会留半份。";

fn upper_drive(path: &str) -> String {
    let mut ch = path.chars();
    match (ch.next(), ch.next()) {
        (Some(d), Some(':')) if d.is_ascii_lowercase() => {
            format!("{}:{}", d.to_ascii_uppercase(), ch.as_str())
        }
        _ => path.to_owned(),
    }
}

/// 上线检查时间：今天只显示时分，更早的带月日（对齐主线 `formatCheckedAt`）。
fn format_checked_at(ms: u64) -> String {
    let full = format_date(ms);
    let today = format_date(crate::data::now_millis());
    if full.len() >= 16 && today.len() >= 10 {
        let date = &full[..10];
        let hm = &full[11..16];
        if date == &today[..10] {
            return format!("今天 {hm}");
        }
        let month = full[5..7].trim_start_matches('0');
        let day = full[8..10].trim_start_matches('0');
        return format!("{month}/{day} {hm}");
    }
    full
}

/// 展开/折叠的提示按钮图标禁用态（主线部分按钮走 `:disabled` + opacity）
fn dim_if(mut e: El, dim: bool) -> El {
    if dim {
        e = e.opacity(0.45).disabled(true);
    }
    e
}

fn s_str(v: &Option<String>, d: &str) -> String {
    v.clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| d.to_owned())
}

fn s_bool(v: Option<bool>, d: bool) -> bool {
    v.unwrap_or(d)
}

fn s_u32(v: Option<u32>, d: u32) -> u32 {
    v.unwrap_or(d)
}

fn flip(v: &mut Option<bool>, d: bool) {
    *v = Some(!v.unwrap_or(d));
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Neutral,
    Ok,
    Bad,
}

// ---------------------------------------------------------------------------
// 通用小部件
// ---------------------------------------------------------------------------

fn pill(label: &str, tone: Tone, k: &Kit) -> El {
    let c = &k.c;
    let (fg, bg, bd) = match tone {
        Tone::Neutral => (c.text_muted, Color::TRANSPARENT, Color::TRANSPARENT),
        Tone::Ok => (ok_text(), ok_soft(), ok_line()),
        Tone::Bad => (danger_text(), danger_soft(), danger_line()),
    };
    row()
        .px(8.0)
        .py(2.0)
        .radius(999.0)
        .fill(bg)
        .border(1.0, bd)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(fg),
        )
}

/// 主线 `.chip.on`：主色浅底 + 主色描边 + 主色文字。
fn chip_accent(label: &str, _k: &Kit) -> El {
    row()
        .h(22.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(999.0)
        .fill(accent_soft())
        .border(1.0, accent_line())
        .border_layout()
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 400.0).tracking(0.2))
                .color(accent_text())
                .truncate(),
        )
}

fn card(k: &Kit, idx: usize, ic: &'static Icon, title: &str, badge: Option<El>) -> El {
    let c = &k.c;
    let mut head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .pb(12.0)
        .mb(14.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            row()
                .center_y()
                .gap(9.0)
                .child(icon(ic, 16.0).color(c.text_muted))
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_base),
                ),
        );
    if let Some(b) = badge {
        head = head.child(b);
    }
    let idx = idx;
    col()
        .key(format!("set-sec-{idx}"))
        .w_full()
        .px(18.0)
        .pt(16.0)
        // 尾部分隔项自带 pb14，这里只补 4，合计 18（与主线 .panel 的 18px 底部内边距一致）
        .pb(4.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .on_layout_tx(move |s: &mut App, r: [f32; 4], _tx: &mut Tx| {
            // r[1] 是窗口坐标，滚动时每帧都在变、且视口外卡片可能不重排：直接存窗口 y，
            // scrollspy 拿到的是过期值，跳转后会错亮两三项。换算成滚动内容里的绝对 y：
            // 卡片窗口 y - 滚动视口窗口 y + 当前滚动偏移。
            // 视口窗口 y 固定是标题栏高度，不依赖 set_sec_stack_y 的就绪顺序
            let content_y = r[1] + s.set_scroll_off - crate::TITLEBAR_H;
            if (s.set_sec_ys[idx] - content_y).abs() > 0.5 || (s.set_sec_hs[idx] - r[3]).abs() > 0.5 {
                s.set_sec_ys[idx] = content_y;
                s.set_sec_hs[idx] = r[3];
            }
        })
        .child(head)
}

/// 设置项：主线 `.field` 上下 14px + 顶部发丝线；首项无内边距和分隔线。
fn field(k: &Kit, label: &str, first: bool, body: Vec<El>) -> El {
    let c = &k.c;
    let mut f = col().w_full().pb(14.0).gap(0.0);
    if first {
        f = f.pt(0.0);
    } else {
        f = f.pt(14.0).border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::border_strong());
    }
    if !label.is_empty() {
        f = f.child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                .color(c.text_faint)
                .mb(6.0),
        );
    }
    f.children(body)
}

/// 解析说明文字里的 `**粗体**` 与 `` `代码` `` 标记（对应主线 `.note` 里的 `<strong>` / `code.mono`）。
fn rich_line(k: &Kit, raw: &str, size: f32, lh: f32, weight: f32, bold_weight: f32, color: Color) -> El {
    let t = crate::theme::cur();
    let _ = k;
    let mut out = String::new();
    let mut marks: Vec<(usize, usize, bool, bool)> = Vec::new();
    let mut bold = false;
    let mut mono = false;
    let mut seg_start = 0usize;
    let mut i = 0usize;
    let bytes = raw;
    while i < bytes.len() {
        let rest = &bytes[i..];
        if rest.starts_with("**") {
            let end = out.len();
            if end > seg_start {
                marks.push((seg_start, end, bold, mono));
            }
            bold = !bold;
            i += 2;
            seg_start = out.len();
        } else if rest.starts_with('`') {
            let end = out.len();
            if end > seg_start {
                marks.push((seg_start, end, bold, mono));
            }
            mono = !mono;
            i += 1;
            seg_start = out.len();
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    if out.len() > seg_start {
        marks.push((seg_start, out.len(), bold, mono));
    }
    let mut spans = Vec::new();
    for (a, b, bd, mn) in marks {
        let mut sp = rune::Span::new(a, b);
        if bd {
            sp = sp.weight(bold_weight);
        }
        if mn {
            sp = sp.mono().size(11.0).bg(t.fill, 2.0);
        }
        spans.push(sp);
    }
    let el = if spans.is_empty() {
        text(out)
    } else {
        rune::rich(out, spans)
    };
    el.font(TextStyle::new(size, weight).lh(lh))
        .color(color)
        .wrap()
}

fn rich_note(k: &Kit, raw: &str, color: Color, mt: f32) -> El {
    let mut el = rich_line(k, raw, 11.5, 18.4, 400.0, 700.0, color);
    if mt > 0.0 {
        el = el.mt(mt);
    }
    el
}

fn note(k: &Kit, s: &str) -> El {
    rich_note(k, s, k.c.text_faint, 7.0)
}

fn note_colored(k: &Kit, s: &str, color: Color) -> El {
    rich_note(k, s, color, 7.0)
}

fn note_warn(k: &Kit, s: &str) -> El {
    note_colored(k, s, warn_text())
}

fn link(_k: &Kit, label: &str, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    row()
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 500.0))
                .color(accent_text()),
        )
}

fn thread_btn(
    k: &Kit,
    label: &str,
    active: bool,
    enabled: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    let mut b = row()
        .h(30.0)
        .px(12.0)
        .center_y()
        .radius(8.0)
        .border(1.0, if active { accent_line() } else { c.border_base })
        .fill(if active {
            accent_soft()
        } else {
            crate::theme::tok::panel2()
        })
        .label(label.to_owned())
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, if active { 600.0 } else { 400.0 }))
                .color(if active { accent_text() } else { c.text_muted }),
        );
    if enabled {
        b = b
            .hover_border(c.border_strong)
            .cursor(rune::Cursor::Pointer)
            .on_press(press);
    } else {
        b = b.opacity(0.45);
    }
    b
}

fn thread_group(k: &Kit, opts: &[(&str, bool)], enabled: bool, pick: fn(&mut App, usize)) -> El {
    let mut r = row().w_full().flex_wrap().gap(6.0);
    for (i, (label, active)) in opts.iter().enumerate() {
        r = r.child(thread_btn(k, label, *active, enabled, move |s, _tx| {
            pick(s, i)
        }));
    }
    r
}

fn strategy_group(k: &Kit, opts: &[(&str, &str, bool)], pick: fn(&mut App, usize)) -> El {
    let c = &k.c;
    let mut r = row().w_full().flex_wrap().gap(8.0);
    for (i, (name, hint, active)) in opts.iter().enumerate() {
        r = r.child(
            col()
                .gap(2.0)
                .px(14.0)
                .py(8.0)
                .radius(9.0)
                .border(1.0, if *active { accent_line() } else { c.border_base })
                .fill(if *active {
                    accent_soft()
                } else {
                    crate::theme::tok::panel2()
                })
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label(format!("{name} · {hint}"))
                .on_press(move |s: &mut App, _tx: &mut Tx| pick(s, i))
                .child(
                    text((*name).to_owned())
                        .font(TextStyle::new(12.5, 600.0))
                        .color(if *active { accent_text() } else { c.text_muted }),
                )
                .child(
                    text((*hint).to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(if *active {
                            accent_text().alpha(0.75)
                        } else {
                            c.text_faint
                        }),
                ),
        );
    }
    r
}

fn mode_group(
    k: &Kit,
    opts: &[(&str, &'static Icon, &str, bool)],
    pick: fn(&mut App, usize),
) -> El {
    let c = &k.c;
    let mut r = row().w_full().flex_wrap().gap(6.0);
    for (i, (label, ic, hint, active)) in opts.iter().enumerate() {
        let mut b = row()
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .center_y()
            .gap(9.0)
            .px(11.0)
            .py(9.0)
            .radius(9.0)
            .border(1.0, if *active { accent_line() } else { c.border_base })
            .fill(if *active {
                accent_soft()
            } else {
                crate::theme::tok::panel2()
            })
            .hover_border(c.border_strong)
            .cursor(rune::Cursor::Pointer)
            .label(format!("{label} · {hint}"))
            .on_press(move |s: &mut App, _tx: &mut Tx| pick(s, i))
            .child(icon(ic, 15.0).color(if *active {
                c.text_base
            } else {
                c.text_muted
            }))
            .child(
                text((*label).to_owned())
                    .font(TextStyle::new(12.5, 600.0))
                    .color(if *active { c.text_base } else { c.text_muted }),
            )
            .child(
                row()
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        text((*hint).to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint)
                            .truncate(),
                    ),
            );
        if *active {
            b = b.child(icon(&CHECK, 13.0).color(accent_text()));
        }
        r = r.child(b);
    }
    r
}

fn switch_line(k: &Kit, title: &str, desc: &[&str], on: bool, toggle: fn(&mut App)) -> El {
    let c = &k.c;
    let mut left = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(0.0)
        .child(
            text(title.to_owned())
                .font(TextStyle::new(13.0, 600.0))
                .color(c.text_base),
        );
    for d in desc {
        left = left.child(
            text((*d).to_owned())
                .font(TextStyle::new(11.5, 400.0).lh(18.4))
                .color(c.text_faint)
                .wrap()
                .mt(6.0),
        );
    }
    row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .child(left)
        .child(toggle_switch(on, move |s: &mut App, _tx: &mut Tx| toggle(s)))
}

fn info_row(k: &Kit, label: &str, value: &str, action: Option<El>, last: bool) -> El {
    info_row_c(k, label, value, k.c.text_muted, false, action, last)
}

/// 主线路径行写的是 `<span class="mono ellipsis">`，等宽字体、12px。
fn info_row_mono(k: &Kit, label: &str, value: &str, action: Option<El>, last: bool) -> El {
    info_row_c(k, label, value, k.c.text_muted, true, action, last)
}

fn info_row_c(
    k: &Kit,
    label: &str,
    value: &str,
    value_color: Color,
    mono: bool,
    action: Option<El>,
    last: bool,
) -> El {
    let c = &k.c;
    let mut r = row()
        .w_full()
        .min_h(34.0)
        .py(5.0)
        .gap(14.0)
        .center_y()
        .border_sides(
            [0.0, 0.0, if last { 0.0 } else { 1.0 }, 0.0],
            crate::theme::tok::line_soft(),
        )
        .border_dash(3.0, 3.0)
        .child(
            row().w(92.0).child(
                text(label.to_owned())
                    .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                    .color(c.text_faint),
            ),
        )
        .child(
            row()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .center_y()
                .gap(8.0)
                .child(
                    text(value.to_owned())
                        .font(if mono {
                            TextStyle::new(12.0, 400.0).mono()
                        } else {
                            TextStyle::new(12.0, 400.0)
                        })
                        .color(value_color)
                        .truncate(),
                ),
        );
    if let Some(a) = action {
        r = r.child(a);
    }
    r
}

fn skin_preview(dark: bool, wuli: bool) -> El {
    // 与主线预览一致：明暗两张卡固定用浅色 / 深色底（不跟随当前皮肤），
    // 皮肤两张卡固定用留白 / 雾璃本身的样子（不跟随当前明暗）；强调色也不跟当前配色走。
    let (bg, side, bar, dot, title_c, card_bg, card_bd, card_r) = if wuli {
        (
            hex("#f6f4fb").unwrap(),
            hex("#ffffff").unwrap().alpha(0.70),
            hex("#7c3aed").unwrap().alpha(0.16),
            hex("#7c3aed").unwrap(),
            hex("#7c3aed").unwrap().alpha(0.22),
            hex("#ffffff").unwrap().alpha(0.82),
            hex("#ffffff").unwrap(),
            6.0,
        )
    } else if dark {
        (
            hex("#0b0d11").unwrap(),
            hex("#12151a").unwrap(),
            hex("#2a313b").unwrap(),
            hex("#e2574a").unwrap(),
            hex("#262d37").unwrap(),
            hex("#171b22").unwrap(),
            hex("#262d36").unwrap(),
            4.0,
        )
    } else {
        (
            hex("#eef1f5").unwrap(),
            hex("#ffffff").unwrap(),
            hex("#dfe3ea").unwrap(),
            hex("#c62f24").unwrap(),
            hex("#c8ced8").unwrap(),
            hex("#ffffff").unwrap(),
            hex("#e5e8ee").unwrap(),
            4.0,
        )
    };
    let mini = |n: usize| -> Vec<El> {
        (0..n)
            .map(|_| {
                el().grow(1.0)
                    .h(34.0)
                    .radius(card_r)
                    .fill(card_bg)
                    .border(1.0, card_bd)
            })
            .collect()
    };
    row()
        .w_full()
        .h(82.0)
        .radius(7.0)
        .clip_rounded(7.0)
        .fill(bg)
        .border(1.0, crate::theme::tok::shadow().alpha(0.12))
        .child(
            col()
                .w(36.0)
                .h_full()
                .px(6.0)
                .py(9.0)
                .gap(5.0)
                .fill(side)
                .child(el().h(4.0).w_full().radius(2.0).fill(bar))
                .child(el().h(4.0).w(18.0).radius(2.0).fill(dot))
                .child(el().h(4.0).w_full().radius(2.0).fill(bar))
                .child(el().h(4.0).w_full().radius(2.0).fill(bar)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .px(9.0)
                .pt(9.0)
                .gap(7.0)
                .child(el().h(6.0).w(56.0).radius(3.0).fill(title_c))
                .child(row().w_full().gap(5.0).children(mini(3))),
        )
}

fn skin_card(
    k: &Kit,
    ic: &'static Icon,
    name: &str,
    hint: &str,
    active: bool,
    preview: El,
    pick: fn(&mut App),
) -> El {
    let c = &k.c;
    let mut meta = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .px(4.0)
        .pt(8.0)
        .child(icon(ic, 14.0).color(c.text_muted))
        .child(
            text(name.to_owned())
                .font(TextStyle::new(12.0, 600.0))
                .color(c.text_base),
        )
        .child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                text(hint.to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint)
                    .truncate(),
            ),
        );
    if active {
        meta = meta.child(icon(&CHECK, 13.0).color(accent_text()));
    }
    col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .px(7.0)
        .pt(7.0)
        .pb(9.0)
        .radius(10.0)
        .fill(crate::theme::tok::panel2())
        .border(
            1.0,
            if active { accent_line() } else { c.border_base },
        )
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: if active { 2.0 } else { 0.0 },
            color: if active {
                crate::theme::tok::accent().alpha(0.18)
            } else {
                Color::TRANSPARENT
            },
            inset: false,
        })
        .hover_border(c.border_strong)
        .cursor(rune::Cursor::Pointer)
        .label(name.to_owned())
        .on_press(move |s: &mut App, _tx: &mut Tx| pick(s))
        .child(preview)
        .child(meta)
}

// ---------------------------------------------------------------------------
// 各分区卡片
// ---------------------------------------------------------------------------
fn api_save_key(s: &mut App, target: &str) {
    let api = s_str(&s.settings.request_mode, "anonymous") == "own_key";
    if !api && !s.set_mode_unlock {
        return;
    }
    let t = target.trim().to_owned();
    let bad_format = || "Steam Web API Key 应该是 32 位十六进制字符串（可在 steamcommunity.com/dev/apikey 申请）";
    s.key_result = None;
    if !api {
        // 匿名模式解锁后填的 Key：保存即生效，顺手把模式切过去
        if let Some(key) = crate::diag::check_key_format(&t) {
            s.settings.steam_api_key = Some(key.clone());
            s.settings.request_mode = Some("own_key".to_owned());
            s.set_mode_unlock = false;
            s.set_key_input = TextEdit::new(&key);
            s.set_show_key = false;
        } else if !t.is_empty() {
            s.toast_err(bad_format());
        }
        return;
    }
    if t.is_empty() {
        // 清除 Key：回到匿名模式
        s.settings.steam_api_key = None;
        s.settings.request_mode = Some("anonymous".to_owned());
        s.set_mode_unlock = false;
        s.set_key_input = TextEdit::new("");
        s.set_show_key = false;
        return;
    }
    if let Some(key) = crate::diag::check_key_format(&t) {
        s.settings.steam_api_key = Some(key.clone());
        s.settings.request_mode = Some("own_key".to_owned());
        s.set_mode_unlock = false;
        s.set_key_input = TextEdit::new(&key);
        s.set_show_key = false;
    } else {
        s.toast_err(bad_format());
    }
}

fn sec_api(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let api = s_str(&s.settings.request_mode, "anonymous") == "own_key";
    let unlocked = s.set_mode_unlock && !api;
    let key_editable = api || unlocked;
    let badge = pill(if api { "API" } else { "匿名" }, if api { Tone::Ok } else { Tone::Neutral }, k);

    // 切换访问模式：匿名模式不用 Key；点「API 模式」时若还没有 Key，先解锁输入框等用户填
    let mut mode_row = row().w_full().flex_wrap().gap(6.0);
    mode_row = mode_row.child(thread_btn(k, "匿名模式", !api, true, |s, _tx| {
        if s_str(&s.settings.request_mode, "anonymous") == "anonymous" {
            if s.set_mode_unlock {
                s.set_mode_unlock = false;
                s.set_show_key = false;
                s.set_key_input = TextEdit::new("");
                s.key_result = None;
            }
            return;
        }
        s.settings.request_mode = Some("anonymous".to_owned());
        s.settings.steam_api_key = None;
        s.set_mode_unlock = false;
        s.set_show_key = false;
        s.set_key_input = TextEdit::new("");
        s.key_result = None;
    }));
    let mut api_btn = thread_btn(k, "API 模式", api, true, |s, _tx| {
        if s_str(&s.settings.request_mode, "anonymous") == "own_key" {
            return;
        }
        let draft = s.set_key_input.text.trim().to_owned();
        let saved = s
            .settings
            .steam_api_key
            .clone()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty());
        if draft.is_empty() && saved.is_none() {
            // 还没有 Key：只是解锁输入框，保存成功才真的切模式
            s.set_mode_unlock = true;
            return;
        }
        let target = if draft.is_empty() {
            saved.unwrap_or_default()
        } else {
            draft
        };
        if let Some(key) = crate::diag::check_key_format(&target) {
            s.settings.steam_api_key = Some(key.clone());
            s.settings.request_mode = Some("own_key".to_owned());
            s.set_mode_unlock = false;
            s.set_key_input = TextEdit::new(&key);
        } else {
            s.toast_err(
                "Steam Web API Key 应该是 32 位十六进制字符串（可在 steamcommunity.com/dev/apikey 申请）",
            );
        }
    });
    if unlocked {
        // 等填 Key：虚线描边表示「模式还没切过去」
        api_btn = api_btn
            .border_dash(4.0, 3.0)
            .border(1.0, accent_line());
    }
    mode_row = mode_row.child(api_btn);

    let mode_body = vec![
        mode_row,
        note(
            k,
            "**匿名模式**不用申请 Key：工坊与服务器列表走内置中转，工坊详情走匿名接口，装上就能用。",
        ),
        note_warn(
            k,
            "**API 模式**下工坊浏览、详情和服务器列表都会带上你自己的 Key。Key 失效或限流会**直接报错，不会自动退回匿名**；这个模式需要本机能够直连 Steam 接口，连不上时请到下面的「网络设置」配置代理或开启 Steam 浏览加速。",
        ),
    ];

    let t = crate::theme::cur();
    let key_empty = s.set_key_input.text.trim().is_empty();
    // 密钥输入框：整行（主线 .key-row .pass-wrap 独占一行，眼睛按钮叠在框内右侧）
    let mut input_line = row()
        .w_full()
        .h(34.0)
        .pl(12.0)
        .pr(6.0)
        .gap(4.0)
        .center_y()
        .radius(8.0)
        .fill(t.input_bg)
        .border(1.0, c.border_base)
        .border_layout();
    if key_editable {
        // 按显示开关同步底层 TextEdit 的 secure 状态：只切 TextInput.secure()
        // 不会解除已掩码的输入模型，点击眼睛后仍是一串圆点。
        let mut key_edit = s.set_key_input.clone();
        key_edit.set_secure(!s.set_show_key);
        let mut ti = TextInput::new(&key_edit)
            .placeholder("32 位十六进制 Key")
            .plain()
            .width(None)
            .height(34.0)
            .text_style(TextStyle::new(12.0, 400.0).mono())
            .on_edit(|s: &mut App| &mut s.set_key_input)
            .on_submit(|s: &mut App, _tx: &mut Tx| {
                let v = s.set_key_input.text.clone();
                api_save_key(s, &v);
            });
        if !s.set_show_key {
            ti = ti.secure();
        }
        input_line = input_line.child(
            row()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .child(ti.build(k)),
        );
    } else {
        input_line = input_line.child(
            row()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .opacity(0.5)
                .child(
                    text("切到 API 模式后可填写")
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    }
    let mut eye = row()
        .size(26.0, 26.0)
        .radius(6.0)
        .center()
        .label(if s.set_show_key {
            "隐藏密钥"
        } else {
            "显示密钥"
        })
        .child(
            icon(if s.set_show_key { &EYE_OFF } else { &EYE }, 13.0).color(c.text_faint),
        );
    if key_editable {
        eye = eye
            .hover_fill(crate::theme::tok::text().alpha(0.06))
            .cursor(rune::Cursor::Pointer)
            .on_press(|s: &mut App, _tx: &mut Tx| s.set_show_key = !s.set_show_key);
    } else {
        eye = eye.opacity(0.4);
    }
    input_line = input_line.child(eye);

    // 按钮另起一行（主线 .key-row flex-wrap + 密码框 100% 宽）
    let mut btns = row().w_full().flex_wrap().gap(8.0).center_y().mt(8.0);
    let save_en = key_editable && !key_empty;
    let mut save = button(
        k,
        "保存",
        None,
        BtnKind::Normal,
        false,
        |s: &mut App, _tx: &mut Tx| {
            let v = s.set_key_input.text.clone();
            api_save_key(s, &v);
        },
    );
    if !save_en {
        save = save.opacity(0.45);
    }
    btns = btns.child(save);
    let verify_en = key_editable && !key_empty && !s.key_verifying;
    let mut verify = button(
        k,
        if s.key_verifying { "验证中…" } else { "验证密钥" },
        None,
        BtnKind::Normal,
        false,
        |s: &mut App, _tx: &mut Tx| {
            if (s_str(&s.settings.request_mode, "anonymous") == "own_key" || s.set_mode_unlock)
                && !s.set_key_input.text.trim().is_empty()
            {
                s.start_key_verify();
            }
        },
    );
    if !verify_en {
        verify = verify.opacity(0.45);
    }
    btns = btns.child(verify);
    if s.settings
        .steam_api_key
        .as_deref()
        .map(|v| !v.is_empty())
        .unwrap_or(false)
    {
        let mut clear = button(
            k,
            "清除",
            None,
            BtnKind::Ghost,
            false,
            |s: &mut App, _tx: &mut Tx| api_save_key(s, ""),
        );
        if !key_editable {
            clear = clear.opacity(0.45);
        }
        btns = btns.child(clear);
    }

    let mut key_body = vec![
        input_line,
        btns,
        note(
            k,
            if key_editable {
                "保存 Key 会自动切到 API 模式；清除 Key 会回到匿名模式。Key 无效、限流或额度用尽会明确报错，不再自动退回匿名接口。"
            } else {
                "匿名模式不用 Key，输入框锁着。点上面的**「API 模式」**就能填写，保存后自动切过去。"
            },
        ),
    ];
    if key_editable {
        key_body.push(
            row().mt(10.0).child(button(
                k,
                "去 Steam 申请密钥",
                None,
                BtnKind::Normal,
                true,
                |_s: &mut App, tx: &mut Tx| {
                    let _ = tx.open_url("https://steamcommunity.com/dev/apikey");
                },
            )),
        );
        key_body.push(note(
            k,
            "密钥明文保存在本机 `settings.json`（和代理密码一样，不上传）。中文标题与简介仍来自工坊网页——Steam 不会机器翻译作者原文。",
        ));
    }
    if s.key_verifying {
        key_body.push(
            row()
                .mt(8.0)
                .gap(5.0)
                .center_y()
                .child(icon(&REFRESH, 13.0).color(c.text_muted))
                .child(
                    text("正在连 Steam 验证 Key…（最长 8 秒）".to_owned())
                        .font(TextStyle::new(11.5, 400.0).lh(17.25))
                        .color(c.text_muted),
                ),
        );
    } else if let Some(res) = &s.key_result {
        let ok = res.ok;
        let colr = if ok { ok_text() } else { danger_text() };
        let mut probe = row()
            .mt(8.0)
            .gap(5.0)
            .center_y()
            .child(icon(if ok { &CHECK } else { &INFO }, 13.0).color(colr))
            .child(
                text(res.message.clone())
                    .font(TextStyle::new(11.5, 400.0).lh(17.25))
                    .color(colr)
                    .wrap(),
            );
        if res.latency_ms > 0 {
            probe = probe.child(
                text(format!("{} ms", res.latency_ms))
                    .font(TextStyle::new(11.5, 400.0).lh(17.25))
                    .color(colr)
                    .opacity(0.7),
            );
        }
        key_body.push(probe);
    }

    card(k, 0, &SHIELD, "访问模式", Some(badge))
        .child(field(
            k,
            "工坊与服务器列表用哪种方式读取",
            true,
            mode_body,
        ))
        .child(field(
            k,
            "Steam Web API Key（API 模式使用）",
            false,
            key_body,
        ))
}

fn opt_card(
    k: &Kit,
    active: bool,
    pick: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    col()
        .px(9.0)
        .pt(8.0)
        .pb(7.0)
        .gap(1.0)
        .radius(9.0)
        .border(1.0, if active { accent_line() } else { c.border_base })
        .fill(if active {
            accent_soft()
        } else {
            crate::theme::tok::panel2()
        })
        .hover_border(c.border_strong)
        .cursor(rune::Cursor::Pointer)
        .on_press(pick)
}

fn ease_chip(
    k: &Kit,
    label: &str,
    hint: &str,
    active: bool,
    pick: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    row()
        .px(10.0)
        .py(4.0)
        .radius(7.0)
        .border(1.0, if active { accent_line() } else { c.border_base })
        .fill(if active {
            accent_soft()
        } else {
            crate::theme::tok::panel2()
        })
        .hover_border(c.border_strong)
        .cursor(rune::Cursor::Pointer)
        .label(hint.to_owned())
        .on_press(pick)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(if active { accent_text() } else { c.text_muted }),
        )
}
const ACCENT_PALETTE: [&str; 28] = [
    "#ef4444", "#f97316", "#f59e0b", "#eab308", "#84cc16", "#22c55e", "#10b981", "#14b8a6",
    "#06b6d4", "#0ea5e9", "#3b82f6", "#6366f1", "#8b5cf6", "#a855f7", "#d946ef", "#ec4899",
    "#f43f5e", "#fda4af", "#fecdd3", "#fde68a", "#bbf7d0", "#bfdbfe", "#e9d5ff", "#64748b",
    "#475569", "#1e293b", "#0f172a", "#ffffff",
];

/// 当前界面字体的展示名（对齐主线 `FontPicker.currentLabel`）
fn font_current_label(s: &App) -> String {
    match s.font_kind {
        1 if !s.font_family.is_empty() => s.font_family.clone(),
        2 if !s.font_label.is_empty() => s.font_label.clone(),
        _ => "默认字体".to_owned(),
    }
}

/// 字体文件大小：≥1 MB 按 MB 显示，否则四舍五入到 KB（最小 1 KB）
fn font_size_label(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{} KB", ((bytes as f64 / 1024.0).round() as u64).max(1))
    }
}

/// 列表项按自己的字体预览：系统字体按族名，已导入字体用注册后回报的族名；
/// 还没注册好（或读不出来）就退回默认字体。缺字自动退到 sans 栈。
fn font_preview_family(s: &App, file: Option<&str>, name: Option<&str>) -> rune::Family {
    if let Some(stack) = file.and_then(|f| s.font_faces.get(f)) {
        return rune::Family::intern(stack);
    }
    match name {
        Some(n) => rune::Family::intern(n),
        None => rune::Family::Sans,
    }
}

/// 字体列表里的一项：名字（按目标字体渲染）+ 可选说明 + 选中时的勾。
fn font_item(
    k: &Kit,
    active: bool,
    name: &str,
    desc: Option<&str>,
    family: rune::Family,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    let mut it = row()
        .w_full()
        .h(34.0)
        .px(9.0)
        .gap(8.0)
        .center_y()
        .radius(7.0)
        .fill(if active {
            accent_soft()
        } else {
            Color::TRANSPARENT
        })
        .border(1.0, if active { accent_line() } else { Color::TRANSPARENT })
        .hover_fill(crate::theme::tok::hover())
        .cursor(rune::Cursor::Pointer)
        .label(name.to_owned())
        .on_press(press)
        .child(
            col().w(0.0).grow(1.0).min_w(0.0).child(
                text(name.to_owned())
                    .font(TextStyle::new(13.0, 400.0).family(family))
                    .color(if active {
                        accent_text()
                    } else {
                        c.text_base
                    })
                    .truncate(),
            ),
        );
    if let Some(d) = desc {
        it = it.child(
            text(d.to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(if active {
                    accent_text().alpha(0.72)
                } else {
                    c.text_faint
                })
                .truncate(),
        );
    }
    if active {
        it = it.child(icon(&CHECK, 13.0).color(accent_text()));
    }
    it
}

/// 设置页「字体」一栏（对齐主线 `c7e3cb2` / `FontPicker.vue`）：
/// 预览条 → 搜索 + 导入 → 虚拟滚动的字体列表 → 说明。
fn font_body(s: &App, k: &Kit) -> Vec<El> {
    let c = &k.c;

    // 预览条：文字继承当前生效的界面字体
    let preview = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .px(12.0)
        .py(9.0)
        .radius(8.0)
        .border(1.0, c.border_base)
        .fill(crate::theme::tok::panel2())
        .child(
            col().w(0.0).grow(1.0).min_w(0.0).child(
                text("安全屋 SafeRoom · 字体预览 Aa 0123".to_owned())
                    .font(TextStyle::new(16.0, 600.0).lh(21.6))
                    .color(c.text_base)
                    .truncate(),
            ),
        )
        .child(chip_accent(&font_current_label(s), k));

    // 搜索框 + 导入按钮
    let mut search = TextInput::new(&s.set_font_search)
        .placeholder("搜索系统字体或已导入字体")
        .leading_icon(&SEARCH)
        .width(None)
        .height(32.0)
        .text_style(TextStyle::new(12.5, 400.0));
    if !s.set_font_search.text.is_empty() {
        search = search.clear_button();
    }
    let tools = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                search
                    .on_edit(|s: &mut App| &mut s.set_font_search)
                    .on_change(|s: &mut App, _tx: &mut Tx| s.refresh_font_rows())
                    .on_action(|s: &mut App, _tx: &mut Tx| {
                        s.set_font_search = TextEdit::new("");
                        s.refresh_font_rows();
                    })
                    .build(k)
                    .key("set-font-search"),
            ),
        )
        .child(
            row()
                .h(32.0)
                .px(11.0)
                .gap(5.0)
                .center_y()
                .radius(8.0)
                .border(1.0, c.border_base)
                .fill(crate::theme::tok::panel2())
                .hover_fill(crate::theme::tok::panel3())
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label("导入字体文件")
                .on_press(|_s: &mut App, tx: &mut Tx| {
                    let options = rune::FileDialogOptions {
                        title: "选择字体文件".to_owned(),
                        filters: vec![(
                            "字体文件 (ttf / otf / woff / woff2)".to_owned(),
                            vec![
                                "ttf".to_owned(),
                                "otf".to_owned(),
                                "woff".to_owned(),
                                "woff2".to_owned(),
                            ],
                        )],
                        ..Default::default()
                    };
                    tx.open_file(options, |s: &mut App, result, _tx| {
                        if let Ok(Some(path)) = result {
                            s.import_font_file(&path.to_string_lossy());
                        }
                    });
                })
                .child(icon(&IMPORT, 13.0).color(c.text_muted))
                .child(
                    text("导入字体文件…".to_owned())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(c.text_muted),
                ),
        );

    // 字体列表：固定最高 292px 自己滚，虚拟列表只挂视口里那十几行（系统字体有两百多项）
    let list = col()
        .key("set-font-list")
        .w_full()
        .max_h(292.0)
        .px(4.0)
        .py(4.0)
        .radius(8.0)
        .border(1.0, c.border_base)
        .fill(crate::theme::tok::panel2())
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col().key("set-font-rows").w_full().virtual_rows(
                s.font_rows.len(),
                34.0,
                |s: &App, i| std::borrow::Cow::Borrowed(s.font_rows[i].key()),
                font_row,
            ),
        );

    vec![
        preview,
        tools,
        list,
        note(
            k,
            "选系统已安装的字体，或导入外部字体文件（ttf / otf / woff / woff2，会复制进配置目录的 `fonts` 文件夹，原文件不动）。系统字体列表默认不读取，省内存和启动开销，点列表里的「加载」按钮才会枚举。列表里每一项都按自己的字体预览，点一下立刻生效；等宽字体（代码、路径）不受影响。",
        ),
    ]
}

/// 字体列表的一行（虚拟列表按索引构建，只拿 `&App`）
fn font_row(s: &App, i: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let Some(row_data) = s.font_rows.get(i) else {
        return el();
    };
    match row_data {
        crate::fonts::FontRow::Default => {
            let active = s.font_kind == 0;
            font_item(
                k,
                active,
                "默认字体",
                Some("Segoe UI · 微软雅黑"),
                rune::Family::Sans,
                |s: &mut App, _tx: &mut Tx| s.pick_default_font(),
            )
        }
        crate::fonts::FontRow::Group { label, .. } => col()
            .w_full()
            .h(28.0)
            .px(8.0)
            .justify_center()
            .child(
                text((*label).to_owned())
                    .font(TextStyle::new(10.5, 600.0).tracking(0.2))
                    .color(c.text_faint),
            ),
        crate::fonts::FontRow::Custom(cf) => {
            let active = s.font_kind == 2 && s.font_file == cf.file;
            let family = font_preview_family(s, Some(&cf.file), None);
            let label = cf.label.clone();
            let desc = format!("{} · {}", font_size_label(cf.size), cf.file);
            let file_a = cf.file.clone();
            let label_a = cf.label.clone();
            let file_b = cf.file.clone();
            let label_b = cf.label.clone();
            row()
                .w_full()
                .gap(2.0)
                .center_y()
                .child(
                    col().w(0.0).grow(1.0).min_w(0.0).child(font_item(
                        k,
                        active,
                        &label,
                        Some(&desc),
                        family,
                        move |s: &mut App, _tx: &mut Tx| s.pick_custom_font(&file_a, &label_a),
                    )),
                )
                .child(
                    row()
                        .size(30.0, 30.0)
                        .center()
                        .radius(7.0)
                        .hover_fill(danger_soft())
                        .cursor(rune::Cursor::Pointer)
                        .label(format!("移除字体 {label_b}"))
                        .on_press(move |s: &mut App, _tx: &mut Tx| s.remove_custom_font(&file_b))
                        .child(icon(&TRASH, 13.0).color(c.text_faint)),
                )
        }
        crate::fonts::FontRow::System(name) => {
            let active = s.font_kind == 1 && s.font_family == *name;
            let family = font_preview_family(s, None, Some(name));
            let n = name.clone();
            font_item(
                k,
                active,
                name,
                None,
                family,
                move |s: &mut App, _tx: &mut Tx| s.pick_system_font(&n),
            )
        }
        crate::fonts::FontRow::Prompt { text: msg, action } => row()
            .w_full()
            .h(38.0)
            .px(9.0)
            .gap(10.0)
            .center_y()
            .child(
                text(msg.clone())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(c.text_faint)
                    .truncate(),
            )
            .child(
                row()
                    .h(26.0)
                    .px(10.0)
                    .gap(4.0)
                    .center_y()
                    .radius(999.0)
                    .border(1.0, accent_line())
                    .fill(accent_soft())
                    .hover_border(accent())
                    .cursor(rune::Cursor::Pointer)
                    .label("加载系统字体列表")
                    .on_press(|s: &mut App, _tx: &mut Tx| s.load_system_fonts())
                    .child(icon(&DOWNLOAD, 12.0).color(accent_text()))
                    .child(
                        text(action.clone())
                            .font(TextStyle::new(11.5, 500.0))
                            .color(accent_text()),
                    ),
            ),
        crate::fonts::FontRow::Empty(msg) => row()
            .w_full()
            .h(38.0)
            .px(9.0)
            .center_y()
            .child(
                text(msg.clone())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(c.text_faint)
                    .truncate(),
            ),
    }
}

fn sec_appearance(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let theme_label = if s.set_dark { "深色" } else { "浅色" };
    let badge = neutral_chip(theme_label, k);

    let light_card = skin_card(
        k,
        &SUN,
        "浅色",
        "默认，干净明亮",
        !s.set_dark,
        skin_preview(false, false),
        |s| s.set_dark = false,
    );
    let dark_card = skin_card(
        k,
        &MOON,
        "深色",
        "夜间护眼",
        s.set_dark,
        skin_preview(true, false),
        |s| s.set_dark = true,
    );
    let mut c_el = card(k, 1, &PALETTE, "外观", Some(badge));
    {
        c_el = c_el.child(field(
            k,
            "明暗",
            true,
            vec![
                row().w_full().gap(12.0).child(light_card).child(dark_card),
                note(k, "切换立即生效，并会在下次启动时保留。默认使用浅色。"),
            ],
        ));
    }
    {
        // 留白皮肤已下线，雾璃是唯一外观（主线 a03f96a）：配色一栏始终显示
        let n_accent = crate::theme::Accent::ALL.len();
        let accent_idx = if s.set_accent >= n_accent {
            n_accent
        } else {
            s.set_accent
        };
        let mut acc_row = row().w_full().flex_wrap().gap(6.0);
        for i in 0..n_accent + 1 {
            let active = accent_idx == i;
            // 色点图标按主线 `.accent-dot`：135° 双色渐变、白色细边与下方轻投影；
            // 「自定义」一律是固定彩虹锥形渐变（from 200deg），不随用户选的色对变化。
            let (label, hint, dot) = if i < n_accent {
                let a = crate::theme::Accent::ALL[i];
                let cols = a.cols_with(false, crate::theme::Accent::default_custom());
                let is_liubai = a == crate::theme::Accent::Liubai;
                (
                    a.label(),
                    a.hint(),
                    el()
                        .size(20.0, 20.0)
                        .radius(999.0)
                        .border(
                            1.0,
                            if is_liubai {
                                c.border_strong
                            } else {
                                Color::WHITE.alpha(0.55)
                            },
                        )
                        .linear_gradient(
                            std::f32::consts::FRAC_PI_4 * 3.0,
                            [(0.0, cols.0), (1.0, cols.1)],
                        ),
                )
            } else {
                let wheel = [
                    (0.0, hex("#7c3aed").unwrap()),
                    (0.2, hex("#2563eb").unwrap()),
                    (0.4, hex("#10b981").unwrap()),
                    (0.6, hex("#f59e0b").unwrap()),
                    (0.8, hex("#e11d48").unwrap()),
                    (1.0, hex("#7c3aed").unwrap()),
                ];
                (
                    crate::theme::Accent::Custom.label(),
                    crate::theme::Accent::Custom.hint(),
                    el()
                        .size(20.0, 20.0)
                        .radius(999.0)
                        .border(1.0, Color::WHITE.alpha(0.55))
                        .conic_gradient([0.5, 0.5], 200.0_f32.to_radians(), wheel),
                )
            };
            let dot = dot.box_shadow(rune::Shadow {
                x: 0.0,
                y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: hex("#181422").unwrap().alpha(0.18),
                inset: false,
            });
            let mut btn = row()
                .h(30.0)
                .pl(5.0)
                .pr(10.0)
                .center_y()
                .gap(6.0)
                .radius(999.0)
                .border(1.0, if active { accent_line() } else { c.border_base })
                .fill(if active {
                    accent_soft()
                } else {
                    crate::theme::tok::panel2()
                })
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label(format!("{label} · {hint}"))
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    s.set_accent = i;
                    if i != n_accent {
                        s.set_accent_pick = None;
                    }
                })
                .child(dot)
                .child(
                    text(label.to_owned())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(if active {
                            accent_text()
                        } else {
                            c.text_muted
                        }),
                );
            if active {
                btn = btn
                    .box_shadow(rune::Shadow {
                        x: 0.0,
                        y: 0.0,
                        blur: 0.0,
                        spread: 1.0,
                        color: accent_line(),
                        inset: true,
                    })
                    .child(icon(&CHECK, 12.0).color(accent_text()));
            }
            acc_row = acc_row.child(btn);
        }

        let custom = accent_idx == n_accent;
        let mut accent_body = vec![acc_row];
        if custom {
            let a = s.set_accent_custom[0];
            let b = s.set_accent_custom[1];
            let hex_a: String = a.hex().chars().take(7).collect::<String>().to_uppercase();
            let hex_b: String = b.hex().chars().take(7).collect::<String>().to_uppercase();
            let pick = s.set_accent_pick;
            let slot_btn = |slot: u8, name: &str, swatch: Color, hexs: &str| -> El {
                row()
                    .gap(7.0)
                    .center_y()
                    .radius(6.0)
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("点击选{name}"))
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.set_accent_pick = if s.set_accent_pick == Some(slot) {
                            None
                        } else {
                            Some(slot)
                        };
                    })
                    .child(
                        el()
                            .size(26.0, 26.0)
                            .radius(8.0)
                            .fill(swatch)
                            .border(1.0, Color::WHITE.alpha(0.6)),
                    )
                    .child(
                        col()
                            .gap(1.0)
                            .child(
                                text(name.to_owned())
                                    .font(TextStyle::new(11.0, 400.0))
                                    .color(c.text_faint),
                            )
                            .child(
                                text(hexs.to_owned())
                                    .font(TextStyle::new(11.5, 400.0).mono())
                                    .color(c.text_muted),
                            ),
                    )
            };
            let picker = row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(8.0)
                .mt(8.0)
                .px(10.0)
                .py(8.0)
                .radius(8.0)
                .border(1.0, c.border_base)
                .fill(crate::theme::tok::panel2())
                .child(slot_btn(0, "主色", a, &hex_a))
                .child(
                    text("→".to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                )
                .child(slot_btn(1, "副色", b, &hex_b))
                .child(
                    el()
                        .h(10.0)
                        .grow(1.0)
                        .min_w(84.0)
                        .max_w(240.0)
                        .radius(999.0)
                        .gradient(a, b),
                );
            accent_body.push(picker);

            if let Some(slot) = pick.filter(|v| *v <= 1) {
                let mut grid = row().w_full().flex_wrap().gap(6.0);
                for name in ACCENT_PALETTE.iter() {
                    let name = *name;
                    let colr = hex(name).unwrap_or(Color::TRANSPARENT);
                    let cur = s.set_accent_custom[slot as usize].hex() == colr.hex();
                    let mut sw = row()
                        .size(22.0, 22.0)
                        .radius(6.0)
                        .fill(colr)
                        .border(
                            1.0,
                            if cur {
                                accent_line()
                            } else {
                                c.border_base
                            },
                        )
                        .cursor(rune::Cursor::Pointer)
                        .label(name.to_owned())
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            if let Some(cc) = hex(name) {
                                s.set_accent_custom[slot as usize] = cc;
                            }
                            s.set_accent_pick = None;
                        });
                    if cur {
                        sw = sw.box_shadow(rune::Shadow {
                            x: 0.0,
                            y: 0.0,
                            blur: 0.0,
                            spread: 2.0,
                            color: accent(),
                            inset: false,
                        });
                    }
                    grid = grid.child(sw);
                }
                accent_body.push(
                    col()
                        .w_full()
                        .mt(6.0)
                        .px(8.0)
                        .py(8.0)
                        .gap(6.0)
                        .radius(8.0)
                        .border(1.0, c.border_base)
                        .fill(crate::theme::tok::panel2())
                        .child(
                            text(format!(
                                "选{}（点一下即生效）",
                                if slot == 0 { "主色" } else { "副色" }
                            ))
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                        )
                        .child(grid),
                );
            }

            accent_body.push(
                row()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .mt(7.0)
                    .child(
                        text("调色板里拖一下就立刻生效，改坏了可以 ".to_owned())
                            .font(TextStyle::new(11.5, 400.0).lh(18.4))
                            .color(c.text_faint),
                    )
                    .child(
                        row()
                            .cursor(rune::Cursor::Pointer)
                            .label("恢复默认")
                            .on_press(|s: &mut App, _tx: &mut Tx| {
                                s.set_accent_custom = crate::theme::Accent::default_custom();
                                s.set_accent_pick = None;
                            })
                            .child(
                                text("恢复默认".to_owned())
                                    .font(TextStyle::new(11.5, 400.0).lh(18.4))
                                    .color(accent_text()),
                            ),
                    )
                    .child(
                        text("。深色下亮的那一档会自动提亮，暗底上也看得清。".to_owned())
                            .font(TextStyle::new(11.5, 400.0).lh(18.4))
                            .color(c.text_faint),
                    ),
            );
        } else {
            accent_body.push(note(
                k,
                "只换主色和背景光斑，玻璃质感、圆角、阴影都不动；切到深色会自动换成更亮的一档。",
            ));
        }
        c_el = c_el.child(field(k, "配色", false, accent_body));
    }

    // 字体（对齐主线 c7e3cb2 / FontPicker）
    c_el = c_el.child(field(k, "字体", false, font_body(s, k)));

    // 字号
    let mut font_row = row().w_full().gap(8.0);
    for (label, hint, zoom) in [
        ("小", "90%", 0.9f32),
        ("标准", "100%", 1.0),
        ("大", "112%", 1.12),
        ("特大", "125%", 1.25),
    ]
    .iter()
    {
        let z = *zoom;
        // 当前倍率恰好等于某个预设档时高亮（滑块拖到 112% 时「大」也会亮）
        let active = (s.set_zoom - z).abs() < 0.005;
        font_row = font_row.child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .center()
                .px(6.0)
                .pt(9.0)
                .pb(7.0)
                .gap(1.0)
                .radius(9.0)
                .border(1.0, if active { accent_line() } else { c.border_base })
                .fill(if active {
                    accent_soft()
                } else {
                    crate::theme::tok::panel2()
                })
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label((*label).to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    s.zoom_dragging = false;
                    s.set_zoom = z;
                })
                .child(
                    text("Aa".to_owned())
                        .font(TextStyle::new(13.0 * zoom, 650.0).tracking(0.3))
                        .color(if active { accent_text() } else { c.text_base }),
                )
                .child(
                    text((*label).to_owned())
                        .font(TextStyle::new(12.0, 600.0))
                        .color(if active { accent_text() } else { c.text_muted }),
                )
                .child(
                    text((*hint).to_owned())
                        .font(TextStyle::new(10.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    }

    // 字号滑块：80% ~ 150% 按 1% 步进。拖动中只实时预览下面这行示例文字，松手才把整页
    // 缩放应用上去（和主线 a066aeb 一致：整页逐帧重排太贵，拖动时只改一行字的 font-size）。
    let zoom_pct = (s.set_zoom * 100.0).round().clamp(80.0, 150.0);
    let zoom_ratio = (zoom_pct - 80.0) / 70.0;
    let zoom_slider = el()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .h(14.0)
        .cursor(rune::Cursor::Pointer)
        .label("界面缩放比例")
        .on_drag(|s: &mut App, d: &mut Drag, _tx: &mut Tx| {
            if d.clicks >= 2 && d.phase != Phase::Up {
                // 双击回到 100%
                s.zoom_dragging = false;
                s.set_zoom = 1.0;
                return;
            }
            if d.phase == Phase::Up {
                // 松手：整页缩放生效（拖动中只预览示例文字）
                s.zoom_dragging = false;
                return;
            }
            if d.w <= 0.0 {
                return;
            }
            let ratio = (d.x / d.w).clamp(0.0, 1.0);
            let pct = (80.0 + ratio * 70.0).round().clamp(80.0, 150.0);
            s.zoom_dragging = true;
            s.set_zoom = pct / 100.0;
        })
        .child(
            el()
                .pin(Some(0.0), Some(5.0), None, None)
                .w_full()
                .h(4.0)
                .radius(2.0)
                .fill(crate::theme::tok::border()),
        )
        .child(
            el()
                .pin(Some(0.0), Some(5.0), None, None)
                .w_frac(zoom_ratio)
                .h(4.0)
                .radius(2.0)
                .fill(accent()),
        )
        .child(
            el()
                .pin(Some(0.0), Some(1.0), None, None)
                .w_full()
                .h(12.0)
                .pr(12.0)
                .child(
                    el().w_frac(zoom_ratio).h(12.0).justify_end().child(
                        el()
                            .size(12.0, 12.0)
                            .radius(999.0)
                            .fill(accent()),
                    ),
                ),
        );
    let zoom_row = row()
        .w_full()
        .gap(9.0)
        .center_y()
        .child(
            text("80%".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint),
        )
        .child(zoom_slider)
        .child(
            text("150%".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint),
        )
        .child(
            text(format!("{:.0}%", zoom_pct))
                .font(TextStyle::new(12.0, 600.0))
                .color(accent_text()),
        );
    // 拖动中的示例行：字号跟着滑块实时变，但整页缩放等松手才应用
    let zoom_preview = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            text("预览".to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint),
        )
        .child(
            text("拖动调整字号，松手后整页生效".to_owned())
                .font(TextStyle::new(13.0 * s.set_zoom, 400.0))
                .color(c.text_muted),
        );

    // 切页动画
    let effects = [
        ("视差推进", "从侧面推进，有纵深"),
        ("上浮淡入", "轻轻往上浮，最克制"),
        ("缩放落定", "像一张纸落到桌上"),
        ("模糊消散", "从虚化里对出来"),
        ("遮罩擦入", "像翻页一样摆出来"),
    ];
    let pm_card = |i: usize, (label, hint): (&str, &str)| -> El {
        let active = s.set_motion == i;
        opt_card(
            k,
            active,
            move |s: &mut App, _tx: &mut Tx| {
                s.set_motion = i;
                s.motion_preview = s.motion_preview.wrapping_add(1);
            },
        )
        // 主线 `.pm-effects` 是 repeat(3, minmax(0,1fr))：三列等分，第二行只占两列
        .w_frac(1.0 / 3.0)
        .items_start()
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 600.0))
                .color(if active { accent_text() } else { c.text_muted }),
        )
        .child(
            text(hint.to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(if active {
                    accent_text().alpha(0.72)
                } else {
                    c.text_faint
                }),
        )
    };
    let mut pm_row1 = row().w_full().gap(8.0);
    for i in 0..3 {
        pm_row1 = pm_row1.child(pm_card(i, effects[i]));
    }
    let mut pm_row2 = row().w_full().gap(8.0);
    for i in 3..5 {
        pm_row2 = pm_row2.child(pm_card(i, effects[i]));
    }

    let ms = s.set_motion_ms.clamp(100, 600);
    let ratio = (ms as f32 - 100.0) / 500.0;
    // 与主线 `.pm-range { flex:1; min-width:0 }` 一致：滑杆随卡片宽度收缩，
    // 填充与滑块用比例宽度定位，不再写死 616px（缩放 / 窄窗时不溢出）。
    let slider = el()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .h(14.0)
        .cursor(rune::Cursor::Pointer)
        .label("切页动画时长")
        .on_drag(|s: &mut App, d: &mut Drag, _tx: &mut Tx| {
            if d.phase == Phase::Up {
                if !d.cancelled() {
                    s.motion_preview = s.motion_preview.wrapping_add(1);
                }
                return;
            }
            if d.w <= 0.0 {
                return;
            }
            let ratio = (d.x / d.w).clamp(0.0, 1.0);
            let stepped = (((100.0 + ratio * 500.0) / 20.0).round() * 20.0).clamp(100.0, 600.0)
                as u32;
            if s.set_motion_ms != stepped {
                s.set_motion_ms = stepped;
            }
        })
        .child(
            el()
                .pin(Some(0.0), Some(5.0), None, None)
                .w_full()
                .h(4.0)
                .radius(2.0)
                .fill(crate::theme::tok::border()),
        )
        .child(
            el()
                .pin(Some(0.0), Some(5.0), None, None)
                .w_frac(ratio)
                .h(4.0)
                .radius(2.0)
                .fill(accent()),
        )
        .child(
            el()
                .pin(Some(0.0), Some(1.0), None, None)
                .w_full()
                .h(12.0)
                .pr(12.0)
                .child(
                    el().w_frac(ratio).h(12.0).justify_end().child(
                        el()
                            .size(12.0, 12.0)
                            .radius(999.0)
                            .fill(accent()),
                    ),
                ),
        );

    let eases = [
        ("标准", "起得快、收得稳"),
        ("柔和", "起步收着，尾巴长"),
        ("快出慢收", "一下出去，慢慢停"),
        ("轻回弹", "过一点再回位"),
    ];
    let mut ease_row = row().gap(6.0);
    for (i, (label, hint)) in eases.iter().enumerate() {
        ease_row = ease_row.child(ease_chip(k, label, hint, s.set_ease == i, move |s, _tx| {
            s.set_ease = i;
            s.motion_preview = s.motion_preview.wrapping_add(1);
        }));
    }

    let demo = col()
        .w_full()
        .h(104.0)
        .mt(10.0)
        .radius(10.0)
        .fill(crate::theme::tok::text().alpha(0.028))
        .border(1.0, c.border_base)
        .clip_rounded(10.0)
        .child(
            col()
                .w_full()
                .h(104.0)
                .gap(7.0)
                .px(14.0)
                .pt(12.0)
                .radius(10.0)
                .fill(crate::theme::tok::panel())
                .border(1.0, c.border_base)
                .child(
                    row()
                        .gap(4.0)
                        .child(el().size(6.0, 6.0).radius(999.0).fill(crate::theme::tok::border_strong()))
                        .child(el().size(6.0, 6.0).radius(999.0).fill(crate::theme::tok::border_strong()))
                        .child(el().size(6.0, 6.0).radius(999.0).fill(crate::theme::tok::border_strong())),
                )
                .child(
                    el()
                        .w(230.0)
                        .h(8.0)
                        .radius(4.0)
                        .fill(accent_line()),
                )
                .child(el().w(520.0).h(5.0).radius(3.0).fill(crate::theme::tok::border()))
                .child(el().w(350.0).h(5.0).radius(3.0).fill(crate::theme::tok::border())),
        );

    // 预览盒：key 跟着计数器变，重挂载时播当前这套切页动效（和真正切页同一套参数）
    let (pt, pa) = crate::theme::page_motion(&s.appearance_now(), 1.0);
    let demo = demo
        .key(format!("motion-demo-{}", s.motion_preview))
        .transition(pt)
        .transition_motion(pa, rune::Anim::INSTANT);
    let motion_field = field(
        k,
        "切页动画",
        false,
        vec![
            pm_row1,
            pm_row2,
            col()
                .w_full()
                .mt(10.0)
                .gap(8.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(10.0)
                        .child(
                            row().w(30.0).child(
                                text("时长".to_owned())
                                    .font(TextStyle::new(12.0, 400.0))
                                    .color(c.text_faint),
                            ),
                        )
                        .child(slider)
                        .child(
                            row().w(58.0).justify_end().child(
                                text(format!("{ms} ms"))
                                    .font(TextStyle::new(11.5, 400.0))
                                    .color(c.text_muted),
                            ),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(10.0)
                        .child(
                            row().w(30.0).child(
                                text("缓动".to_owned())
                                    .font(TextStyle::new(12.0, 400.0))
                                    .color(c.text_faint),
                            ),
                        )
                        .child(ease_row),
                ),
            demo,
            row()
                .w_full()
                .items_start()
                .justify_between()
                .gap(14.0)
                .mt(8.0)
                .child(
                    col().w(0.0).grow(1.0).min_w(0.0).child(
                        text("预览和真正切页用的是同一套规则。视差方向跟着导航顺序走，擦入固定从左往右；模糊是每帧重绘，MOD 库那种长列表切过去可能会掉一帧。".to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint)
                            .wrap(),
                    ),
                )
                .child(
                    row()
                        .px(12.0)
                        .py(5.0)
                        .radius(7.0)
                        .border(1.0, accent_line())
                        .fill(accent_soft())
                        .cursor(rune::Cursor::Pointer)
                        .label("预览切页动画".to_owned())
                        .on_press(|s: &mut App, _tx: &mut Tx| {
                            s.motion_preview = s.motion_preview.wrapping_add(1);
                        })
                        .child(
                            text("预览".to_owned())
                                .font(TextStyle::new(12.0, 600.0))
                                .color(accent_text()),
                        ),
                ),
        ],
    );

    // MOD 列表显示方式
    let modes = [
        ("表格", "分栏显示名称/体积/标签/状态", &LIST),
        ("大图", "封面卡片，信息最全", &GRID),
        ("缩略图", "小卡片，一屏看更多", &GALLERY),
    ];
    let mut mode_row = row().w_full().gap(6.0);
    for (i, (label, hint, ic)) in modes.iter().enumerate() {
        let active = s.set_view_mode == i;
        mode_row = mode_row.child(
            row()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .center_y()
                .gap(9.0)
                .px(11.0)
                .py(9.0)
                .radius(9.0)
                .border(1.0, if active { accent_line() } else { c.border_base })
                .fill(if active {
                    accent_soft()
                } else {
                    crate::theme::tok::panel2()
                })
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label((*label).to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    s.set_view_mode = i;
                })
                .child(icon(ic, 16.0).color(if active { accent_text() } else { c.text_muted }))
                .child(
                    text((*label).to_owned())
                        .font(TextStyle::new(12.5, 600.0))
                        .color(c.text_base),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text((*hint).to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint)
                            .truncate(),
                    ),
                )
                .children(if active {
                    Some(icon(&CHECK, 13.0).color(accent_text()))
                } else {
                    None
                }),
        );
    }

    // 封面填充方式
    let fits = [
        ("创意工坊物品封面", "完整显示时背后垫同一张图的模糊底图"),
        ("MOD 卡片封面", "大卡片和缩略图两档共用这一个设置"),
        ("表格 / 列表行封面", "格子只有 34×34，完整显示会让大部分封面只剩中间一条"),
        ("MOD 详情抽屉封面", "抽屉顶部 16:9 大图"),
    ];
    let mut fit_list = col().w_full().gap(8.0);
    for (i, (label, desc)) in fits.iter().enumerate() {
        let cur = s.set_fit[i];
        fit_list = fit_list.child(
            row()
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(12.0)
                .child(
                    col()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(260.0)
                        .gap(1.0)
                        .child(
                            text((*label).to_owned())
                                .font(TextStyle::new(12.5, 600.0))
                                .color(c.text_base),
                        )
                        .child(
                            text((*desc).to_owned())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(c.text_faint),
                        ),
                )
                .child(
                    row()
                        .gap(6.0)
                        .child(thread_btn(k, "裁切填满", cur == 0, true, move |s, _tx| {
                            s.set_fit[i] = 0;
                        }))
                        .child(thread_btn(k, "完整显示", cur == 1, true, move |s, _tx| {
                            s.set_fit[i] = 1;
                        })),
                ),
        );
    }

    c_el
        .child(field(
            k,
            "字号",
            false,
            vec![
                font_row,
                zoom_row,
                zoom_preview,
                note(
                    k,
                    "整体缩放界面（文字、间距、封面一起变），而不是只放大文字——只放大字会把按钮和卡片撑破。也可以拖动上面的滑块在 80%–150% 之间细调，正好落在预设档上时按钮会跟着高亮。",
                ),
            ],
        ))
        .child(motion_field)
        .child(field(
            k,
            "MOD 列表显示方式",
            false,
            vec![
                mode_row,
                note(k, "MOD 库页面的工具栏里也有同一组按钮，可以随时切换。"),
            ],
        ))
        .child(field(
            k,
            "封面填充方式",
            false,
            vec![
                fit_list,
                note(
                    k,
                    "「裁切填满」铺满格子但会切掉图片边缘；「完整显示」整张露出来，工坊封面会垫一层同一张图的模糊底图，其它位置比例不合时在格子里留底色。四个位置分开设，是因为它们的格子形状本来就不一样：卡片是 16:9 的大格，表格行只有 34×34——同一个值放这两处，效果会差很远。",
                ),
            ],
        ))
}

fn sec_display(s: &App, k: &Kit) -> El {
    let t = crate::theme::cur();
    let tag_lang = s_str(&s.settings.tag_lang, "zh");
    let tag_source = s_str(&s.settings.tag_source, "workshop");
    let text_lang = s_str(&s.settings.mod_text_lang, "zh");
    let badge = neutral_chip(
        if tag_lang == "zh" {
            "中文标签"
        } else {
            "英文标签"
        },
        k,
    );

    let start_view = s_str(&s.settings.start_view, "home");

    let close = s_str(&s.settings.close_behavior, "tray");
    let region = s_str(&s.settings.server_region, "asia");
    let mut region_opts: Vec<(&str, bool)> = Vec::new();
    for (key, label) in SERVER_REGIONS.iter() {
        region_opts.push((label, region == *key));
    }

    let page = s.set_page_size;
    let page_opts: Vec<(&str, bool)> = vec![
        ("100 台", page == 100),
        ("200 台", page == 200),
        ("500 台", page == 500),
        ("1000 台", page == 1000),
        ("不分页", page == 0),
    ];

    card(k, 2, &FILTER, "显示与筛选", Some(badge))
        .child(field(
            k,
            "标签语言",
            true,
            vec![mode_group(
                k,
                &[
                    ("中文", &TAG, "使用翻译后的中文标签", tag_lang == "zh"),
                    ("英文", &TAG, "保持 Steam 上的英文标签", tag_lang != "zh"),
                ],
                |s, i| {
                    s.settings.tag_lang = Some(if i == 0 { "zh" } else { "en" }.to_owned());
                },
            )],
        ))
        .child(field(
            k,
            "标签来源",
            false,
            vec![
                mode_group(
                    k,
                    &[
                        (
                            "工坊标签",
                            &TAG,
                            "作者在上传时勾选的标签",
                            tag_source == "workshop",
                        ),
                        (
                            "内容分析",
                            &PACKAGE,
                            "基于VPK内容进行判断",
                            tag_source != "workshop",
                        ),
                    ],
                    |s, i| {
                        s.settings.tag_source =
                            Some(if i == 0 { "workshop" } else { "content" }.to_owned());
                    },
                ),
                note(
                    k,
                    "内容分析扫描 vpk 目录树得出，不联网、不额外读盘；两套标签都保留，切换会同步影响列表、筛选浮层和 MOD 详情，可随时切回。",
                ),
            ],
        ))
        .child(field(
            k,
            "标题与简介语言",
            false,
            vec![
                mode_group(
                    k,
                    &[
                        (
                            "中文",
                            &FILE,
                            "网页中文标题 / 简介（没有就回落原文）",
                            text_lang == "zh",
                        ),
                        (
                            "原文",
                            &FILE,
                            "接口返回的原始标题 / 简介",
                            text_lang != "zh",
                        ),
                    ],
                    |s, i| {
                        s.settings.mod_text_lang =
                            Some(if i == 0 { "zh" } else { "original" }.to_owned());
                    },
                ),
                note(
                    k,
                    "工坊物品有两套文字：接口给的原文（多数作者写英文）和工坊网页上的中文标题 / 简介。下载时两份都写进 MOD 自己的 `meta.json`，这里只决定列表和详情显示哪一套；中文那份缺失时自动回落原文，不会显示空白。",
                ),
            ],
        ))
        .child(field(
            k,
            "启动后默认打开",
            false,
            vec![
                // 主线原生 <select class="input start-view-select">：宽 220、高 34、14px
                row()
                    .key("set-start-view")
                    .w(220.0)
                    .h(34.0)
                    .px(12.0)
                    .gap(6.0)
                    .center_y()
                    .radius(8.0)
                    .fill(t.input_bg)
                    .border(1.0, t.border)
                    .border_layout()
                    .hover_border(t.border_strong)
                    .cursor(rune::Cursor::Pointer)
                    .label("启动后默认打开")
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.set_start_open = !s.set_start_open;
                    })
                    .on_layout_tx(|s: &mut App, r: [f32; 4], _tx: &mut Tx| {
                        s.set_start_rect = r;
                    })
                    .child(
                        row().w(0.0).grow(1.0).min_w(0.0).child(
                            text(
                                START_VIEWS
                                    .iter()
                                    .find(|(key, _)| *key == start_view)
                                    .map(|(_, label)| *label)
                                    .unwrap_or("首页")
                                    .to_owned(),
                            )
                            .font(TextStyle::new(14.0, 400.0))
                            .color(t.text)
                            .truncate(),
                        ),
                    )
                    .child(icon(&CHEVRON_DOWN, 12.0).color(t.text2)),
                note(k, "下次启动直接落在这一页。"),
            ],
        ))
        .child(field(
            k,
            "点关闭按钮时",
            false,
            vec![
                strategy_group(
                    k,
                    &[
                        ("收进托盘", "默认：程序继续在后台跑", close == "tray"),
                        ("完全退出程序", "有下载未完成时会先确认", close != "tray"),
                    ],
                    |s, i| {
                        s.settings.close_behavior =
                            Some(if i == 0 { "tray" } else { "quit" }.to_owned());
                    },
                ),
                note(
                    k,
                    "收进托盘时程序继续在后台跑，下载队列、深链监听、托盘菜单都不受影响，点托盘图标就回来。选「完全退出」则直接关掉进程——**不管选哪个，退出前只要还有下载没跑完，都会先弹一次确认**。",
                ),
            ],
        ))
        .child(field(
            k,
            "服务器搜索默认区域",
            false,
            vec![
                thread_group(k, &region_opts, true, |s, i| {
                    if let Some((key, _)) = SERVER_REGIONS.get(i) {
                        s.settings.server_region = Some((*key).to_owned());
                    }
                }),
                note(
                    k,
                    "工具箱里的服务器浏览器打开时先用这个区域拉列表；在那边换区会静默存回这里，所以这里显示的也等于「上次用的区」。「全部」= 不按地区筛。区域只影响列表拉取，不影响手动输入 `ip:port` 查询。",
                ),
            ],
        ))
        .child(field(
            k,
            "服务器列表分页大小",
            false,
            vec![
                thread_group(k, &page_opts, true, |s, i| {
                    let v = [100u32, 200, 500, 1000, 0][i.min(4)];
                    s.set_page_size = v;
                    s.settings.server_page_size = Some(v);
                }),
                note(
                    k,
                    "一次往列表里铺多少行。中转一次给满一万台，全塞进页面会明显掉帧，所以默认 200，看不够点行尾的「再显示」续一页。「不分页」就一次全部显示——机器较弱时滚动会变钝。无论选哪档，浏览时自动补的那遍延迟都只探前 600 台，其余行显示「—」，可以点行尾 ↻ 单探。",
                ),
            ],
        ))
}
fn sec_library(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let active_id = s.settings.active_library_id.clone().unwrap_or_default();
    let libs = s.settings.mod_libraries();
    let has_lib = !libs.is_empty();
    let mut rows: Vec<El> = Vec::new();
    for lib in libs {
        let current = lib.id == active_id;
        let lib_id = lib.id.clone();
        let lib_path = lib.path.clone();
        let renaming = s.lib_rename_id.as_deref() == Some(lib.id.as_str());

        let name_el: El = if renaming {
            TextInput::new(&s.lib_rename_input)
                .width(Some(200.0))
                .height(24.0)
                .plain()
                .text_style(TextStyle::new(12.5, 600.0))
                .on_edit(|s: &mut App| &mut s.lib_rename_input)
                .on_key(|s: &mut App, ev: &rune::KeyEvent, _tx: &mut Tx| -> bool {
                    use rune::Key;
                    match ev.key {
                        Key::Enter => {
                            s.commit_lib_rename();
                            true
                        }
                        Key::Escape => {
                            s.cancel_lib_rename();
                            true
                        }
                        _ => false,
                    }
                })
                .on_blur(|s: &mut App, _tx: &mut Tx| s.commit_lib_rename())
                .build(k)
        } else {
            let id_name = lib_id.clone();
            let id_pencil = lib_id.clone();
            let name = lib.name.clone();
            row()
                .center_y()
                .gap(4.0)
                .child(
                    row()
                        .cursor(rune::Cursor::Pointer)
                        .label(format!("{}（双击改名）", lib.name))
                        .on_double_press(move |s: &mut App, _tx: &mut Tx| {
                            s.start_lib_rename(&id_name);
                        })
                        .child(
                            text(name)
                                .font(TextStyle::new(12.5, 600.0))
                                .color(c.text_base)
                                .truncate(),
                        ),
                )
                .child(
                    row()
                        .size(18.0, 18.0)
                        .radius(4.0)
                        .center()
                        .cursor(rune::Cursor::Pointer)
                        .label("重命名库")
                        .hover_fill(crate::theme::tok::hover())
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            s.start_lib_rename(&id_pencil);
                        })
                        .child(icon(&PENCIL, 12.0).color(c.text_faint).opacity(0.55)),
                )
        };

        let name_row = row()
            .center_y()
            .gap(4.0)
            .child(name_el)
            .child(
                row()
                    .px(5.0)
                    .py(1.0)
                    .radius(4.0)
                    .fill(crate::theme::tok::fill())
                    .child(
                        text("自建库".to_owned())
                            .font(TextStyle::new(10.0, 500.0))
                            .color(c.text_faint),
                    ),
            );

        let mut r = row()
            .w_full()
            .center_y()
            .gap(9.0)
            .px(9.0)
            .py(8.0)
            .radius(8.0)
            .border(
                1.0,
                if current {
                    accent_line()
                } else {
                    Color::TRANSPARENT
                },
            )
            .fill(if current {
                accent_soft()
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(if current {
                accent_soft()
            } else {
                crate::theme::tok::hover()
            })
            .child(
                row()
                    .size(7.0, 7.0)
                    .radius(999.0)
                    .fill(if current { accent() } else { c.text_faint }),
            )
            .child(
                col()
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(name_row)
                    .child(
                        text(upper_drive(&lib.path))
                            .font(TextStyle::new(10.5, 400.0).mono())
                            .color(c.text_faint)
                            .label(lib.path.clone())
                            .truncate(),
                    ),
            );
        if current {
            r = r.child(chip_accent("使用中", k));
        } else {
            let id = lib_id.clone();
            r = r.child(link(k, "切换", move |s, _tx| {
                s.activate_library(&id);
            }));
        }
        let path = lib_path.clone();
        r = r.child(link(k, "打开", move |_s, tx| {
            let _ = tx.open_path(path.clone());
        }));
        let mid = lib_id.clone();
        r = r.child(
            link(k, "迁移", move |s, _tx| s.open_migrate_dialog(&mid))
                .label("把整个库搬到另一个目录（MOD、启用状态、加载顺序一起走）"),
        );
        let rid = lib_id.clone();
        r = r.child(
            row()
                .size(22.0, 22.0)
                .radius(6.0)
                .center()
                .opacity(0.45)
                .cursor(rune::Cursor::Pointer)
                .label("从应用里移除（磁盘上的 MOD 不会被删）")
                .hover_fill(danger_soft())
                .hover_border(danger_line())
                .on_press(move |s: &mut App, _tx: &mut Tx| s.ask_remove_library(&rid))
                .child(icon(&TRASH, 12.0).color(c.text_muted)),
        );
        rows.push(r);
    }
    if rows.is_empty() {
        rows.push(
            text("还没有自建库。点右上角「新建库」选一个目录开始 —— 游戏目录不能直接当 MOD 库用。")
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint)
                .wrap(),
        );
    }
    let rows_col = col().w_full().gap(4.0).children(rows);

    let bulk = s_u32(s.settings.bulk_confirm_threshold, 20);
    let bulk_opts: Vec<(&str, bool)> = vec![
        ("不询问", bulk == 0),
        ("10 个", bulk == 10),
        ("20 个", bulk == 20),
        ("50 个", bulk == 50),
        ("100 个", bulk == 100),
        ("200 个", bulk == 200),
    ];

    let new_btn = if has_lib {
        dim_if(
            button(k, "新建库", Some(&PLUS), BtnKind::Normal, true, |_s, _tx| {}),
            true,
        )
        .label("目前只支持一个自建库，先移除现有的")
    } else {
        button(k, "新建库", Some(&PLUS), BtnKind::Normal, true, |s, _tx| {
            s.open_new_library_dialog()
        })
        .label("新建自建库")
    };

    let active_lib = s.settings.active_library();
    let meta_enabled = !s.meta_busy
        && active_lib.map(|l| l.kind != "game").unwrap_or(false);
    let meta_label = if s.meta_busy {
        "刷写中…".to_owned()
    } else {
        "按最新标准重刷 meta.json".to_owned()
    };
    let meta_can = meta_enabled;
    let meta_btn = dim_if(
        button(
            k,
            &meta_label,
            Some(&WRENCH),
            BtnKind::Normal,
            false,
            move |s: &mut App, _tx: &mut Tx| {
                if meta_can {
                    s.start_meta_normalize();
                }
            },
        ),
        !meta_enabled,
    );
    let meta_result_el = match &s.meta_report {
        Some(Ok(rep)) => {
            let mut parts = vec![format!("共 {} 个", rep.total)];
            if rep.created > 0 {
                parts.push(format!("新建 {}", rep.created));
            }
            if rep.updated > 0 {
                parts.push(format!("重写 {}", rep.updated));
            }
            if rep.authors_migrated > 0 {
                parts.push(format!("作者改存 ID {}", rep.authors_migrated));
            }
            parts.push(format!("未变 {}", rep.unchanged));
            if rep.remote_missing > 0 {
                parts.push(format!("工坊查不到 {}", rep.remote_missing));
            }
            if !rep.failed.is_empty() {
                parts.push(format!("失败 {}", rep.failed.len()));
            }
            note(k, &format!("上次结果：{}", parts.join(" · ")))
        }
        Some(Err(e)) => note_warn(k, &format!("上次失败：{e}")),
        None => note(
            k,
            "会联网批量取工坊数据，几千个 MOD 约几十秒；只对自建库有效。",
        ),
    };

    card(k, 3, &LAYERS, "MOD 库", Some(new_btn))
        .child(field(
            k,
            "",
            true,
            vec![
                rows_col,
                note(
                    k,
                    "MOD 原文件只存在自建库里，游戏目录的 `addons` 里放的是它的链接或副本。**MOD 列表就是唯一真值**：在列表里启用一份，就把它装进 `addons` 并按库内顺序写进 `addonlist.txt`；禁用一份，就把 `addons` 里那份撤掉、连同清单里那条一起删掉（清单只留启用项，作用只是加载顺序）。所以列表上的开关状态 = 游戏目录里真实的样子。这里的「移除」只删应用内的记录，磁盘上的 MOD 原样留着。「迁移」会把整个目录（含启用状态和加载顺序）搬到新位置，并同步改掉库路径。",
                ),
            ],
        ))
        .child(field(
            k,
            "元数据维护",
            false,
            vec![
                row().child(meta_btn),
                note(
                    k,
                    "给库内每个 MOD 目录重写一份 `meta.json`：工坊字段（订阅数、收藏数、直链、更新时间…）按接口原样补齐，`author` 统一存成 SteamID64，昵称挪到 `authorName`。已经是新标准的文件不会重写。",
                ),
                meta_result_el,
            ],
        ))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "启动时自动补全工坊数据",
                &[
                    "给只有工坊 ID 的 MOD 补名称、简介、标签、发布时间。每条要打好几次网络，新下载几千个时能跑几个小时，日志刷屏还容易撞 Steam 限流（429）。",
                    "关掉后启动不再自动跑，**正在跑的也会立刻停**（当前这条处理完即止）；之后用右键「校验」或详情面板单独拉。",
                ],
                s_bool(s.settings.auto_backfill_titles, true),
                |s| flip(&mut s.settings.auto_backfill_titles, true),
            )],
        ))
        .child(field(
            k,
            "批量操作前确认",
            false,
            vec![
                thread_group(k, &bulk_opts, true, |s, i| {
                    let v = [0u32, 10, 20, 50, 100, 200][i.min(5)];
                    s.set_bulk = v;
                    s.settings.bulk_confirm_threshold = Some(v);
                }),
                note(
                    k,
                    "「检查更新」「质检」「冲突检测」要处理的 MOD **超过**这个数量时，先弹窗问一句再开始。默认 20：勾十几个查更新是日常操作，每次都拦一下只会烦；而整库那几千个点错一下就是几分钟（还会连着打几千次网络请求，容易撞 Steam 限流）。",
                ),
                note(
                    k,
                    "只影响这三个批量动作。单个 MOD 的启用、校验、删除都不问；选「不询问」就一律直接跑。",
                ),
            ],
        ))
}
fn sec_verify(s: &App, k: &Kit) -> El {
    let t = crate::theme::cur();
    let badge = if s.audit_running {
        Some(chip_accent("校验中", k))
    } else if s.last_verify.is_some() {
        Some(neutral_chip(
            if s.last_verify_canceled {
                "上次已取消"
            } else {
                "上次已完成"
            },
            k,
        ))
    } else {
        None
    };
    let status_msg: Option<String> = s.last_verify.map(|(checked, bad, ms)| {
        let secs = ms as f32 / 1000.0;
        if s.last_verify_canceled {
            format!("校验已停止：已检查 {checked} 个，{bad} 个异常（{secs:.1} 秒）")
        } else if bad == 0 {
            format!("校验完成：{checked} 个全部通过（{secs:.1} 秒）")
        } else {
            format!(
                "校验完成：{} 个通过，{bad} 个异常（{secs:.1} 秒）",
                checked.saturating_sub(bad)
            )
        }
    });

    let (p_percent, p_done, p_total, p_current) = s
        .audit_progress
        .lock()
        .map(|g| (g.percent, g.done, g.total, g.current.clone()))
        .unwrap_or((0.0, 0, 0, String::new()));

    let lib_name = s.settings.active_library().map(|l| l.name.clone());
    let can_start = !s.audit_running && lib_name.is_some();
    let start_title = lib_name
        .as_ref()
        .map(|n| format!("校验「{n}」里的全部 MOD"))
        .unwrap_or_else(|| "先选一个库".to_owned());
    let start_btn = dim_if(
        button(
            k,
            if s.audit_running {
                "校验中…"
            } else {
                "校验全部 MOD"
            },
            Some(&VERIFY),
            BtnKind::Normal,
            false,
            move |s: &mut App, _tx: &mut Tx| {
                if can_start {
                    s.open_verify_steps_dialog();
                }
            },
        ),
        !can_start,
    )
    .label(start_title);

    let mut btn_row = row().gap(8.0).center_y().child(start_btn);
    if s.audit_running {
        let stop_btn = dim_if(
            button(k, "停止", Some(&X), BtnKind::Ghost, false, |s, _tx| {
                s.cancel_audit()
            }),
            s.verify_cancelling,
        )
        .label("当前这条跑完就停");
        btn_row = btn_row.child(stop_btn);
    } else if s.last_verify.is_some() {
        btn_row = btn_row.child(
            link(k, "查看结果", |s, _tx| s.nav = 3)
                .label("进度卡片和历史明细在「下载」页"),
        );
    }

    let mut left_body: Vec<El> = vec![btn_row];
    if s.audit_running {
        let p = (p_percent / 100.0).clamp(0.0, 1.0);
        let (g1, g2) = crate::theme::accent_grad(&t);
        let mut track = row()
            .w_full()
            .h(6.0)
            .mt(10.0)
            .radius(999.0)
            .fill(crate::theme::tok::fill())
            .clip_rounded(999.0);
        if p > 0.0 {
            track = track.child(
                row()
                    .h(6.0)
                    .grow(p)
                    .radius(999.0)
                    .gradient(g1, g2),
            );
            if p < 1.0 {
                track = track.child(row().h(6.0).grow(1.0 - p));
            }
        }
        left_body.push(track);
        let counter = if p_total > 0 {
            format!("{p_done} / {p_total}")
        } else {
            "正在清点库里的 MOD…".to_owned()
        };
        let mut live = row()
            .w_full()
            .mt(6.0)
            .center_y()
            .child(
                text(counter)
                    .font(TextStyle::new(12.0, 400.0))
                    .color(t.text2),
            );
        if !p_current.is_empty() {
            live = live.child(
                text(format!(" · {p_current}"))
                    .font(TextStyle::new(12.0, 400.0))
                    .color(t.text2)
                    .truncate(),
            );
        }
        left_body.push(live);
    } else if let Some(msg) = status_msg {
        left_body.push(note(k, &msg));
    } else {
        left_body.push(note(k, "还没跑过。"));
    }
    let left = col()
        .w(0.0)
        .flex_basis(210.0)
        .grow(1.0)
        .min_w(190.0)
        .gap(0.0)
        .children(left_body);

    let mut right = col()
        .w(0.0)
        .flex_basis(400.0)
        .grow(2.0)
        .min_w(260.0)
        .gap(0.0)
        .child(rich_note(
            k,
            "对**当前库**里的每个 MOD 依次执行下面这些操作（按实际执行顺序，和右键「校验」是同一套逻辑，只是不用一个个点）；点上面的按钮可以只挑其中几项跑：",
            t.text3,
            0.0,
        ));
    let mut steps = col().w_full().gap(5.0).mt(6.0).pl(4.0);
    for (i, (title, detail)) in VERIFY_STEPS.iter().enumerate() {
        steps = steps.child(
            row()
                .w_full()
                .items_start()
                .gap(4.0)
                .child(
                    text(format!("{}.", i + 1))
                        .font(TextStyle::new(12.0, 400.0).lh(18.6))
                        .color(t.text3),
                )
                .child(
                    col().w(0.0).grow(1.0).min_w(0.0).child(rich_line(
                        k,
                        &format!("**{title}** — {detail}"),
                        12.0,
                        18.6,
                        400.0,
                        600.0,
                        t.text3,
                    )),
                ),
        );
    }
    right = right
        .child(steps)
        .child(note(k, VERIFY_ALWAYS));

    card(k, 4, &VERIFY, "MOD 校验", badge)
        .child(
            row()
                .w_full()
                .gap(22.0)
                .flex_wrap()
                .items_start()
                .child(left)
                .child(right),
        )
        .child(note(
            k,
            "含「联网」的项每条都要查一次工坊，几千个 MOD 会连着跑一阵；只勾本地项（包内路径 / sha1）则可以完全离线、快得多。中途可以停止（等手上这条跑完）。进度、失败明细和「发现新版」的下载都显示在「下载」页。游戏库的 MOD 平铺存放、没有各自的 `meta.json`，这类库只记 sha1 与封面。",
        ))
        // 本卡结尾不是 field，补足 .panel 的 18px 底部内边距（card 自带 4）
        .child(el().h(14.0))
}
fn sec_proxy(s: &App, k: &Kit) -> El {
    let proxy = s.settings.proxy.clone().unwrap_or_default();
    let mode_http = s_str(&s.settings.proxy_mode, "none") == "http";
    let http = s.set_proxy_tab_http || mode_http;
    let accel_on = s.set_accel;
    let badge = if accel_on {
        if s.accel_running {
            pill("Steam 浏览加速 · 运行中", Tone::Ok, k)
        } else if s.accel_error.is_some() {
            pill("Steam 浏览加速 · 未运行", Tone::Bad, k)
        } else {
            pill("Steam 浏览加速", Tone::Neutral, k)
        }
    } else if mode_http {
        if proxy.is_empty() {
            pill("HTTP 代理未配置", Tone::Bad, k)
        } else {
            pill("HTTP 代理", Tone::Ok, k)
        }
    } else {
        pill("无代理", Tone::Neutral, k)
    };

    let mode_busy = s.saving_proxy;
    let mut c_el = card(k, 5, &PROXY, "网络设置", Some(badge)).child(field(
        k,
        "全局代理",
        true,
        vec![
            thread_group(
                k,
                &[("无代理", !http), ("HTTP 代理", http)],
                !mode_busy,
                |s, i| s.pick_proxy_mode(i == 1),
            ),
            note(
                k,
                if http {
                    "兜底出口：非 Steam 相关请求走这个 HTTP 代理；Steam 相关请求在 Steam 浏览加速不可用时回退到这里。"
                } else {
                    "兜底出口：非 Steam 相关请求直连；Steam 相关请求在 Steam 浏览加速不可用时也回退到直连。不使用任何代理，也不读取 Windows 系统代理设置。"
                },
            ),
        ],
    ));

    if http {
        let can_save = !s.set_proxy_input.text.trim().is_empty() && !s.saving_proxy;
        let mut proxy_row = row()
            .w_full()
            .flex_wrap()
            .gap(8.0)
            .center_y()
            .child(
                TextInput::new(&s.set_proxy_input)
                    .placeholder("http://127.0.0.1:7890 或 127.0.0.1:7890")
                    .width(Some(360.0))
                    .text_style(TextStyle::new(14.0, 400.0).lh(18.0))
                    .on_edit(|s: &mut App| &mut s.set_proxy_input)
                    .on_submit(|s: &mut App, _tx: &mut Tx| s.save_proxy(None))
                    .build(k),
            );
        let save_btn = button(
            k,
            if s.saving_proxy { "校验中…" } else { "保存并启用" },
            None,
            BtnKind::Normal,
            false,
            |s: &mut App, _tx: &mut Tx| s.save_proxy(None),
        );
        proxy_row = proxy_row.child(dim_if(save_btn, !can_save));
        if !proxy.is_empty() {
            let clr = button(
                k,
                "清除",
                None,
                BtnKind::Ghost,
                false,
                |s: &mut App, _tx: &mut Tx| s.save_proxy(Some("")),
            );
            proxy_row = proxy_row.child(dim_if(clr, s.saving_proxy));
        }
        let mut body = vec![
            proxy_row,
            note(
                k,
                "只支持 http / https 代理，且必须带端口（如 127.0.0.1:7890）；保存时会校验，保存成功后自动启用 HTTP 代理。",
            ),
        ];
        if !proxy.is_empty() {
            body.push(rich_note(
                k,
                &format!("当前已保存：`{proxy}`"),
                k.c.text_faint,
                7.0,
            ));
        }
        c_el = c_el.child(field(k, "HTTP 代理地址", false, body));

        let mut pass_edit = s.set_proxy_pass.clone();
        pass_edit.set_secure(!s.set_show_proxy_pass);
        let mut pass_in = TextInput::new(&pass_edit)
            .placeholder("密码")
            .width(Some(160.0))
            .text_style(TextStyle::new(14.0, 400.0).lh(18.0))
            .on_edit(|s: &mut App| &mut s.set_proxy_pass)
            .on_submit(|s: &mut App, _tx: &mut Tx| s.save_proxy_auth());
        if !s.set_show_proxy_pass {
            pass_in = pass_in.secure();
        }
        let pass_row = row()
            .w_full()
            .center_y()
            .gap(4.0)
            .child(row().w(0.0).grow(1.0).min_w(0.0).child(pass_in.build(k)))
            .child(
                row()
                    .w(24.0)
                    .h(24.0)
                    .center_y()
                    .justify_center()
                    .radius(6.0)
                    .cursor(rune::Cursor::Pointer)
                    .hover_fill(crate::theme::tok::hover())
                    .label(if s.set_show_proxy_pass {
                        "隐藏密码"
                    } else {
                        "显示密码"
                    })
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.set_show_proxy_pass = !s.set_show_proxy_pass
                    })
                    .child(
                        icon(
                            if s.set_show_proxy_pass {
                                &EYE_OFF
                            } else {
                                &EYE
                            },
                            13.0,
                        )
                        .color(k.c.text_muted),
                    ),
            );

        let auth_disabled = s.saving_proxy_auth
            || (s.set_proxy_user.text.trim().is_empty()
                && s.settings.proxy_password.as_deref().unwrap_or("").is_empty());
        let mut auth_row = row()
            .w_full()
            .flex_wrap()
            .gap(8.0)
            .center_y()
            .child(
                TextInput::new(&s.set_proxy_user)
                    .placeholder("用户名")
                    .width(Some(170.0))
                    .text_style(TextStyle::new(14.0, 400.0).lh(18.0))
                    .on_edit(|s: &mut App| &mut s.set_proxy_user)
                    .on_submit(|s: &mut App, _tx: &mut Tx| s.save_proxy_auth())
                    .build(k),
            )
            .child(row().w(170.0).child(pass_row));
        let auth_btn = button(
            k,
            if s.saving_proxy_auth {
                "保存中…"
            } else {
                "保存"
            },
            None,
            BtnKind::Normal,
            false,
            |s: &mut App, _tx: &mut Tx| s.save_proxy_auth(),
        );
        auth_row = auth_row.child(dim_if(auth_btn, auth_disabled));
        if s.settings.proxy_username.is_some() {
            let cancel_btn = button(
                k,
                "取消认证",
                None,
                BtnKind::Ghost,
                false,
                |s: &mut App, _tx: &mut Tx| s.clear_proxy_auth(),
            );
            auth_row = auth_row.child(dim_if(cancel_btn, s.saving_proxy_auth));
        }
        c_el = c_el.child(field(
            k,
            "代理认证（可选）",
            false,
            vec![
                auth_row,
                note(
                    k,
                    "企业代理常见 HTTP Basic 认证；用户名和密码与地址一起明文存在本机 settings.json 里。",
                ),
            ],
        ));
    }

    let accel = s.set_accel;
    let accel_busy = s.saving_accel;
    let mut accel_body = vec![
        thread_group(
            k,
            &[("关闭", !accel), ("启用", accel)],
            !accel_busy,
            |s, i| s.pick_steam_accel(i == 1),
        ),
        note(
            k,
            "用于代理程序内与 Steam 相关的请求（社区、商店、工坊、Web API、图片与 MOD 下载）：启用后自动开启 IP 优选并从中获取 IP，Steam 相关请求优先经本机加速转发；不可用时回退到全局代理，全局代理未开启则回退到直连。程序内其他请求始终走全局代理，全局代理未开启则直连。",
        ),
    ];
    if accel {
        let status = if s.accel_running {
            let mut st = format!(
                "运行中：本程序代理 `127.0.0.1:{}`，覆盖 {} 个 Steam 域名；本次已转发 {} 个请求，失败 {} 个。",
                s.accel_port,
                ACCEL_DOMAINS.len(),
                s.accel_requests,
                s.accel_failures
            );
            let custom = s
                .settings
                .download_cdn_ip
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned);
            let using_ip = custom.or_else(|| s.cdn_cache.nodes.first().map(|n| n.ip.clone()));
            if let Some(ip) = using_ip {
                st.push_str(&format!("优选节点：`{ip}`。"));
            }
            st
        } else if accel_busy {
            "正在启动本机加速代理，无需管理员授权，稍等片刻。".to_owned()
        } else if mode_http && !proxy.is_empty() {
            "尚未运行，Steam 相关请求已回退到全局 HTTP 代理。".to_owned()
        } else {
            "尚未运行，Steam 相关请求已回退到直连。".to_owned()
        };
        accel_body.push(rich_note(k, &status, k.c.text_muted, 7.0));
        if let Some(err) = &s.accel_error {
            accel_body.push(rich_note(k, err, danger_text(), 7.0));
        }
        let mut faint_col = col()
            .w_full()
            .gap(0.0)
            .child(rich_note(
                k,
                "仅在本程序内部跑一个本机回环代理，只接管本程序的 Steam 请求；不改 hosts、不占 443、不装系统根证书、不需管理员授权，关闭或退出即恢复。",
                k.c.text_faint,
                7.0,
            ))
            .child(
                row()
                    .mt(4.0)
                    .child(link(
                        k,
                        &if s.accel_domains_open {
                            format!(
                                "收起已接管域名（{}）",
                                ACCEL_DOMAINS.len()
                            )
                        } else {
                            format!(
                                "已接管域名（{}）",
                                ACCEL_DOMAINS.len()
                            )
                        },
                        |s, _tx| s.accel_domains_open = !s.accel_domains_open,
                    )),
            );
        if s.accel_domains_open {
            let mut doms = col().w_full().mt(6.0).gap(4.0);
            for d in ACCEL_DOMAINS.iter() {
                doms = doms.child(
                    text((*d).to_owned())
                        .font(TextStyle::new(12.0, 400.0).lh(18.0))
                        .color(k.c.text_muted),
                );
            }
            faint_col = faint_col.child(doms);
        }
        accel_body.push(faint_col);
        if let Some(fp) = &s.accel_fingerprint {
            accel_body.push(rich_note(
                k,
                &format!("本地证书 SHA-256 指纹（仅本程序信任，不装入系统）：`{fp}`"),
                k.c.text_faint,
                7.0,
            ));
        }
    }
    c_el = c_el.child(field(k, "Steam 浏览加速", false, accel_body));

    if s_str(&s.settings.request_mode, "anonymous") == "anonymous" {
        c_el = c_el.child(field(
            k,
            "工坊浏览中转",
            false,
            vec![
                rich_note(
                    k,
                    "匿名模式下固定走内置中转 `https://queryfile.l4d2game.workers.dev`（代码在 `server-api/worker-query.js`）：密钥留在 Worker 的 Secret 里，不用自己申请 Steam Web API Key；同一组筛选的列表在边缘缓存 5 分钟，多人共用时不容易撞限流。",
                    k.c.text_faint,
                    0.0,
                ),
                rich_note(
                    k,
                    "中转地址不再单独设置：要用自己的 Key 直连 Steam，请在「访问模式」里切到「API 模式」。",
                    k.c.text_faint,
                    7.0,
                ),
            ],
        ));
    }
    c_el
}
fn sec_ip_optimize(s: &App, k: &Kit) -> El {
    let c = crate::theme::cur();
    let t_border_base = k.c.border_base;
    let on = s.set_ipopt;
    let badge = pill(
        if on { "已开启" } else { "已关闭" },
        if on { Tone::Ok } else { Tone::Neutral },
        k,
    );
    let mut c_el = card(k, 6, &CROSSHAIR, "IP 优选", Some(badge)).child(field(
        k,
        "",
        true,
        vec![switch_line(
            k,
            "启用 IP 优选",
            &["自动向阿里 / 腾讯 / 360 / Google 的 DoH 查 `cdn.steamusercontent.com` 的候选 IP（再用几组 ECS 问出别的片区的节点），在本机逐个测速（TCP 握手 + 一次真实 HTTPS 校验），留下最快的节点。Steam 浏览加速启用后会自动从这里获取 IP；下载出口选「IP 优选」时会钉住这里最快的节点。关闭时 Steam 浏览加速会一并关闭，下载出口若为「IP 优选」则切回「跟随网络设置」。"],
            on,
            |s| s.toggle_ip_optimize(!s.set_ipopt),
        )],
    ));
    if !on {
        return c_el;
    }

    let custom = s
        .settings
        .download_cdn_ip
        .as_deref()
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(str::to_owned);
    let cache = &s.cdn_cache;
    let nodes = &cache.nodes;
    let best = nodes.first();
    let current_ip = custom.clone().or_else(|| best.map(|n| n.ip.clone()));
    let egress_text = if let Some(ip) = &custom {
        format!("{ip} · 手动指定")
    } else if let Some(b) = best {
        match b.geo.as_deref().filter(|g| !g.is_empty()) {
            Some(geo) => format!("{} · {geo} · {} ms", b.ip, b.latency_ms),
            None => format!("{} · {} ms", b.ip, b.latency_ms),
        }
    } else {
        "还没测过速".to_owned()
    };
    let mut cur_line = format!("当前节点：`{egress_text}`");
    if !nodes.is_empty() && cache.measured_at > 0 {
        cur_line.push_str(&format!(
            " · 测速于 {}",
            format_relative(Some(cache.measured_at))
        ));
    }
    let mut using_parts: Vec<&str> = Vec::new();
    if s.set_accel && s.accel_running {
        using_parts.push("Steam 浏览加速");
    }
    if s_str(&s.settings.download_egress, "follow") == "cdn" {
        using_parts.push("下载出口「IP 优选」");
    }
    let using_text = using_parts.join("、");

    let bg = crate::theme::tok::panel2();
    let state_text = if s.cdn_busy {
        if s.cdn_message.is_empty() {
            "正在测速…".to_owned()
        } else {
            s.cdn_message.clone()
        }
    } else if let Some(e) = &s.cdn_error {
        e.clone()
    } else if nodes.is_empty() {
        "从未测速".to_owned()
    } else {
        format_relative(Some(cache.measured_at))
    };
    let state_err = !s.cdn_busy && s.cdn_error.is_some();
    let progress = s
        .cdn_progress
        .lock()
        .ok()
        .map(|g| g.percent.clamp(0.0, 100.0))
        .unwrap_or(0.0);

    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(12.0)
        .child(
            text(state_text)
                .font(TextStyle::new(12.5, 400.0).lh(19.0))
                .color(if state_err { danger_text() } else { c.text2 })
                .wrap(),
        )
        .child(dim_if(
            button(
                k,
                if s.cdn_busy { "停止测速" } else { "重新测速" },
                None,
                BtnKind::Ghost,
                true,
                |s: &mut App, _tx: &mut Tx| {
                    if s.cdn_busy {
                        s.cancel_cdn_measure();
                    } else {
                        s.start_cdn_measure();
                    }
                },
            ),
            s.cdn_cancelling,
        ));

    let mut box_el = col()
        .w_full()
        .mt(12.0)
        .px(14.0)
        .py(12.0)
        .gap(0.0)
        .radius(10.0)
        .border(1.0, t_border_base)
        .fill(bg)
        .child(head);

    if s.cdn_busy {
        let p = progress / 100.0;
        let mut bar = row()
            .w_full()
            .h(4.0)
            .mt(8.0)
            .mb(4.0)
            .radius(999.0)
            .fill(t_border_base);
        if p > 0.0 {
            bar = bar.child(
                row()
                    .h(4.0)
                    .grow(p)
                    .radius(999.0)
                    .fill(accent()),
            );
            if p < 1.0 {
                bar = bar.child(row().h(4.0).grow(1.0 - p));
            }
        }
        box_el = box_el.child(bar);
    }

    if nodes.is_empty() {
        box_el = box_el.child(note(
            k,
            "还没有测速结果。点「重新测速」跑一轮；开关打开后缓存过期时也会自动测。",
        ));
    } else {
        // 主线 .cdn-list：最多 216px 高，超出在框里滚（12 行左右），不把卡片撑长
        let mut list = col()
            .w_full()
            .mt(10.0)
            .gap(4.0)
            .max_h(216.0)
            .scroll(ScrollSpec { stick_bottom: false });
        for (i, n) in nodes.iter().enumerate() {
            let ip = n.ip.clone();
            let ip_copy = n.ip.clone();
            let is_custom = custom.as_deref() == Some(n.ip.as_str());
            let using = current_ip.as_deref() == Some(n.ip.as_str());
            let is_best = i == 0;
            let row_bg = if using {
                accent_soft()
            } else {
                crate::theme::tok::panel()
            };
            let r = row()
                .w_full()
                .center_y()
                .gap(10.0)
                .px(8.0)
                .py(5.0)
                .radius(7.0)
                .fill(row_bg)
                .border(
                    1.0,
                    if using || is_best {
                        crate::theme::tok::accent_ring()
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .child(
                    row()
                        .w(104.0)
                        .cursor(rune::Cursor::Pointer)
                        .label(format!("点击复制 {ip_copy}"))
                        .on_press(move |s: &mut App, tx: &mut Tx| {
                            tx.copy(ip_copy.clone());
                            s.toast(format!("已复制 {ip_copy}"));
                        })
                        .child(
                            text(n.ip.clone())
                                .font(TextStyle::new(12.5, 400.0).mono())
                                .color(if is_best { k.c.text_base } else { c.text2 }),
                        ),
                )
                .child(
                    row().w(62.0).child(
                        text(n.geo.clone().unwrap_or_default())
                            .font(TextStyle::new(12.0, 400.0))
                            .color(c.text2)
                            .truncate(),
                    ),
                )
                .child(
                    row().w(52.0).justify_end().child(
                        text(format!("{} ms", n.latency_ms))
                            .font(TextStyle::new(12.5, 400.0))
                            .color(c.text2),
                    ),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).justify_end().child(
                        text(n.source.clone().unwrap_or_default())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text3)
                            .truncate(),
                    ),
                );
            let tag_el: El = if using || is_best {
                row()
                    .px(6.0)
                    .py(1.0)
                    .center_y()
                    .radius(999.0)
                    .border(1.0, crate::theme::tok::accent_ring())
                    .child(
                        text(if using { "使用中" } else { "最快" }.to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(accent()),
                    )
            } else {
                el().w(0.0)
            };
            let r = if using || is_best {
                r.child(row().w(52.0).justify_end().child(tag_el))
            } else {
                r.child(row().w(52.0))
            };
            let spec_btn = row()
                .h(20.0)
                .px(7.0)
                .center_y()
                .radius(6.0)
                .border(
                    1.0,
                    if is_custom {
                        crate::theme::tok::accent_ring()
                    } else {
                        t_border_base
                    },
                )
                .fill(if is_custom {
                    accent_soft()
                } else {
                    crate::theme::tok::panel()
                })
                .hover_border(crate::theme::tok::accent_ring())
                .cursor(rune::Cursor::Pointer)
                .label(if is_custom {
                    "取消指定，回到自动选优".to_owned()
                } else {
                    format!("固定使用 {ip}")
                })
                .on_press(move |s: &mut App, _tx: &mut Tx| s.specify_cdn_ip(&ip))
                .child(
                    text(if is_custom { "取消" } else { "指定" }.to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(if is_custom { accent_text() } else { c.text2 }),
                );
            list = list.child(r.child(spec_btn));
        }
        box_el = box_el.child(list);
    }

    box_el = box_el
        .child(
            text("手动指定节点（可选）".to_owned())
                .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                .color(k.c.text_faint)
                .mt(14.0)
                .mb(6.0),
        )
        .child(
            row().w_full().child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    TextInput::new(&s.set_cdn_ip)
                        .placeholder("例如 203.0.113.10，留空 = 自动选优")
                        .width(None)
                        .text_style(TextStyle::new(12.0, 400.0).mono())
                        .on_edit(|s: &mut App| &mut s.set_cdn_ip)
                        .on_submit(|s: &mut App, _tx: &mut Tx| s.save_cdn_ip())
                        .on_blur(|s: &mut App, _tx: &mut Tx| s.save_cdn_ip())
                        .build(k),
                ),
            ),
        )
        .child(note(
            k,
            "不填就用测速最快的那一个；列表行尾的「指定」是同一个开关，点一次固定、再点一次取消。填了它就只用这一个 IP、不再自动测速——是「优选出来的也不好使」时的逃生口。内网 / 回环 / 非法地址会被自动清空，回到自动选优。",
        ));

    let mut notes = vec![rich_note(k, &cur_line, k.c.text_muted, 0.0)];
    if !using_text.is_empty() {
        notes.push(note(k, &format!("正在使用这里的优选 IP：{using_text}。")));
    }
    notes.push(box_el);
    c_el = c_el.child(field(k, "", false, notes));
    c_el
}
fn sec_netcheck(s: &App, k: &Kit) -> El {
    let c = crate::theme::cur();
    let t_border_strong = k.c.border_strong;
    let badge = if s.net_busy {
        pill("测试中", Tone::Neutral, k)
    } else if let Some(r) = &s.net_report {
        if r.failed > 0 {
            pill(&format!("{} 条不通", r.failed), Tone::Bad, k)
        } else {
            pill("全部连通", Tone::Ok, k)
        }
    } else {
        pill("未测试", Tone::Neutral, k)
    };

    let mut test_row = row()
        .w_full()
        .mt(8.0)
        .gap(10.0)
        .center_y()
        .child(dim_if(
            button(
                k,
                if s.net_busy {
                    "测试中…"
                } else if s.net_report.is_some() {
                    "重新测试"
                } else {
                    "开始测试"
                },
                Some(&REFRESH),
                BtnKind::Normal,
                false,
                |s: &mut App, _tx: &mut Tx| s.start_netcheck(),
            ),
            s.net_busy,
        ));
    if let Some(r) = &s.net_report {
        let parse = if let Some(p) = crate::diag::proxy_of(&s.settings) {
            format!("代理 {p}")
        } else if s.set_accel && s.accel_running {
            "Steam 浏览加速".to_owned()
        } else {
            "直连".to_owned()
        };
        let meta = format!(
            "下载 {} · 解析 {} · {} 通 · {} ms",
            r.egress, parse, r.passed, r.elapsed_ms
        );
        test_row = test_row.child(
            text(meta)
                .font(TextStyle::new(11.5, 400.0).mono())
                .color(c.text3),
        );
    }
    let mut body: Vec<El> = vec![
        note(
            k,
            "把程序实际会连的链路各探一次：工坊接口、浏览列表、网页标签、封面与下载、DNS 解析、服务器列表、在线更新。判定沿用程序自己的口径：拿到 HTTP 响应就算通（4xx / 5xx 只代表这次请求被服务端拒了，链路本身是通的）。",
        ),
        test_row,
    ];
    if let Some(e) = &s.net_error {
        body.push(note_colored(k, e, danger_text()));
    }
    if let Some(r) = &s.net_report {
        let t = crate::theme::cur();
        let mut list = col().w_full().mt(8.0).gap(0.0);
        for (i, it) in r.items.iter().enumerate() {
            let skip = it.state == crate::diag::CheckState::Skip;
            let dot_color = match it.state {
                crate::diag::CheckState::Ok => ok_text(),
                crate::diag::CheckState::Slow | crate::diag::CheckState::Warn => warn_text(),
                crate::diag::CheckState::Fail => danger_text(),
                crate::diag::CheckState::Skip => Color::TRANSPARENT,
            };
            let mut dot_el = row().w(7.0).h(7.0).mt(6.0).radius(999.0).fill(dot_color);
            if skip {
                dot_el = dot_el.border(1.5, t_border_strong);
            }
            let detail_color = if it.state == crate::diag::CheckState::Fail {
                danger_text()
            } else {
                t.text2
            };
            let line = row()
                .w_full()
                .items_baseline()
                .gap(8.0)
                .child(
                    text(it.label.to_owned())
                        .font(TextStyle::new(12.5, 500.0))
                        .color(t.text),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(it.target.clone())
                            .font(TextStyle::new(11.0, 400.0).mono())
                            .color(t.text3)
                            .truncate(),
                    ),
                );
            let detail_el = if it.latency_ms > 0 && !skip {
                let lat = format!("{} ms", it.latency_ms);
                let combined = format!("{}  {}", it.detail, lat);
                let end = combined.len();
                let start = end - lat.len();
                rune::rich(combined, vec![rune::Span::new(start, end).color(t.text3)])
            } else {
                text(it.detail.clone())
            };
            let detail_el = detail_el
                .font(TextStyle::new(11.5, 400.0).lh(17.825))
                .color(detail_color)
                .wrap()
                .mt(3.0);
            let mut body_col = col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(0.0)
                .child(line)
                .child(detail_el);
            if let Some(h) = it.hint {
                body_col = body_col.child(
                    text(h.to_owned())
                        .font(TextStyle::new(11.5, 400.0).lh(17.825))
                        .color(warn_text())
                        .wrap()
                        .mt(2.0),
                );
            }
            let mut row_el = row()
                .w_full()
                .items_start()
                .gap(10.0)
                .px(2.0)
                .py(9.0)
                .child(dot_el)
                .child(body_col);
            if skip {
                row_el = row_el.opacity(0.62);
            }
            if i + 1 < r.items.len() {
                row_el =
                    row_el.border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft());
            }
            list = list.child(row_el);
        }
        body.push(list);
    }

    card(k, 7, &LINK, "网络测试", Some(badge)).child(field(k, "", true, body))
}

fn sec_servers(s: &App, k: &Kit) -> El {
    let via = s_bool(s.settings.server_via_proxy, false);
    let badge = pill(
        if via { "经代理" } else { "直连" },
        if via { Tone::Ok } else { Tone::Neutral },
        k,
    );
    card(k, 8, &SERVERS, "服务器搜索", Some(badge)).child(field(
        k,
        "",
        true,
        vec![switch_line(
            k,
            "搜服务器走代理",
            &["匿名模式列表来自自建中转（Key 在 Worker 那边）；API 模式直连 Steam。本地打不开这些域名时打开它，请求改走上面填写的 HTTP 代理地址（需在「全局代理」里选择「HTTP 代理」；选「无代理」时此项不生效）。"],
            via,
            |s| flip(&mut s.settings.server_via_proxy, false),
        )],
    ))
}

/// 「更新线路」列表中的一行（对齐主线 `.ul-item` radio 行）。
fn update_line_row(
    k: &Kit,
    active: bool,
    name: &str,
    desc: &str,
    state: &str,
    tone: Option<Tone>,
    id: Option<String>,
) -> El {
    let key = format!(
        "ul-{}",
        id.as_deref().unwrap_or("hint")
    );
    let c = &k.c;
    let mut radio = el()
        .size(14.0, 14.0)
        .radius(999.0)
        .border(1.5, if active { accent() } else { c.border_strong });
    if active {
        radio = radio.child(
            el()
                .size(6.0, 6.0)
                .radius(999.0)
                .fill(accent()),
        );
    }
    let mut row_el = row()
        .key(key)
        .w_full()
        .gap(10.0)
        .px(12.0)
        .py(8.0)
        .radius(10.0)
        .border(1.0, if active { accent_line() } else { c.border_base })
        .fill(if active { accent_soft() } else { crate::theme::tok::panel2() })
        .hover_border(c.border_strong)
        .cursor(rune::Cursor::Pointer)
        .center_y()
        .child(radio)
        .child(
            col().w(0.0).grow(1.0).min_w(0.0).gap(2.0).child(
                text(name.to_owned())
                    .font(TextStyle::new(12.5, 600.0))
                    .color(if active { accent_text() } else { c.text_base })
                    .truncate(),
            ).child(
                text(desc.to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_faint)
                    .truncate(),
            ),
        );
    if let Some(tone) = tone {
        row_el = row_el.child(pill(state, tone, k));
    }
    if let Some(id) = id {
        row_el = row_el.on_press(move |s: &mut App, _tx: &mut Tx| s.pick_update_line(id.clone()));
    }
    row_el
}

fn sec_update(s: &App, k: &Kit) -> El {
    let channel = s_str(&s.settings.update_channel, "stable");
    let auto = s_bool(s.settings.auto_check_update, true);
    let badge = pill(
        if auto { "自动检查" } else { "手动检查" },
        if auto { Tone::Ok } else { Tone::Neutral },
        k,
    );
    let hint = if channel == "beta" {
        "能更早拿到修好的问题，但可能有新坑；版本号会带 -beta 后缀，方便和正式版区分。"
    } else {
        "只收正式发布：新功能先在测试版里放一阵，确认没大问题再进这里。"
    };

    let mut url_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                TextInput::new(&s.set_update_url)
                    .placeholder("留空使用默认地址")
                    .width(None)
                    .text_style(TextStyle::new(14.0, 400.0).lh(18.0))
                    .on_edit(|s: &mut App| &mut s.set_update_url)
                    .on_focus_change(|s: &mut App, focused: bool, _tx: &mut Tx| {
                        if focused {
                            s.set_url_edited = true;
                        }
                    })
                    .on_submit(|s: &mut App, _tx: &mut Tx| s.save_update_url())
                    .build(k),
            ),
        );
    let save_url = dim_if(
        button(
            k,
            "保存",
            None,
            BtnKind::Normal,
            true,
            |s: &mut App, _tx: &mut Tx| s.save_update_url(),
        ),
        !s.set_url_edited,
    );
    url_row = url_row.child(save_url);

    let current_ver = format!("v{}", crate::theme::VERSION);
    let mut manual_row = row().gap(8.0).center_y().child(dim_if(
        button(
            k,
            if s.app_update_busy {
                "检查中…"
            } else {
                "检查更新"
            },
            Some(&REFRESH),
            BtnKind::Normal,
            true,
            |s: &mut App, _tx: &mut Tx| s.start_app_update_check(),
        ),
        s.app_update_busy,
    ));
    let mut check_err: Option<String> = None;
    match &s.app_update_result {
        Some(Ok(uc)) if uc.newer => {
            manual_row = manual_row.child(button(
                k,
                &format!("有新版本 v{}", uc.latest),
                None,
                BtnKind::Primary,
                true,
                |s: &mut App, _tx: &mut Tx| s.update_info_open = true,
            ));
        }
        Some(Ok(uc)) => {
            manual_row = manual_row.child(
                text(format!("已是最新（{}）", uc.current))
                    .font(TextStyle::new(11.5, 400.0).lh(18.4))
                    .color(k.c.text_muted),
            );
        }
        Some(Err(e)) => {
            check_err = Some(e.clone());
        }
        None => {}
    }

    let mut manual_body = vec![
        manual_row,
        note(
            k,
            &format!(
                "查到的版本会跟当前 {current_ver} 比较（这一栏是手上这版程序，不随频道变）；「测试版」频道里的版本号带 `-beta` 后缀。"
            ),
        ),
    ];
    if let Some(err) = check_err {
        manual_body.push(note_warn(k, &format!("上次检查没成功：{err}")));
    } else if let Some(at) = s.settings.update_last_check {
        manual_body.push(note_colored(
            k,
            &format!("上次检查：{}", format_checked_at(at)),
            k.c.text_faint,
        ));
    }

    card(k, 9, &UPDATE, "在线更新", Some(badge))
        .child(field(
            k,
            "接收哪个频道的更新",
            true,
            vec![
                thread_group(
                    k,
                    &[("稳定版", channel != "beta"), ("测试版", channel == "beta")],
                    true,
                    |s, i| s.pick_update_channel(if i == 0 { "stable" } else { "beta" }),
                ),
                note(k, hint),
            ],
        ))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "启动时自动检查更新",
                &["打开后每次启动静默查一次：有新版本才弹窗，没新版本或断网都一声不吭。"],
                auto,
                |s| s.toggle_auto_check_update(!s_bool(s.settings.auto_check_update, true)),
            )],
        ))
        .child(field(k, "手动检查", false, manual_body))
        .child(field(
            k,
            "更新地址（latest.json）",
            false,
            vec![
                url_row,
                note(k, "填 latest.json 的完整地址（支持 http / https）。留空就用内置默认地址（GitHub 原始线路，连不上时按下面「更新线路」的顺序自动回退中转）。"),
            ],
        ))
        .child(field(k, "更新线路", false, update_lines_body(s, k)))
}

/// 更新线路列表：自动选择 + 逐条实测可用性（对齐主线 `SettingsView.vue`）。
fn update_lines_body(s: &App, k: &Kit) -> Vec<El> {
    let picked = crate::diag::update_line(&s.settings).unwrap_or_default();
    let head = row()
        .key("ul-head")
        .w_full()
        .gap(10.0)
        .center_y()
        .mb(8.0)
        .child(
            text("更新线路".to_owned())
                .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                .color(k.c.text_faint),
        )
        .child(
            row().w(0.0).grow(1.0).min_w(0.0),
        )
        .child(dim_if(
            button(
                k,
                if s.update_lines_busy {
                    "测试中…"
                } else {
                    "重新测试"
                },
                Some(&REFRESH),
                BtnKind::Normal,
                true,
                |s: &mut App, _tx: &mut Tx| s.start_update_lines_probe(),
            ),
            s.update_lines_busy,
        ));
    let mut body = vec![head];
    let mut lines = vec![update_line_row(
        k,
        picked.is_empty(),
        "自动选择",
        "按列表顺序逐条尝试：GitHub 原始线路 → 各中转 → jsDelivr，哪条通用哪条，失败自动换下一条",
        "默认",
        Some(Tone::Neutral),
        Some(String::new()),
    )];
    for l in &s.update_lines {
        let active = picked == l.id;
        let state = if l.ok {
            format!("可用 · {} ms", l.ms)
        } else {
            "不可用".to_owned()
        };
        let desc = if l.ok {
            l.url.clone()
        } else {
            l.error.clone().unwrap_or_else(|| l.url.clone())
        };
        lines.push(update_line_row(
            k,
            active,
            &l.label,
            &desc,
            &state,
            Some(if l.ok { Tone::Ok } else { Tone::Bad }),
            Some(l.id.clone()),
        ));
    }
    if s.update_lines.is_empty() {
        lines.push(
            row()
                .w_full()
                .px(2.0)
                .py(8.0)
                .child(
                    text(if s.update_lines_busy {
                        "正在逐条测试线路…"
                    } else {
                        "还没测过，点右上角「重新测试」看看各条线路通不通。"
                    })
                    .font(TextStyle::new(12.0, 400.0))
                    .color(k.c.text_faint),
                ),
        );
    }
    body.push(col().key("ul-list").w_full().gap(6.0).children(lines));
    if let Some(probe) = s.update_lines.iter().find(|l| l.id == picked && !l.ok) {
        body.push(note_warn(
            k,
            &format!(
                "手动指定的线路现在不可用（{}）：检查更新和下载都会失败，可以点「重新测试」或切回自动选择。",
                probe.error.as_deref().unwrap_or("请求失败")
            ),
        ));
    }
    body.push(note(k, "每行的状态是刚刚逐个请求 latest.json 实测出来的（耗时以本机为准）。手动点选某条后，检查更新和下载安装包都只走这一条；选「自动选择」则按顺序逐条尝试、失败自动回退。jsDelivr 只能取清单文件，下载安装包时会自动改用其它线路。"));
    body
}

fn sec_debug(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let dbg = s_bool(s.settings.debug_mode, false);
    let fps = s_bool(s.settings.show_fps, false);
    let exp = s_bool(s.settings.experimental_features, true);
    let badge = pill(
        if dbg { "已开启" } else { "已关闭" },
        if dbg { Tone::Ok } else { Tone::Neutral },
        k,
    );

    let shortcut = s
        .settings
        .debug_shortcut
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("Ctrl+F12")
        .to_owned();
    let recording = s.recording_shortcut;
    let key_label = if recording {
        if s.record_hint.is_empty() {
            "请按下组合键…".to_owned()
        } else {
            s.record_hint.clone()
        }
    } else {
        shortcut.clone()
    };
    let key_btn = row()
        .min_w(150.0)
        .h(34.0)
        .px(14.0)
        .center_y()
        .radius(6.0)
        .border(
            1.0,
            if recording {
                accent_line()
            } else {
                c.border_strong
            },
        )
        .fill(if recording {
            accent_soft()
        } else {
            crate::theme::tok::panel()
        })
        .hover_border(crate::theme::tok::accent_line())
        .cursor(rune::Cursor::Pointer)
        .label(if recording {
            "按 Esc 取消录制"
        } else {
            "点一下，再按下新的组合键"
        })
        .on_press(|s: &mut App, _tx: &mut Tx| {
            if s.recording_shortcut {
                s.recording_shortcut = false;
                s.record_hint.clear();
            } else {
                s.recording_shortcut = true;
                s.record_hint.clear();
            }
        })
        .child(
            text(key_label)
                .font(TextStyle::new(12.5, 500.0).mono().tracking(0.3))
                .color(if recording {
                    accent_text()
                } else {
                    c.text_base
                }),
        );

    card(k, 10, &BUG, "调试模式", Some(badge))
        .child(field(
            k,
            "",
            true,
            vec![switch_line(
                k,
                "打开后台日志窗口",
                &["开启后会额外弹出一个窗口，实时打印后端在做什么：工坊解析、代理选择、下载分块、扫描结果、写 addonlist 的每一步，以及前端每次调用命令的耗时和错误原因。排查问题时把它开着，比翻终端快得多；关掉窗口就等于关闭调试模式。"],
                dbg,
                |s| flip(&mut s.settings.debug_mode, false),
            )],
        ))
        .child(field(
            k,
            "打开 / 关闭日志窗口的快捷键",
            false,
            vec![
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(key_btn)
                    .child(button(
                        k,
                        "恢复默认",
                        None,
                        BtnKind::Ghost,
                        true,
                        |s: &mut App, _tx: &mut Tx| {
                            s.settings.debug_shortcut = Some("Ctrl+F12".to_owned());
                            s.recording_shortcut = false;
                            s.record_hint.clear();
                            s.toast("快捷键已恢复默认 Ctrl+F12");
                        },
                    )),
                rich_note(
                    k,
                    "默认 `Ctrl+F12`。只在程序窗口处于最前（有焦点）时生效，不会抢游戏或其它软件里的按键。",
                    k.c.text_faint,
                    7.0,
                ),
            ],
        ))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "性能检测",
                &["标题栏左侧常驻帧率（带最近 6 秒折线）、本程序占用的 CPU、内存与 GPU。翻长列表、切主题、开抽屉时掉不掉帧、吃多少资源，一眼就能看出来。平时不必一直开着——截图、录屏时它也会一起被拍进去。"],
                fps,
                |s| flip(&mut s.settings.show_fps, false),
            )],
        ))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "实验性功能",
                &["工具箱里的「游戏路径」和「人物资源」两页还在迭代，先收在这个开关后面。开启时工具箱会显示这两页；关闭后两个页签直接从工具箱隐藏，也不会再去扫描官方游戏目录建索引。当前停在隐藏页时会退回工具箱的第一个页签。"],
                exp,
                |s| flip(&mut s.settings.experimental_features, true),
            )],
        ))
}

fn sec_download(s: &App, k: &Kit) -> El {
    let threads = s_u32(s.settings.download_threads, 4);
    let badge = if threads > 1 {
        pill(&format!("{threads} 线程"), Tone::Ok, k)
    } else {
        pill("单线程", Tone::Neutral, k)
    };

    let thread_opts: Vec<(&str, bool)> = [1u32, 2, 4, 8, 16]
        .iter()
        .map(|&n| {
            let l: &'static str = match n {
                1 => "单线程",
                2 => "2 线程",
                4 => "4 线程",
                8 => "8 线程",
                _ => "16 线程",
            };
            (l, threads == n)
        })
        .collect();

    let strategy = s_str(&s.settings.download_strategy, "queue");
    let block = s.settings.download_block_mb.unwrap_or(8) as u32;
    let block_enabled = strategy == "queue";
    let block_opts: Vec<(String, bool)> = [1u32, 2, 4, 8, 16]
        .iter()
        .map(|&n| (format!("{n} MB"), block == n))
        .collect();
    let block_refs: Vec<(&str, bool)> = block_opts
        .iter()
        .map(|(l, a)| (l.as_str(), *a))
        .collect();

    let conc = s_u32(s.settings.max_concurrent_downloads, 2);
    let conc_opts: Vec<(String, bool)> = [1u32, 2, 3, 4, 5]
        .iter()
        .map(|&n| (format!("{n} 个"), conc == n))
        .collect();
    let conc_refs: Vec<(&str, bool)> = conc_opts
        .iter()
        .map(|(l, a)| (l.as_str(), *a))
        .collect();

    let egress = s_str(&s.settings.download_egress, "follow");
    let verify = s_bool(s.settings.verify_downloads, true);
    let notify = s_bool(s.settings.notifications, true);
    let auto_enable = s_bool(s.settings.auto_enable_after_download, false);
    let keep_old = s_bool(s.settings.keep_old_version_on_update, true);

    let proxy = s.settings.proxy.clone().unwrap_or_default();
    let proxy_mode_http = s_str(&s.settings.proxy_mode, "none") == "http";
    let accel_on = s.set_accel;
    let custom_ip = s
        .settings
        .download_cdn_ip
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned);
    let using_ip = custom_ip.or_else(|| s.cdn_cache.nodes.first().map(|n| n.ip.clone()));
    let egress_text = if egress == "cdn" {
        match using_ip {
            Some(ip) => format!("IP 优选 · 节点 {ip}"),
            None => "IP 优选（按系统 DNS）".to_owned(),
        }
    } else if egress == "direct" {
        "直连（不走代理与 Steam 浏览加速）".to_owned()
    } else if egress == "proxy" {
        if !proxy.is_empty() {
            format!("代理（固定走 {proxy}）")
        } else {
            "代理（未填写 HTTP 代理地址，按直连处理）".to_owned()
        }
    } else if accel_on && s.accel_running {
        if proxy_mode_http && !proxy.is_empty() {
            format!("跟随网络设置 · 经 Steam 浏览加速（不可用时回退 HTTP 代理 {proxy}）")
        } else {
            "跟随网络设置 · 经 Steam 浏览加速".to_owned()
        }
    } else if accel_on {
        if proxy_mode_http && !proxy.is_empty() {
            format!("跟随网络设置 · Steam 浏览加速未运行（回退 HTTP 代理 {proxy}）")
        } else {
            "跟随网络设置 · Steam 浏览加速未运行（回退直连）".to_owned()
        }
    } else if proxy_mode_http {
        if !proxy.is_empty() {
            format!("跟随网络设置 · 经 HTTP 代理 {proxy}")
        } else {
            "跟随网络设置 · HTTP 代理未配置（直连）".to_owned()
        }
    } else {
        "跟随网络设置 · 直连".to_owned()
    };

    let egress_current = row()
        .w_full()
        .flex_wrap()
        .gap(6.0)
        .center_y()
        .child(
            text("当前出口：".to_owned())
                .font(TextStyle::new(11.5, 400.0).lh(18.4))
                .color(k.c.text_faint),
        )
        .child(
            text(egress_text.clone())
                .font(TextStyle::new(11.5, 400.0).mono().lh(18.4))
                .color(k.c.text_faint),
        )
        .child(link(k, "去设置 IP 优选", |s, tx| {
            s.set_sec = 6;
            tx.scroll_into_view("set-sec-6");
        }));

    card(k, 11, &DOWNLOAD, "工坊下载", Some(badge))
        .child(field(
            k,
            "并发连接数",
            true,
            vec![
                thread_group(k, &thread_opts, true, |s, i| {
                    s.settings.download_threads = Some([1u32, 2, 4, 8, 16][i.min(4)]);
                }),
                rich_note(
                    k,
                    "文件走 Steam CDN 直链（`cdn.steamusercontent.com`，详情接口直接给 `file_url`），匿名可下，不需要 SteamCMD、不用登录 Steam；下载按 `Range` 分块并发，游戏缓存里已有这份内容时直接本地复制。",
                    k.c.text_faint,
                    7.0,
                ),
                note(
                    k,
                    "实测 4 线程比单线程快 2~3 倍（9 MB 从 30s 降到 12s）；8 线程以上在部分网络下反而更慢。网络不稳或经常断流时，调成单线程更省心。",
                ),
            ],
        ))
        .child(field(
            k,
            "分片方式",
            false,
            vec![
                strategy_group(
                    k,
                    &[
                        ("小块队列", "下完一块再取下一块", strategy == "queue"),
                        ("按线程均分", "一人一段下到底", strategy != "queue"),
                    ],
                    |s, i| {
                        s.set_strategy = i;
                        s.settings.download_strategy =
                            Some(if i == 0 { "queue" } else { "segmented" }.to_owned());
                    },
                ),
                rich_note(
                    k,
                    "**小块队列**：把文件切成 16 MB 以内的小块排队，谁下完一块谁取下一块。各连接快慢不一时（Steam CDN 常见）不会互相等，整体速度最稳，默认选它。",
                    k.c.text_faint,
                    7.0,
                ),
                rich_note(
                    k,
                    "**按线程均分**：开始时就按线程数把文件切成几段，一人一段下到底。界面上每段正好一条线程，续传最直观；但只要有一段分到的连接慢，其它线程下完就只能干等。",
                    k.c.text_faint,
                    4.0,
                ),
            ],
        ))
        .child(field(
            k,
            "小块大小",
            false,
            vec![
                thread_group(k, &block_refs, block_enabled, |s, i| {
                    let v = [1u32, 2, 4, 8, 16][i.min(4)];
                    s.set_block_mb = v;
                    s.settings.download_block_mb = Some(v as u64);
                }),
                note(
                    k,
                    "小块队列每取一块下一次，块越小越不容易被一条慢连接拖住，但每块都要单独握手。默认 8 MB。改完只影响之后开始的任务，正在跑的那条要「重试」才按新大小切。",
                ),
            ],
        ))
        .child(field(
            k,
            "同时下载任务数",
            false,
            vec![
                thread_group(k, &conc_refs, true, |s, i| {
                    s.settings.max_concurrent_downloads = Some([1u32, 2, 3, 4, 5][i.min(4)]);
                }),
                note(
                    k,
                    "队列里同时跑几条任务。每条任务自己还会开上面那几路连接，所以这个值管的是「几个 MOD 一起下」：一次订阅一堆小 MOD 时调高更省事，下大文件时调回 1~2 更稳。",
                ),
            ],
        ))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "下载后校验",
                &["下完先核对文件大小和 VPK 结构，再算一遍 SHA1，跟下载直链里带的 SHA1 比对（Steam CDN 路径末尾那串 40 位十六进制就是文件指纹）。指纹对不上就删掉文件并报错，不会留一个坏 MOD 在库里；这份 sha1 顺手存进 meta.json，合集详情里能直接看到。拿不到直链指纹时（比如从游戏缓存复制）退回比对 VPK 目录树里的 CRC32。关掉只保留体积和 VPK 魔数检查，校验更快但抓不出内容损坏。"],
                verify,
                |s| flip(&mut s.settings.verify_downloads, true),
            )],
        ))
        .child(field(
            k,
            "下载出口",
            false,
            vec![
                thread_group(
                    k,
                    &[
                        ("跟随网络设置", egress == "follow"),
                        ("直连", egress == "direct"),
                        ("代理", egress == "proxy"),
                        ("IP 优选", egress == "cdn"),
                    ],
                    true,
                    |s, i| s.set_download_egress(["follow", "direct", "proxy", "cdn"][i.min(3)]),
                ),
                rich_note(
                    k,
                    "拉取 MOD 文件（`cdn.steamusercontent.com`）的出口，四选一：**跟随网络设置**（加速 → 全局代理 → 直连）、**直连**、**代理**（固定走已保存的 HTTP 代理，未填则直连）、**IP 优选**（直连并钉住最快的 CDN 节点，节点在「IP 优选」卡片维护）。其他请求不受这里影响；切换后排队与下载中的任务都按新出口走。",
                    k.c.text_faint,
                    7.0,
                ),
                egress_current,
            ],
        ))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "下载提醒",
                &["任务开始、完成、失败时在桌面右下角弹一条提醒，显示 MOD 标题和状态。提醒是独立的小窗口，主窗口最小化或被浏览器挡住时也看得见，不抢键盘焦点。一次订阅一堆 MOD 时嫌吵就关掉，进度在「下载」页里照样能看。"],
                notify,
                |s| flip(&mut s.settings.notifications, true),
            )],
        ))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "下载完成后自动启用",
                &["MOD 下载入库之后自动启用：按「安装到游戏的方式」放进 addons，并写进 addonlist.txt，省掉回列表里一个个勾。只处理这次下载的那几个文件，库里其它禁用的 MOD 不会被顺手打开；游戏库（把 addons 目录本身当库）只改 addonlist.txt，不搬文件。还没设置游戏目录时启用会失败，后台日志与桌面提醒会说明原因，下载本身不受影响。"],
                auto_enable,
                |s| flip(&mut s.settings.auto_enable_after_download, false),
            )],
        ))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "下载 / 更新 MOD 时保留旧版本",
                &["检查更新或手动下载同一 MOD 时，旧版会改名为 <id>_v1.vpk 留在库里，默认禁用，方便回退。关闭后新版直接覆盖旧版，不再保留旧副本。只影响之后加入队列的任务，已经排队的任务不回头改。"],
                keep_old,
                |s| flip(&mut s.settings.keep_old_version_on_update, true),
            )],
        ))
}

fn sec_net(s: &App, k: &Kit) -> El {
    let t = crate::theme::cur();
    let c = &k.c;
    let range = s.set_net_range;
    let metered = s_bool(s.settings.metered_guard, false);
    let bucket = |idx: usize| -> (u64, u64) {
        match s.net_snapshot.as_ref() {
            Some(sn) => {
                let b = match range {
                    0 => &sn.session[idx],
                    1 => &sn.today[idx],
                    _ => &sn.total[idx],
                };
                (b.bytes, b.requests)
            }
            None => (0, 0),
        }
    };
    const KINDS: [(&str, &str, &str); 7] = [
        ("download", "MOD 下载", "MOD 本体从 Steam CDN 下载的字节"),
        (
            "workshop",
            "工坊解析",
            "工坊接口与页面：详情、搜索、作者、合集",
        ),
        ("image", "图片", "封面、截图、简介里的外链图"),
        ("update", "更新检查", "检查新版本、下载安装包"),
        ("probe", "测速探测", "CDN 节点测速、DoH 查询、连通性探测"),
        ("servers", "服务器列表", "服务器列表与详情"),
        ("other", "其它", "没归到上面几类的请求"),
    ];
    let mut rows_data: Vec<(&str, &str, &str, u64, u64)> = KINDS
        .iter()
        .enumerate()
        .map(|(i, (key, label, hint))| {
            let (b, r) = bucket(i);
            (*key, *label, *hint, b, r)
        })
        .collect();
    rows_data.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(b.0)));
    let total_b: u64 = rows_data.iter().map(|r| r.3).sum();
    let total_r: u64 = rows_data.iter().map(|r| r.4).sum();

    let cost = &s.net_cost;
    let cost_text = if let Some(err) = &cost.error {
        err.clone()
    } else {
        let name = if cost.network.is_empty() {
            "未知网络"
        } else {
            &cost.network
        };
        if !cost.connected {
            format!("{name} · 未联网")
        } else if cost.metered {
            format!("{name} · 计费网络{}", if cost.wwan { "（蜂窝）" } else { "" })
        } else {
            format!("{name} · 不计费")
        }
    };
    let cost_color = if cost.metered && cost.error.is_none() {
        warn_text()
    } else if cost.error.is_some() {
        danger_text()
    } else {
        c.text_faint
    };

    let metered_line = row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(0.0)
                .child(
                    text("节流模式".to_owned())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(c.text_base),
                )
                .child(
                    text("开着的时候，如果当前网络被系统标记为「按流量计费」（或者走的是蜂窝网络），点下载会先弹窗说明大概要花多少流量，确认了才入队。同一网络在本次运行内只提醒一次，换网络会重新提醒。".to_owned())
                        .font(TextStyle::new(11.5, 400.0).lh(18.4))
                        .color(c.text_faint)
                        .wrap()
                        .mt(6.0),
                )
                .child(
                    text(format!("现在：{cost_text}"))
                        .font(TextStyle::new(11.5, 400.0).lh(18.4))
                        .color(cost_color)
                        .wrap()
                        .mt(4.0),
                ),
        )
        .child(toggle_switch(metered, move |s: &mut App, _tx: &mut Tx| {
            flip(&mut s.settings.metered_guard, false)
        }));

    let mut ranges = row()
        .gap(2.0)
        .px(2.0)
        .py(2.0)
        .radius(8.0)
        .border(1.0, k.c.border_base)
        .fill(t.panel2);
    for (i, label) in ["本次运行", "今天", "累计"].iter().enumerate() {
        let active = range == i;
        ranges = ranges.child(
            row()
                .px(9.0)
                .py(3.0)
                .radius(6.0)
                .fill(if active { t.panel } else { Color::TRANSPARENT })
                .hover_fill(if active { t.panel } else { t.hover })
                .cursor(rune::Cursor::Pointer)
                .label(*label)
                .on_press(move |s: &mut App, _tx: &mut Tx| s.set_net_range = i)
                .child(
                    text(*label)
                        .font(TextStyle::new(12.0, 400.0))
                        .color(if active { t.text } else { t.text2 }),
                ),
        );
    }
    let head = row()
        .w_full()
        .center_y()
        .gap(10.0)
        .child(
            text("流量统计".to_owned())
                .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                .color(c.text_faint),
        )
        .child(ranges)
        .child(row().h(1.0).grow(1.0))
        .child(button(
            k,
            "清零",
            None,
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| s.open_traffic_reset_confirm(),
        ));

    // 主线 .net-bars：margin-top 10 / padding-top 12 / 顶部一条 --line-soft 发丝线
    let mut bars = col()
        .w_full()
        .pt(12.0)
        .mt(10.0)
        .gap(6.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::line_soft());
    for (_key, name, hint, bytes, reqs) in rows_data {
        let share = if total_b > 0 {
            (bytes as f32 / total_b as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut bar = row()
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .h(6.0)
            .radius(999.0)
            .fill(k.c.border_base);
        if share > 0.0 {
            bar = bar.child(
                row()
                    .h(6.0)
                    .grow(share)
                    .radius(999.0)
                    .fill(accent()),
            );
            if share < 1.0 {
                bar = bar.child(row().h(6.0).grow(1.0 - share));
            }
        }
        bars = bars.child(
            row()
                .w_full()
                .center_y()
                .gap(10.0)
                .child(
                    row().w(92.0).child(
                        text(name.to_owned())
                            .font(TextStyle::new(12.5, 400.0))
                            .color(c.text_base)
                            .label(hint.to_owned()),
                    ),
                )
                .child(bar)
                .child(
                    row().w(78.0).justify_end().child(
                        text(crate::theme::fmt_size(bytes))
                            .font(TextStyle::new(12.5, 500.0))
                            .color(c.text_base),
                    ),
                )
                .child(
                    row().w(52.0).justify_end().child(
                        text(format!("{reqs} 次"))
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint),
                    ),
                ),
        );
    }

    let mut foot = format!(
        "只统计本程序自己发出的请求，算的是下行字节（请求头那几百字节不计）。界面渲染用的本地资源不经过网络，不在其中。"
    );
    if let Some(e) = &s.net_error {
        foot.push_str(&format!(" · 读取失败：{e}"));
    }

    card(k, 12, &PROXY, "网络与流量", Some(pill(&crate::theme::fmt_size(total_b), Tone::Neutral, k)))
        .child(field(k, "", true, vec![metered_line]))
        .child(field(
            k,
            "",
            false,
            vec![
                head,
                row()
                    .w_full()
                    .items_baseline()
                    .gap(8.0)
                    .mt(12.0)
                    .mb(4.0)
                    .child(
                        text(crate::theme::fmt_size(total_b))
                            .font(TextStyle::new(20.0, 700.0))
                            .color(c.text_base),
                    )
                    .child(
                        text(format!("{total_r} 次请求"))
                            .font(TextStyle::new(12.0, 400.0))
                            .color(c.text_muted),
                    ),
                bars,
                note(k, &foot),
            ],
        ))
}
fn sec_ext(s: &App, k: &Kit) -> El {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "—".to_owned());
    let (registered, matches, _cmd) = &s.deeplink_status;
    let registered = *registered;
    let ready = *matches;
    let badge = if ready {
        pill("已启用", Tone::Ok, k)
    } else {
        pill("未启用", Tone::Neutral, k)
    };
    let (proto_text, proto_color) = if !registered {
        ("未注册 saferoom://".to_owned(), k.c.text_muted)
    } else if ready {
        ("已注册".to_owned(), k.c.text_muted)
    } else {
        ("已注册，但未指向当前程序".to_owned(), warn_text())
    };
    let register_label = if registered { "重新注册" } else { "立即注册" };
    let reg_btn = row()
        .h(28.0)
        .px(10.0)
        .center_y()
        .gap(6.0)
        .radius(8.0)
        .border(1.0, k.c.border_base)
        .fill(crate::theme::tok::panel2())
        .hover_fill(crate::theme::tok::panel3())
        .hover_border(k.c.border_strong)
        .cursor(rune::Cursor::Pointer)
        .label(register_label.to_owned())
        .on_press(|s: &mut App, _tx: &mut Tx| {
            if !s.saving_deeplink {
                s.register_deeplink();
            }
        })
        .child(icon(&REFRESH, 12.0).color(k.c.text_muted))
        .child(
            text(register_label.to_owned())
                .font(TextStyle::new(12.0, 500.0))
                .color(k.c.text_base),
        );
    let action = dim_if(reg_btn, s.saving_deeplink);
    let tip = row()
        .w_full()
        .items_start()
        .gap(8.0)
        .mt(14.0)
        .px(12.0)
        .py(10.0)
        .radius(9.0)
        .fill(accent_soft())
        .border(1.0, accent_line())
        .child(icon(&INFO, 14.0).color(accent_text()))
        .child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                // row 的子元素按内容定宽，不给 w_full 的话 rich 文本会撑成一行并溢出提示框
                rich_line(
                    k,
                    "装上配套浏览器扩展后，Steam 创意工坊的物品页会多出一个「使用SAFEROOM下载」按钮，点它就通过 `saferoom://item/<物品ID>` 把链接交给本程序；合集页的按钮走 `saferoom://list/<合集ID>`，本程序会把合集里的物品整包加进队列。首次点击浏览器会问「是否打开 SafeRoom」，勾选始终允许即可。",
                    11.5,
                    18.975,
                    400.0,
                    400.0,
                    accent_text(),
                )
                .w_full(),
            ),
        );

    card(k, 13, &LINK, "浏览器扩展联动", Some(badge))
        .child(field(
            k,
            "",
            true,
            vec![
                info_row_mono(k, "当前程序", &exe, None, false),
                info_row_c(k, "协议注册", &proto_text, proto_color, false, Some(action), true),
                tip,
            ],
        ))
}
fn sec_gamedir(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let loc = s
        .settings
        .game_dir()
        .and_then(|d| crate::data::validate_game_dir(std::path::Path::new(&d)));
    let dir = loc.as_ref().map(|l| l.game_dir.clone());
    let located = dir.is_some();
    let badge = if located {
        pill("已定位", Tone::Ok, k)
    } else {
        pill("未定位", Tone::Bad, k)
    };
    let addons = loc.as_ref().map(|l| std::path::PathBuf::from(&l.addons_dir));

    let mut path_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            row()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .h(34.0)
                .px(12.0)
                .center_y()
                .radius(8.0)
                .fill(crate::theme::tok::panel())
                .border(1.0, c.border_base)
                .child(
                    text(
                        dir.as_deref()
                            .map(upper_drive)
                            .unwrap_or_else(|| "尚未设置".to_owned()),
                    )
                    .font(TextStyle::new(12.0, 400.0).mono())
                    .color(c.text_muted)
                    .truncate(),
                ),
        );
    if let Some(addons) = addons.clone() {
        path_row = path_row.child(button(
            k,
            "打开 addons",
            Some(&FOLDER),
            BtnKind::Normal,
            false,
            move |_s: &mut App, tx: &mut Tx| {
                let _ = tx.open_path(addons.clone());
            },
        ));
    }

    let mode = s_str(&s.settings.install_mode, "hardlink");
    let mode_hint = match mode.as_str() {
        "symlink" => "addons 里是一个指向库里文件的快捷方式，可以跨盘。Windows 建符号链接要「管理员权限」或开启「开发者模式」：没权限时会弹一次授权框，点了「否」就自动改用复制。",
        "copy" => "真复制一份到 addons，最稳、跨盘也没问题，代价是占双份空间；之后改库里的文件不会影响游戏那一份。",
        _ => "同一份数据在库里和 addons 各有一个名字：不占第二份空间，库里删掉文件游戏里照样能读。要求两边在同一个盘（同卷）。",
    };

    let detecting = s.detecting_game;
    let mut auto_row = row()
        .w_full()
        .flex_wrap()
        .gap(10.0)
        .center_y()
        .child(dim_if(
            button(
                k,
                if detecting {
                    "检测中…"
                } else {
                    "重新检测游戏位置"
                },
                Some(&CROSSHAIR),
                BtnKind::Primary,
                false,
                |s: &mut App, _tx: &mut Tx| s.detect_game_dir(),
            ),
            detecting,
        ));
    if let Some(at) = s.settings.last_scan_at {
        auto_row = auto_row.child(
            text(format!("上次扫描 {}", format_relative(Some(at))))
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint),
        );
    }

    let can_save = !s.set_gamedir_input.text.trim().is_empty() && !s.saving_gamedir;
    let manual_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                TextInput::new(&s.set_gamedir_input)
                    .placeholder("例如 D:\\SteamLibrary\\steamapps\\common\\Left 4 Dead 2")
                    .width(None)
                    .text_style(TextStyle::new(14.0, 400.0).lh(18.0))
                    .on_edit(|s: &mut App| &mut s.set_gamedir_input)
                    .on_submit(|s: &mut App, _tx: &mut Tx| s.save_game_dir())
                    .build(k),
            ),
        )
        .child(button(
            k,
            "浏览",
            Some(&FOLDER),
            BtnKind::Normal,
            false,
            |s: &mut App, _tx: &mut Tx| s.open_browse_dialog(),
        ))
        .child(dim_if(
            button(
                k,
                if s.saving_gamedir { "校验中…" } else { "保存" },
                None,
                BtnKind::Normal,
                false,
                |s: &mut App, _tx: &mut Tx| s.save_game_dir(),
            ),
            !can_save,
        ));

    let mut install_body = vec![
        thread_group(
            k,
            &[
                ("硬链接", mode == "hardlink"),
                ("符号链接", mode == "symlink"),
                ("复制", mode == "copy"),
            ],
            true,
            |s, i| {
                s.settings.install_mode =
                    Some(["hardlink", "symlink", "copy"][i.min(2)].to_owned());
            },
        ),
        note(k, mode_hint),
    ];
    if mode == "symlink" {
        install_body.push(
            row()
                .w_full()
                .flex_wrap()
                .gap(8.0)
                .center_y()
                .mt(7.0)
                .child(button(
                    k,
                    "打开「开发者模式」设置",
                    Some(&WRENCH),
                    BtnKind::Normal,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.open_dev_mode(),
                ))
                .child(
                    text("开了之后普通账号也能建链接，推送时不再弹「用户账户控制」；只是本机的一个开关，不影响游戏。".to_owned())
                        .font(TextStyle::new(11.5, 400.0).lh(18.4))
                        .color(c.text_faint)
                        .wrap(),
                ),
        );
    }

    card(k, 14, &GAMEPAD, "游戏目录", Some(badge))
        .child(field(
            k,
            "当前路径",
            true,
            vec![
                path_row,
                rich_note(
                    k,
                    "管理器通过注册表 + Steam `libraryfolders.vdf` 自动查找，每次启动会校验路径是否仍然有效。",
                    c.text_faint,
                    7.0,
                ),
            ],
        ))
        .child(field(k, "自动检测", false, vec![auto_row]))
        .child(field(
            k,
            "手动指定",
            false,
            vec![
                manual_row,
                rich_note(
                    k,
                    "选择包含 `left4dead2` 文件夹的那一层即可。",
                    c.text_faint,
                    7.0,
                ),
            ],
        ))
        .child(field(k, "安装到游戏的方式", false, install_body))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "锁定 addonlist.txt（只读）",
                &["游戏退出时会把 left4dead2\\addonlist.txt 整个重写一遍，在这里调好的加载顺序一关游戏就被冲掉。设成只读后游戏写不进去，顺序才能留住；本应用自己写之前会临时解锁、写完再锁回去。"],
                s_bool(s.settings.addonlist_lock, true),
                |s| flip(&mut s.settings.addonlist_lock, true),
            )],
        ))
}

fn sec_args(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let raw = s.set_args_input.text.clone();
    let tokens = split_args(&raw);
    let n = tokens.len();
    let badge = if s.args_saving {
        pill("保存中…", Tone::Neutral, k)
    } else if n > 0 {
        pill(&format!("{n} 个参数"), Tone::Ok, k)
    } else {
        pill("未设置", Tone::Neutral, k)
    };

    let mut groups: Vec<El> = Vec::new();
    for (group_key, group_label) in LAUNCH_GROUPS.iter() {
        let mut chips = row().w(0.0).grow(1.0).min_w(0.0).flex_wrap().gap(6.0);
        for arg in LAUNCH_ARGS.iter().filter(|a| a.group == *group_key) {
            let arg = *arg;
            let on = has_arg(&tokens, &arg);
            let caution = arg.caution;
            let border = if on && caution {
                danger_line()
            } else if on {
                accent_line()
            } else {
                c.border_base
            };
            let fill = if on && caution {
                danger_soft()
            } else if on {
                accent_soft()
            } else {
                crate::theme::tok::panel2()
            };
            let mono_color = if on && caution {
                danger_text()
            } else if on {
                accent_text()
            } else {
                c.text_faint
            };
            let name_color = if on && caution {
                danger_text()
            } else if on {
                accent_text()
            } else if caution {
                danger_text()
            } else {
                c.text_muted
            };
            let chip = row()
                .h(27.0)
                .px(9.0)
                .center_y()
                .gap(6.0)
                .radius(7.0)
                .border(1.0, border)
                .fill(fill)
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label(arg.desc.to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    let cur = s.set_args_input.text.clone();
                    let next = toggle_arg(&cur, &arg);
                    s.set_args_input = TextEdit::new(&next);
                    s.args_dirty = true;
                    s.args_save_at = Some(Instant::now() + Duration::from_millis(600));
                })
                .child(
                    text(arg.insert.to_owned())
                        .font(TextStyle::new(11.0, 500.0).mono())
                        .color(mono_color),
                )
                .child(
                    text(arg.name.to_owned())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(name_color),
                );
            chips = chips.child(chip);
        }
        groups.push(
            row()
                .w_full()
                .items_start()
                .gap(10.0)
                .mb(10.0)
                .child(
                    row().w(34.0).pt(5.0).child(
                        text((*group_label).to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
                )
                .child(chips),
        );
    }

    let option_line = join_args(&tokens);
    let option_line_copy = option_line.clone();
    let exe_path = match s.settings.game_dir() {
        Some(d) => {
            let mut up = d.clone();
            if up.len() >= 2 && up.as_bytes()[1] == b':' {
                let first = up[..1].to_ascii_uppercase();
                up.replace_range(..1, &first);
            }
            let base = up.trim_end_matches(['\\', '/']).to_owned();
            format!("{base}\\left4dead2.exe")
        }
        None => "left4dead2.exe".to_owned(),
    };
    let command_line = if option_line.is_empty() {
        exe_path.clone()
    } else {
        format!("{exe_path} {option_line}")
    };

    let has_raw = !raw.trim().is_empty();
    // 主线 .field-head .args-copy：22px 高、px 7、11.5px 字、13px 图标（比普通 btn-sm 更克制）
    let mut copy_args_btn = row()
        .h(22.0)
        .px(7.0)
        .gap(7.0)
        .center_y()
        .radius(8.0)
        .hover_fill(crate::theme::cur().hover)
        .cursor(rune::Cursor::Pointer)
        .label("复制这段参数原文")
        .on_press(|s: &mut App, tx: &mut Tx| {
            let text = s.set_args_input.text.trim().to_owned();
            if !text.is_empty() {
                tx.copy(text);
                s.toast("参数已复制");
            }
        })
        .child(icon(&COPY, 13.0).color(c.text_faint))
        .child(
            text("复制".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    if !has_raw {
        copy_args_btn = copy_args_btn.opacity(0.45);
    }

    let preview_line = |label: &str, value: &str, extra: Option<El>| -> El {
        let mut line = row()
            .w_full()
            .items_start()
            .gap(10.0)
            .px(8.0)
            .pl(12.0)
            .py(7.0)
            .child(
                row().w(52.0).pt(1.0).child(
                    text(label.to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
            )
            .child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    text(value.to_owned())
                        .font(TextStyle::new(12.0, 400.0).mono().lh(18.6))
                        .color(if value == "（空）" { c.text_faint } else { c.text_base })
                        .wrap(),
                ),
            );
        if let Some(e) = extra {
            line = line.child(e);
        }
        line
    };

    let has_option = !option_line.is_empty();
    let mut copy_option_btn = button(
        k,
        "复制",
        Some(&COPY),
        BtnKind::Ghost,
        has_option,
        move |s: &mut App, tx: &mut Tx| {
            if !option_line_copy.is_empty() {
                tx.copy(option_line_copy.clone());
                s.toast("启动选项已复制，粘到 Steam 的启动选项里即可");
            }
        },
    );
    if !has_option {
        copy_option_btn = copy_option_btn.opacity(0.45);
    }
    let mut steam_btn = button(
        k,
        if s.syncing_steam {
            "写入中…"
        } else {
            "写入 Steam"
        },
        Some(&STEAMID),
        BtnKind::Ghost,
        !s.syncing_steam,
        |s: &mut App, _tx: &mut Tx| s.sync_steam_args_confirm(),
    );
    steam_btn = steam_btn.label("直接把这一串写进 Steam 的启动选项（会先备份配置文件，要求 Steam 已完全退出）");
    if s.syncing_steam {
        steam_btn = steam_btn.opacity(0.45);
    }
    let preview = col()
        .w_full()
        .radius(8.0)
        .border(1.0, c.border_base)
        .fill(crate::theme::tok::input_bg())
        .clip_rounded(8.0)
        .child(preview_line(
            "启动选项",
            if has_option { &option_line } else { "（空）" },
            Some(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(copy_option_btn)
                    .child(steam_btn),
            ),
        ))
        .child(
            row()
                .w_full()
                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                .child(preview_line("命令行", &command_line, None)),
        );

    let mut preview_children = vec![preview];
    if tokens.is_empty() {
        preview_children.push(rich_note(
            k,
            "还没填参数：启动游戏时直接跑 `left4dead2.exe`，**不会**带上 Steam 里配置的那串。",
            c.text_faint,
            7.0,
        ));
    } else {
        let mut rows = col().w_full().mt(10.0).gap(6.0);
        for row_data in preview_args(&tokens) {
            let flag_color = if !row_data.known {
                danger_text()
            } else {
                c.text_base
            };
            let flag_border = if !row_data.known {
                danger_line()
            } else {
                c.border_base
            };
            let flag_fill = if !row_data.known {
                danger_soft()
            } else {
                crate::theme::tok::panel2()
            };
            let desc_color = if !row_data.known {
                danger_text()
            } else {
                c.text_faint
            };
            let desc = match row_data.name {
                Some(name) => format!("**{name}** · {}", row_data.desc),
                None => row_data.desc.clone(),
            };
            let mut r = row()
                .w_full()
                .items_start()
                .gap(8.0)
                .child(
                    row()
                        .px(6.0)
                        .py(1.0)
                        .radius(5.0)
                        .border(1.0, flag_border)
                        .fill(flag_fill)
                        .child(
                            text(if row_data.flag.is_empty() {
                                "—".to_owned()
                            } else {
                                row_data.flag.clone()
                            })
                            .font(TextStyle::new(11.0, 400.0).mono())
                            .color(flag_color),
                        ),
                );
            if !row_data.values.is_empty() {
                r = r.child(
                    text(row_data.values.join(" "))
                        .font(TextStyle::new(11.5, 400.0).mono())
                        .color(accent_text()),
                );
            }
            r = r.child(
                col().w(0.0).grow(1.0).min_w(0.0).child(rich_line(
                    k,
                    &desc,
                    11.5,
                    18.4,
                    400.0,
                    600.0,
                    desc_color,
                )),
            );
            if row_data.secondary {
                r = r.opacity(0.78);
            }
            rows = rows.child(r);
        }
        preview_children.push(rows);
    }

    let mut launch_btn = button(
        k,
        if s.launching {
            "启动中…"
        } else if n > 0 {
            "使用以上参数启动"
        } else {
            "启动游戏"
        },
        Some(&PLAY),
        BtnKind::Primary,
        !s.launching,
        |s: &mut App, _tx: &mut Tx| {
            if s.launching {
                return;
            }
            s.launching = true;
            let raw = s.set_args_input.text.clone();
            match s.launch_game_with(&raw) {
                Ok((via, count)) => {
                    if via == "exe" {
                        if count > 0 {
                            s.toast(format!("已用 {count} 个参数启动游戏"));
                        } else {
                            s.toast("已启动游戏（未附加参数）");
                        }
                    } else {
                        s.toast("已通过 Steam 启动游戏");
                    }
                }
                Err(e) => s.toast_err(e),
            }
            s.launching = false;
        },
    );
    if s.launching {
        launch_btn = launch_btn.opacity(0.45);
    }
    let mut clear_btn = button(
        k,
        "清空",
        None,
        BtnKind::Normal,
        has_raw,
        |s: &mut App, _tx: &mut Tx| {
            s.set_args_input = TextEdit::new("");
            s.args_dirty = true;
            s.args_save_at = Some(Instant::now() + Duration::from_millis(600));
        },
    );
    if !has_raw {
        clear_btn = clear_btn.opacity(0.45);
    }
    let status_text = if s.args_saving {
        "保存中…"
    } else if s.args_dirty {
        "有改动待保存…"
    } else {
        "只存在本应用里；要 Steam 也带上就点「写入 Steam」"
    };
    let bottom = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .pt(12.0)
        .pb(8.0)
        .child(launch_btn)
        .child(clear_btn)
        .child(
            text(status_text.to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );

    let args_input = TextArea::new(&s.set_args_input)
        .placeholder("-novid -console -windowed -noborder")
        .rows(2)
        .width(None)
        .on_edit(|s: &mut App| &mut s.set_args_input)
        .on_change(|s: &mut App, _tx: &mut Tx| {
            s.args_dirty = true;
            s.args_save_at = Some(Instant::now() + Duration::from_millis(600));
        })
        .build(k);

    card(k, 15, &PLAY, "游戏启动参数", Some(badge))
        .child(field(
            k,
            "",
            true,
            vec![
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .mb(6.0)
                    .child(
                        text("参数".to_owned())
                            .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                            .color(c.text_faint),
                    )
                    .child(copy_args_btn),
                args_input,
                rich_note(
                    k,
                    "空格分隔，值里带空格就用双引号包住（如 `+exec \"my cfg.cfg\"`）。下面两个按钮对应两种用法：**带参数启动**会直接执行 `left4dead2.exe`（需要 Steam 已登录，且不会叠加 Steam 里那串选项）；**复制启动选项**则是给 Steam 用的，粘到「库 → 右键 Left 4 Dead 2 → 属性 → 启动选项」。",
                    c.text_faint,
                    7.0,
                ),
            ],
        ))
        .child(field(
            k,
            "常用参数（点一下加入 / 再点移除）",
            false,
            groups,
        ))
        .child(field(k, "预览", false, preview_children))
        .child(bottom)
}
fn sec_files(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let active = s.settings.active_library();
    let lib_path = active.as_ref().map(|l| upper_drive(&l.path));
    let loc = s
        .settings
        .game_dir()
        .and_then(|d| crate::data::validate_game_dir(std::path::Path::new(&d)));
    let addons = loc.as_ref().map(|l| std::path::PathBuf::from(&l.addons_dir));
    let addonlist = addons.as_ref().map(|d| d.join("addonlist.txt"));
    let config = crate::data::config_dir().join("settings.json");

    let actions = row()
        .gap(6.0)
        .center_y()
        .child(button(
            k,
            "导出配置",
            Some(&PACKAGE),
            BtnKind::Normal,
            true,
            |s: &mut App, _tx: &mut Tx| s.open_bundle_dialog(0),
        ))
        .child(button(
            k,
            "导入配置",
            Some(&IMPORT),
            BtnKind::Normal,
            true,
            |s: &mut App, _tx: &mut Tx| s.open_bundle_dialog(1),
        ));

    let enabled = s.mods.iter().filter(|m| m.enabled).count();
    let mut rows: Vec<El> = Vec::new();

    if let (Some(path), Some(_)) = (lib_path.as_ref(), active.as_ref()) {
        let p = path.clone();
        let lib_id = active.as_ref().map(|l| l.id.clone());
        rows.push(info_row_mono(
            k,
            "当前库目录",
            path,
            Some(dim_if(
                link(k, "打开", move |_s, tx| {
                    let _ = tx.open_path(p.clone());
                }),
                lib_id.is_none(),
            )),
            false,
        ));
    } else {
        rows.push(info_row(k, "当前库目录", "—", None, false));
    }

    let addons_text = addons
        .as_ref()
        .map(|p| upper_drive(&p.to_string_lossy()))
        .unwrap_or_else(|| "尚未设置游戏目录".to_owned());
    rows.push(info_row_mono(
        k,
        "addons 目录",
        &addons_text,
        addons.clone().map(|p| {
            let p = upper_drive(&p.to_string_lossy());
            link(k, "打开", move |_s, tx| {
                let _ = tx.open_path(p.clone());
            })
        }),
        false,
    ));

    let al_text = addonlist
        .as_ref()
        .map(|p| upper_drive(&p.to_string_lossy()))
        .unwrap_or_else(|| "尚未设置游戏目录".to_owned());
    rows.push(info_row_mono(
        k,
        "addonlist.txt",
        &al_text,
        addonlist.clone().map(|p| {
            let p = upper_drive(&p.to_string_lossy());
            link(k, "定位", move |_s, tx| {
                let _ = tx.reveal_path(p.clone());
            })
        }),
        false,
    ));

    let cfg = upper_drive(&config.to_string_lossy());
    let cfg_p = cfg.clone();
    rows.push(info_row_mono(
        k,
        "配置文件",
        &cfg,
        Some(link(k, "打开", move |_s, tx| {
            let _ = tx.open_path(cfg_p.clone());
        })),
        false,
    ));

    let scan = match s.settings.last_scan_at {
        Some(at) => match s.scan_elapsed_ms {
            Some(ms) => format!("{} · {} ms", format_date(at), ms),
            None => format_date(at),
        },
        None => "—".to_owned(),
    };
    rows.push(info_row(k, "上次扫描", &scan, None, false));
    rows.push(info_row(
        k,
        "统计",
        &format!("{} 个 Mod · 已启用 {enabled}", s.mods.len()),
        None,
        true,
    ));

    let mut reset_btn = row()
        .h(34.0)
        .px(14.0)
        .center_y()
        .gap(7.0)
        .radius(11.0) // 主线 --radius-sm: 11px
        // 主线雾璃皮肤里 [data-skin="wuli"] #app .btn 的特异性压过 .reset-btn 的
        // --danger-soft / --danger-line，实际是中性玻璃底 + 极浅灰边 + 危险色文字；
        // Rune 没有 CSS 特异性这一层，直接取对应的 glass_btn / glass_line。
        .border(1.0, crate::theme::tok::glass_line())
        .fill(crate::theme::tok::glass_btn())
        // 主线 hover 是实心 --danger + 白字；这里没有 hover 改字色的通道，
        // 用一层略深的危险色面代替（红底红字会糊掉）
        .hover_fill(crate::theme::tok::danger().alpha(0.18))
        .hover_border(danger_text())
        .cursor(rune::Cursor::Pointer)
        .label("初始化：删除本机全部配置并重启")
        .on_press(|s: &mut App, _tx: &mut Tx| {
            if !s.reset_busy {
                s.open_factory_reset_confirm();
            }
        })
        .child(icon(&REFRESH, 13.0).color(danger_text()))
        .child(
            text(
                if s.reset_busy {
                    "正在重启…"
                } else {
                    "初始化"
                }
                .to_owned(),
            )
            .font(TextStyle::new(14.0, 500.0))
            .color(danger_text()),
        );
    if s.reset_busy {
        reset_btn = reset_btn.opacity(0.55);
    }

    let reset = row()
        .w_full()
        .items_start()
        .gap(14.0)
        .mt(12.0)
        .pt(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::line_soft())
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(0.0)
                .child(
                    text("初始化".to_owned())
                        .font(TextStyle::new(12.5, 600.0))
                        .color(c.text_base),
                )
                .child(rich_note(
                    k,
                    "删掉本机全部配置并重启，回到第一次打开的样子。**MOD 文件、库目录、游戏目录都不动。**",
                    c.text_faint,
                    4.0,
                )),
        )
        .child(reset_btn);

    // 主线 .rows 是卡片直接子节点（gap 2px），后面紧跟 .reset-zone 的 12px 上边距；
    // 用 field() 包一层会多出 14px 底部内边距，把两块的间距撑大。
    card(k, 16, &FILE, "文件与数据", Some(actions))
        .child(col().w_full().gap(2.0).children(rows))
        .child(reset)
        // card 固定 pb4；其它卡片靠末尾 field 的 pb14 补到主线 .panel 的 18px 底内边距
        .child(el().h(14.0))
}

fn sec_about(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let ver = format!("v{}", crate::theme::VERSION);
    let sys = sys_env();
    let zoom = s.appearance_now().zoom();
    let mut env = col()
        .w_full()
        .gap(4.0)
        .mt(12.0)
        .px(12.0)
        .py(10.0)
        .radius(8.0)
        .fill(crate::theme::tok::fill());
    let cpu = std::thread::available_parallelism()
        .map(|n| format!("{} 核", n.get()))
        .unwrap_or_else(|_| "—".to_owned());
    // 主线 .env-grid 里除「网络状态」外的值都带 .mono（12px Cascadia Mono / lh 19.2），
    // 键是 11.5px / lh 18.4；Rune 之前值也用 11.5px 无衬线，字重和行距都偏小偏紧。
    let env_rows = [
        ("操作系统", sys.os.clone(), true),
        ("系统架构", sys.arch.clone(), true),
        ("应用版本", ver.clone(), true),
        ("WebView2", "Rune 自绘".to_owned(), true),
        ("界面缩放", format!("{}×", zoom), true),
        ("系统语言", sys.lang.clone(), true),
        ("时区", sys.tz.clone(), true),
        ("网络状态", "在线".to_owned(), false),
        ("CPU 逻辑核数", cpu, true),
        ("总内存", sys.mem.clone(), true),
    ];
    for (key, val, mono) in env_rows {
        env = env.child(
            row()
                .w_full()
                .gap(14.0)
                .child(
                    row().w(88.0).child(
                        text(key.to_owned())
                            .font(TextStyle::new(11.5, 400.0).lh(18.4))
                            .color(c.text_faint),
                    ),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(val)
                            .font(if mono {
                                TextStyle::new(12.0, 400.0)
                                    .mono()
                                    .tracking(-0.2)
                                    .lh(19.2)
                            } else {
                                TextStyle::new(11.5, 400.0).lh(18.4)
                            })
                            .color(c.text_muted)
                            .truncate(),
                    ),
                ),
        );
    }
    let mut tags = row().w_full().flex_wrap().gap(6.0).mt(10.0);
    for t in ["Rust 2021", "Tauri 2", "Vue 3.5", "TypeScript", "Vite 6"] {
        tags = tags.child(neutral_chip(t, k));
    }

    card(
        k,
        17,
        &INFO,
        "关于",
        Some(neutral_chip(&ver, k)),
    )
    .child(field(
        k,
        "",
        true,
        vec![
            text("安全屋 SafeRoom —— L4D2 MOD 管理器，Rust + Tauri 2 + Vue 3 桌面应用。装 MOD 的活都在本机完成：解析 VPK、读写 addonlist、浏览工坊下载、整理合集与加载清单、检测冲突。")
                .font(TextStyle::new(12.5, 400.0).lh(21.875))
                .color(c.text_muted)
                .wrap(),
            env,
            tags,
        ],
    ))
}

// ---------------------------------------------------------------------------
// 「关于」运行环境：系统信息只读一次，缓存到进程结束
// ---------------------------------------------------------------------------

struct SysEnv {
    os: String,
    arch: String,
    lang: String,
    tz: String,
    mem: String,
}

fn sys_env() -> &'static SysEnv {
    use std::sync::OnceLock;
    static ENV: OnceLock<SysEnv> = OnceLock::new();
    ENV.get_or_init(sys_env_read)
}

fn sys_env_read() -> SysEnv {
    #[cfg(windows)]
    {
        sysinfo_win::read()
    }
    #[cfg(not(windows))]
    {
        SysEnv {
            os: "—".to_owned(),
            arch: if cfg!(target_arch = "x86_64") { "x64" } else { "—" }.to_owned(),
            lang: "—".to_owned(),
            tz: "—".to_owned(),
            mem: "—".to_owned(),
        }
    }
}

#[cfg(windows)]
mod sysinfo_win {
    use std::ffi::c_void;

    use super::SysEnv;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            key: *mut c_void,
            sub: *const u16,
            options: u32,
            access: u32,
            out: *mut *mut c_void,
        ) -> i32;
        fn RegQueryValueExW(
            key: *mut c_void,
            name: *const u16,
            reserved: *mut u32,
            ty: *mut u32,
            data: *mut u8,
            size: *mut u32,
        ) -> i32;
        fn RegCloseKey(key: *mut c_void) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
        fn GetUserDefaultLocaleName(buf: *mut u16, cch: i32) -> i32;
        fn GetTimeZoneInformation(tz: *mut TimeZoneInformation) -> u32;
    }

    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct SystemTime {
        w_year: u16,
        w_month: u16,
        w_day_of_week: u16,
        w_day: u16,
        w_hour: u16,
        w_minute: u16,
        w_second: u16,
        w_milliseconds: u16,
    }

    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: SystemTime,
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: SystemTime,
        daylight_bias: i32,
    }

    const HKLM: *mut c_void = 0x8000_0002usize as *mut c_void;
    const KEY_READ: u32 = 0x20019;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn reg_read(sub: &str, name: &str) -> Option<String> {
        unsafe {
            let mut h: *mut c_void = std::ptr::null_mut();
            if RegOpenKeyExW(HKLM, wide(sub).as_ptr(), 0, KEY_READ, &mut h) != 0 || h.is_null() {
                return None;
            }
            let mut buf = [0u16; 260];
            let mut len = (buf.len() * 2) as u32;
            let mut ty = 0u32;
            let rc = RegQueryValueExW(
                h,
                wide(name).as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                &mut len,
            );
            RegCloseKey(h);
            if rc != 0 || (ty != 1 && ty != 2) {
                return None;
            }
            let n = (len as usize / 2).min(buf.len());
            Some(
                String::from_utf16_lossy(&buf[..n])
                    .trim_end_matches('\0')
                    .trim()
                    .to_owned(),
            )
        }
    }

    pub fn read() -> SysEnv {
        let cv = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let mut product = reg_read(cv, "ProductName").unwrap_or_else(|| "Windows".to_owned());
        let build = reg_read(cv, "CurrentBuild").unwrap_or_default();
        if let Ok(n) = build.parse::<u32>() {
            if n >= 22000 && product.starts_with("Windows 10") {
                product = product.replacen("Windows 10", "Windows 11", 1);
            }
        }
        let version = reg_read(cv, "DisplayVersion").unwrap_or_default();
        let mut os = product;
        if !version.is_empty() {
            os.push(' ');
            os.push_str(&version);
        }
        if !build.is_empty() {
            os.push_str(&format!(" ({})", build));
        }
        let arch = if cfg!(target_arch = "x86_64") {
            "x64"
        } else if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x86"
        };
        let mut lang_buf = [0u16; 85];
        let lang = unsafe {
            let n = GetUserDefaultLocaleName(lang_buf.as_mut_ptr(), lang_buf.len() as i32);
            if n > 1 {
                String::from_utf16_lossy(&lang_buf[..(n as usize - 1)])
            } else {
                "—".to_owned()
            }
        };
        let tz = unsafe {
            let mut tzi: TimeZoneInformation = std::mem::zeroed();
            let kind = GetTimeZoneInformation(&mut tzi);
            if kind == 0xffff_ffff {
                "—".to_owned()
            } else {
                let extra = if kind == 2 {
                    tzi.daylight_bias
                } else {
                    tzi.standard_bias
                };
                let offset_min = -(tzi.bias + extra);
                let offset_h = offset_min / 60;
                if offset_h == 8 && offset_min % 60 == 0 {
                    "Asia/Shanghai".to_owned()
                } else if offset_h == 9 && offset_min % 60 == 0 {
                    "Asia/Tokyo".to_owned()
                } else if offset_min == 0 {
                    "UTC".to_owned()
                } else {
                    format!("UTC{:+}:{:02}", offset_h, (offset_min % 60).abs())
                }
            }
        };
        let mem = unsafe {
            let mut m: MemoryStatusEx = std::mem::zeroed();
            m.dw_length = std::mem::size_of::<MemoryStatusEx>() as u32;
            if GlobalMemoryStatusEx(&mut m) != 0 {
                format!(
                    "{:.1} GB",
                    m.ull_total_phys as f64 / (1024.0 * 1024.0 * 1024.0)
                )
            } else {
                "—".to_owned()
            }
        };
        SysEnv {
            os,
            arch: arch.to_owned(),
            lang,
            tz,
            mem,
        }
    }
}

// ---------------------------------------------------------------------------
// 页面
// ---------------------------------------------------------------------------

pub fn settings_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let wuli = crate::theme::tok::wuli();
    let head = col()
        .w_full()
        .px(if wuli { 25.0 } else { 26.0 })
        .pt(if wuli { 25.0 } else { 22.0 })
        .pb(0.0)
        .mb(16.0)
        .gap(3.0)
        .child(
            text("设置")
                .font(TextStyle::new(21.0, 650.0).tracking(0.4))
                .color(c.text_base),
        )
        .child(
            text("外观与字号、MOD 显示方式、工坊下载、游戏目录、启动参数与配置存储")
                .font(TextStyle::new(12.0, 400.0))
                .color(c.text_faint),
        );

    let nav = col()
        .key("set-nav")
        .w(168.0)
        .shrink_by(0.0)
        .gap(4.0)
        .pt(12.0)
        .pb(2.0)
        .self_start()
        .sticky_top(0.0)
        .children(SECTIONS.iter().enumerate().map(|(i, (label, full))| {
            let active = s.set_sec == i;
            row()
                .w_full()
                .h(30.0)
                .px(12.0)
                .center_y()
                .radius(8.0)
                .border(
                    1.0,
                    if active {
                        accent()
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .fill(if active {
                    accent()
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(if active {
                    accent()
                } else {
                    crate::theme::tok::panel2()
                })
                .cursor(rune::Cursor::Pointer)
                .label((*full).to_owned())
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    s.set_sec = i;
                    s.set_jump = Some(i);
                    // 与主线 jumpSec 一致：第一块回到绝对顶部，其余把卡片顶对齐到判定线下方 18px
                    let target = if i == 0 { 0.0 } else { (s.set_sec_ys[i] - 18.0).max(0.0) };
                    s.set_jump_off = target;
                    tx.scroll_to("settings-scroll", 0.0, target);
                })
                .child(
                    text((*label).to_owned())
                        .font(TextStyle::new(12.0, if active { 600.0 } else { 400.0 }))
                        .color(if active { Color::WHITE } else { c.text_muted }),
                )
        }));

    let cards: Vec<El> = vec![
        sec_api(s, k),
        sec_appearance(s, k),
        sec_display(s, k),
        sec_library(s, k),
        sec_verify(s, k),
        sec_proxy(s, k),
        sec_ip_optimize(s, k),
        sec_netcheck(s, k),
        sec_servers(s, k),
        sec_update(s, k),
        sec_debug(s, k),
        sec_download(s, k),
        sec_net(s, k),
        sec_ext(s, k),
        sec_gamedir(s, k),
        sec_args(s, k),
        sec_files(s, k),
        sec_about(s, k),
    ];
    // 与主线 `.view-inner` 一致：三列 168 / minmax(0,760) / 168，总宽最多 1200，
    // 窗口比 1200 窄时只收中间列；固定 w(1200) 会被居中挤出左边界，把左侧分区目录裁掉。
    let stack = col().w(0.0).min_w(0.0).max_w(760.0).grow(1.0).gap(16.0).children(cards);
    let body = row()
        .w_full()
        .max_w(1200.0)
        .px(if wuli { 25.0 } else { 26.0 })
        .pb(if wuli { 25.0 } else { 30.0 })
        .gap(20.0)
        .items_start()
        .child(nav)
        .child(stack)
        .child(col().w(168.0).shrink_by(0.0));

    let scroll = col()
        .key("settings-scroll")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_layout_tx(|s: &mut App, r: [f32; 4], _tx: &mut Tx| {
            if (s.set_sec_stack_y - r[1]).abs() > 0.5 {
                s.set_sec_stack_y = r[1];
            }
        })
        .on_scroll_offset_state::<App>(|s: &mut App, pos: rune::ScrollPos, _tx: &mut Tx| {
            s.set_scroll_off = pos.offset[1];
            if s.set_sec_ys.iter().all(|y| *y < 0.0) {
                return;
            }
            // set_sec_ys 存的是滚动内容里的绝对 y，所以判定线 / 视口也换算到内容坐标
            // （主线 spyScroll 的 box.top + 34 等价于滚动偏移 + 34）。
            let box_top = pos.offset[1];
            let box_bottom = box_top + pos.viewport[1];
            // 判定线贴着滚动视口上沿再让 34px：`[data-sec]` 的 scroll-margin 18px 落在线下，
            // 刚跳过去的那张自己也算「正在看」（与主线 spyScroll 同一套规矩）
            let line = box_top + 34.0;
            let at_bottom = pos.max[1] > 1.0 && pos.offset[1] + pos.viewport[1] >= pos.max[1] - 24.0;
            let n = s.set_sec_ys.len();

            // 用户自己滚了（滚轮 / 触控 / 惯性 / 滚动条 / 翻页键）：立刻放开目录点击的粘性高亮，
            // 交回位置判定（与主线 view.addEventListener("wheel"|"touchstart"|"keydown", dropJump) 一致）。
            // 不能只靠「离跳转落点多远」判断：滚轮一格常常直接跨过落点，landed 再也不成立，
            // 粘性就会永久卡在点击的那一项上，滚到其他分区也不换高亮。
            if matches!(
                pos.source,
                rune::ScrollSource::Direct
                    | rune::ScrollSource::Momentum
                    | rune::ScrollSource::EdgeReturn
            ) {
                s.set_jump = None;
            }
            // 目录点击后的粘性高亮：程序跳转还在飞、或落地后目标仍在屏幕里时继续亮它，
            // 压住两列/文末位置判定的死角；目标滚出屏幕后也交回位置判定。
            if let Some(j) = s.set_jump {
                if j >= n {
                    s.set_jump = None;
                } else {
                    let cur_off = pos.offset[1];
                    let target = s.set_jump_off;
                    let landed = (cur_off - target).abs() <= 16.0 || at_bottom;
                    let top = s.set_sec_ys[j];
                    let h = s.set_sec_hs[j];
                    let visible = h > 0.0 && top + h > line && top < box_bottom;
                    if visible || !landed {
                        if s.set_sec != j {
                            s.set_sec = j;
                        }
                        return;
                    }
                    s.set_jump = None;
                }
            }

            // 候选：顶端已越过判定线、整块还没滚出屏幕的卡片 → 取最靠下的那张
            let mut best = f32::NEG_INFINITY;
            let mut cand: Option<usize> = None;
            let mut ahead_top = f32::INFINITY;
            let mut ahead: Option<usize> = None;
            for i in 0..n {
                let top = s.set_sec_ys[i];
                let h = s.set_sec_hs[i];
                if h <= 0.0 {
                    continue;
                }
                if top <= line && top + h >= box_top && top > best {
                    best = top;
                    cand = Some(i);
                }
                if top + h > box_top && top < ahead_top {
                    ahead_top = top;
                    ahead = Some(i);
                }
            }
            let mut cur = if at_bottom && cand.is_some() {
                n - 1
            } else {
                match cand.or(ahead) {
                    Some(i) => i,
                    None => return,
                }
            };
            // 死区：现在亮着的这块也还在候选里、只是被甩开不到 18px，就继续亮它
            if !at_bottom && cur != s.set_sec {
                let a = s.set_sec.min(n - 1);
                let a_top = s.set_sec_ys[a];
                let a_h = s.set_sec_hs[a];
                let a_cand = a_h > 0.0 && a_top <= line && a_top + a_h >= box_top;
                if a_cand && best - a_top < 18.0 && best > f32::NEG_INFINITY {
                    cur = a;
                }
            }
            if s.set_sec != cur {
                s.set_sec = cur;
            }
        })
        .child(head)
        .child(row().w_full().justify_center().child(body));

    col()
        .key("settings-view")
        .w_full()
        .h_full()
        // 不铺不透明渐变：根 app 已有底色渐变 + 第一层光斑，body 上还有第二层，
        // 这里再盖一层就把主线的 --bg-layer 径向光斑全挡住了（背景会变成一块死白）。
        .key_layer(|s: &mut App, e: &rune::KeyEvent, _tx: &mut Tx| -> bool {
            s.record_shortcut_event(e)
        })
        .child(scroll)
}

/// 「启动后默认打开」下拉菜单（对应主线原生 `<select>` 展开后的选项列表）。
pub fn start_view_popover(s: &App, k: &Kit) -> Option<El> {
    if !s.set_start_open {
        return None;
    }
    let c = &k.c;
    let exp = s_bool(s.settings.experimental_features, true);
    let cur = s_str(&s.settings.start_view, "home");
    let w = 300.0;
    let r = s.set_start_rect;
    let mut x = if r[2] > 1.0 { r[0] } else { 300.0 };
    if x + w > s.win_w - 8.0 {
        x = (s.win_w - w - 8.0).max(8.0);
    }
    let y = if r[3] > 1.0 { r[1] + r[3] + 4.0 } else { 150.0 };
    let y = y.min((s.win_h - 340.0).max(8.0));

    let mut panel = col()
        .key("set-start-menu")
        .w(w)
        .max_h(340.0)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_strong)
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 8.0,
            blur: 22.0,
            spread: 0.0,
            color: crate::theme::tok::shadow().alpha(0.20),
            inset: false,
        })
        .pin(Some(x), Some(y), None, None)
        .modal::<App>(true, |s: &mut App| {
            s.set_start_open = false;
        });
    let mut list = col().w_full().gap(1.0).px(5.0).py(5.0).scroll(ScrollSpec {
        stick_bottom: false,
    });
    for (key, label) in START_VIEWS.iter() {
        if !exp && (*key == "toolbox:vanilla" || *key == "toolbox:characters") {
            continue;
        }
        let sel = cur == *key;
        let mut item = row()
            .w_full()
            .h(28.0)
            .px(9.0)
            .gap(6.0)
            .center_y()
            .radius(6.0)
            .hover_fill(crate::theme::tok::hover())
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.settings.start_view = Some((*key).to_owned());
                s.set_start_open = false;
            })
            .child(
                text((*label).to_owned())
                    .font(TextStyle::new(11.5, if sel { 500.0 } else { 400.0 }))
                    .color(if sel {
                        crate::theme::tok::accent_text()
                    } else {
                        c.text_muted
                    })
                    .truncate(),
            );
        if sel {
            item = item
                .child(row().w(0.0).grow(1.0))
                .child(icon(&CHECK, 12.0).color(crate::theme::tok::accent_text()));
        }
        list = list.child(item);
    }
    panel = panel.child(list);
    Some(panel)
}
