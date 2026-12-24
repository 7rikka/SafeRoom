//! 设置页（对应原版 `src/views/SettingsView.vue`）：左侧 18 个分区目录，右侧一列设置卡片。
//! 所有改动只落在内存里的 `s.settings` / `s.set_*` 上（与原型其它页面一致，不写回 settings.json）。

use rune::{Color, El, Icon, ScrollSpec, TextStyle, TextEdit, Tx, col, el, hex, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::data::format_relative;
use crate::icons::{
    BOX, BUG, CHECK, COPY, CROSSHAIR, DOWNLOAD, EYE, EYE_OFF, FILE, FILTER, FOLDER, GALLERY, GAMEPAD,
    GRID, IMPORT, INFO, LAYERS, LINK, LIST, MOON, PACKAGE, PALETTE, PENCIL, PLAY, PLUS, PROXY, REFRESH,
    SERVERS, SHIELD, STEAMID, SUN, TAG, TRASH, UPDATE, VERIFY, WRENCH,
};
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
        "直接读文件、不走扫描缓存，只解目录树不解压；顺手算内容标签，并按同一棵树判质检（装进去会不会生效）。",
    ),
    (
        "重算 sha1",
        "整份 vpk 读一遍，和上次记的比；不一致说明文件被覆盖过，会一并清掉上一版的拆包分析缓存。",
    ),
];

const LAUNCH_GROUPS: [(&str, &[(&str, &str, bool)]); 5] = [
    ("启动", &[("-novid", "跳过片头", false), ("-console", "启用控制台", false)]),
    (
        "画面",
        &[
            ("-windowed", "窗口化", false),
            ("-novsync", "关闭垂直同步", false),
        ],
    ),
    ("性能", &[("-fps_max 120", "帧率上限", false)]),
    ("联机", &[("-tickrate 100", "服务器帧率", false)]),
    (
        "进阶",
        &[
            ("-insecure", "允许第三方服务器", true),
            ("-language schinese", "界面语言", false),
        ],
    ),
];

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
    crate::theme::tok::accent_text()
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
        Tone::Neutral => (c.text_base, Color::TRANSPARENT, Color::TRANSPARENT),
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
                .font(TextStyle::new(11.0, 500.0))
                .color(fg),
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
        .mb(2.0)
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
    col()
        .key(format!("set-sec-{idx}"))
        .w_full()
        .px(18.0)
        .pt(16.0)
        .pb(18.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head)
}

fn field(k: &Kit, label: &str, first: bool, body: Vec<El>) -> El {
    let c = &k.c;
    let mut f = col().w_full().pt(12.0).pb(12.0).gap(0.0);
    if !first {
        f = f.border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::border());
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

fn note(k: &Kit, s: &str) -> El {
    text(s.to_owned())
        .font(TextStyle::new(11.5, 400.0))
        .color(k.c.text_faint)
        .wrap()
        .mt(7.0)
}

fn note_colored(_k: &Kit, s: &str, color: Color) -> El {
    text(s.to_owned())
        .font(TextStyle::new(11.5, 400.0))
        .color(color)
        .wrap()
        .mt(7.0)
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
                        .color(if *active { accent_text() } else { c.text_base }),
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
                accent_text()
            } else {
                c.text_faint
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
                .font(TextStyle::new(11.5, 400.0))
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
    let c = &k.c;
    let mut r = row()
        .w_full()
        .min_h(34.0)
        .py(5.0)
        .gap(14.0)
        .center_y()
        .border_sides(
            [0.0, 0.0, if last { 0.0 } else { 1.0 }, 0.0],
            crate::theme::tok::text().alpha(0.07),
        )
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
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_muted)
                        .truncate(),
                ),
        );
    if let Some(a) = action {
        r = r.child(a);
    }
    r
}

fn skin_preview(dark: bool, wuli: bool) -> El {
    let (bg, side, bar, dot, title_c, card_bg, card_bd) = if wuli {
        (
            hex("#f3f0fb").unwrap(),
            hex("#ffffff").unwrap().alpha(0.75),
            hex("#7c3aed").unwrap().alpha(0.16),
            hex("#7c3aed").unwrap(),
            hex("#7c3aed").unwrap().alpha(0.22),
            hex("#ffffff").unwrap().alpha(0.88),
            hex("#ffffff").unwrap(),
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
        )
    } else {
        (
            hex("#eef1f5").unwrap(),
            hex("#ffffff").unwrap(),
            hex("#dfe3ea").unwrap(),
            accent(),
            hex("#c8ced8").unwrap(),
            hex("#ffffff").unwrap(),
            hex("#e5e8ee").unwrap(),
        )
    };
    let mini = |n: usize| -> Vec<El> {
        (0..n)
            .map(|_| {
                el().grow(1.0)
                    .h(34.0)
                    .radius(4.0)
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

fn mini_seg(k: &Kit, opts: &[(&str, bool)], pick: fn(&mut App, usize)) -> El {
    let c = &k.c;
    let mut r = row()
        .gap(2.0)
        .px(2.0)
        .py(2.0)
        .radius(8.0)
        .fill(crate::theme::tok::panel2())
        .border(1.0, c.border_base);
    for (i, (label, active)) in opts.iter().enumerate() {
        r = r.child(
            row()
                .px(9.0)
                .py(3.0)
                .radius(6.0)
                .fill(if *active {
                    Color::WHITE
                } else {
                    Color::TRANSPARENT
                })
                .cursor(rune::Cursor::Pointer)
                .label((*label).to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| pick(s, i))
                .child(
                    text((*label).to_owned())
                        .font(TextStyle::new(12.0, if *active { 600.0 } else { 400.0 }))
                        .color(if *active { c.text_base } else { c.text_muted }),
                ),
        );
    }
    r
}

// ---------------------------------------------------------------------------
// 各分区卡片
// ---------------------------------------------------------------------------

fn sec_api(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let api = s_str(&s.settings.request_mode, "anonymous") == "own_key";
    let badge = pill(if api { "API" } else { "匿名" }, if api { Tone::Ok } else { Tone::Neutral }, k);

    let mode_body = vec![
        thread_group(
            k,
            &[("匿名模式", !api), ("API 模式", api)],
            true,
            |s, i| {
                s.settings.request_mode =
                    Some(if i == 0 { "anonymous" } else { "own_key" }.to_owned());
            },
        ),
        note(
            k,
            "匿名模式 不用申请 Key：工坊与服务器列表走内置中转，工坊详情走匿名接口，装上就能用。",
        ),
        note_warn(
            k,
            "API 模式 下工坊浏览、详情和服务器列表都会带上你自己的 Key。Key 失效或限流会直接报错，不会自动退回匿名；这个模式需要本机能够直连 Steam 接口，连不上时请到下面的「网络设置」配置代理或开启 Steam 浏览加速。",
        ),
    ];

    let mut key_row = row().w_full().flex_wrap().gap(8.0).center_y();
    if api {
        let mut ti = TextInput::new(&s.set_key_input)
            .placeholder("32 位十六进制 Key")
            .width(Some(306.0))
            .on_edit(|s: &mut App| &mut s.set_key_input)
            .on_submit(|s: &mut App, _tx: &mut Tx| {
                let v = s.set_key_input.text.trim().to_owned();
                if !v.is_empty() {
                    s.settings.steam_api_key = Some(v);
                    s.settings.request_mode = Some("own_key".to_owned());
                }
            });
        if !s.set_show_key {
            ti = ti.secure();
        }
        key_row = key_row
            .child(ti.build(k))
            .child(
                row()
                    .size(26.0, 26.0)
                    .radius(6.0)
                    .center()
                    .hover_fill(crate::theme::tok::text().alpha(0.06))
                    .cursor(rune::Cursor::Pointer)
                    .label(if s.set_show_key {
                        "隐藏密钥"
                    } else {
                        "显示密钥"
                    })
                    .on_press(|s: &mut App, _tx: &mut Tx| s.set_show_key = !s.set_show_key)
                    .child(
                        icon(
                            if s.set_show_key { &EYE_OFF } else { &EYE },
                            13.0,
                        )
                        .color(k.c.text_faint),
                    ),
            );
    } else {
        key_row = key_row.child(
            row()
                .w(340.0)
                .h(34.0)
                .px(12.0)
                .center_y()
                .radius(8.0)
                .fill(crate::theme::tok::panel2())
                .border(1.0, c.border_base)
                .child(
                    text("切到 API 模式后可填写")
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    }
    key_row = key_row
        .child(button(
            k,
            "保存",
            None,
            BtnKind::Normal,
            false,
            |s: &mut App, _tx: &mut Tx| {
                let v = s.set_key_input.text.trim().to_owned();
                if !v.is_empty() {
                    s.settings.steam_api_key = Some(v);
                    s.settings.request_mode = Some("own_key".to_owned());
                }
            },
        ))
        .child(button(
            k,
            if s.key_verifying { "验证中…" } else { "验证密钥" },
            None,
            BtnKind::Normal,
            false,
            |s: &mut App, _tx: &mut Tx| s.start_key_verify(),
        ));
    if s.settings
        .steam_api_key
        .as_deref()
        .map(|v| !v.is_empty())
        .unwrap_or(false)
    {
        key_row = key_row.child(button(
            k,
            "清除",
            None,
            BtnKind::Ghost,
            false,
            |s: &mut App, _tx: &mut Tx| {
                s.settings.steam_api_key = None;
                s.set_key_input = TextEdit::new("");
                s.settings.request_mode = Some("anonymous".to_owned());
            },
        ));
    }

    let mut key_body = vec![
        key_row,
        note(
            k,
            if api {
                "保存 Key 会自动切到 API 模式；清除 Key 会回到匿名模式。Key 无效、限流或额度用尽会明确报错，不再自动退回匿名接口。"
            } else {
                "匿名模式不用 Key，输入框锁着。点上面的「API 模式」就能填写，保存后自动切过去。"
            },
        ),
    ];
    if let Some(res) = &s.key_result {
        let ok = res.ok;
        key_body.push(
            row()
                .mt(8.0)
                .items_start()
                .gap(7.0)
                .child(icon(if ok { &CHECK } else { &INFO }, 14.0).color(if ok { ok_text() } else { danger_text() }))
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(format!("{}（{} ms）", res.message, res.latency_ms))
                        .font(TextStyle::new(11.5, 500.0))
                        .color(if ok { ok_text() } else { danger_text() })
                        .wrap(),
                    ),
                ),
        );
    }
    if api {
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
            "密钥明文保存在本机 settings.json（和代理密码一样，不上传）。中文标题与简介仍来自工坊网页——Steam 不会机器翻译作者原文。",
        ));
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

fn ease_chip(k: &Kit, label: &str, active: bool, pick: impl Fn(&mut App, &mut Tx) + 'static) -> El {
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
        .label(label.to_owned())
        .on_press(pick)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(if active { accent_text() } else { c.text_muted }),
        )
}

fn sec_appearance(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let skin_label = if s.set_skin == 0 { "留白" } else { "雾璃" };
    let theme_label = if s.set_dark { "深色" } else { "浅色" };
    let badge = neutral_chip(&format!("{skin_label} · {theme_label}"), k);

    let light_card = skin_card(
        k,
        &SUN,
        "浅色",
        "留白与雾璃默认的浅色界面",
        !s.set_dark,
        skin_preview(false, s.set_skin == 1),
        |s| s.set_dark = false,
    );
    let dark_card = skin_card(
        k,
        &MOON,
        "深色",
        "夜里不刺眼",
        s.set_dark,
        skin_preview(true, s.set_skin == 1),
        |s| s.set_dark = true,
    );
    let lb_card = skin_card(
        k,
        &BOX,
        "留白",
        "实色面板 · 干净基线",
        s.set_skin == 0,
        skin_preview(s.set_dark, false),
        |s| s.set_skin = 0,
    );
    let wl_card = skin_card(
        k,
        &LAYERS,
        "雾璃",
        "玻璃面板 · 柔和光斑",
        s.set_skin == 1,
        skin_preview(s.set_dark, true),
        |s| s.set_skin = 1,
    );

    let mut c_el = card(k, 1, &PALETTE, "外观", Some(badge));
    {
        c_el = c_el
            .child(field(
                k,
                "明暗",
                true,
                vec![
                    row().w_full().gap(12.0).child(light_card).child(dark_card),
                    note(k, "切换立即生效，并会在下次启动时保留。默认使用浅色。"),
                ],
            ))
            .child(field(
                k,
                "皮肤",
                false,
                vec![
                    row().w_full().gap(12.0).child(lb_card).child(wl_card),
                    note(
                        k,
                        if s.set_skin == 0 {
                            "实色面板、素圆角。所有装饰收掉，只留排版和信息，只换表面，布局和功能不动。"
                        } else {
                            "玻璃质感、柔和光斑。只换表面，布局和功能不动。"
                        },
                    ),
                ],
            ));
    }
    if s.set_skin == 1 {
        c_el = c_el.child(field(
            k,
            "配色",
            false,
            vec![thread_group(
                k,
                &[
                    ("紫粉", s.set_accent == 0),
                    ("海蓝", s.set_accent == 1),
                    ("薄荷", s.set_accent == 2),
                    ("琥珀", s.set_accent == 3),
                    ("玫瑰", s.set_accent == 4),
                    ("石墨", s.set_accent == 5),
                ],
                true,
                |s, i| s.set_accent = i,
            )],
        ));
    }

    // 字号
    let mut font_row = row().w_full().gap(8.0);
    for (i, (label, hint, zoom)) in [
        ("小", "90%", 0.9f32),
        ("标准", "100%", 1.0),
        ("大", "112%", 1.12),
        ("特大", "125%", 1.25),
    ]
    .iter()
    .enumerate()
    {
        let active = s.set_font_scale == i;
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
                .on_press(move |s: &mut App, _tx: &mut Tx| s.set_font_scale = i)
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
            move |s: &mut App, _tx: &mut Tx| s.set_motion = i,
        )
        .w(236.0)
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
    let fill_w = 616.0 * (ms as f32 - 100.0) / 500.0;
    let slider = el().w(616.0).h(14.0).child(
        el()
            .pin(Some(0.0), Some(5.0), None, None)
            .size(616.0, 4.0)
            .radius(2.0)
            .fill(crate::theme::tok::border()),
    )
    .child(
        el()
            .pin(Some(0.0), Some(5.0), None, None)
            .size(fill_w.max(4.0), 4.0)
            .radius(2.0)
            .fill(accent()),
    )
    .child(
        el()
            .pin(Some((fill_w - 6.0).max(0.0)), Some(1.0), None, None)
            .size(12.0, 12.0)
            .radius(999.0)
            .fill(accent()),
    );

    let eases = ["标准", "柔和", "快出慢收", "轻回弹"];
    let mut ease_row = row().gap(6.0);
    for (i, label) in eases.iter().enumerate() {
        ease_row = ease_row.child(ease_chip(k, label, s.set_ease == i, move |s, _tx| {
            s.set_ease = i;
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
                    row().w(0.0).grow(1.0).min_w(0.0).child(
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
                note(
                    k,
                    "整体缩放界面（文字、间距、封面一起变），而不是只放大文字——只放大字会把按钮和卡片撑破。",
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
    let exp = s_bool(s.settings.experimental_features, true);
    let mut starts: Vec<(&str, bool)> = Vec::new();
    for (key, label) in START_VIEWS.iter() {
        if !exp && (*key == "toolbox:vanilla" || *key == "toolbox:characters") {
            continue;
        }
        starts.push((label, start_view == *key));
    }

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
                    "工坊物品有两套文字：接口给的原文（多数作者写英文）和工坊网页上的中文标题 / 简介。下载时两份都写进 MOD 自己的 meta.json，这里只决定列表和详情显示哪一套；中文那份缺失时自动回落原文，不会显示空白。",
                ),
            ],
        ))
        .child(field(
            k,
            "启动后默认打开",
            false,
            vec![
                thread_group(k, &starts, true, |s, i| {
                    let exp = s_bool(s.settings.experimental_features, true);
                    let mut list: Vec<&str> = START_VIEWS.iter().map(|(key, _)| *key).collect();
                    if !exp {
                        list.retain(|k| *k != "toolbox:vanilla" && *k != "toolbox:characters");
                    }
                    if let Some(key) = list.get(i) {
                        s.settings.start_view = Some((*key).to_owned());
                    }
                }),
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
                    "收进托盘时程序继续在后台跑，下载队列、深链监听、托盘菜单都不受影响，点托盘图标就回来。选「完全退出」则直接关掉进程——不管选哪个，退出前只要还有下载没跑完，都会先弹一次确认。",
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
                    "工具箱里的服务器浏览器打开时先用这个区域拉列表；在那边换区会静默存回这里，所以这里显示的也等于「上次用的区」。「全部」= 不按地区筛。区域只影响列表拉取，不影响手动输入 ip:port 查询。",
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
                    "一次往列表里铺多少行。中转一次给满一万台，全塞进页面会明显掉帧，所以默认 200，看不够点行尾的「再显示」续一页。「不分页」就一次全部显示——机器较弱时滚动会变钝。",
                ),
            ],
        ))
}

fn sec_library(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let active_id = s.settings.active_library_id.clone().unwrap_or_default();
    let libs = s.settings.mod_libraries();
    let mut rows: Vec<El> = Vec::new();
    for lib in libs {
        let current = lib.id == active_id;
        let lib_id = lib.id.clone();
        let lib_path = lib.path.clone();
        let name_row = row()
            .center_y()
            .gap(4.0)
            .child(
                text(lib.name.clone())
                    .font(TextStyle::new(12.5, 600.0))
                    .color(c.text_base),
            )
            .child(
                row()
                    .size(18.0, 18.0)
                    .radius(4.0)
                    .center()
                    .child(icon(&PENCIL, 12.0).color(c.text_faint)),
            )
            .child(
                row()
                    .px(5.0)
                    .py(1.0)
                    .radius(4.0)
                    .fill(crate::theme::tok::text().alpha(0.045))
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
                crate::theme::tok::text().alpha(0.028)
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
                        text(lib.path.clone())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint)
                            .truncate(),
                    ),
            );
        if current {
            r = r.child(pill("使用中", Tone::Ok, k));
        } else {
            let id = lib_id.clone();
            r = r.child(link(k, "切换", move |s, _tx| {
                s.settings.active_library_id = Some(id.clone());
            }));
        }
        let path = lib_path.clone();
        r = r.child(link(k, "打开", move |_s, tx| {
            let _ = tx.open_path(path.clone());
        }));
        let mid = lib_id.clone();
        r = r.child(link(k, "迁移", move |s, _tx| s.open_migrate_dialog(&mid)));
        r = r.child(
            row()
                .size(22.0, 22.0)
                .radius(6.0)
                .center()
                .cursor(rune::Cursor::Pointer)
                .label("从应用里移除（磁盘上的 MOD 不会被删）")
                .hover_fill(danger_soft())
                .child(icon(&TRASH, 12.0).color(c.text_faint).opacity(0.6)),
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

    let bulk = s.set_bulk;
    let bulk_opts: Vec<(&str, bool)> = vec![
        ("不询问", bulk == 0),
        ("10 个", bulk == 10),
        ("20 个", bulk == 20),
        ("50 个", bulk == 50),
        ("100 个", bulk == 100),
        ("200 个", bulk == 200),
    ];

    let new_btn = button(
        k,
        "新建库",
        Some(&PLUS),
        BtnKind::Normal,
        true,
        |s: &mut App, _tx: &mut Tx| s.open_new_library_dialog(),
    );

    card(k, 3, &LAYERS, "MOD 库", Some(new_btn))
        .child(field(k, "", true, rows))
        .child(field(
            k,
            "",
            false,
            vec![note(
                k,
                "MOD 原文件只存在自建库里，游戏目录的 addons 里放的是它的链接或副本。MOD 列表就是唯一真值：在列表里启用一份，就把它装进 addons 并按库内顺序写进 addonlist.txt；禁用一份，就把 addons 里那份撤掉、连同清单里那条一起删掉。这里的「移除」只删应用内的记录，磁盘上的 MOD 原样留着；「迁移」会把整个目录（含启用状态和加载顺序）搬到新位置，并同步改掉库路径。",
            )],
        ))
        .child(field(
            k,
            "元数据维护",
            false,
            vec![
                row().child(button(
                    k,
                    if s.meta_busy {
                        "刷写中…"
                    } else {
                        "按最新标准重刷 meta.json"
                    },
                    Some(&WRENCH),
                    BtnKind::Normal,
                    false,
                    |s: &mut App, _tx: &mut Tx| s.start_meta_normalize(),
                )),
                match &s.meta_report {
                    Some(Ok(rep)) => note(
                        k,
                        &{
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
                            format!("上次重刷：{}", parts.join(" · "))
                        },
                    ),
                    Some(Err(e)) => note_warn(k, &format!("上次重刷失败：{e}")),
                    None => note(
                        k,
                        "给库内每个 MOD 目录重写一份 meta.json：工坊字段（订阅数、收藏数、直链、更新时间…）按接口原样补齐，author 统一存成 SteamID64，昵称挪到 authorName。已经是新标准的文件不会重写。",
                    ),
                },
                note(
                    k,
                    "会联网批量取工坊数据，几千个 MOD 约几十秒；只对自建库有效。",
                ),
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
                    "关掉后启动不再自动跑，正在跑的也会立刻停（当前这条处理完即止）；之后用右键「校验」或详情面板单独拉。",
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
                    "「检查更新」「质检」「冲突检测」要处理的 MOD 超过这个数量时，先弹窗问一句再开始。默认 20：勾十几个查更新是日常操作，每次都拦一下只会烦；而整库那几千个点错一下就是几分钟（还会连着打几千次网络请求，容易撞 Steam 限流）。",
                ),
                note(k, "只影响这三个批量动作。单个 MOD 的启用、校验、删除都不问；选「不询问」就一律直接跑。"),
            ],
        ))
}

fn sec_verify(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let (badge, status_line) = match s.last_verify {
        Some((checked, bad, ms)) => {
            let secs = ms as f32 / 1000.0;
            if bad == 0 {
                (
                    pill(&format!("全部通过 · {checked}"), Tone::Ok, k),
                    format!("上次校验：{checked} 个全部通过（{secs:.1} 秒）。"),
                )
            } else {
                (
                    pill(&format!("{bad} 个异常"), Tone::Bad, k),
                    format!("上次校验：{checked} 个中 {bad} 个异常（{secs:.1} 秒）。打开库页的校验对话框或右键「校验」看明细。"),
                )
            }
        }
        None => (pill("未校验", Tone::Neutral, k), "还没跑过。".to_owned()),
    };
    let left = col()
        .w(250.0)
        .gap(8.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(button(
                    k,
                    if s.audit_running {
                        "校验中…"
                    } else {
                        "校验全部 MOD"
                    },
                    Some(&VERIFY),
                    BtnKind::Normal,
                    false,
                    |s: &mut App, _tx: &mut Tx| s.start_audit(crate::audit::JobKind::Verify),
                ))
                .child(link(k, "查看结果", |s, _tx| s.nav = 3)),
        )
        .child(note(k, &status_line));

    let mut right = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(0.0)
        .child(
            text("对当前库里的每个 MOD 依次执行下面这些操作（按实际执行顺序，和右键「校验」是同一套逻辑，只是不用一个个点）：")
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint)
                .wrap(),
        );
    for (i, (title, detail)) in VERIFY_STEPS.iter().enumerate() {
        right = right.child(
            row()
                .w_full()
                .items_start()
                .gap(6.0)
                .mt(6.0)
                .child(
                    text(format!("{}.", i + 1))
                        .font(TextStyle::new(11.5, 600.0))
                        .color(accent_text()),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(format!("{title} — {detail}"))
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_muted)
                            .wrap(),
                    ),
                ),
        );
    }
    right = right.child(note(
        k,
        "全部走完才写 meta.json；中途哪一步出错，磁盘上还是上一份记录，不会留半份。",
    ));

    card(
        k,
        4,
        &VERIFY,
        "MOD 校验",
        Some(badge),
    )
    .child(field(
        k,
        "",
        true,
        vec![row().w_full().items_start().gap(16.0).child(left).child(right)],
    ))
    .child(field(
        k,
        "",
        false,
        vec![note(
            k,
            "含「联网」的项每条都要查一次工坊，几千个 MOD 会连着跑一阵；只勾本地项（包内路径 / sha1）则可以完全离线、快得多。中途可以停止（等手上这条跑完）。进度、失败明细和「发现新版」的下载都显示在「下载」页。游戏库的 MOD 平铺存放、没有各自的 meta.json，这类库只记 sha1 与封面。",
        )],
    ))
}

fn sec_proxy(s: &App, k: &Kit) -> El {
    let proxy = s.settings.proxy.clone().unwrap_or_default();
    let http = s_str(&s.settings.proxy_mode, "none") == "http";
    let badge = if http && !proxy.is_empty() {
        pill("HTTP 代理", Tone::Ok, k)
    } else {
        pill("直连", Tone::Neutral, k)
    };

    let mut c_el = card(k, 5, &PROXY, "网络设置", Some(badge)).child(field(
        k,
        "全局代理",
        true,
        vec![
            thread_group(
                k,
                &[("无代理", !http), ("HTTP 代理", http)],
                true,
                |s, i| {
                    s.settings.proxy_mode =
                        Some(if i == 0 { "none" } else { "http" }.to_owned());
                },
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
        let mut proxy_row = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                TextInput::new(&s.set_proxy_input)
                    .placeholder("http://127.0.0.1:7890 或 127.0.0.1:7890")
                    .width(Some(360.0))
                    .on_edit(|s: &mut App| &mut s.set_proxy_input)
                    .on_submit(|s: &mut App, _tx: &mut Tx| {
                        let v = s.set_proxy_input.text.trim().to_owned();
                        if !v.is_empty() {
                            s.settings.proxy = Some(v);
                            s.settings.proxy_mode = Some("http".to_owned());
                        }
                    })
                    .build(k),
            )
            .child(button(
                k,
                "保存并启用",
                None,
                BtnKind::Normal,
                false,
                |s: &mut App, _tx: &mut Tx| {
                    let v = s.set_proxy_input.text.trim().to_owned();
                    if !v.is_empty() {
                        s.settings.proxy = Some(v);
                        s.settings.proxy_mode = Some("http".to_owned());
                    }
                },
            ));
        if !proxy.is_empty() {
            proxy_row = proxy_row.child(button(
                k,
                "清除",
                None,
                BtnKind::Ghost,
                false,
                |s: &mut App, _tx: &mut Tx| {
                    s.settings.proxy = None;
                    s.set_proxy_input = TextEdit::new("");
                    s.settings.proxy_mode = Some("none".to_owned());
                },
            ));
        }
        let mut body = vec![
            proxy_row,
            note(
                k,
                "只支持 http / https 代理，且必须带端口（如 127.0.0.1:7890）；保存时会校验，保存成功后自动启用 HTTP 代理。",
            ),
        ];
        if !proxy.is_empty() {
            body.push(note(k, &format!("当前已保存：{proxy}")));
        }
        c_el = c_el.child(field(k, "HTTP 代理地址", false, body));

        let mut auth_row = row()
            .w_full()
            .flex_wrap()
            .gap(8.0)
            .center_y()
            .child(
                TextInput::new(&s.set_proxy_user)
                    .placeholder("用户名")
                    .width(Some(170.0))
                    .on_edit(|s: &mut App| &mut s.set_proxy_user)
                    .build(k),
            )
            .child(
                TextInput::new(&s.set_proxy_pass)
                    .placeholder("密码")
                    .width(Some(170.0))
                    .on_edit(|s: &mut App| &mut s.set_proxy_pass)
                    .build(k),
            )
            .child(button(
                k,
                "保存",
                None,
                BtnKind::Normal,
                false,
                |s: &mut App, _tx: &mut Tx| {
                    let u = s.set_proxy_user.text.trim().to_owned();
                    let p = s.set_proxy_pass.text.clone();
                    s.settings.proxy_username = if u.is_empty() { None } else { Some(u) };
                    s.settings.proxy_password = if p.is_empty() { None } else { Some(p) };
                    s.toast("已保存代理认证");
                },
            ));
        if !s.set_proxy_user.text.trim().is_empty() {
            auth_row = auth_row.child(button(
                k,
                "取消认证",
                None,
                BtnKind::Ghost,
                false,
                |s: &mut App, _tx: &mut Tx| {
                    s.set_proxy_user = TextEdit::new("");
                    s.set_proxy_pass = TextEdit::new("");
                },
            ));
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
    let mut accel_body = vec![
        thread_group(k, &[("关闭", !accel), ("启用", accel)], true, |s, i| {
            s.set_accel = i == 1;
            s.settings.steam_accel = Some(i == 1);
        }),
        note(
            k,
            "用于代理程序内与 Steam 相关的请求（社区、商店、工坊、Web API、图片与 MOD 下载）：启用后自动开启 IP 优选并从中获取 IP，Steam 相关请求优先经本机加速转发；不可用时回退到全局代理，全局代理未开启则回退到直连。程序内其他请求始终走全局代理，全局代理未开启则直连。",
        ),
    ];
    if accel {
        accel_body.push(note(
            k,
            "尚未运行，Steam 相关请求已回退到直连。",
        ));
    }
    c_el = c_el.child(field(k, "Steam 浏览加速", false, accel_body));

    if !http || proxy.is_empty() {
        if s_str(&s.settings.request_mode, "anonymous") != "own_key" {
            c_el = c_el.child(field(
                k,
                "工坊浏览中转",
                false,
                vec![
                    note(
                        k,
                        "匿名模式下固定走内置中转：密钥留在 Worker 的 Secret 里，不用自己申请 Steam Web API Key；同一组筛选的列表在边缘缓存 5 分钟，多人共用时不容易撞限流。",
                    ),
                    note(
                        k,
                        "中转地址不再单独设置：要用自己的 Key 直连 Steam，请在「访问模式」里切到「API 模式」。",
                    ),
                ],
            ));
        }
    }
    c_el
}

fn sec_ip_optimize(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let on = s.set_ipopt;
    let badge = pill(if on { "已开启" } else { "已关闭" }, if on { Tone::Ok } else { Tone::Neutral }, k);
    let mut c_el = card(k, 6, &CROSSHAIR, "IP 优选", Some(badge)).child(field(
        k,
        "",
        true,
        vec![switch_line(
            k,
            "启用 IP 优选",
            &["自动向阿里 / 腾讯 / 360 / Google 的 DoH 查 cdn.steamusercontent.com 的候选 IP（再用几组 ECS 问出别的片区的节点），在本机逐个测速（TCP 握手 + 一次真实 HTTPS 校验），留下最快的节点。Steam 浏览加速启用后会自动从这里获取 IP；下载出口选「IP 优选」时会钉住这里最快的节点。关闭时 Steam 浏览加速会一并关闭，下载出口若为「IP 优选」则切回「跟随网络设置」。"],
            on,
            |s| {
                s.set_ipopt = !s.set_ipopt;
                s.settings.ip_optimize = Some(s.set_ipopt);
            },
        )],
    ));
    if on {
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
        let current_text = match (&current_ip, &custom) {
            (Some(ip), Some(_)) => format!("当前节点：{ip} · 手动指定"),
            (Some(ip), None) => format!("当前节点：{ip} · 自动选优（最快节点）"),
            (None, _) => "当前节点：—".to_owned(),
        };
        let (head_text, head_color) = if s.cdn_busy {
            ("正在测速…".to_owned(), c.text_muted)
        } else if let Some(e) = &s.cdn_error {
            (format!("测速失败：{e}"), danger_text())
        } else if let Some(b) = best {
            (
                format!(
                    "上次测速于 {} · 最快 {} · {} ms",
                    format_relative(Some(cache.measured_at)),
                    b.ip,
                    b.latency_ms
                ),
                c.text_muted,
            )
        } else {
            (
                "还没有测速结果".to_owned(),
                c.text_muted,
            )
        };

        let mut box_el = col()
            .w_full()
            .mt(12.0)
            .px(14.0)
            .py(12.0)
            .gap(0.0)
            .radius(10.0)
            .border(1.0, c.border_base)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .child(
                        text(head_text)
                            .font(TextStyle::new(12.0, 500.0))
                            .color(head_color),
                    )
                    .child(button(
                        k,
                        if s.cdn_busy { "测速中…" } else { "重新测速" },
                        None,
                        BtnKind::Ghost,
                        true,
                        |s: &mut App, _tx: &mut Tx| s.start_cdn_measure(),
                    )),
            )
            .child(note(
                k,
                if nodes.is_empty() {
                    "还没有测速结果。点「重新测速」跑一轮；开关打开后缓存过期时也会自动测。"
                } else {
                    "点一行右侧的「指定」固定使用该节点，再点一次取消、回到自动选优；点 IP 可复制。"
                },
            ));
        if !nodes.is_empty() {
            for (i, n) in nodes.iter().take(5).enumerate() {
                let ip = n.ip.clone();
                let ip_copy = n.ip.clone();
                let is_custom = custom.as_deref() == Some(n.ip.as_str());
                let mut r = row()
                    .w_full()
                    .center_y()
                    .gap(9.0)
                    .mt(6.0)
                    .px(9.0)
                    .py(5.0)
                    .radius(7.0)
                    .fill(if is_custom {
                        accent_soft()
                    } else {
                        Color::TRANSPARENT
                    })
                    .child(
                        text(format!("{}.", i + 1))
                            .font(TextStyle::new(11.0, 600.0))
                            .color(if is_custom { accent_text() } else { c.text_faint }),
                    )
                    .child(
                        row()
                            .w(128.0)
                            .cursor(rune::Cursor::Pointer)
                            .label("点击复制 IP")
                            .on_press(move |_s: &mut App, tx: &mut Tx| tx.copy(ip_copy.clone()))
                            .child(
                                text(n.ip.clone())
                                    .font(TextStyle::new(12.0, 550.0))
                                    .color(c.text_base),
                            ),
                    )
                    .child(
                        row().w(88.0).child(
                            text(format!("{} ms", n.latency_ms))
                                .font(TextStyle::new(11.5, 500.0))
                                .color(c.text_muted),
                        ),
                    )
                    .child(
                        row().w(0.0).grow(1.0).min_w(0.0).child(
                            text(n.source.clone().unwrap_or_default())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint)
                                .truncate(),
                        ),
                    )
                    .child(link(
                        k,
                        if is_custom { "取消" } else { "指定" },
                        move |s, _tx| {
                            if s.settings.download_cdn_ip.as_deref() == Some(ip.as_str()) {
                                s.settings.download_cdn_ip = None;
                                s.set_cdn_ip = TextEdit::new("");
                            } else {
                                s.settings.download_cdn_ip = Some(ip.clone());
                                s.set_cdn_ip = TextEdit::new(&ip);
                            }
                        },
                    ));
                if i + 1 == nodes.len().min(5) {
                    r = r.mb(4.0);
                }
                box_el = box_el.child(r);
            }
            if nodes.len() > 5 {
                box_el = box_el.child(note(k, &format!("共 {} 个可用节点，这里列出最快的 5 个。", nodes.len())));
            }
        }
        box_el = box_el
            .child(
                text("手动指定节点（可选）")
                    .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                    .color(c.text_faint)
                    .mt(10.0)
                    .mb(6.0),
            )
            .child(
                TextInput::new(&s.set_cdn_ip)
                    .placeholder("例如 203.0.113.10，留空 = 自动选优")
                    .width(Some(360.0))
                    .on_edit(|s: &mut App| &mut s.set_cdn_ip)
                    .on_submit(|s: &mut App, _tx: &mut Tx| {
                        let v = s.set_cdn_ip.text.trim().to_owned();
                        s.settings.download_cdn_ip = if v.is_empty() { None } else { Some(v) };
                        s.toast("已保存 CDN 节点");
                    })
                    .build(k),
            )
            .child(note(
                k,
                "不填就用测速最快的那一个；列表行尾的「指定」是同一个开关，点一次固定、再点一次取消。填了它就只用这一个 IP、不再自动测速——是「优选出来的也不好使」时的逃生口。内网 / 回环 / 非法地址会被自动清空，回到自动选优。",
            ));
        c_el = c_el.child(field(
            k,
            "",
            false,
            vec![note(k, &current_text), box_el],
        ));
    }
    c_el
}

fn sec_netcheck(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let (badge, head) = if s.net_busy {
        (pill("测试中…", Tone::Neutral, k), "正在并行探测七条链路…".to_owned())
    } else if let Some(r) = &s.net_report {
        let total = r.items.len();
        if r.failed > 0 {
            (
                pill(&format!("{} / {total} 通过", r.passed), Tone::Bad, k),
                format!(
                    "出口：{} · 通过 {} 条，失败 {} 条 · 用时 {} ms",
                    r.egress, r.passed, r.failed, r.elapsed_ms
                ),
            )
        } else {
            (
                pill(&format!("全部通过 · {total}"), Tone::Ok, k),
                format!(
                    "出口：{} · 通过 {} 条，失败 0 条 · 用时 {} ms",
                    r.egress, r.passed, r.elapsed_ms
                ),
            )
        }
    } else {
        (pill("未测试", Tone::Neutral, k), String::new())
    };

    let mut body: Vec<El> = vec![
        note(
            k,
            "把程序实际会连的链路各探一次：工坊接口、浏览列表、网页标签、封面与下载、DNS 解析、服务器列表、在线更新。判定沿用程序自己的口径：拿到 HTTP 响应就算通（4xx / 5xx 只代表这次请求被服务端拒了，链路本身是通的）。",
        ),
        row().mt(8.0).child(button(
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
        )),
    ];
    if !head.is_empty() {
        body.push(note(k, &head));
    }
    if let Some(r) = &s.net_report {
        let mut list = col().w_full().mt(8.0).gap(0.0).radius(9.0).border(1.0, c.border_base);
        for (i, it) in r.items.iter().enumerate() {
            let (label, fg, bg, bd) = match it.state {
                crate::diag::CheckState::Ok => ("通过", ok_text(), ok_soft(), ok_line()),
                crate::diag::CheckState::Slow => ("偏慢", warn_text(), Color::TRANSPARENT, warn_text().alpha(0.4)),
                crate::diag::CheckState::Warn => ("服务端异常", warn_text(), Color::TRANSPARENT, warn_text().alpha(0.4)),
                crate::diag::CheckState::Fail => ("不通", danger_text(), danger_soft(), danger_line()),
                crate::diag::CheckState::Skip => ("未启用", c.text_faint, Color::TRANSPARENT, c.border_base),
            };
            let mut row_el = row()
                .w_full()
                .items_start()
                .gap(10.0)
                .px(11.0)
                .py(8.0)
                .child(
                    row()
                        .px(6.0)
                        .py(2.0)
                        .radius(5.0)
                        .fill(bg)
                        .border(1.0, bd)
                        .child(
                            text(label.to_owned())
                                .font(TextStyle::new(10.5, 550.0))
                                .color(fg),
                        ),
                )
                .child(
                    col()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(8.0)
                                .child(
                                    text(it.label.to_owned())
                                        .font(TextStyle::new(12.0, 550.0))
                                        .color(c.text_base),
                                )
                                .child(
                                    text(if it.state == crate::diag::CheckState::Skip {
                                        String::new()
                                    } else {
                                        format!("{} ms", it.latency_ms)
                                    })
                                    .font(TextStyle::new(10.5, 500.0))
                                    .color(c.text_faint),
                                ),
                        )
                        .child(
                            text(it.detail.clone())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(if it.state == crate::diag::CheckState::Fail {
                                    danger_text()
                                } else {
                                    c.text_muted
                                })
                                .wrap(),
                        )
                        .child(
                            text(it.target.clone())
                                .font(TextStyle::new(10.0, 400.0))
                                .color(c.text_faint)
                                .truncate(),
                        ),
                );
            if let Some(h) = it.hint {
                row_el = row_el.child(
                    text(h.to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint)
                        .wrap(),
                );
            }
            if i + 1 < r.items.len() {
                row_el = row_el.border_sides([0.0, 0.0, 1.0, 0.0], c.border_base);
            }
            list = list.child(row_el);
        }
        body.push(list);
    }

    card(k, 7, &LINK, "网络测试", Some(badge)).child(field(k, "", true, body))
}

fn sec_servers(s: &App, k: &Kit) -> El {
    let via = s_bool(s.settings.server_via_proxy, false);
    let badge = pill(if via { "经代理" } else { "直连" }, if via { Tone::Ok } else { Tone::Neutral }, k);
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
            TextInput::new(&s.set_update_url)
                .placeholder("留空使用默认地址")
                .width(Some(460.0))
                .on_edit(|s: &mut App| &mut s.set_update_url)
                .build(k),
        )
        .child(button(
            k,
            "保存",
            None,
            BtnKind::Normal,
            true,
            |s: &mut App, _tx: &mut Tx| {
                let v = s.set_update_url.text.trim().to_owned();
                s.settings.update_url = if v.is_empty() { None } else { Some(v) };
            },
        ));

    let checked = s
        .settings
        .update_last_check
        .map(|at| format!("上次检查：{}", format_relative(Some(at))))
        .unwrap_or_else(|| "上次检查：从未".to_owned());
    let current_ver = format!("v{}", crate::theme::VERSION);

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
                    |s, i| {
                        s.settings.update_channel =
                            Some(if i == 0 { "stable" } else { "beta" }.to_owned());
                    },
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
                |s| flip(&mut s.settings.auto_check_update, true),
            )],
        ))
        .child(field(
            k,
            "手动检查",
            false,
            vec![
                row()
                    .gap(8.0)
                    .center_y()
                    .child(button(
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
                    ))
                    .child(
                        text(checked)
                            .font(TextStyle::new(11.5, 400.0))
                            .color(k.c.text_faint),
                    ),
                match &s.app_update_result {
                    Some(Ok(uc)) => {
                        let msg = if uc.newer {
                            format!(
                                "发现新版本 v{}（当前 {} · 频道 {}）{}",
                                uc.latest,
                                uc.current,
                                uc.channel,
                                uc.notes
                                    .as_deref()
                                    .filter(|n| !n.trim().is_empty())
                                    .map(|n| format!("：{}", n.trim()))
                                    .unwrap_or_default()
                            )
                        } else {
                            format!("已是最新版本 {}（频道 {}）", uc.current, uc.channel)
                        };
                        let fg = if uc.newer { accent_text() } else { ok_text() };
                        row()
                            .mt(8.0)
                            .items_start()
                            .gap(7.0)
                            .child(icon(if uc.newer { &UPDATE } else { &CHECK }, 14.0).color(fg))
                            .child(
                                row().w(0.0).grow(1.0).min_w(0.0).child(
                                    text(msg)
                                        .font(TextStyle::new(11.5, 500.0))
                                        .color(fg)
                                        .wrap(),
                                ),
                            )
                    }
                    Some(Err(e)) => note_warn(k, &format!("检查更新失败：{e}")),
                    None => note(
                        k,
                        &format!(
                            "查到的版本会跟当前 {current_ver} 比较（这一栏是手上这版程序，不随频道变）；「测试版」频道里的版本号带 -beta 后缀。"
                        ),
                    ),
                },
            ],
        ))
        .child(field(
            k,
            "更新地址（latest.json）",
            false,
            vec![
                url_row,
                note(k, "填 latest.json 的完整地址（支持 http / https）。留空就用内置的中转地址。"),
            ],
        ))
}

fn sec_debug(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let dbg = s_bool(s.settings.debug_mode, false);
    let fps = s_bool(s.settings.show_fps, true);
    let exp = s_bool(s.settings.experimental_features, true);
    let badge = pill(if dbg { "已开启" } else { "已关闭" }, if dbg { Tone::Ok } else { Tone::Neutral }, k);

    let shortcut = s
        .settings
        .debug_shortcut
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("Ctrl+F12")
        .to_owned();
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
                    .gap(8.0)
                    .center_y()
                    .child(
                        row()
                            .min_w(150.0)
                            .h(34.0)
                            .px(14.0)
                            .center_y()
                            .radius(6.0)
                            .border(1.0, c.border_strong)
                            .fill(crate::theme::tok::panel())
                            .child(
                                text(shortcut.clone())
                                    .font(TextStyle::new(12.5, 500.0).tracking(0.3))
                                    .color(c.text_base),
                            ),
                    )
                    .child(button(
                        k,
                        "恢复默认",
                        None,
                        BtnKind::Ghost,
                        true,
                        |s: &mut App, _tx: &mut Tx| {
                            s.settings.debug_shortcut = Some("Ctrl+F12".to_owned());
                            s.toast("快捷键已恢复默认 Ctrl+F12");
                        },
                    )),
                note(
                    k,
                    "默认 Ctrl+F12。只在程序窗口处于最前（有焦点）时生效，不会抢游戏或其它软件里的按键。",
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
                |s| flip(&mut s.settings.show_fps, true),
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
    let c = &k.c;
    let threads = s_u32(s.settings.download_threads, 4);
    let badge_text = if threads > 1 {
        format!("{threads} 线程")
    } else {
        "单线程".to_owned()
    };
    let badge = pill(
        &badge_text,
        if threads > 1 { Tone::Ok } else { Tone::Neutral },
        k,
    );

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

    let strategy = s.set_strategy;
    let block = s.set_block_mb;
    let block_enabled = strategy == 0;
    let block_opts: Vec<(&str, bool)> = [1u32, 2, 4, 8, 16]
        .iter()
        .map(|&n| {
            let l: &'static str = match n {
                1 => "1 MB",
                2 => "2 MB",
                4 => "4 MB",
                8 => "8 MB",
                _ => "16 MB",
            };
            (l, block == n)
        })
        .collect();

    let conc = s_u32(s.settings.max_concurrent_downloads, 2);
    let conc_opts: Vec<(&str, bool)> = [
        ("1 个", conc == 1),
        ("2 个", conc == 2),
        ("3 个", conc == 3),
        ("4 个", conc == 4),
        ("5 个", conc == 5),
    ]
    .to_vec();

    let egress = s_str(&s.settings.download_egress, "follow");
    let verify = s_bool(s.settings.verify_downloads, true);
    let notify = s_bool(s.settings.notifications, true);
    let auto_enable = s_bool(s.settings.auto_enable_after_download, false);
    let keep_old = s_bool(s.settings.keep_old_version_on_update, true);

    card(k, 11, &DOWNLOAD, "工坊下载", Some(badge))
        .child(field(
            k,
            "并发连接数",
            true,
            vec![
                thread_group(k, &thread_opts, true, |s, i| {
                    s.settings.download_threads = Some([1u32, 2, 4, 8, 16][i.min(4)]);
                }),
                note(
                    k,
                    "文件走 Steam CDN 直链（cdn.steamusercontent.com，详情接口直接给 file_url），匿名可下，不需要 SteamCMD、不用登录 Steam；下载按 Range 分块并发，游戏缓存里已有这份内容时直接本地复制。",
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
                        ("小块队列", "下完一块再取下一块", strategy == 0),
                        ("按线程均分", "一人一段下到底", strategy != 0),
                    ],
                    |s, i| {
                        s.set_strategy = i;
                        s.settings.download_strategy =
                            Some(if i == 0 { "queue" } else { "segmented" }.to_owned());
                    },
                ),
                note(
                    k,
                    "小块队列：把文件切成 16 MB 以内的小块排队，谁下完一块谁取下一块。各连接快慢不一时（Steam CDN 常见）不会互相等，整体速度最稳，默认选它。按线程均分：开始时就按线程数把文件切成几段，一人一段下到底。界面上每段正好一条线程，续传最直观；但只要有一段分到的连接慢，其它线程下完就只能干等。",
                ),
            ],
        ))
        .child(field(
            k,
            "小块大小",
            false,
            vec![
                thread_group(k, &block_opts, block_enabled, |s, i| {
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
                thread_group(k, &conc_opts, true, |s, i| {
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
                &["下完先核对文件大小和 VPK 结构，再算一遍 SHA1，跟下载直链里带的 SHA1 比对（Steam CDN 路径末尾那串 40 位十六进制就是文件指纹）。指纹对不上就删掉文件并报错，不会留一个坏 MOD 在库里；这份 sha1 顺手存进 meta.json，合集详情里能直接看到。关掉只保留体积和 VPK 魔数检查，校验更快但抓不出内容损坏。"],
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
                    |s, i| {
                        s.settings.download_egress = Some(
                            ["follow", "direct", "proxy", "cdn"][i.min(3)].to_owned(),
                        );
                    },
                ),
                note(
                    k,
                    "拉取 MOD 文件（cdn.steamusercontent.com）的出口，四选一：跟随网络设置（加速 → 全局代理 → 直连）、直连、代理（固定走已保存的 HTTP 代理，未填则直连）、IP 优选（直连并钉住最快的 CDN 节点，节点在「IP 优选」卡片维护）。其他请求不受这里影响；切换后排队与下载中的任务都按新出口走。",
                ),
                note(k, &format!("当前出口：{egress}。")),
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

fn fmt_bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if n as f64 >= GB {
        format!("{:.2} GB", n as f64 / GB)
    } else if n as f64 >= MB {
        format!("{:.1} MB", n as f64 / MB)
    } else if n as f64 >= KB {
        format!("{:.1} KB", n as f64 / KB)
    } else {
        format!("{n} B")
    }
}

fn sec_net(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let range = s.set_net_range;
    let metered = s_bool(s.settings.metered_guard, false);
    let snap = s.net_snapshot.as_ref();
    let bucket = |idx: usize| -> (u64, u64) {
        match snap {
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
    let (w_b, w_r) = bucket(1);
    let (i_b, i_r) = bucket(2);
    let (d_b, d_r) = bucket(0);
    let (o_b, o_r) = ([3usize, 4, 5, 6]).iter().fold((0u64, 0u64), |a, &idx| {
        let (b, r) = bucket(idx);
        (a.0 + b, a.1 + r)
    });
    let rows_data: [(&str, u64, u64); 4] = [
        ("工坊接口", w_b, w_r),
        ("封面与图片", i_b, i_r),
        ("MOD 下载", d_b, d_r),
        ("其他", o_b, o_r),
    ];
    let total_b = w_b + i_b + d_b + o_b;
    let total_r = w_r + i_r + d_r + o_r;
    let max_b = rows_data.iter().map(|r| r.1).max().unwrap_or(0).max(1);
    let badge = pill(&fmt_bytes(total_b), Tone::Neutral, k);

    let mut bars = col().w_full().pt(12.0).mt(10.0).gap(6.0);
    bars = bars.border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::text().alpha(0.07));
    for (name, bytes, reqs) in rows_data {
        let share = (bytes as f32 / max_b as f32).clamp(0.0, 1.0);
        let mut bar = row()
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .h(6.0)
            .radius(999.0)
            .fill(c.border_base);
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
                            .color(c.text_base),
                    ),
                )
                .child(bar)
                .child(
                    row().w(78.0).justify_end().child(
                        text(fmt_bytes(bytes))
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

    let range_note = match range {
        0 => "本次运行：从程序启动开始记账，重启后归零（已结算部分仍计入「今天 / 累计」）。",
        1 => "今天：本地时间当天 0 点起，跨天自动滚入「累计」。",
        _ => "累计：有记录以来的总和。",
    };

    card(k, 12, &PROXY, "网络与流量", Some(badge))
        .child(field(
            k,
            "",
            true,
            vec![switch_line(
                k,
                "节流模式",
                &["开着的时候，如果当前网络被系统标记为「按流量计费」（或者走的是蜂窝网络），点下载会先弹窗说明大概要花多少流量，确认了才入队。同一网络在本次运行内只提醒一次，换网络会重新提醒。"],
                metered,
                |s| flip(&mut s.settings.metered_guard, false),
            )],
        ))
        .child(field(
            k,
            "",
            false,
            vec![
                row()
                    .w_full()
                    .center_y()
                    .gap(10.0)
                    .child(
                        text("流量统计")
                            .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                            .color(c.text_faint),
                    )
                    .child(mini_seg(
                        k,
                        &[
                            ("本次", range == 0),
                            ("今天", range == 1),
                            ("累计", range == 2),
                        ],
                        |s, i| s.set_net_range = i,
                    ))
                    .child(row().w(0.0).grow(1.0))
                    .child(button(
                        k,
                        "清零",
                        None,
                        BtnKind::Ghost,
                        true,
                        |s: &mut App, _tx: &mut Tx| s.open_traffic_reset_confirm(),
                    )),
                row()
                    .w_full()
                    .items_end()
                    .gap(8.0)
                    .mt(12.0)
                    .child(
                        text(fmt_bytes(total_b))
                            .font(TextStyle::new(20.0, 700.0))
                            .color(c.text_base),
                    )
                    .child(
                        text(format!("{total_r} 次请求"))
                            .font(TextStyle::new(12.0, 400.0))
                            .color(c.text_muted),
                    ),
                bars,
                note(k, range_note),
                note(
                    k,
                    "只统计本程序自己发出的请求，算的是下行字节（请求头那几百字节不计）。界面渲染用的本地资源不经过网络，不在其中。",
                ),
            ],
        ))
}

fn sec_ext(s: &App, k: &Kit) -> El {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "—".to_owned());
    let (registered, matches, cmd) = &s.deeplink_status;
    let badge = if *registered && *matches {
        pill("已启用", Tone::Ok, k)
    } else if *registered {
        pill("已注册 · 路径已过期", Tone::Neutral, k)
    } else {
        pill("未注册", Tone::Neutral, k)
    };
    let proto_value = match (registered, cmd) {
        (true, Some(c)) => c.clone(),
        (true, None) => "已注册 saferoom://".to_owned(),
        (false, _) => "未注册 saferoom://".to_owned(),
    };
    let proto_action = if *matches {
        None
    } else {
        Some(link(k, "立即注册", |s, _tx| s.register_deeplink()))
    };
    let link_state = if *registered && *matches {
        "saferoom://item/<id> 与 saferoom://list/<id> 会交给当前程序处理"
    } else if *registered {
        "注册表里的 saferoom:// 指向的不是当前程序（可能移动过 exe）；点「立即注册」刷新"
    } else {
        "未注册：浏览器里的「使用SAFEROOM下载」按钮暂时唤起不了本程序"
    };
    card(k, 13, &LINK, "浏览器扩展联动", Some(badge))
    .child(field(
        k,
        "",
        true,
        vec![
            info_row(k, "当前程序", &exe, None, false),
            info_row(k, "协议注册", &proto_value, proto_action, false),
            info_row(k, "联动状态", link_state, None, true),
            row()
                .w_full()
                .items_start()
                .gap(8.0)
                .mt(14.0)
                .px(12.0)
                .py(10.0)
                .radius(9.0)
                .fill(danger_soft())
                .border(1.0, danger_line())
                .child(icon(&INFO, 14.0).color(danger_text()))
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text("装上配套浏览器扩展后，Steam 创意工坊的物品页会多出一个「使用SAFEROOM下载」按钮，点它就通过 saferoom://item/<物品ID> 把链接交给本程序；合集页的按钮走 saferoom://list/<合集ID>，本程序会把合集里的物品整包加进队列。首次点击浏览器会问「是否打开 SafeRoom」，勾选始终允许即可。")
                            .font(TextStyle::new(11.5, 400.0))
                            .color(danger_text())
                            .wrap(),
                    ),
                ),
        ],
    ))
}

fn sec_gamedir(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let dir = s.settings.game_dir();
    let located = dir.is_some();
    let badge = pill(
        if located { "已定位" } else { "未定位" },
        if located { Tone::Ok } else { Tone::Bad },
        k,
    );
    let addons = dir
        .as_ref()
        .map(|d| std::path::Path::new(d).join("left4dead2").join("addons"));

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
                        dir.clone()
                            .unwrap_or_else(|| "尚未设置".to_owned()),
                    )
                    .font(TextStyle::new(12.0, 400.0))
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

    let mut auto_row = row()
        .gap(8.0)
        .center_y()
        .child(button(
            k,
            "重新检测游戏位置",
            Some(&CROSSHAIR),
            BtnKind::Primary,
            false,
            |s: &mut App, _tx: &mut Tx| s.detect_game_dir(),
        ));
    if let Some(at) = s.settings.last_scan_at {
        auto_row = auto_row.child(
            text(format!("上次扫描 {}", format_relative(Some(at))))
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    }

    card(k, 14, &GAMEPAD, "游戏目录", Some(badge))
        .child(field(
            k,
            "当前路径",
            true,
            vec![
                path_row,
                note(
                    k,
                    "管理器通过注册表 + Steam libraryfolders.vdf 自动查找，每次启动会校验路径是否仍然有效。",
                ),
            ],
        ))
        .child(field(k, "自动检测", false, vec![auto_row]))
        .child(field(
            k,
            "手动指定",
            false,
            vec![
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        TextInput::new(&s.set_gamedir_input)
                            .placeholder("例如 D:\\SteamLibrary\\steamapps\\common\\Left 4 Dead 2")
                            .width(Some(380.0))
                            .on_edit(|s: &mut App| &mut s.set_gamedir_input)
                            .on_submit(|s: &mut App, _tx: &mut Tx| save_gamedir(s))
                            .build(k),
                    )
                    .child(button(
                        k,
                        "浏览",
                        Some(&FOLDER),
                        BtnKind::Normal,
                        false,
                        |s: &mut App, _tx: &mut Tx| s.open_browse_dialog(),
                    ))
                    .child(button(
                        k,
                        "保存",
                        None,
                        BtnKind::Normal,
                        false,
                        |s: &mut App, _tx: &mut Tx| save_gamedir(s),
                    )),
                note(k, "选择包含 left4dead2 文件夹的那一层即可。"),
            ],
        ))
        .child(field(
            k,
            "安装到游戏的方式",
            false,
            vec![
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
            ],
        ))
        .child(field(
            k,
            "",
            false,
            vec![switch_line(
                k,
                "锁定 addonlist.txt（只读）",
                &["游戏退出时会把 left4dead2\\addonlist.txt 整个重写一遍，在这里调好的加载顺序一关游戏就被冲掉。设成只读后游戏写不进去，顺序才能留住；本应用自己写之前会临时解锁、写完再锁回去。"],
                s_bool(s.settings.addonlist_lock, false),
                |s| flip(&mut s.settings.addonlist_lock, false),
            )],
        ))
}

fn save_gamedir(s: &mut App) {
    let v = s.set_gamedir_input.text.trim().to_owned();
    s.settings.game_dir = if v.is_empty() { None } else { Some(v) };
}

fn has_phrase(text: &str, phrase: &str) -> bool {
    text.contains(phrase)
}

fn toggle_phrase(text: &mut String, phrase: &str) {
    if let Some(pos) = text.find(phrase) {
        let end = pos + phrase.len();
        let before = text[..pos].trim_end().to_owned();
        let rest = text[end..].trim_start().to_owned();
        *text = if before.is_empty() {
            rest
        } else if rest.is_empty() {
            before
        } else {
            format!("{before} {rest}")
        };
    } else {
        let t = text.trim_end().to_owned();
        *text = if t.is_empty() {
            phrase.to_owned()
        } else {
            format!("{t} {phrase}")
        };
    }
}

fn sec_args(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let args = s.set_args_input.text.trim().to_owned();
    let n = args.split_whitespace().count();
    let badge = if n > 0 {
        pill(&format!("{n} 个参数"), Tone::Ok, k)
    } else {
        pill("未设置", Tone::Neutral, k)
    };

    let mut groups: Vec<El> = Vec::new();
    for (group, items) in LAUNCH_GROUPS.iter() {
        let mut chips = row().w(0.0).grow(1.0).min_w(0.0).flex_wrap().gap(6.0);
        for (insert, name, caution) in items.iter() {
            let on = has_phrase(&args, insert);
            let mut chip = row()
                .h(27.0)
                .px(9.0)
                .center_y()
                .gap(6.0)
                .radius(7.0)
                .border(
                    1.0,
                    if on && *caution {
                        danger_line()
                    } else if on {
                        accent_line()
                    } else {
                        c.border_base
                    },
                )
                .fill(if on && *caution {
                    danger_soft()
                } else if on {
                    accent_soft()
                } else {
                    crate::theme::tok::panel2()
                })
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label((*insert).to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    let mut t = s.set_args_input.text.clone();
                    toggle_phrase(&mut t, insert);
                    s.set_args_input = TextEdit::new(t);
                    s.settings.launch_options = Some(s.set_args_input.text.clone());
                })
                .child(
                    text((*insert).to_owned())
                        .font(TextStyle::new(11.0, 500.0))
                        .color(if on {
                            if *caution {
                                danger_text()
                            } else {
                                accent_text()
                            }
                        } else {
                            c.text_faint
                        }),
                );
            let name_color = if on && *caution {
                danger_text()
            } else if on {
                accent_text()
            } else if *caution {
                danger_text()
            } else {
                c.text_muted
            };
            chip = chip.child(
                text((*name).to_owned())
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
                        text((*group).to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
                )
                .child(chips),
        );
    }

    let option_line = args.clone();
    let option_line_copy = option_line.clone();
    let command_line = if args.is_empty() {
        "left4dead2.exe".to_owned()
    } else {
        format!("left4dead2.exe {args}")
    };

    let mut copy_args_btn = row()
        .h(22.0)
        .px(7.0)
        .center_y()
        .gap(4.0)
        .radius(6.0)
        .cursor(rune::Cursor::Pointer)
        .label("复制这段参数原文")
        .child(icon(&COPY, 12.0).color(c.text_faint))
        .child(
            text("复制".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    if !args.is_empty() {
        let a = args.clone();
        copy_args_btn = copy_args_btn.on_press(move |_s: &mut App, tx: &mut Tx| {
            tx.copy(a.clone());
        });
    }

    let preview_line = |label: &str, value: &str, extra: Option<El>| -> El {
        let mut line = row()
            .w_full()
            .center_y()
            .gap(10.0)
            .px(12.0)
            .py(7.0)
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(12.0, 500.0))
                    .color(c.text_muted),
            )
            .child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    text(value.to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_base)
                        .wrap(),
                ),
            );
        if let Some(e) = extra {
            line = line.child(e);
        }
        line
    };

    let preview = col()
        .w_full()
        .radius(8.0)
        .border(1.0, c.border_base)
        .fill(crate::theme::tok::panel())
        .child(preview_line(
            "启动选项",
            if option_line.is_empty() {
                "（空）"
            } else {
                &option_line
            },
            Some(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(button(
                        k,
                        "复制",
                        Some(&COPY),
                        BtnKind::Ghost,
                        true,
                        move |_s: &mut App, tx: &mut Tx| {
                            tx.copy(option_line_copy.clone());
                        },
                    ))
                    .child(button(
                        k,
                        "写入 Steam",
                        Some(&STEAMID),
                        BtnKind::Ghost,
                        true,
                        |s: &mut App, _tx: &mut Tx| s.sync_steam_args_confirm(),
                    )),
            ),
        ))
        .child(
            row()
                .w_full()
                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                .child(preview_line("命令行", &command_line, None)),
        );

    let bottom = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .pt(12.0)
        .pb(8.0)
        .child(button(
            k,
            if n > 0 {
                "使用以上参数启动"
            } else {
                "启动游戏"
            },
            Some(&PLAY),
            BtnKind::Primary,
            false,
            |s: &mut App, tx: &mut Tx| {
                if let Some(dir) = s.settings.game_dir() {
                    let exe = std::path::Path::new(&dir)
                        .join("left4dead2")
                        .join("left4dead2.exe");
                    if exe.exists() {
                        let _ = tx.open_path(exe);
                    }
                }
            },
        ))
        .child(button(
            k,
            "清空",
            None,
            BtnKind::Normal,
            false,
            |s: &mut App, _tx: &mut Tx| {
                s.set_args_input = TextEdit::new("");
                s.settings.launch_options = None;
            },
        ))
        .child(
            text("只存在本应用里；要 Steam 也带上就点「写入 Steam」".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );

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
                        text("参数")
                            .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                            .color(c.text_faint),
                    )
                    .child(copy_args_btn),
                TextInput::new(&s.set_args_input)
                    .placeholder("-novid -console -windowed -noborder")
                    .width(Some(700.0))
                    .on_edit(|s: &mut App| &mut s.set_args_input)
                    .on_change(|s: &mut App, _tx: &mut Tx| {
                        s.settings.launch_options = Some(s.set_args_input.text.clone());
                    })
                    .build(k),
                note(
                    k,
                    "空格分隔，值里带空格就用双引号包住（如 +exec \"my cfg.cfg\"）。下面两个按钮对应两种用法：带参数启动会直接执行 left4dead2.exe（需要 Steam 已登录，且不会叠加 Steam 里那串选项）；复制启动选项则是给 Steam 用的，粘到「库 → 右键 Left 4 Dead 2 → 属性 → 启动选项」。",
                ),
            ],
        ))
        .child(field(
            k,
            "常用参数（点一下加入 / 再点移除）",
            false,
            groups,
        ))
        .child(field(k, "预览", false, vec![preview]))
        .child(bottom)
}

fn sec_files(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let active = s.settings.active_library();
    let lib_path = active
        .map(|l| l.path.clone())
        .unwrap_or_else(|| "—".to_owned());
    let game_dir = s.settings.game_dir();
    let addons = game_dir
        .as_ref()
        .map(|d| std::path::Path::new(d).join("left4dead2").join("addons"));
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
            |s: &mut App, _tx: &mut Tx| s.open_bundle_dialog(),
        ))
        .child(button(
            k,
            "导入配置",
            Some(&IMPORT),
            BtnKind::Normal,
            true,
            |s: &mut App, _tx: &mut Tx| s.open_bundle_dialog(),
        ));

    let enabled = s.mods.iter().filter(|m| m.enabled).count();

    let mut rows: Vec<El> = Vec::new();
    let p = lib_path.clone();
    rows.push(info_row(
        k,
        "当前库目录",
        &lib_path,
        Some(link(k, "打开", move |_s, tx| {
            let _ = tx.open_path(p.clone());
        })),
        false,
    ));
    let a = addons
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "尚未设置游戏目录".to_owned());
    rows.push(info_row(
        k,
        "addons 目录",
        &a,
        addons.clone().map(|p| {
            link(k, "打开", move |_s, tx| {
                let _ = tx.open_path(p.clone());
            })
        }),
        false,
    ));
    let al = addonlist
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "尚未设置游戏目录".to_owned());
    rows.push(info_row(
        k,
        "addonlist.txt",
        &al,
        addonlist.clone().map(|p| {
            link(k, "定位", move |_s, tx| {
                let _ = tx.open_path(p.clone());
            })
        }),
        false,
    ));
    let cfg = config.to_string_lossy().to_string();
    let cfg_path = config.clone();
    rows.push(info_row(
        k,
        "配置文件",
        &cfg,
        Some(link(k, "打开", move |_s, tx| {
            let _ = tx.open_path(cfg_path.clone());
        })),
        false,
    ));
    let scan = s
        .settings
        .last_scan_at
        .map(|at| crate::data::format_date(at))
        .unwrap_or_else(|| "—".to_owned());
    rows.push(info_row(k, "上次扫描", &scan, None, false));
    rows.push(info_row(
        k,
        "统计",
        &format!("{} 个 Mod · 已启用 {enabled}", s.mods.len()),
        None,
        true,
    ));

    let reset = row()
        .w_full()
        .items_start()
        .gap(14.0)
        .mt(12.0)
        .pt(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::text().alpha(0.07))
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
                .child(note(
                    k,
                    "删掉本机全部配置并重启，回到第一次打开的样子。MOD 文件、库目录、游戏目录都不动。",
                )),
        )
        .child(
            row()
                .h(34.0)
                .px(14.0)
                .center_y()
                .gap(7.0)
                .radius(8.0)
                .border(1.0, danger_line())
                .fill(danger_soft())
                .cursor(rune::Cursor::Pointer)
                .label("初始化")
                .child(icon(&REFRESH, 13.0).color(danger_text()))
                .child(
                    text("初始化".to_owned())
                        .font(TextStyle::new(13.0, 500.0))
                        .color(danger_text()),
                ),
        );

    card(k, 16, &FILE, "文件与数据", Some(actions))
        .child(field(k, "", true, rows))
        .child(reset)
        .child(el().h(8.0))
}

fn sec_about(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let ver = format!("v{}", crate::theme::VERSION);
    let data_dir = s
        .settings
        .active_library()
        .map(|l| std::path::Path::new(&l.path).join(".saferoom").to_string_lossy().to_string())
        .unwrap_or_else(|| "（尚未选择 MOD 库）".to_owned());
    let cfg_dir = crate::data::config_dir().to_string_lossy().to_string();
    let mut env = col()
        .w_full()
        .gap(4.0)
        .mt(12.0)
        .px(12.0)
        .py(10.0)
        .radius(8.0)
        .fill(crate::theme::tok::text().alpha(0.045));
    let env_rows = [
        ("当前原型", format!("Rune PoC · {ver}")),
        ("界面框架", "Rune（Rust 自绘）".to_owned()),
        ("数据目录", data_dir),
        ("配置目录", cfg_dir),
    ];
    for (key, val) in env_rows {
        env = env.child(
            row()
                .w_full()
                .gap(14.0)
                .child(
                    row().w(92.0).child(
                        text(key.to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint),
                    ),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(val)
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_muted)
                            .truncate(),
                    ),
                ),
        );
    }
    let mut tags = row().w_full().flex_wrap().gap(6.0).mt(14.0);
    for t in ["Rust 2021", "Rune（自绘 UI）", "serde_json", "ureq"] {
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
            text("安全屋 SafeRoom —— L4D2 MOD 管理器（Rune 原型）。装 MOD 的活都在本机完成：解析 VPK、读写 addonlist、浏览工坊下载、整理合集与加载清单、检测冲突。")
                .font(TextStyle::new(12.5, 400.0))
                .color(c.text_muted)
                .wrap(),
            env,
            tags,
        ],
    ))
}

// ---------------------------------------------------------------------------
// 页面
// ---------------------------------------------------------------------------

pub fn settings_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let head = col()
        .w_full()
        .px(26.0)
        .pt(22.0)
        .pb(16.0)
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
        .gap(4.0)
        .pt(12.0)
        .pb(2.0)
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
                    tx.scroll_into_view(format!("set-sec-{i}"));
                })
                .child(
                    text((*label).to_owned())
                        .font(TextStyle::new(12.0, if active { 600.0 } else { 400.0 }))
                        .color(if active { Color::WHITE } else { c.text_muted }),
                )
        }));

    let mut cards: Vec<El> = vec![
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
    let stack = col()
        .key("settings-scroll")
        .w(760.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .gap(16.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .pb(10.0)
        .children(cards);

    col()
        .key("settings-view")
        .w_full()
        .h_full()
        .gradient(crate::theme::tok::bg_top(), crate::theme::tok::bg_bottom())
        .child(head)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .justify_center()
                .child(
                    row()
                        .key("settings-body")
                        .w(1200.0)
                        .h_full()
                        .min_h(0.0)
                        .px(26.0)
                        .pb(30.0)
                        .gap(20.0)
                        .child(nav)
                        .child(stack)
                        .child(col().w(168.0)),
                ),
        )
}
