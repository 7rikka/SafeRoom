//! 工具箱（对应原版 `src/views/ToolboxView.vue`）：含喷漆、服务器、音效、准星、SteamID 等页签。

use rune::{Color, El, Icon, ScrollSpec, TextStyle, TextEdit, Tx, col, el, hex, icon, row, text};
use rune_kit::{Kit, Slider, TextInput};

use crate::icons::{
    ALERT, ARROW_DOWN, ARROW_UP, AUDIO, BAN, CHECK, CHEVRON_DOWN, COPY, CROSSHAIR, DOWNLOAD,
    EXTERNAL, FILE, FILTER, FOLDER, IMAGE, INFO, LAYERS, PACKAGE, PENCIL, PLAY, PLUS, REFRESH,
    SEARCH, SERVERS, SHIELD, SPRAY, STAR, STEAMID, TRASH, USER, VPK, WRENCH, X,
};
use super::library::toggle_switch;
use crate::theme::{BtnKind, button, button_ic, fmt_size};
use crate::App;

#[derive(Clone, Copy)]
pub struct Crosshair {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub alpha: u8,
    pub thickness: u8,
    pub dynamic: u8,
}

impl Default for Crosshair {
    fn default() -> Self {
        Self {
            r: 138,
            g: 182,
            b: 220,
            alpha: 255,
            thickness: 2,
            dynamic: 1,
        }
    }
}

struct Tab {
    label: &'static str,
    hint: &'static str,
    icon: &'static Icon,
}

fn tabs() -> [Tab; 9] {
    [
        Tab { label: "喷漆制作", hint: "图片 → VTF + VMT → VPK", icon: &SPRAY },
        Tab { label: "VPK 工具", hint: "拆包 / 封包 / 结构预览", icon: &VPK },
        Tab { label: "VTF 解析", hint: "看头部字段、mip 链、资源目录", icon: &LAYERS },
        Tab { label: "自定义准星", hint: "调颜色粗细，导出控制台代码", icon: &CROSSHAIR },
        Tab { label: "SteamID", hint: "任意格式的 SteamID 互转", icon: &STEAMID },
        Tab { label: "服务器", hint: "搜索、查询、直连", icon: &crate::icons::SERVERS },
        Tab { label: "游戏路径", hint: "官方 VPK / 散装路径与相互覆盖来源", icon: &LAYERS },
        Tab { label: "人物资源", hint: "按人物查看模型、贴图、脚本与语音", icon: &USER },
        Tab { label: "音效缓存", hint: "按目录里的 wav / mp3 重建 sound.cache", icon: &AUDIO },
    ]
}

fn head(k: &Kit) -> El {
    let c = &k.c;
    col()
        .w_full()
        .gap(4.0)
        .mb(14.0)
        .child(
            text("工具箱")
                .font(TextStyle::new(21.0, 700.0).lh(28.0).tracking(0.4))
                .color(c.text_base),
        )
        .child(
            text("喷漆制作、VPK 拆包封包、服务器查询都在这里")
                .font(TextStyle::new(12.0, 400.0).lh(16.0))
                .color(c.text_faint),
        )
}

fn tab_bar(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let mut bar = row()
        .key("tool-tabs")
        .gap(3.0)
        .px(3.0)
        .py(3.0)
        .radius(10.0)
        .fill(crate::theme::tok::fill())
        .border(1.0, c.border_base)
        .border_layout()
        .flex_wrap();
    let exp = s.settings.experimental_features != Some(false);
    for (i, t) in tabs().iter().enumerate() {
        // 主线「实验性功能」关掉时隐藏「游戏路径」「人物资源」两页
        if !exp && matches!(i, 6 | 7) {
            continue;
        }
        let active = s.tool_tab == i;
        let mut tab = row()
            .h(30.0)
            .px(13.0)
            .gap(6.0)
            .center_y()
            .radius(7.0)
            .cursor(rune::Cursor::Pointer)
            .label(t.hint.to_owned())
            .on_press(move |s: &mut App, _tx: &mut Tx| s.enter_tool_tab(i))
            .child(icon(t.icon, 15.0).color(if active { crate::theme::tok::accent_text() } else { c.text_faint }))
            .child(
                text(t.label.to_owned())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(if active { crate::theme::tok::accent_text() } else { c.text_faint }),
            );
        if active {
            // SlideThumb：白底 + --shadow-sm + 1px 主色内描边
            tab = tab
                .fill(crate::theme::tok::seg_active())
                .border(1.0, crate::theme::tok::accent_line())
                .box_shadow(rune::Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 3.0,
                    spread: 0.0,
                    color: Color::BLACK.alpha(0.10),
                    inset: false,
                });
        } else {
            tab = tab.hover_fill(crate::theme::tok::hover());
        }
        bar = bar.child(tab);
    }
    row().w_full().mb(16.0).child(bar)
}

fn panel(k: &Kit, title: &str) -> El {
    let c = &k.c;
    col()
        .w_full()
        .gap(12.0)
        .px(16.0)
        .py(14.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            text(title.to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
}

fn mini_btn(k: &Kit, ic: &'static Icon, label: &str) -> El {
    let c = &k.c;
    row()
        .size(24.0, 24.0)
        .radius(6.0)
        .center()
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .border_layout()
        .hover_border(crate::theme::tok::border_strong())
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .child(icon(ic, 13.0).color(c.text_faint))
}

// ---------------------------------------------------------------------------
// SteamID
// ---------------------------------------------------------------------------

fn steamid_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let res = crate::steamid::parse(&s.sid_input.text);
    let mut card = col()
        .w(780.0)
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base);
    // .panel-head：h2 13/600 tracking .3，mb 12
    card = card.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(10.0)
            .mb(12.0)
            .child(
                text("SteamID 转换")
                    .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                    .color(c.text_base),
            ),
    );
    // .field：label mb5 / input / hint mt5，field mb12
    let mut field = col()
        .w_full()
        .mb(12.0)
        .child(
            row()
                .w_full()
                .mb(5.0)
                .child(
                    text("任意一种都能认")
                        .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                        .color(c.text_faint),
                ),
        )
        .child(
            TextInput::new(&s.sid_input)
                .placeholder("SteamID64 / STEAM_1:0:11101 / [U:1:22202] / 好友代码 / 主页链接")
                .width(Some(746.0))
                .height(34.0)
                .text_style(TextStyle::new(12.5, 400.0).lh(14.4).mono())
                .on_edit(|s: &mut App| &mut s.sid_input)
                .build(k)
                .key("sid-input")
                .fill(crate::theme::tok::panel()),
        )
        .child(
            row()
                .w_full()
                .mt(5.0)
                .child({
                    let hint_str = "支持 SteamID64（7656…）、旧版 STEAM_X:Y:Z、Steam3 [U:1:…]、纯好友代码、steamcommunity.com/profiles/… 链接和 steam://url/SteamIDPage/… 深链。";
                    let mut spans = Vec::new();
                    for part in [
                        "STEAM_X:Y:Z",
                        "[U:1:…]",
                        "steamcommunity.com/profiles/…",
                        "steam://url/SteamIDPage/…",
                    ] {
                        if let Some(pos) = hint_str.find(part) {
                            spans.push(
                                rune::Span::new(pos, pos + part.len())
                                    .mono()
                                    .color(c.text_muted),
                            );
                        }
                    }
                    rune::rich(hint_str, spans)
                        .font(TextStyle::new(10.5, 400.0).lh(18.375))
                        .color(c.text_faint)
                        .wrap()
                        .w_full()
                }),
        );
    card = card.child(field);

    if let Some(id) = &res.id {
        card = card.child(
            row()
                .w_full()
                .gap(0.0)
                .mb(10.0)
                .child(
                    text("识别为：")
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                )
                .child(
                    text(id.from.clone())
                        .font(TextStyle::new(11.0, 600.0))
                        .color(c.text_muted),
                ),
        );
        let rows: Vec<(&str, String, bool)> = vec![
            ("SteamID64", id.id64.clone(), false),
            ("旧版 SteamID", id.legacy.clone(), false),
            ("旧版（宇宙位 0）", id.legacy0.clone(), false),
            ("Steam3", id.steam3.clone(), false),
            ("账户 ID / 好友代码", id.account_id.clone(), false),
            ("个人主页", id.profile_url.clone(), true),
            ("L4D2 工坊作品", id.workshop_url.clone(), true),
        ];
        let mut list = col().w_full().gap(6.0);
        for (label, value, is_url) in rows {
            let v_copy = value.clone();
            let v_open = value.clone();
            let mut r = row()
                .w_full()
                .center_y()
                .gap(10.0)
                .px(9.0)
                .py(7.0)
                .radius(8.0)
                .fill(crate::theme::tok::panel2())
                .border(1.0, c.border_base)
                .border_layout()
                .child(
                    text(label.to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                        .w(132.0),
                )
                .child(
                    text(value.clone())
                        .font(TextStyle::new(12.0, 400.0).mono())
                        .color(c.text_base)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                );
            let mut acts = row().gap(4.0);
            if is_url {
                acts = acts.child(mini_btn(k, &EXTERNAL, "在浏览器里打开").on_press(
                    move |_s: &mut App, tx: &mut Tx| {
                        let _ = tx.open_url(&v_open);
                    },
                ));
            }
            acts = acts.child(mini_btn(k, &COPY, &format!("复制{label}")).on_press(
                move |_s: &mut App, tx: &mut Tx| tx.copy(v_copy.clone()),
            ));
            r = r.child(acts);
            list = list.child(r);
        }
        card = card.child(list);
    } else if !s.sid_input.text.trim().is_empty() {
        let mut bad = col()
            .w_full()
            .mb(10.0)
            .px(11.0)
            .py(9.0)
            .radius(8.0)
            .fill(crate::theme::tok::danger_soft())
            .border(1.0, crate::theme::tok::danger_line())
            .border_layout()
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(icon(&ALERT, 13.0).color(crate::theme::tok::danger_text()))
                    .child(
                        text(res.error.clone().unwrap_or_default())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(crate::theme::tok::danger_text()),
                    ),
            );
        if let Some(hint) = &res.hint {
            bad = bad.child(
                row().w_full().mt(4.0).child(
                    text(hint.clone())
                        .font(TextStyle::new(10.5, 400.0).lh(18.375))
                        .color(c.text_muted)
                        .wrap()
                        .w_full(),
                ),
            );
        }
        card = card.child(bad);
    }
    let _ = WRENCH;
    row().w_full().child(card)
}

// ---------------------------------------------------------------------------
// 自定义准星
// ---------------------------------------------------------------------------

/// 对齐主线 `copyXhair()`：复制完成后给成功/失败提示，避免点了没反应
fn xh_copy_handler(
    text: String,
    what: &'static str,
) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |_s: &mut App, tx: &mut Tx| {
        let text = text.clone();
        tx.copy_then(text, move |s: &mut App, res, _tx| {
            if res.is_ok() {
                s.toast(format!("{what}已复制，去控制台粘贴就行"));
            } else {
                s.toast_err("复制失败，手动选中下面的代码复制吧");
            }
        });
    }
}

fn xh_card(k: &Kit, head: El) -> El {
    let c = &k.c;
    col()
        .w(0.0)
        .min_w(0.0)
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(head)
}

fn crosshair_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let xh = s.xh;
    let rgb = hex(&format!("#{:02x}{:02x}{:02x}", xh.r, xh.g, xh.b))
        .unwrap_or(Color::WHITE);
    let color = rgb.alpha(xh.alpha as f32 / 255.0);

    let clamp_u8 = |v: i32| -> u8 { v.clamp(0, 255) as u8 };

    // ---- 第一栏：预览 ----
    let head1 = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            text("预览".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(crate::theme::neutral_chip(
            &format!(
                "粗细 {} · {}",
                xh.thickness,
                if xh.dynamic != 0 { "动态" } else { "静态" }
            ),
            k,
        ));

    // 背景：游戏场景 / 亮墙 / 暗处 / 草地
    let bgs: [(&str, &str, &str); 4] = [
        ("游戏场景", "#4a4438", "#161512"),
        ("亮墙", "#f2f3f5", "#cdd1d7"),
        ("暗处", "#1a1c1f", "#08090a"),
        ("草地", "#4a6b32", "#2c4320"),
    ];
    let bg = s.xh_bg.min(bgs.len() - 1);
    let bg_top = hex(bgs[bg].1).unwrap();
    let bg_bot = hex(bgs[bg].2).unwrap();

    // 准星四臂（取景框 120 像素 → 舞台高 210）
    let scale = 210.0 / 120.0;
    let tw = (xh.thickness.max(1) as f32) * scale;
    let arm_len = 20.0 * scale;
    let gap = 10.0 * scale;
    let cross = col()
        .center()
        .child(el().w(tw).h(arm_len).fill(color))
        .child(el().h(gap))
        .child(
            row()
                .center_y()
                .child(el().w(arm_len).h(tw).fill(color))
                .child(el().w(gap * 2.0).h(tw))
                .child(el().w(arm_len).h(tw).fill(color)),
        )
        .child(el().h(gap))
        .child(el().w(tw).h(arm_len).fill(color));

    let mut dots = row()
        .gap(6.0)
        .px(7.0)
        .py(5.0)
        .radius(999.0)
        .fill(hex("#000000").unwrap().alpha(0.28));
    for (i, (name, top, bot)) in bgs.iter().enumerate() {
        let active = bg == i;
        let _ = (top, bot);
        dots = dots.child(
            row()
                .size(15.0, 15.0)
                .radius(7.5)
                .gradient(hex(top).unwrap(), hex(bgs[i].2).unwrap())
                .border(
                    1.5,
                    if active {
                        Color::WHITE
                    } else {
                        crate::theme::tok::panel().alpha(0.35)
                    },
                )
                .cursor(rune::Cursor::Pointer)
                .label(format!("预览背景：{name}"))
                .on_press(move |s: &mut App, _tx: &mut Tx| s.xh_bg = i),
        );
    }
    let stage = row()
        .w_full()
        .h(210.0)
        .radius(8.0)
        .clip_rounded(8.0)
        .gradient(bg_top, bg_bot)
        .border(1.0, c.border_base)
        .center()
        .child(cross)
        .child(row().pin(None, Some(10.0), Some(10.0), None).child(dots));

    let hint1 = if xh.dynamic != 0 {
        "动态准星在游戏里会随武器散布张开 —— 不同枪的散布不一样，这里只画基础形态（动态关闭时的大小）。"
    } else {
        "静态准星永远是固定大小（竞技玩家常用）。"
    };

    // 配色预设
    let presets: [(&str, &str, Crosshair); 5] = [
        ("默认", "官方原始配色（淡蓝）", Crosshair { r: 138, g: 182, b: 220, alpha: 255, ..xh }),
        ("纯绿", "在沼泽等绿植场景最扎眼", Crosshair { r: 0, g: 255, b: 0, ..xh }),
        ("纯红", "高对比，背景亮时更清楚", Crosshair { r: 255, g: 0, b: 0, ..xh }),
        ("亮青", "深色背景下的经典选择", Crosshair { r: 0, g: 255, b: 255, ..xh }),
        ("隐形", "全透明，准星完全不可见", Crosshair { alpha: 0, ..xh }),
    ];
    let mut preset_row = row().w_full().gap(8.0).flex_wrap();
    for (name, note, st) in presets {
        let dot_col = hex(&format!("#{:02x}{:02x}{:02x}", st.r, st.g, st.b))
            .unwrap_or(Color::WHITE)
            .alpha(st.alpha as f32 / 255.0);
        preset_row = preset_row.child(
            row()
                .gap(7.0)
                .center_y()
                .px(11.0)
                .py(6.0)
                .radius(7.0)
                .fill(crate::theme::tok::panel2())
                .border(1.0, c.border_base)
                .hover_border(crate::theme::tok::accent())
                .cursor(rune::Cursor::Pointer)
                .label(note.to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    s.xh = st;
                    s.xh_r = TextEdit::new(st.r.to_string());
                    s.xh_g = TextEdit::new(st.g.to_string());
                    s.xh_b = TextEdit::new(st.b.to_string());
                })
                .child(
                    row()
                        .size(12.0, 12.0)
                        .radius(6.0)
                        .fill(dot_col)
                        .border(1.0, hex("#000000").unwrap().alpha(0.35)),
                )
                .child(
                    text(name.to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_base),
                ),
        );
    }

    let col1 = xh_card(k, head1)
        .child(stage)
        .child(
            text(hint1.to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint)
                .wrap(),
        )
        .child(
            col()
                .w_full()
                .mt(6.0)
                .gap(10.0)
                .child(
                    text("配色预设".to_owned())
                        .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                        .color(c.text_base),
                )
                .child(preset_row),
        );

    // ---- 第二栏：参数 ----
    let head2 = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            text("参数".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(button(
            k,
            "恢复默认",
            Some(&REFRESH),
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| {
                s.xh = Crosshair::default();
                s.xh_r = TextEdit::new("138");
                s.xh_g = TextEdit::new("182");
                s.xh_b = TextEdit::new("220");
            },
        ));

    let label_row = |l: &str, v: String| -> El {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(
                text(l.to_owned())
                    .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                    .color(c.text_faint),
            )
            .child(
                text(v)
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_faint),
            )
    };

    let chan = |label: &str, idx: u8, field: &TextEdit, key: &'static str| -> El {
        col()
            .gap(4.0)
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_muted),
            )
            .child(
                TextInput::new(field)
                    .width(Some(68.0))
                    .height(34.0)
                    .text_style(TextStyle::new(12.0, 400.0).mono())
                    .on_edit(move |s: &mut App| match idx {
                        0 => &mut s.xh_r,
                        1 => &mut s.xh_g,
                        _ => &mut s.xh_b,
                    })
                    .on_change(move |s: &mut App, _tx: &mut Tx| {
                        let parsed = match idx {
                            0 => s.xh_r.text.trim().parse::<i32>(),
                            1 => s.xh_g.text.trim().parse::<i32>(),
                            _ => s.xh_b.text.trim().parse::<i32>(),
                        };
                        if let Ok(v) = parsed {
                            let v = v.clamp(0, 255) as u8;
                            match idx {
                                0 => s.xh.r = v,
                                1 => s.xh.g = v,
                                _ => s.xh.b = v,
                            }
                        }
                    })
                    .build(k)
                    .key(key),
            )
    };
    let rgb_row = row()
        .w_full()
        .gap(8.0)
        .items_end()
        .child(chan("R", 0, &s.xh_r, "xh-r"))
        .child(chan("G", 1, &s.xh_g, "xh-g"))
        .child(chan("B", 2, &s.xh_b, "xh-b"))
        .child(row().w(0.0).grow(1.0))
        .child(
            col()
                .gap(4.0)
                .child(
                    text("色板".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                )
                .child(
                    row()
                        .w(68.0)
                        .h(30.0)
                        .px(2.0)
                        .py(2.0)
                        .radius(6.0)
                        .fill(crate::theme::tok::panel2())
                        .border(1.0, c.border_base)
                        .child(row().w_full().h_full().radius(4.0).fill(rgb)),
                ),
        );
    let slider_alpha = Slider::new("xh-alpha", xh.alpha as f32)
        .range(0.0..=255.0)
        .step(1.0)
        .fill()
        .on_change(|s: &mut App, v: f32, _done: bool| {
            s.xh.alpha = v.round().clamp(0.0, 255.0) as u8;
        })
        .build(k);
    let slider_thick = Slider::new("xh-thick", xh.thickness as f32)
        .range(1.0..=5.0)
        .step(1.0)
        .fill()
        .on_change(|s: &mut App, v: f32, _done: bool| {
            s.xh.thickness = v.round().clamp(1.0, 5.0) as u8;
        })
        .build(k);

    let col2 = xh_card(k, head2)
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(label_row(
                    "颜色",
                    format!("{}, {}, {}", xh.r, xh.g, xh.b),
                ))
                .child(rgb_row),
        )
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(label_row("透明度", xh.alpha.to_string()))
                .child(slider_alpha),
        )
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(label_row("粗细", format!("{} 像素", xh.thickness)))
                .child(slider_thick),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(12.0)
                .child(
                    text("动态准星".to_owned())
                        .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                        .color(c.text_faint),
                )
                .child(toggle_switch(xh.dynamic != 0, |s: &mut App, _tx: &mut Tx| {
                    s.xh.dynamic = if s.xh.dynamic != 0 { 0 } else { 1 };
                })),
        );

    // ---- 第三栏：控制台代码 ----
    let commands = vec![
        format!("cl_crosshair_red {}", xh.r),
        format!("cl_crosshair_green {}", xh.g),
        format!("cl_crosshair_blue {}", xh.b),
        format!("cl_crosshair_alpha {}", xh.alpha),
        format!("cl_crosshair_thickness {}", xh.thickness),
        format!("cl_crosshair_dynamic {}", xh.dynamic),
    ];
    let console_code = commands
        .iter()
        .map(|c| format!("{c};"))
        .collect::<Vec<_>>()
        .join(" ");
    let autoexec = {
        let mut lines = vec![
            "// ===== L4D2 准星（由 SafeRoom 工具箱 · 自定义准星 导出）=====".to_owned(),
            "// 粘进 left4dead2\\cfg\\autoexec.cfg，每次开游戏自动生效".to_owned(),
        ];
        lines.extend(commands.iter().cloned());
        lines.join("\n")
    };
    let code_console = console_code.clone();
    let code_autoexec = autoexec.clone();

    let code_box = |txt: String| -> El {
        col()
            .w_full()
            .px(14.0)
            .py(12.0)
            .radius(8.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .child(
                text(txt)
                    .font(TextStyle::new(12.0, 400.0).mono().lh(21.0))
                    .color(c.text_base)
                    .wrap(),
            )
    };

    let head3 = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            text("控制台代码".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(button(
            k,
            "复制代码",
            Some(&COPY),
            BtnKind::Primary,
            true,
            xh_copy_handler(code_console.clone(), "控制台代码"),
        ));

    let col3 = xh_card(k, head3)
        .child(
            text("进游戏按 ~ 呼出控制台，整段粘进去回车即可生效".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint)
                .wrap(),
        )
        .child(code_box(console_code))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(10.0)
                .mt(4.0)
                .child(
                    text("autoexec.cfg".to_owned())
                        .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                        .color(c.text_base),
                )
                .child(button(
                    k,
                    "复制片段",
                    Some(&COPY),
                    BtnKind::Ghost,
                    true,
                    xh_copy_handler(code_autoexec.clone(), "autoexec.cfg 片段"),
                )),
        )
        .child(
            text("粘到 left4dead2\\cfg\\autoexec.cfg，每次开游戏自动生效。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint)
                .wrap(),
        )
        .child(code_box(autoexec));

    // 与主线 `.xh-grid` 的媒体查询一致（1180 / 760 按 1.25× 折算到 Rune 布局坐标，
    // 同 titlebar 断点）：宽窗口三栏（预览 / 参数 / 交付）；上排两栏 + 交付整行；单列竖排。
    if s.win_w <= 608.0 {
        return col()
            .w_full()
            .gap(14.0)
            .child(col1.w_full())
            .child(col2.w_full())
            .child(col3.w_full());
    }
    if s.win_w <= 944.0 {
        return col()
            .w_full()
            .gap(14.0)
            .child(
                row()
                    .w_full()
                    .gap(14.0)
                    .items_start()
                    .child(col1.w(0.0).min_w(0.0).flex_basis(0.0).grow(1.0))
                    .child(col2.w(0.0).min_w(0.0).flex_basis(0.0).grow(0.9)),
            )
            .child(col3.w_full());
    }
    row()
        .w_full()
        .gap(14.0)
        .items_start()
        .child(col1.w(0.0).min_w(0.0).flex_basis(0.0).grow(1.0))
        .child(col2.w(0.0).min_w(0.0).flex_basis(0.0).grow(0.9))
        .child(col3.w(0.0).min_w(0.0).flex_basis(0.0).grow(1.15))
}

// ---------------------------------------------------------------------------
// 游戏路径（简版：列出游戏目录里的官方 VPK / 关键路径）
// ---------------------------------------------------------------------------

fn vn_seg_btn(
    k: &Kit,
    label: &str,
    active: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    row()
        .h(26.0)
        .px(10.0)
        .center_y()
        .radius(6.0)
        .fill(if active {
            crate::theme::tok::panel()
        } else {
            Color::TRANSPARENT
        })
        .box_shadow(if active {
            rune::Shadow {
                x: 0.0,
                y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: crate::theme::tok::shadow().alpha(0.08),
                inset: false,
            }
        } else {
            rune::Shadow {
                x: 0.0,
                y: 0.0,
                blur: 0.0,
                spread: 0.0,
                color: Color::TRANSPARENT,
                inset: false,
            }
        })
        .cursor(rune::Cursor::Pointer)
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, if active { 600.0 } else { 400.0 }))
                .color(if active { c.text_base } else { c.text_faint }),
        )
}

fn vn_seg(k: &Kit, children: Vec<El>) -> El {
    let c = &k.c;
    row()
        .gap(0.0)
        .px(2.0)
        .py(2.0)
        .radius(8.0)
        .fill(crate::theme::tok::panel2())
        .border(1.0, c.border_base)
        .border_layout()
        .children(children)
}

fn vn_stat(k: &Kit, num: &str, label: &str, tail: &str, warn: bool) -> El {
    let c = &k.c;
    let mut b = row()
        .gap(4.0)
        .px(9.0)
        .py(4.0)
        .radius(7.0)
        .border(
            1.0,
            if warn {
                crate::theme::tok::warn_line()
            } else {
                c.border_base
            },
        )
        .border_layout()
        .fill(if warn {
            crate::theme::tok::warn_soft()
        } else {
            crate::theme::tok::panel2()
        })
        .child(
            text(num.to_owned())
                .font(TextStyle::new(12.0, 600.0).mono())
                .color(if warn {
                    crate::theme::tok::warn_text()
                } else {
                    c.text_base
                }),
        )
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(if warn {
                    crate::theme::tok::warn_text()
                } else {
                    c.text_faint
                }),
        );
    if !tail.is_empty() {
        b = b.child(
            text(tail.to_owned())
                .font(TextStyle::new(10.0, 400.0))
                .color(c.text_faint),
        );
    }
    b
}

fn rel_game_path(game_dir: &str, p: &str) -> String {
    let low = p.to_lowercase();
    let gd = game_dir.trim_end_matches(['\\', '/']).to_lowercase();
    let rest = if !gd.is_empty() && low.starts_with(&gd) {
        &p[gd.len()..]
    } else {
        p
    };
    rest.trim_start_matches(['\\', '/']).replace('/', "\\")
}

fn vanilla_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            text("游戏路径".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(
            row()
                .h(26.0)
                .center_y()
                .gap(5.0)
                .px(9.0)
                .radius(999.0)
                .border(1.0, c.border_base)
                .border_layout()
                .fill(crate::theme::tok::panel2())
                .child(icon(&INFO, 13.0).color(c.text_faint))
                .child(
                    text("说明".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    let head = head.mb(8.0);
    let mut card = col()
        .key("vn-card")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(16.0)
        .pt(15.0)
        .pb(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(head);

    if let Some(err) = &s.vn_error {
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(crate::theme::tok::danger().alpha(0.07))
                .border(1.0, crate::theme::tok::danger().alpha(0.28))
                .child(icon(&ALERT, 15.0).color(crate::theme::tok::accent_text()))
                .child(
                    col().w(0.0).grow(1.0).min_w(0.0).child(
                        text(err.clone())
                            .font(TextStyle::new(12.0, 500.0))
                            .color(crate::theme::tok::accent_text())
                            .wrap(),
                    ),
                ),
        );
        return card;
    }
    let Some(idx) = &s.vn else {
        return card.child(
            col()
                .w_full()
                .grow(1.0)
                .center()
                .child(
                    text("正在整理官方路径索引…".to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    };

    // 统计
    let stats = row()
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .mb(10.0)
        .child(vn_stat(k, &fmt_num(idx.count), "条路径", "", false))
        .child(vn_stat(
            k,
            &fmt_num(idx.multi_paths),
            "条相互覆盖",
            "",
            idx.multi_paths > 0,
        ))
        .child(vn_stat(
            k,
            &fmt_num(idx.vpk_sources),
            "个 VPK 来源",
            &format!("（涉及 {} 条路径）", fmt_num(idx.vpk_paths)),
            false,
        ))
        .child(vn_stat(
            k,
            &fmt_num(idx.loose_sources),
            "个散装来源",
            &format!("（涉及 {} 条路径）", fmt_num(idx.loose_paths)),
            false,
        ));

    // 过滤条
    let search = row()
        .grow(1.0)
        .min_w(200.0)
        .child(
            TextInput::new(&s.vn_kw)
                .placeholder("按路径关键字过滤，例如 sound/weapons/katana")
                .leading_icon(&SEARCH)
                .width(None)
                .height(32.0)
                .text_style(TextStyle::new(12.0, 400.0).mono())
                .on_edit(|s: &mut App| &mut s.vn_kw)
                .on_change(|s: &mut App, _tx: &mut Tx| s.vn_page = 0)
                .build(k)
                .key("vn-search")
                .fill(crate::theme::tok::panel()),
        );

    let mut cov_seg = Vec::new();
    for (i, label) in ["全部", "相互覆盖", "单一来源"].iter().enumerate() {
        cov_seg.push(vn_seg_btn(k, label, s.vn_overlap == i, move |s: &mut App, _tx: &mut Tx| {
            s.vn_overlap = i;
            s.vn_page = 0;
        }));
    }
    let mut kind_seg = Vec::new();
    for (i, label) in ["全部", "生效为 VPK", "生效为散装"].iter().enumerate() {
        kind_seg.push(vn_seg_btn(k, label, s.vn_kind == i, move |s: &mut App, _tx: &mut Tx| {
            s.vn_kind = i;
            s.vn_page = 0;
        }));
    }
    let mut order_seg = Vec::new();
    for (i, label) in ["路径 A–Z", "来源数优先"].iter().enumerate() {
        order_seg.push(vn_seg_btn(k, label, s.vn_order == i, move |s: &mut App, _tx: &mut Tx| {
            s.vn_order = i;
            s.vn_page = 0;
        }));
    }
    let bar = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .mb(10.0)
        .child(search)
        .child(vn_seg(k, cov_seg))
        .child(vn_seg(k, kind_seg))
        .child(vn_seg(k, order_seg));

    // 过滤 + 排序
    let kw = s.vn_kw.text.trim().to_lowercase();
    let mut matched: Vec<&crate::vanilla::Entry> = idx
        .entries
        .iter()
        .filter(|e| {
            if !kw.is_empty() && !e.path.contains(&kw) {
                return false;
            }
            let multi = e.sources.len() > 1;
            match s.vn_overlap {
                1 if !multi => return false,
                2 if multi => return false,
                _ => {}
            }
            let eff = e.sources.first().map(|x| x.kind).unwrap_or("");
            match s.vn_kind {
                1 if eff != "vpk" => return false,
                2 if eff != "loose" => return false,
                _ => {}
            }
            true
        })
        .collect();
    if s.vn_order == 1 {
        matched.sort_by(|a, b| {
            b.sources
                .len()
                .cmp(&a.sources.len())
                .then_with(|| a.path.cmp(&b.path))
        });
    }

    const PAGE: usize = 50;
    let total = matched.len();
    let page_count = ((total + PAGE - 1) / PAGE).max(1);
    let page = s.vn_page.min(page_count - 1);
    let from = page * PAGE;
    let to = (from + PAGE).min(total);

    // 列表
    let head_row = row()
        .w_full()
        .gap(18.0)
        .px(6.0)
        .pt(8.0)
        .pb(7.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                text("路径".to_owned())
                    .font(TextStyle::new(10.5, 500.0).tracking(0.4))
                    .color(c.text_faint),
            ),
        )
        .child(
            row().w(0.0).grow(1.2).min_w(0.0).child(
                text("来源（按优先级从高到低）".to_owned())
                    .font(TextStyle::new(10.5, 500.0).tracking(0.4))
                    .color(c.text_faint),
            ),
        );

    let mut rows: Vec<El> = vec![head_row];
    if total == 0 {
        rows.push(
            col()
                .w_full()
                .py(30.0)
                .center()
                .gap(6.0)
                .child(icon(&INFO, 17.0).color(c.text_faint))
                .child(
                    text("没有符合条件的路径".to_owned())
                        .font(TextStyle::new(12.0, 600.0))
                        .color(c.text_muted),
                )
                .child(
                    text("换个关键字，或把筛选切回「全部」。".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    }
    for e in matched.iter().skip(from).take(PAGE) {
        let multi = e.sources.len() > 1;
        let mut left = col()
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .gap(5.0)
            .child(
                text(e.path.clone())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(c.text_base)
                    .wrap(),
            );
        if multi {
            left = left.child(
                row()
                    .center_y()
                    .gap(4.0)
                    .px(6.0)
                    .py(1.0)
                    .radius(5.0)
                    .fill(crate::theme::tok::warn_text().alpha(0.10))
                    .border(1.0, crate::theme::tok::warn_text().alpha(0.30))
                    .child(icon(&LAYERS, 11.0).color(crate::theme::tok::warn_text()))
                    .child(
                        text(format!("{} 处来源 · 相互覆盖", e.sources.len()))
                            .font(TextStyle::new(10.0, 500.0))
                            .color(crate::theme::tok::warn_text()),
                    ),
            );
        }
        let mut sources_col = col().w(0.0).grow(1.2).min_w(0.0).gap(5.0);
        for src in &e.sources {
            let is_vpk = src.kind == "vpk";
            let mut meta = row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(
                    row()
                        .h(17.0)
                        .px(6.0)
                        .center_y()
                        .radius(4.0)
                        .fill(if is_vpk {
                            crate::theme::tok::info_text().alpha(0.08)
                        } else {
                            crate::theme::tok::panel()
                        })
                        .border(
                            1.0,
                            if is_vpk {
                                crate::theme::tok::info_text().alpha(0.28)
                            } else {
                                c.border_strong
                            },
                        )
                        .child(
                            text(if is_vpk { "VPK" } else { "散装" }.to_owned())
                                .font(TextStyle::new(10.0, 600.0).tracking(0.3))
                                .color(if is_vpk {
                                    crate::theme::tok::info_text()
                                } else {
                                    c.text_muted
                                }),
                        ),
                );
            if src.effective {
                meta = meta.child(
                    row()
                        .h(17.0)
                        .px(6.0)
                        .gap(2.0)
                        .center_y()
                        .radius(4.0)
                        .fill(crate::theme::tok::ok().alpha(0.08))
                        .border(1.0, crate::theme::tok::ok().alpha(0.28))
                        .child(icon(&CHECK, 11.0).color(crate::theme::tok::ok_text()))
                        .child(
                            text("生效中".to_owned())
                                .font(TextStyle::new(10.0, 600.0))
                                .color(crate::theme::tok::ok_text()),
                        ),
                );
            } else {
                meta = meta.child(
                    row()
                        .h(17.0)
                        .px(6.0)
                        .center_y()
                        .radius(4.0)
                        .border(1.0, c.border_strong)
                        .child(
                            text("被覆盖".to_owned())
                                .font(TextStyle::new(10.0, 400.0))
                                .color(c.text_faint),
                        ),
                );
            }
            meta = meta.child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    text(src.label.clone())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted)
                        .truncate(),
                ),
            );

            let sp = src.path.clone();
            let ep = e.path.clone();
            let vpk_path = sp.clone();
            let loose_path = sp.clone();
            let acts = row()
                .center_y()
                .gap(3.0)
                .child(
                    row()
                        .size(22.0, 22.0)
                        .center()
                        .radius(5.0)
                        .hover_fill(crate::theme::tok::text().alpha(0.05))
                        .cursor(rune::Cursor::Pointer)
                        .label("复制来源路径")
                        .on_press(move |_s: &mut App, tx: &mut Tx| tx.copy(sp.clone()))
                        .child(icon(&COPY, 12.0).color(c.text_faint)),
                )
                .child(if is_vpk {
                    row()
                        .size(22.0, 22.0)
                        .center()
                        .radius(5.0)
                        .hover_fill(crate::theme::tok::text().alpha(0.05))
                        .cursor(rune::Cursor::Pointer)
                        .label("在 VPK 工具里打开这个 VPK，并定位到这个文件")
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            s.open_vpk_path(&vpk_path);
                            preview_vpk_entry(s, &ep);
                        })
                        .child(icon(&PACKAGE, 12.0).color(c.text_faint))
                } else {
                    row()
                        .size(22.0, 22.0)
                        .center()
                        .radius(5.0)
                        .hover_fill(crate::theme::tok::text().alpha(0.05))
                        .cursor(rune::Cursor::Pointer)
                        .label("在资源管理器中定位")
                        .on_press(move |_s: &mut App, tx: &mut Tx| {
                            let dir = std::path::Path::new(&loose_path)
                                .parent()
                                .map(|d| d.display().to_string())
                                .unwrap_or_else(|| loose_path.clone());
                            let _ = tx.open_path(dir);
                        })
                        .child(icon(&FOLDER, 12.0).color(c.text_faint))
                });

            let src_box = col()
                .w_full()
                .gap(3.0)
                .px(7.0)
                .py(5.0)
                .radius(7.0)
                .fill(if src.effective {
                    crate::theme::tok::ok().alpha(0.05)
                } else {
                    crate::theme::tok::panel2()
                })
                .border(
                    1.0,
                    if src.effective {
                        crate::theme::tok::ok().alpha(0.28)
                    } else {
                        c.border_base
                    },
                )
                .opacity(if src.effective { 1.0 } else { 0.78 })
                .child(meta)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(
                            row().w(0.0).grow(1.0).min_w(0.0).child(
                                text(rel_game_path(&idx.game_dir, &src.path))
                                    .font(TextStyle::new(11.0, 400.0))
                                    .color(if src.effective {
                                        c.text_muted
                                    } else {
                                        c.text_faint
                                    })
                                    .truncate(),
                            ),
                        )
                        .child(acts),
                );
            sources_col = sources_col.child(src_box);
        }
        rows.push(
            row()
                .w_full()
                .gap(18.0)
                .px(6.0)
                .py(9.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::text().alpha(0.045))
                .fill(if multi {
                    crate::theme::tok::warn_text().alpha(0.03)
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(if multi {
                    crate::theme::tok::warn_text().alpha(0.08)
                } else {
                    crate::theme::tok::text().alpha(0.04)
                })
                .child(left)
                .child(sources_col),
        );
    }

    let list_scroll = col()
        .key("vn-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(0.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .children(rows);

    let range_text = if total == 0 {
        "没有匹配的路径".to_owned()
    } else {
        format!("第 {}–{} 条 · 共命中 {} 条", from + 1, to, fmt_num(total))
    };
    let page_btn = |label: &str, enabled: bool, delta: i32| -> El {
        let mut b = row()
            .h(27.0)
            .px(11.0)
            .center_y()
            .radius(7.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .opacity(if enabled { 1.0 } else { 0.45 })
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_muted),
            );
        if enabled {
            b = b
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    let cur = s.vn_page as i32 + delta;
                    s.vn_page = cur.max(0) as usize;
                });
        }
        b
    };
    let footer = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .pt(9.0)
        .mt(2.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
        .child(
            text(range_text)
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(page_btn("上一页", page > 0, -1))
                .child(
                    text(format!("{} / {}", page + 1, page_count))
                        .font(TextStyle::new(11.0, 500.0))
                        .color(c.text_muted),
                )
                .child(page_btn("下一页", page + 1 < page_count, 1)),
        );

    card.child(stats)
        .child(bar)
        .child(list_scroll)
        .child(footer)
}

/// 原版卡片头部的幽灵小按钮（打开 / 关闭 / 解包 / 封包 / 导出 / 清空）
fn card_ghost(
    label: &str,
    ic: &'static Icon,
    disabled: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let fg = if disabled {
        crate::theme::tok::text3()
    } else {
        crate::theme::tok::text2()
    };
    let mut b = row()
        .h(28.0)
        .px(10.5)
        .gap(7.0)
        .center_y()
        .radius(8.0)
        .label(label.to_owned())
        .child(icon(ic, 14.0).color(fg))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 500.0))
                .color(fg),
        );
    if disabled {
        b = b.opacity(0.45);
    } else {
        b = b
            .cursor(rune::Cursor::Pointer)
            .hover_fill(crate::theme::tok::text().alpha(0.05))
            .on_press(press);
    }
    b
}

fn vpk_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;

    /* ---------- 左卡：结构预览 ---------- */
    let mut left_title = row()
        .center_y()
        .gap(8.0)
        .min_w(0.0)
        .child(
            text("结构预览")
                .font(TextStyle::new(13.0, 600.0).lh(22.0).tracking(0.3))
                .color(c.text_base),
        );
    if let Some(v) = &s.vpk {
        left_title = left_title
            .child(
                text(v.file_name.clone())
                    .font(TextStyle::new(11.5, 500.0))
                    .color(c.text_muted)
                    .truncate(),
            )
            .child(crate::theme::neutral_chip(&format!("v{}", v.version), k))
            .child(crate::theme::neutral_chip(
                &format!("{} 个文件 · {}", v.entries.len(), fmt_size(v.total_bytes)),
                k,
            ));
    }
    let has_vpk = s.vpk.is_some();
    let left_actions = row()
        .gap(8.0)
        .center_y()
        .child(card_ghost("打开", &FOLDER, false, |_s: &mut App, tx: &mut Tx| {
            let options = rune::FileDialogOptions {
                title: "打开 VPK".to_owned(),
                filters: vec![("VPK 文件".to_owned(), vec!["vpk".to_owned()])],
                ..Default::default()
            };
            tx.open_file(options, |s: &mut App, result, _tx| {
                if let Ok(Some(path)) = result {
                    let p = path.to_string_lossy().to_string();
                    s.open_vpk_path(&p);
                }
            });
        }))
        .child(card_ghost("关闭", &X, !has_vpk, |s: &mut App, _tx: &mut Tx| {
            s.vpk = None;
            s.vpk_preview = None;
            s.vpk_error = None;
            s.vpk_msg = None;
            s.vpk_filter = TextEdit::new("");
            s.vpk_input = TextEdit::new("");
        }))
        .child(card_ghost("解包", &PACKAGE, !has_vpk, |s: &mut App, _tx: &mut Tx| {
            s.extract_vpk()
        }))
        .child(card_ghost("封包", &PACKAGE, false, |s: &mut App, _tx: &mut Tx| {
            s.toast_info("封包：选择目录重新打成 VPK，后续版本支持");
        }));
    let left_head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .mb(12.0)
        .child(left_title)
        .child(left_actions);

    let mut left_body = col().w_full().grow(1.0).min_h(0.0);
    if let Some(err) = &s.vpk_error {
        left_body = left_body.child(
            row()
                .w_full()
                .mb(10.0)
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(crate::theme::tok::danger().alpha(0.07))
                .border(1.0, crate::theme::tok::danger().alpha(0.28))
                .child(icon(&ALERT, 15.0).color(crate::theme::tok::accent_text()))
                .child(
                    text(err.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(crate::theme::tok::accent_text())
                        .wrap(),
                ),
        );
    }
    if let Some(msg) = &s.vpk_msg {
        left_body = left_body.child(
            row()
                .w_full()
                .mb(10.0)
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(crate::theme::tok::ok().alpha(0.09))
                .border(1.0, crate::theme::tok::ok().alpha(0.28))
                .child(icon(&CHECK, 14.0).color(crate::theme::tok::ok_text()))
                .child(
                    text(msg.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(crate::theme::tok::ok_text())
                        .wrap(),
                ),
        );
    }
    let left_body = match &s.vpk {
        None => left_body.child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .center()
                .gap(5.0)
                .child(icon(&PACKAGE, 22.0).color(crate::theme::tok::text3()))
                .child(
                    text("选一个 vpk 文件看它的内部结构".to_owned())
                        .font(TextStyle::new(12.5, 400.0))
                        .color(crate::theme::tok::text2()),
                )
                .child(
                    text("只读目录树，不会解压出文件".to_owned())
                        .font(TextStyle::new(14.0, 400.0))
                        .color(crate::theme::tok::text3()),
                ),
        ),
        Some(v) => {
            let q = s.vpk_filter.text.trim().to_lowercase();
            let filtered: Vec<&crate::vpk::VpkEntry> = v
                .entries
                .iter()
                .filter(|e| q.is_empty() || e.path.to_lowercase().contains(&q))
                .collect();
            let shown_max = 200usize;
            let tools = row()
                .w_full()
                .center_y()
                .gap(12.0)
                .flex_wrap()
                .mb(7.0)
                .child(
                    TextInput::new(&s.vpk_filter)
                        .placeholder("筛选文件名，可带目录（hud/vgui）")
                        .leading_icon(&SEARCH)
                        .width(Some(300.0))
                        .on_edit(|s: &mut App| &mut s.vpk_filter)
                        .build(k)
                        .key("vpk-filter"),
                )
                .child(
                    text(if q.is_empty() {
                        format!(
                            "共 {} 个文件 · {} 个分卷{}",
                            v.entries.len(),
                            v.archives,
                            if v.archives > 0 {
                                format!(" · 目录树 {} KB", (v.tree_size / 1024).max(1))
                            } else {
                                String::new()
                            }
                        )
                    } else {
                        format!("筛出 {} 个文件", filtered.len())
                    })
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_faint),
                );
            let mut rows: Vec<El> = Vec::new();
            for e in filtered.iter().take(shown_max) {
                let path = e.path.clone();
                let size = e.total_len();
                let active = s
                    .vpk_preview
                    .as_ref()
                    .map(|(p, _)| p == &e.path)
                    .unwrap_or(false);
                rows.push(
                    row()
                        .w_full()
                        .h(28.0)
                        .center_y()
                        .gap(8.0)
                        .px(8.0)
                        .radius(6.0)
                        .fill(if active {
                            crate::theme::tok::accent().alpha(0.08)
                        } else {
                            Color::TRANSPARENT
                        })
                        .hover_fill(crate::theme::tok::text().alpha(0.035))
                        .cursor(rune::Cursor::Pointer)
                        .label(path.clone())
                        .on_press(move |s: &mut App, _tx: &mut Tx| preview_vpk_entry(s, &path))
                        .child(icon(&FILE, 12.0).color(c.text_faint))
                        .child(
                            row().w(0.0).grow(1.0).min_w(0.0).child(
                                text(e.path.clone())
                                    .font(TextStyle::new(11.5, 400.0))
                                    .color(c.text_base)
                                    .truncate(),
                            ),
                        )
                        .child(
                            text(fmt_size(size))
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint),
                        ),
                );
            }
            let mut list = col().w_full().gap(0.0);
            if filtered.is_empty() {
                list = list.child(
                    row().w_full().h(90.0).center().child(
                        text("没有文件名包含该关键字的条目".to_owned())
                            .font(TextStyle::new(12.0, 400.0))
                            .color(c.text_faint),
                    ),
                );
            } else {
                list = list.child(col().w_full().gap(0.0).children(rows));
                if filtered.len() > shown_max {
                    list = list.child(
                        text(format!(
                            "仅显示前 {shown_max} 条（共 {} 条），输入关键字缩小范围。",
                            filtered.len()
                        ))
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                        .mt(8.0),
                    );
                }
            }
            left_body
                .child(tools)
                .child(
                    col()
                        .key("vpk-list")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .pb(0.0)
                        .child(list),
                )
        }
    };
    let left_card = col()
        .key("vpk-card")
        .w(0.0)
        .grow(1.15)
        .h_full()
        .min_h(0.0)
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(left_head)
        .child(left_body);

    /* ---------- 右卡：预览 ---------- */
    let preview = s.vpk_preview.clone();
    let right_head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .mb(12.0)
        .child(
            row().center_y().gap(8.0).min_w(0.0).child(
                text("预览")
                    .font(TextStyle::new(13.0, 600.0).lh(22.0).tracking(0.3))
                    .color(c.text_base),
            ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(card_ghost(
                    "导出",
                    &DOWNLOAD,
                    preview.is_none(),
                    move |s: &mut App, tx: &mut Tx| {
                        if let Some((_, text)) = &s.vpk_preview {
                            tx.copy(text.clone());
                            s.toast("已复制预览内容");
                        }
                    },
                ))
                .child(card_ghost(
                    "清空",
                    &X,
                    preview.is_none(),
                    |s: &mut App, _tx: &mut Tx| {
                        s.vpk_preview = None;
                    },
                )),
        );
    let right_body = match preview {
        None => col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .center()
            .gap(5.0)
            .child(icon(&FILE, 22.0).color(crate::theme::tok::text3()))
            .child(
                text("左边点一个文件看内容".to_owned())
                    .font(TextStyle::new(12.5, 400.0))
                    .color(crate::theme::tok::text2()),
            )
            .child(
                text("图片、音效、addoninfo.txt、.vtf 都在这里预览".to_owned())
                    .font(TextStyle::new(14.0, 400.0))
                    .color(crate::theme::tok::text3()),
            ),
        Some((ppath, ptext)) => {
            let t = ptext.clone();
            let path_row = row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(16.0)
                .pt(12.0)
                .pb(8.0)
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(ppath)
                            .font(TextStyle::new(11.5, 600.0))
                            .color(c.text_base)
                            .truncate(),
                    ),
                )
                .child(button(
                    k,
                    "复制",
                    Some(&COPY),
                    BtnKind::Ghost,
                    true,
                    move |_s: &mut App, tx: &mut Tx| tx.copy(t.clone()),
                ));
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(path_row)
                .child(
                    col()
                        .key("vpk-preview-scroll")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .px(16.0)
                        .pb(12.0)
                        .child(
                            text(ptext)
                                .font(TextStyle::new(11.5, 400.0))
                                .color(c.text_muted)
                                .wrap(),
                        ),
                )
        }
    };
    let right_card = col()
        .key("vpk-preview-card")
        .w(0.0)
        .grow(0.85)
        .h_full()
        .min_h(0.0)
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(right_head)
        .child(right_body);

    row()
        .key("vpk-split")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(14.0)
        .child(left_card)
        .child(right_card)
}

pub(crate) fn preview_vpk_entry(s: &mut App, path: &str) {
    let Some(v) = &s.vpk else { return };
    let Some(e) = v.entries.iter().find(|e| e.path == path) else {
        return;
    };
    let len = e.total_len();
    let mut out = String::new();
    if len <= 96 * 1024 {
        match v.read_entry(e) {
            Ok(bytes) => {
                let text_like = bytes
                    .iter()
                    .take(512)
                    .all(|&b| b == b'\n' || b == b'\r' || b == b'\t' || (0x20..0x7f).contains(&b) || b >= 0x80);
                if text_like {
                    let lossy = String::from_utf8_lossy(&bytes);
                    let mut lines: Vec<&str> = lossy.lines().collect();
                    if lines.len() > 80 {
                        lines.truncate(80);
                        out.push_str(&lines.join("\n"));
                        out.push_str("\n…（已截断）");
                    } else {
                        out.push_str(&lines.join("\n"));
                    }
                    if out.trim().is_empty() {
                        out = "（空文本文件）".to_owned();
                    }
                } else {
                    out.push_str(&format!("二进制文件 · {len} 字节\n"));
                    let head: Vec<String> = bytes
                        .iter()
                        .take(96)
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    for chunk in head.chunks(16) {
                        out.push_str(&chunk.join(" "));
                        out.push('\n');
                    }
                }
            }
            Err(err) => out = format!("读取失败：{err}"),
        }
    } else {
        out = format!("文件较大（{}），不在此处预览；可点「解包」导出后查看。", fmt_size(len));
    }
    s.vpk_preview = Some((path.to_owned(), out));
}

fn kv_tile(k: &Kit, label: &str, value: &str) -> El {
    let c = &k.c;
    col()
        .w(146.0)
        .gap(3.0)
        .px(11.0)
        .py(8.0)
        .radius(8.0)
        .fill(crate::theme::tok::text().alpha(0.028))
        .border(1.0, c.border_base)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint),
        )
        .child(
            text(value.to_owned())
                .font(TextStyle::new(12.0, 600.0))
                .color(c.text_base)
                .truncate(),
        )
}

fn sub_title(k: &Kit, title: &str) -> El {
    text(title.to_owned())
        .font(TextStyle::new(12.5, 600.0))
        .color(k.c.text_base)
        .mt(4.0)
}

fn vtf_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;

    let mut tb_right = row().center_y().gap(6.0).flex_wrap();
    if let Some(v) = &s.vtf {
        tb_right = tb_right
            .child(
                text(v.file_name.clone())
                    .font(TextStyle::new(11.5, 500.0))
                    .color(c.text_muted)
                    .truncate(),
            )
            .child(crate::theme::neutral_chip(&format!("{}.{}", v.major, v.minor), k))
            .child(crate::theme::neutral_chip(&format!("{}×{}", v.width, v.height), k))
            .child(crate::theme::neutral_chip(&format!("{}", v.format_name), k))
            .child(crate::theme::neutral_chip(&fmt_size(v.file_size), k));
    }
    let toolbar = row()
        .key("vtf-toolbar")
        .w_full()
        .center_y()
        .justify_between()
        .gap(14.0)
        .px(14.0)
        .py(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .border_layout()
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 1.0,
            blur: 3.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.10),
            inset: false,
        })
        .child(
            row().center_y().gap(8.0).child(button(
                k,
                "导入 VTF",
                Some(&FOLDER),
                BtnKind::Normal,
                true,
                |_s: &mut App, tx: &mut Tx| {
                    let options = rune::FileDialogOptions {
                        title: "导入 VTF".to_owned(),
                        filters: vec![("VTF 贴图".to_owned(), vec!["vtf".to_owned()])],
                        ..Default::default()
                    };
                    tx.open_file(options, |s: &mut App, result, _tx| {
                        if let Ok(Some(path)) = result {
                            let p = path.to_string_lossy().to_string();
                            s.vtf_input = TextEdit::new(&p);
                            s.open_vtf();
                        }
                    });
                },
            ))
            .child(
                text("选一个 .vtf，或从 VPK 结构预览里点一下里面的 .vtf".to_owned())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(c.text_faint),
            ),
        )
        .child(tb_right);

    let mut err_el: Option<El> = None;
    if let Some(err) = &s.vtf_error {
        err_el = Some(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(crate::theme::tok::danger().alpha(0.07))
                .border(1.0, crate::theme::tok::danger().alpha(0.28))
                .child(icon(&ALERT, 15.0).color(crate::theme::tok::accent_text()))
                .child(
                    text(err.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(crate::theme::tok::accent_text())
                        .wrap(),
                ),
        );
    }

    let Some(v) = &s.vtf else {
        let mut top = col().w_full().gap(12.0).child(toolbar);
        if let Some(e) = err_el {
            top = top.child(e);
        }
        return col()
            .key("vtf-pane")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(14.0)
            .child(top)
            .child(
                col()
                    .key("vtf-empty")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .center()
                    .gap(6.0)
                    .px(16.0)
                    .pt(15.0)
                    .pb(16.0)
                    .radius(12.0)
                    .fill(crate::theme::tok::panel())
                    .border(1.0, c.border_base)
                    .border_layout()
                    .box_shadow(rune::Shadow {
                        x: 0.0,
                        y: 1.0,
                        blur: 3.0,
                        spread: 0.0,
                        color: Color::BLACK.alpha(0.10),
                        inset: false,
                    })
                    .child(icon(&LAYERS, 24.0).color(c.text_faint))
                    .child(
                        text("还没有导入贴图".to_owned())
                            .font(TextStyle::new(12.5, 400.0))
                            .color(c.text_muted),
                    )
                    .child(
                        text("只读解析：不会改动文件，也不会写回 VPK".to_owned())
                            .font(TextStyle::new(14.0, 400.0))
                            .color(c.text_faint),
                    ),
            );
    };

    let title = row()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .child(
            text("VTF 解析".to_owned())
                .font(TextStyle::new(13.5, 600.0))
                .color(c.text_base),
        );
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .flex_wrap()
        .child(title);
    let mut card = col()
        .key("vtf-card")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .px(16.0)
        .pt(14.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head);

    let flags_names = crate::vtf::flags_list(v.flags);
    let flags_text = if flags_names.is_empty() {
        "无".to_owned()
    } else {
        flags_names.join(" | ")
    };

    // 概览
    let mut tiles = row().w_full().flex_wrap().gap(8.0);
    for (label, value) in [
        ("版本", format!("{}.{}", v.major, v.minor)),
        ("尺寸", format!("{}×{}", v.width, v.height)),
        ("像素格式", v.format_name.clone()),
        ("帧数", format!("{}（首帧 {}）", v.frames, v.first_frame)),
        ("深度", v.depth.to_string()),
        ("Mipmap 级数", v.mip_count.to_string()),
        ("头部大小", format!("{} 字节", v.header_size)),
        ("文件大小", fmt_size(v.file_size)),
        (
            "反射率",
            format!(
                "{:.2}, {:.2}, {:.2}",
                v.reflectivity[0], v.reflectivity[1], v.reflectivity[2]
            ),
        ),
        ("Bump 缩放", format!("{:.2}", v.bump_scale)),
        ("Flags", format!("0x{:04x}", v.flags)),
        (
            "低分辨率图",
            if v.low_res_format >= 0 {
                format!("{}×{} · {}", v.low_res_w, v.low_res_h, v.low_res_name)
            } else {
                "无".to_owned()
            },
        ),
    ] {
        tiles = tiles.child(kv_tile(k, label, &value));
    }
    card = card.child(tiles);

    // 提示
    if !v.warnings.is_empty() {
        let mut wbox = col()
            .w_full()
            .gap(4.0)
            .px(12.0)
            .py(9.0)
            .radius(9.0)
            .fill(crate::theme::tok::warn().alpha(0.14))
            .border(1.0, crate::theme::tok::warn().alpha(0.32));
        for w in &v.warnings {
            wbox = wbox.child(
                text(format!("· {w}"))
                    .font(TextStyle::new(11.5, 400.0))
                    .color(crate::theme::tok::warn_text())
                    .wrap(),
            );
        }
        card = card.child(wbox);
    }

    // Flags
    let mut flag_row = row().w_full().flex_wrap().gap(6.0);
    flag_row = flag_row.child(crate::theme::neutral_chip(
        &format!("0x{:04x}", v.flags),
        k,
    ));
    if flags_names.is_empty() {
        flag_row = flag_row.child(
            text("无".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    } else {
        for name in &flags_names {
            flag_row = flag_row.child(crate::theme::neutral_chip(name, k));
        }
    }
    card = card
        .child(sub_title(k, "Flags"))
        .child(flag_row)
        .child(
            text(format!("0x{:04x} = {flags_text}", v.flags))
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint)
                .wrap(),
        );

    // 文件布局
    card = card.child(sub_title(k, "文件布局"));
    let mut layout_rows = col().w_full().gap(2.0);
    for (label, start, len) in &v.layout {
        layout_rows = layout_rows.child(
            row()
                .w_full()
                .h(28.0)
                .center_y()
                .gap(10.0)
                .px(8.0)
                .radius(6.0)
                .fill(crate::theme::tok::text().alpha(0.028))
                .child(
                    row().w(120.0).child(
                        text((*label).to_owned())
                            .font(TextStyle::new(11.5, 500.0))
                            .color(c.text_muted),
                    ),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(format!("偏移 0x{start:x}"))
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
                )
                .child(
                    text(fmt_size(*len))
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted),
                ),
        );
    }
    card = card.child(layout_rows);

    // Mip 链
    card = card.child(sub_title(k, "Mip 链"));
    let mut mips = col().w_full().gap(2.0);
    mips = mips.child(
        row()
            .w_full()
            .h(24.0)
            .center_y()
            .gap(10.0)
            .px(8.0)
            .child(
                row().w(56.0).child(
                    text("级别".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint),
                ),
            )
            .child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    text("尺寸".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint),
                ),
            )
            .child(
                text("单帧字节数".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(c.text_faint),
            ),
    );
    for (level, w, h, bytes) in &v.mips {
        mips = mips.child(
            row()
                .w_full()
                .h(26.0)
                .center_y()
                .gap(10.0)
                .px(8.0)
                .radius(6.0)
                .hover_fill(crate::theme::tok::text().alpha(0.028))
                .child(
                    row().w(56.0).child(
                        text(format!("mip {level}"))
                            .font(TextStyle::new(11.5, 500.0))
                            .color(c.text_muted),
                    ),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(format!("{w}×{h}"))
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_base),
                    ),
                )
                .child(
                    text(fmt_size(*bytes))
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted),
                ),
        );
    }
    mips = mips.child(
        text(format!(
            "合计 {} 帧 × {} 深度 → 图像数据 {}",
            v.frames,
            v.depth,
            fmt_size(v.image_bytes)
        ))
        .font(TextStyle::new(10.5, 400.0))
        .color(c.text_faint)
        .mt(4.0),
    );
    card = card.child(mips);

    // 资源目录
    card = card.child(sub_title(k, "资源目录"));
    if v.resources.is_empty() {
        card = card.child(
            text(format!(
                "无资源条目（numResources = {}，7.3 以下版本没有资源目录）",
                v.num_resources
            ))
            .font(TextStyle::new(11.5, 400.0))
            .color(c.text_faint),
        );
    } else {
        let mut res = col().w_full().gap(2.0);
        for r in &v.resources {
            res = res.child(
                row()
                    .w_full()
                    .h(28.0)
                    .center_y()
                    .gap(10.0)
                    .px(8.0)
                    .radius(6.0)
                    .hover_fill(crate::theme::tok::text().alpha(0.028))
                    .child(
                        row().w(96.0).child(
                            text(r.tag_hex())
                                .font(TextStyle::new(11.0, 500.0))
                                .color(c.text_muted),
                        ),
                    )
                    .child(
                        row().w(0.0).grow(1.0).min_w(0.0).child(
                            text(r.kind().to_owned())
                                .font(TextStyle::new(11.5, 400.0))
                                .color(c.text_base),
                        ),
                    )
                    .child(
                        text(format!("flags 0x{:02x}", r.flags))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint),
                    )
                    .child(
                        text(format!("0x{:08x}", r.data))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_muted),
                    ),
            );
        }
        card = card.child(res);
    }

    let mut top = col().w_full().gap(12.0).child(toolbar);
    if let Some(e) = err_el {
        top = top.child(e);
    }
    col()
        .key("vtf-pane")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(top)
        .child(card)
}

fn fmt_num(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn path_ext(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(i) => name[i + 1..].to_lowercase(),
        None => String::new(),
    }
}

fn ext_label(ext: &str) -> &'static str {
    match ext {
        "mdl" => "模型",
        "vvd" => "顶点数据",
        "vtx" => "模型索引",
        "phy" => "物理数据",
        "ani" => "动画",
        "pre" => "表情预设",
        "vmt" => "材质定义",
        "vtf" => "贴图",
        "swatch" => "色板缓存",
        "txt" => "脚本",
        "vfe" => "表情定义",
        "wav" | "mp3" | "ogg" => "音频",
        "png" | "jpg" => "图片",
        _ => "",
    }
}

fn vpk_rel(label: &str) -> &'static str {
    match label {
        "update" => "update/pak01_dir.vpk",
        "dlc3" => "left4dead2_dlc3/pak01_dir.vpk",
        "dlc2" => "left4dead2_dlc2/pak01_dir.vpk",
        "dlc1" => "left4dead2_dlc1/pak01_dir.vpk",
        _ => "left4dead2/pak01_dir.vpk",
    }
}

fn cr_shadow() -> rune::Shadow {
    rune::Shadow {
        x: 0.0,
        y: 1.0,
        blur: 3.0,
        spread: 0.0,
        color: crate::theme::tok::shadow().alpha(0.08),
        inset: false,
    }
}

fn cr_ext_badge(k: &Kit, ext: &str, cat: u8) -> El {
    let t = crate::theme::cur();
    let _ = k;
    let (bg, bd, fg) = match cat {
        0 => (t.warn_soft, t.warn_line, t.warn_text),
        1 => (t.info_soft, t.info_line, t.info_text),
        2 => (t.ok_soft, t.ok_line, t.ok_text),
        _ => (t.accent_soft, t.accent_line, t.accent_text),
    };
    row()
        .w(40.0)
        .h(17.0)
        .center()
        .radius(4.0)
        .fill(bg)
        .border(1.0, bd)
        .border_layout()
        .child(
            text(ext.to_uppercase())
                .font(TextStyle::new(9.5, 600.0).mono().tracking(0.2))
                .color(fg),
        )
}

/// 分类 seg（`全部 / 模型 / 贴图 / 脚本 / 语音`）的单个按钮：
/// 高 26、左右 10、圆角 6；选中态白底（`--seg-active-bg`）+ 轻投影，只有文字颜色变深。
fn cr_seg_btn(
    k: &Kit,
    label: &str,
    count: usize,
    active: bool,
    ext_style: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let t = crate::theme::cur();
    let _ = k;
    let fg = if active { t.text } else { t.text3 };
    let weight = if active { 600.0 } else { 400.0 };
    let mut b = row()
        .h(if ext_style { 24.0 } else { 26.0 })
        .px(if ext_style { 8.0 } else { 10.0 })
        .gap(4.0)
        .center_y()
        .center()
        .radius(6.0)
        .fill(if active {
            t.seg_active
        } else {
            Color::TRANSPARENT
        })
        .cursor(rune::Cursor::Pointer)
        .on_press(press);
    if active {
        b = b.box_shadow(cr_shadow());
    }
    let mut lab = text(label.to_owned()).color(fg);
    lab = if ext_style {
        lab.font(TextStyle::new(10.5, weight).mono())
    } else {
        lab.font(TextStyle::new(11.5, weight))
    };
    b.child(lab).child(
        text(fmt_num(count))
            .font(TextStyle::new(10.0, weight).mono())
            .color(fg.alpha(0.75)),
    )
}

fn cr_src_badge(k: &Kit, loose: bool) -> El {
    let t = crate::theme::cur();
    let _ = k;
    let (bg, bd, fg) = if loose {
        (t.panel2, t.border, t.text3)
    } else {
        (t.info_soft, t.info_line, t.info_text)
    };
    row()
        .px(5.0)
        .py(1.0)
        .radius(4.0)
        .fill(bg)
        .border(1.0, bd)
        .border_layout()
        .child(
            text(if loose { "散装".to_owned() } else { "VPK".to_owned() })
                .font(TextStyle::new(9.5, 400.0))
                .color(fg),
        )
}

fn cr_empty_error(k: &Kit, msg: &str, retry: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let t = crate::theme::cur();
    let _ = k;
    row()
        .w_full()
        .center_y()
        .gap(8.0)
        .px(12.0)
        .py(10.0)
        .radius(10.0)
        .fill(t.danger_soft)
        .border(1.0, t.danger_line)
        .border_layout()
        .child(icon(&ALERT, 15.0).color(t.danger_text))
        .child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                text(msg.to_owned())
                    .font(TextStyle::new(12.5, 400.0))
                    .color(t.danger_text)
                    .wrap(),
            ),
        )
        .child(
            row()
                .cursor(rune::Cursor::Pointer)
                .on_press(retry)
                .child(
                    text("重试".to_owned())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(t.accent_text),
                ),
        )
}

fn cr_empty_full(k: &Kit, title: &str, hint: &str) -> El {
    let t = crate::theme::cur();
    let _ = k;
    let mut e = col()
        .w_full()
        .items_center()
        .gap(6.0)
        .px(14.0)
        .py(22.0)
        .radius(10.0)
        .fill(t.panel2)
        .border(1.0, t.border)
        .border_layout()
        .child(icon(&INFO, 17.0).color(t.text3))
        .child(
            text(title.to_owned())
                .font(TextStyle::new(12.0, 600.0))
                .color(t.text2),
        );
    if !hint.is_empty() {
        e = e.child(
            text(hint.to_owned())
                .font(TextStyle::new(11.0, 400.0).lh(18.7))
                .color(t.text3)
                .max_w(460.0)
                .wrap()
                .align(rune::Align::Center),
        );
    }
    e
}

fn cr_page_btn(k: &Kit, label: &str, enabled: bool, delta: i32) -> El {
    let t = crate::theme::cur();
    let _ = k;
    let mut b = row()
        .h(27.0)
        .px(11.0)
        .center_y()
        .center()
        .radius(7.0)
        .fill(t.panel2)
        .border(1.0, t.border)
        .border_layout()
        .opacity(if enabled { 1.0 } else { 0.45 })
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(t.text2),
        );
    if enabled {
        b = b
            .hover_fill(t.panel3)
            .hover_border(t.border_strong)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                let cur = s.char_page as i32 + delta;
                s.char_page = cur.max(0) as usize;
                s.char_pick = None;
            });
    }
    b
}

fn characters_pane(s: &App, k: &Kit) -> El {
    let t = crate::theme::cur();
    let lead = "官方游戏资源按人物归档：模型、贴图、脚本、语音。点开右侧可预览贴图、脚本与语音；模型等二进制文件显示体积与来源，并可一键定位。";

    // ---- 人物选择卡 ----
    let mut pick = col()
        .key("char-pick")
        .w_full()
        .px(16.0)
        .pt(14.0)
        .pb(14.0)
        .radius(12.0)
        .fill(t.panel)
        .border(1.0, t.border)
        .border_layout()
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(10.0)
                .mb(8.0)
                .child(
                    text("人物资源".to_owned())
                        .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                        .color(t.text),
                ),
        )
        .child(
            text(lead.to_owned())
                .font(TextStyle::new(11.0, 400.0).lh(18.7))
                .color(t.text3)
                .wrap(),
        );

    if let Some(err) = &s.char_error {
        pick = pick
            .child(row().w_full().h(10.0))
            .child(cr_empty_error(k, err, |s: &mut App, _tx: &mut Tx| {
                s.scan_characters()
            }));
    }

    let Some(cat) = &s.char_catalog else {
        if s.char_error.is_none() {
            pick = pick
                .child(row().w_full().h(10.0))
                .child(cr_empty_full(k, "正在整理人物资源…", ""));
        }
        return col()
            .key("char-pane")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(pick);
    };

    // 人物计数
    let mut counts = vec![0usize; crate::characters::CHARACTERS.len()];
    for r in &cat.resources {
        if r.ch < counts.len() {
            counts[r.ch] += 1;
        }
    }
    for (faction, label) in [("幸存者", "幸存者"), ("感染者", "感染者")] {
        let mut chips = row().w(0.0).grow(1.0).min_w(0.0).gap(5.0).flex_wrap();
        let mut any_chip = false;
        for (i, ch) in crate::characters::CHARACTERS.iter().enumerate() {
            if ch.faction != faction {
                continue;
            }
            any_chip = true;
            let active = s.char_sel == Some(i);
            let fg = if active {
                t.accent_text
            } else {
                t.text2
            };
            let cnt_fg = if active {
                t.accent_text
            } else {
                t.text3
            };
            chips = chips.child(
                row()
                    .h(28.0)
                    .px(7.0)
                    .gap(4.0)
                    .center_y()
                    .radius(7.0)
                    .fill(if active { t.accent_soft } else { t.panel2 })
                    .border(1.0, if active { t.accent_line } else { t.border })
                    .border_layout()
                    .hover_border(t.border_strong)
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("{} · {}（{} 项）", ch.name, ch.role, counts[i]))
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        if s.char_sel == Some(i) {
                            return;
                        }
                        s.char_sel = Some(i);
                        s.char_page = 0;
                        s.char_ext.clear();
                        s.char_pick = None;
                    })
                    .child(
                        row().min_w(48.0).min_h(0.0).center_y().child(
                            text(ch.name.to_owned())
                                .font(TextStyle::new(11.5, 600.0))
                                .color(fg)
                                .truncate(),
                        ),
                    )
                    .child(
                        row().min_w(30.0).justify_end().child(
                            text(fmt_num(counts[i]))
                                .font(TextStyle::new(10.0, 400.0).mono())
                                .color(cnt_fg),
                        ),
                    ),
            );
        }
        if any_chip {
            pick = pick.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(10.0)
                    .mt(7.0)
                    .child(
                        row().w(52.0).h(28.0).center_y().child(
                            text(label.to_owned())
                                .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                                .color(t.text3),
                        ),
                    )
                    .child(chips),
            );
        }
    }

    // 当前人物
    let sel = s
        .char_sel
        .filter(|&i| i < crate::characters::CHARACTERS.len() && counts[i] > 0)
        .or_else(|| counts.iter().position(|&n| n > 0))
        .unwrap_or(0);
    let ch = &crate::characters::CHARACTERS[sel];
    let mine: Vec<usize> = cat
        .resources
        .iter()
        .enumerate()
        .filter(|(_, r)| r.ch == sel)
        .map(|(i, _)| i)
        .collect();
    let mut cat_counts = [0usize; 4];
    for &i in &mine {
        let ct = cat.resources[i].category as usize;
        if ct < 4 {
            cat_counts[ct] += 1;
        }
    }
    let tab_cats = [usize::MAX, 0usize, 1, 2, 3];
    let tab_labels = ["全部", "模型", "贴图", "脚本", "语音"];

    // 人物标题行：Coach 教练 [幸存者] …… 2,765 项资源
    let faction_tag = {
        let (bg, bd, fg) = if ch.faction == "幸存者" {
            (t.info_soft, t.info_line, t.info_text)
        } else {
            (t.warn_soft, t.warn_line, t.warn_text)
        };
        row()
            .px(6.0)
            .py(1.0)
            .radius(4.0)
            .fill(bg)
            .border(1.0, bd)
            .border_layout()
            .child(
                text(ch.faction.to_owned())
                    .font(TextStyle::new(10.0, 400.0))
                    .color(fg),
            )
    };
    let char_head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .mb(9.0)
        .child(
            row()
                .items_baseline()
                .gap(7.0)
                .child(
                    text(ch.name.to_owned())
                        .font(TextStyle::new(13.5, 600.0))
                        .color(t.text),
                )
                .child(
                    text(ch.role.to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(t.text3),
                )
                .child(faction_tag),
        )
        .child(
            text(format!("{} 项资源", fmt_num(mine.len())))
                .font(TextStyle::new(11.0, 400.0))
                .color(t.text3),
        );

    // 分类 seg
    let mut cat_seg = row()
        .px(2.0)
        .py(2.0)
        .radius(8.0)
        .fill(t.panel2)
        .border(1.0, t.border)
        .border_layout()
        .flex_wrap();
    for (ti, label) in tab_labels.iter().enumerate() {
        let cnt = if ti == 0 {
            mine.len()
        } else {
            cat_counts[ti - 1]
        };
        let active = s.char_tab == ti;
        cat_seg = cat_seg.child(cr_seg_btn(k, label, cnt, active, false, move |s: &mut App, _tx: &mut Tx| {
            if s.char_tab == ti {
                return;
            }
            s.char_tab = ti;
            s.char_ext.clear();
            s.char_page = 0;
            s.char_pick = None;
        }));
    }

    // 关键字（扩展名统计也受它影响，与主线一致）
    let kw = s.char_kw.text.trim().to_lowercase();
    let ctab = s.char_tab.min(4);
    let cat_ok = |r: &crate::characters::CharRes| -> bool {
        let ok = if ctab == 0 {
            true
        } else {
            r.category as usize == tab_cats[ctab]
        };
        ok && (kw.is_empty() || r.path.to_lowercase().contains(&kw))
    };
    let mut ext_counts: Vec<(String, usize)> = Vec::new();
    for &i in &mine {
        let r = &cat.resources[i];
        if !cat_ok(r) {
            continue;
        }
        let e = path_ext(&r.path);
        match ext_counts.iter_mut().find(|(k, _)| *k == e) {
            Some((_, n)) => *n += 1,
            None => ext_counts.push((e, 1)),
        }
    }
    ext_counts.sort_by(|a, b| a.0.cmp(&b.0));
    let cur_ext = if ext_counts.iter().any(|(e, _)| *e == s.char_ext) {
        s.char_ext.clone()
    } else {
        String::new()
    };

    // 文件类型 seg（只有一种类型时不显示整行）
    let mut ext_seg: Option<El> = None;
    if ext_counts.len() > 1 {
        let mut seg = row()
            .w_full()
            .px(2.0)
            .py(2.0)
            .radius(8.0)
            .fill(t.panel2)
            .border(1.0, t.border)
            .border_layout()
            .flex_wrap();
        let cat_total: usize = ext_counts.iter().map(|(_, n)| *n).sum();
        seg = seg.child(cr_seg_btn(
            k,
            "全部类型",
            cat_total,
            cur_ext.is_empty(),
            true,
            |s: &mut App, _tx: &mut Tx| {
                s.char_ext.clear();
                s.char_page = 0;
                s.char_pick = None;
            },
        ));
        for (e, n) in &ext_counts {
            let active = cur_ext == *e;
            let ev = e.clone();
            let lab = format!("{}{}", e.to_uppercase(), ext_label(e));
            seg = seg.child(cr_seg_btn(k, &lab, *n, active, true, move |s: &mut App, _tx: &mut Tx| {
                if s.char_ext == ev {
                    return;
                }
                s.char_ext = ev.clone();
                s.char_page = 0;
                s.char_pick = None;
            }));
        }
        ext_seg = Some(row().w_full().mb(8.0).child(seg));
    }

    // 搜索框：整行宽、32 高、白底、左侧放大镜、有内容时右侧 24×24 清空按钮
    let search = {
        let inp = TextInput::new(&s.char_kw)
            .placeholder("按文件名或路径筛选，例如 voice/coach 或 .wav")
            .plain()
            .width(None)
            .height(32.0)
            .text_style(TextStyle::new(12.0, 400.0).mono())
            .on_edit(|s: &mut App| &mut s.char_kw)
            .on_change(|s: &mut App, _tx: &mut Tx| {
                s.char_page = 0;
                s.char_pick = None;
            })
            .build(k)
            .key("char-search");
        let mut box_row = row()
            .w_full()
            .h(32.0)
            .pl(10.0)
            .pr(8.0)
            .gap(7.0)
            .center_y()
            .radius(8.0)
            .fill(t.input_bg)
            .border(1.0, t.border)
            .border_layout()
            .child(icon(&SEARCH, 13.0).color(t.text3))
            .child(row().w(0.0).grow(1.0).min_w(0.0).child(inp));
        if !s.char_kw.text.is_empty() {
            box_row = box_row.child(
                row()
                    .size(24.0, 24.0)
                    .center()
                    .radius(6.0)
                    .fill(t.panel)
                    .border(1.0, t.border)
                    .border_layout()
                    .hover_border(t.border_strong)
                    .cursor(rune::Cursor::Pointer)
                    .label("清空关键字")
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.char_kw = TextEdit::new("");
                        s.char_page = 0;
                        s.char_pick = None;
                    })
                    .child(icon(&X, 11.0).color(t.text3)),
            );
        }
        box_row
    };

    // 过滤 + 排序（人物 → 分类 → 扩展名 → 路径，与主线后端一致）
    let mut filtered: Vec<usize> = mine
        .iter()
        .copied()
        .filter(|&i| {
            let r = &cat.resources[i];
            if !cat_ok(r) {
                return false;
            }
            if !cur_ext.is_empty() && path_ext(&r.path) != cur_ext {
                return false;
            }
            true
        })
        .collect();
    filtered.sort_by(|&a, &b| {
        let ra = &cat.resources[a];
        let rb = &cat.resources[b];
        ra.category
            .cmp(&rb.category)
            .then_with(|| path_ext(&ra.path).cmp(&path_ext(&rb.path)))
            .then_with(|| ra.path.cmp(&rb.path))
    });

    const PAGE: usize = 60;
    let total = filtered.len();
    let page_count = ((total + PAGE - 1) / PAGE).max(1);
    let page = s.char_page.min(page_count - 1);
    let from = page * PAGE;
    let to = (from + PAGE).min(total);
    let slice = &filtered[from..to];

    // 列表：按扩展名分节，节头吸顶（sticky）
    let mut rows: Vec<El> = Vec::new();
    if slice.is_empty() {
        rows.push(
            col()
                .w_full()
                .center()
                .gap(6.0)
                .px(10.0)
                .py(26.0)
                .child(icon(&INFO, 16.0).color(t.text3))
                .child(
                    text("没有符合条件的资源".to_owned())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(t.text3),
                ),
        );
    } else {
        let mut gi = 0usize;
        while gi < slice.len() {
            let ext = path_ext(&cat.resources[slice[gi]].path);
            let mut gj = gi + 1;
            while gj < slice.len() && path_ext(&cat.resources[slice[gj]].path) == ext {
                gj += 1;
            }
            let grp = &slice[gi..gj];
            let gcat = cat.resources[grp[0]].category;
            let gtotal = ext_counts
                .iter()
                .find(|(e, _)| *e == ext)
                .map(|(_, n)| *n)
                .unwrap_or(grp.len());
            let glabel = ext.to_uppercase();
            let ghint = ext_label(&ext).to_owned();
            rows.push(
                row()
                    .w_full()
                    .center_y()
                    .gap(6.0)
                    .px(6.0)
                    .py(5.0)
                    .fill(t.panel)
                    .border_sides([0.0, 0.0, 1.0, 0.0], t.line_soft)
                    .child(cr_ext_badge(k, &ext, gcat))
                    .child(
                        row()
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .label(ghint)
                            .child(
                                text(glabel)
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(t.text2)
                                    .truncate(),
                            ),
                    )
                    .child(
                        text(format!("{} 个", fmt_num(gtotal)))
                            .font(TextStyle::new(10.0, 400.0).mono())
                            .color(t.text3),
                    ),
            );
            for &ri in grp {
                let r = &cat.resources[ri];
                let active = s.char_pick == Some(ri);
                rows.push(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .px(6.0)
                        .py(6.0)
                        .fill(if active {
                            t.accent_soft
                        } else {
                            Color::TRANSPARENT
                        })
                        .hover_fill(t.hover)
                        .border_sides([0.0, 0.0, 1.0, 0.0], t.line_soft)
                        .cursor(rune::Cursor::Pointer)
                        .label(r.path.clone())
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            s.char_pick = Some(ri);
                        })
                        .child(
                            row().w(0.0).grow(1.0).min_w(0.0).child(
                                text(r.path.clone())
                                    .font(TextStyle::new(11.5, 400.0).mono().tracking(-0.2))
                                    .color(if active { t.accent_text } else { t.text })
                                    .truncate(),
                            ),
                        )
                        .child(cr_src_badge(k, r.loose)),
                );
            }
            gi = gj;
        }
    }

    let list_scroll = col()
        .key("char-rows")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(0.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.border)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .children(rows);

    // 底栏：范围 + 分页
    let range_text = if total == 0 {
        "没有匹配的资源".to_owned()
    } else {
        format!("第 {}–{} 条 · 共命中 {} 条", from + 1, to, fmt_num(total))
    };
    let footer = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .pt(9.0)
        .mt(2.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.border)
        .child(
            text(range_text)
                .font(TextStyle::new(11.0, 400.0))
                .color(t.text3),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(cr_page_btn(k, "上一页", page > 0, -1))
                .child(
                    row().w(56.0).center().child(
                        text(format!("{} / {}", page + 1, page_count))
                            .font(TextStyle::new(11.5, 400.0).mono())
                            .color(t.text2),
                    ),
                )
                .child(cr_page_btn(k, "下一页", page + 1 < page_count, 1)),
        );

    let mut list_card = col()
        .key("char-list")
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .px(16.0)
        .pt(14.0)
        .pb(14.0)
        .radius(12.0)
        .fill(t.panel)
        .border(1.0, t.border)
        .border_layout()
        .clip_rounded(12.0)
        .child(char_head)
        .child(
            row()
                .w_full()
                .mb(if ext_seg.is_some() { 6.0 } else { 8.0 })
                .child(cat_seg),
        );
    if let Some(es) = ext_seg {
        list_card = list_card.child(es);
    }
    list_card = list_card
        .child(row().w_full().mb(8.0).child(search))
        .child(list_scroll)
        .child(footer);

    // ---- 右侧预览 ----
    let picked = s
        .char_pick
        .filter(|&i| i < cat.resources.len() && cat.resources[i].ch == sel);
    let mut prev_head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .mb(8.0)
        .child(
            text("预览".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(t.text),
        );
    if let Some(pi) = picked {
        let r = &cat.resources[pi];
        let p = r.path.clone();
        let src_path = r.vpk.clone();
        prev_head = prev_head.child(
            row()
                .center_y()
                .gap(4.0)
                .child(
                    row()
                        .size(24.0, 24.0)
                        .center()
                        .radius(6.0)
                        .fill(t.panel)
                        .border(1.0, t.border)
                        .border_layout()
                        .hover_border(t.border_strong)
                        .cursor(rune::Cursor::Pointer)
                        .label("复制资源路径")
                        .on_press(move |_s: &mut App, tx: &mut Tx| tx.copy(p.clone()))
                        .child(icon(&COPY, 13.0).color(t.text3)),
                )
                .child(
                    row()
                        .size(24.0, 24.0)
                        .center()
                        .radius(6.0)
                        .fill(t.panel)
                        .border(1.0, t.border)
                        .border_layout()
                        .hover_border(t.border_strong)
                        .cursor(rune::Cursor::Pointer)
                        .label(if r.loose {
                            "在资源管理器中定位"
                        } else {
                            "在 VPK 工具里打开这个 VPK，并定位到这个文件"
                        })
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            if src_path == "VPK" {
                                s.toast_info("在「VPK 工具」里打开该文件");
                            } else {
                                s.toast_info("在资源管理器中定位");
                            }
                        })
                        .child(
                            icon(if r.loose { &FOLDER } else { &PACKAGE }, 13.0)
                                .color(t.text3),
                        ),
                ),
        );
    }
    let mut prev_card = col()
        .key("char-preview")
        .w(330.0)
        .h_full()
        .min_h(0.0)
        .px(16.0)
        .pt(14.0)
        .pb(14.0)
        .radius(12.0)
        .fill(t.panel)
        .border(1.0, t.border)
        .border_layout()
        .clip_rounded(12.0)
        .child(prev_head);

    if let Some(pi) = picked {
        let r = &cat.resources[pi];
        let kind_label = crate::characters::CAT_LABELS
            .get(r.category as usize)
            .copied()
            .unwrap_or("资源");
        let ext = path_ext(&r.path);
        let src_rel = if r.loose {
            r.path.clone()
        } else {
            vpk_rel(&r.vpk).to_owned()
        };
        prev_card = prev_card
            .child(
                col()
                    .w_full()
                    .mb(8.0)
                    .px(9.0)
                    .py(7.0)
                    .gap(0.0)
                    .radius(8.0)
                    .fill(t.panel2)
                    .border(1.0, t.border)
                    .border_layout()
                    .child(
                        text(r.path.clone())
                            .font(TextStyle::new(11.0, 400.0).mono().lh(17.05))
                            .color(t.text)
                            .wrap(),
                    )
                    .child(
                        row()
                            .w_full()
                            .mt(5.0)
                            .center_y()
                            .gap(6.0)
                            .flex_wrap()
                            .child(
                                row()
                                    .h(17.0)
                                    .px(6.0)
                                    .center_y()
                                    .radius(4.0)
                                    .fill(if r.loose { t.panel } else { t.info_soft })
                                    .border(
                                        1.0,
                                        if r.loose { t.border_strong } else { t.info_line },
                                    )
                                    .border_layout()
                                    .child(
                                        text(if r.loose {
                                            "散装".to_owned()
                                        } else {
                                            "VPK".to_owned()
                                        })
                                            .font(TextStyle::new(10.0, 600.0))
                                            .color(if r.loose { t.text2 } else { t.info_text }),
                                    ),
                            )
                            .child(
                                text(r.vpk.clone())
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(t.text3),
                            )
                            .child(
                                row().w(0.0).grow(1.0).min_w(0.0).child(
                                    text(src_rel)
                                        .font(TextStyle::new(10.5, 400.0).mono())
                                        .color(t.text3)
                                        .truncate(),
                                ),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .mb(8.0)
                    .child(
                        row().center_y().gap(6.0).child(if ext.is_empty() {
                            row()
                        } else {
                            cr_ext_badge(k, &ext, r.category)
                        })
                        .child(
                            text(if ext_label(&ext).is_empty() {
                                kind_label.to_owned()
                            } else {
                                format!("{} · {}", kind_label, ext_label(&ext))
                            })
                            .font(TextStyle::new(11.0, 400.0))
                            .color(t.text2),
                        ),
                    )
                    .child(
                        text(format!("体积 {}", fmt_size(r.size)))
                            .font(TextStyle::new(11.0, 400.0))
                            .color(t.text2),
                    ),
            )
            .child(
                text(
                    "贴图、脚本、语音可在「VPK 工具」里打开该条目直接预览；模型等二进制文件在这里显示体积与来源。"
                        .to_owned(),
                )
                .font(TextStyle::new(10.5, 400.0).lh(17.85))
                .color(t.text3)
                .wrap(),
            );
    } else {
        prev_card = prev_card.child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .center()
                .gap(6.0)
                .px(14.0)
                .py(22.0)
                .radius(10.0)
                .fill(t.panel2)
                .border(1.0, t.border)
                .border_layout()
                .child(icon(&USER, 22.0).color(t.text3))
                .child(
                    text("点左边一条资源查看".to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(t.text2),
                )
                .child(
                    text(
                        "贴图、脚本、语音可直接预览；模型等二进制文件会显示体积与来源"
                            .to_owned(),
                    )
                    .font(TextStyle::new(10.5, 400.0).lh(17.85))
                    .color(t.text3)
                    .max_w(270.0)
                    .wrap()
                    .align(rune::Align::Center),
                ),
        );
    }

    col()
        .key("char-pane")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(pick)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(12.0)
                .child(list_card)
                .child(prev_card),
        )
}

const SPRAY_SIZES: [u32; 4] = [128, 256, 512, 1020];
const SPRAY_FMTS: [(&str, &str); 4] = [
    ("dxt5", "DXT5"),
    ("dxt1", "DXT1"),
    ("bgra8888", "BGRA8888"),
    ("bgr888", "BGR888"),
];
const SPRAY_VERS: [&str; 4] = ["7.1", "7.2", "7.3", "7.4"];
const SPRAY_FITS: [(&str, &str); 3] = [
    ("cover", "裁切填满"),
    ("contain", "完整留白"),
    ("stretch", "拉伸铺满"),
];
const SPRAY_SHADERS: [(&str, &str); 3] = [
    ("UnlitGeneric", "UnlitGeneric"),
    ("DecalModulate", "DecalModulate"),
    ("LightmappedGeneric", "LightmappedGeneric"),
];

fn spray_num_field(
    k: &Kit,
    label: &str,
    edit: &rune::TextEdit,
    get: impl Fn(&mut App) -> &mut rune::TextEdit + 'static,
) -> El {
    spray_field(
        k,
        label,
        TextInput::new(edit)
            .width(None)
            .height(30.0)
            .on_edit(get)
            .build(k),
    )
}

fn spray_field(k: &Kit, label: &str, control: El) -> El {
    let c = &k.c;
    col()
        .w_full()
        .gap(5.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                .color(c.text_faint)
                .truncate(),
        )
        .child(control)
}

/// 主线 `.seg-btn`：11.5/400；选中态由滑块画（白底 `--seg-active-bg` + `--shadow-sm` +
/// 1px `--accent-line` 内描边），文字只变色不加粗；禁用态 0.45 透明度、不响应点击。
fn spray_seg_btn_d(
    k: &Kit,
    label: &str,
    active: bool,
    disabled: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    let mut b = row()
        .h(26.0)
        .px(10.0)
        .gap(4.0)
        .center_y()
        .justify_center()
        .radius(6.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(if active {
                    crate::theme::tok::accent_text()
                } else {
                    c.text_faint
                }),
        );
    if active {
        b = b
            .fill(crate::theme::tok::seg_active())
            .box_shadow(rune::Shadow {
                x: 0.0,
                y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: crate::theme::tok::shadow().alpha(0.10),
                inset: false,
            })
            .box_shadow(rune::Shadow {
                x: 0.0,
                y: 0.0,
                blur: 0.0,
                spread: 1.0,
                color: crate::theme::tok::accent_line(),
                inset: true,
            });
    } else if !disabled {
        b = b.hover_fill(crate::theme::tok::hover());
    }
    if disabled {
        b = b.opacity(0.45);
    } else {
        b = b.cursor(rune::Cursor::Pointer).on_press(press);
    }
    b
}

fn spray_seg_btn(
    k: &Kit,
    label: &str,
    active: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    spray_seg_btn_d(k, label, active, false, press)
}

fn spray_seg(k: &Kit, children: Vec<El>) -> El {
    let c = &k.c;
    row()
        .w_full()
        .gap(3.0)
        .flex_wrap()
        .px(3.0)
        .py(3.0)
        .radius(8.0)
        .fill(crate::theme::tok::fill())
        .border(1.0, c.border_base)
        .border_layout()
        .children(children)
}

/// 「高清」角标：只在 1020×1020 那档出现；用中性色，选中时跟主色走。
fn spray_hd_tag(k: &Kit, active: bool) -> El {
    row().px(4.0).radius(4.0).fill(if active {
        crate::theme::tok::accent_soft()
    } else {
        crate::theme::tok::fill()
    }).child(
        text("高清".to_owned())
            .font(TextStyle::new(9.5, 400.0).lh(13.0).tracking(0.19))
            .color(if active {
                crate::theme::tok::accent()
            } else {
                k.c.text_faint
            }),
    )
}

/// 选 1020×1020 高清档时，主线会强制 DXT1 + 关闭 mipmap；点回普通尺寸时保留当前格式。
fn spray_pick_file() -> impl Fn(&mut App, &mut Tx) + 'static {
    |s: &mut App, tx: &mut Tx| {
        let options = rune::FileDialogOptions {
            title: "添加图片".to_owned(),
            filters: vec![(
                "图片".to_owned(),
                vec![
                    "png".to_owned(),
                    "jpg".to_owned(),
                    "jpeg".to_owned(),
                    "bmp".to_owned(),
                    "webp".to_owned(),
                    "gif".to_owned(),
                    "apng".to_owned(),
                ],
            )],
            ..Default::default()
        };
        tx.open_file(options, |s: &mut App, result, _tx| {
            if let Ok(Some(path)) = result {
                let p = path.to_string_lossy().to_string();
                s.sp_img = TextEdit::new(&p);
                s.sp_load();
            }
        });
    }
}

fn spray_switch_row(
    k: &Kit,
    title: &str,
    desc: &str,
    on: bool,
    toggle: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(12.0)
        .py(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::text().alpha(0.05))
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(12.0, 600.0))
                        .color(c.text_base),
                )
                .child(
                    text(desc.to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint)
                        .wrap(),
                ),
        )
        .child(toggle_switch(on, toggle))
}

fn spray_group(k: &Kit, title: &str, body: El, first: bool) -> El {
    let c = &k.c;
    let mut g = col().w_full().gap(10.0);
    if !first {
        g = g
            .mt(12.0)
            .pt(12.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::text().alpha(0.05));
    }
    g.child(
        text(title.to_owned())
            .font(TextStyle::new(11.0, 600.0).tracking(0.4))
            .color(c.text_faint),
    )
    .child(body)
}

fn spray_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let do_build = |s: &mut App, _tx: &mut Tx| {
        if s.sp_mode == 2 {
            s.sp_export();
        } else {
            s.sp_build();
        }
    };

    // ---- 左栏：图片素材 ----
    let mut mat_actions = row().center_y().gap(8.0).child(crate::theme::neutral_chip(
        &format!("{} / 16", if s.sp_src.is_some() { 1 } else { 0 }),
        k,
    ));
    mat_actions = mat_actions.child(button(
        k,
        "添加图片",
        Some(&PLUS),
        BtnKind::Ghost,
        true,
        spray_pick_file(),
    ));
    if s.sp_src.is_some() {
        mat_actions = mat_actions.child(button(
            k,
            "清空",
            Some(&TRASH),
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| {
                s.sp_img = TextEdit::new("");
                s.sp_src = None;
                s.sp_error = None;
                s.sp_result = None;
                s.sp_vmt_text = None;
            },
        ));
    }
    let material_head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            text("图片素材".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(mat_actions);

    // 主线素材卡：没有单独的路径输入框，空态就是整块虚线投放区（点它 / 标题「添加图片」都走选文件）
    let drop_body = if let Some(src) = &s.sp_src {
        col()
            .w_full()
            .center()
            .gap(6.0)
            .px(14.0)
            .py(26.0)
            .radius(10.0)
            .border(1.0, c.border_base)
            .border_dash(3.0, 3.0)
            .cursor(rune::Cursor::Pointer)
            .on_press(spray_pick_file())
            .child(icon(&IMAGE, 22.0).color(c.text_faint))
            .child(
                text(format!("{} × {}", src.w, src.h))
                    .font(TextStyle::new(12.0, 600.0))
                    .color(c.text_muted),
            )
            .child(
                text("已读取图片，可在右侧设置输出参数".to_owned())
                    .font(TextStyle::new(14.0, 400.0).lh(19.2))
                    .color(c.text_faint),
            )
    } else {
        col()
            .w_full()
            .center()
            .gap(6.0)
            .px(14.0)
            .py(26.0)
            .radius(10.0)
            .border(1.0, c.border_base)
            .border_dash(3.0, 3.0)
            .cursor(rune::Cursor::Pointer)
            .on_press(spray_pick_file())
            .child(icon(&IMAGE, 22.0).color(c.text_faint))
            .child(
                text("把图片拖进来，或点「添加图片」".to_owned())
                    .font(TextStyle::new(12.0, 600.0))
                    .color(c.text_muted),
            )
            .child(
                text("一次可多选，最多 16 张；格子顺序就是游戏喷漆菜单里的顺序".to_owned())
                    .font(TextStyle::new(14.0, 400.0).lh(19.2))
                    .color(c.text_faint),
            )
    };
    let material_card = col()
        .key("spray-material")
        .w_full()
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(material_head)
        .child(drop_body);

    // ---- 左栏：预览 ----
    let mut prev_chips = row().center_y().gap(6.0);
    if s.sp_src.is_some() {
        prev_chips = prev_chips.child(crate::theme::neutral_chip("第 1 / 1 张", k));
    }
    prev_chips = prev_chips.child(crate::theme::neutral_chip(
        &format!("{} × {}", SPRAY_SIZES[s.sp_size], SPRAY_SIZES[s.sp_size]),
        k,
    ));
    let prev_head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            text("预览".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(prev_chips);
    let preview_box = col()
        .w(340.0)
        .h(340.0)
        .center()
        .gap(6.0)
        .radius(10.0)
        .fill(crate::theme::tok::panel2())
        .border(1.0, c.border_strong)
        .border_dash(3.0, 3.0)
        .cursor(rune::Cursor::Pointer)
        .on_press(spray_pick_file());
    let preview_box = if s.sp_animated && !s.sp_frames.is_empty() {
        let sz = SPRAY_SIZES[s.sp_size.min(SPRAY_SIZES.len() - 1)];
        let kept = s.sp_frame_keep.iter().filter(|v| **v).count();
        preview_box
            .child(icon(&IMAGE, 26.0).color(c.text_faint))
            .child(
                text(format!("{sz} × {sz} · {} 帧", kept))
                    .font(TextStyle::new(12.5, 600.0))
                    .color(c.text_muted),
            )
            .child(
                text("动图喷漆已抽帧，可在右侧「动图喷漆」调整抽帧与帧率".to_owned())
                    .font(TextStyle::new(12.0, 400.0).lh(19.2))
                    .color(c.text_faint),
            )
    } else if let Some(src) = &s.sp_src {
        preview_box
            .child(icon(&IMAGE, 26.0).color(c.text_faint))
            .child(
                text(format!("{} × {}", src.w, src.h))
                    .font(TextStyle::new(12.5, 600.0))
                    .color(c.text_muted),
            )
            .child(
                text("已读取图片，可在右侧设置输出参数".to_owned())
                    .font(TextStyle::new(14.0, 400.0).lh(19.2))
                    .color(c.text_faint),
            )
    } else {
        preview_box
            .child(icon(&IMAGE, 26.0).color(c.text_faint))
            .child(
                text("点击选择，或把图片拖进来（可多选）".to_owned())
                    .font(TextStyle::new(12.5, 600.0))
                    .color(c.text_muted),
            )
            .child(
                text(format!(
                    "PNG / JPG / WebP / GIF，会自动缩放到 {}×{}；最多 16 张打成同一个包",
                    SPRAY_SIZES[s.sp_size], SPRAY_SIZES[s.sp_size]
                ))
                .font(TextStyle::new(14.0, 400.0).lh(19.2))
                .color(c.text_faint)
                .wrap(),
            )
    };
    let preview_card = col()
        .key("spray-preview")
        .w_full()
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(prev_head)
        .child(row().w_full().justify_center().child(preview_box));

    // ---- 右栏：设置 ----
    let build_label = if s.sp_mode == 2 {
        if s.sp_vmt {
            "导出 VTF + VMT"
        } else {
            "导出 VTF"
        }
    } else if s.sp_mode == 1 {
        "生成 VPK 并导出"
    } else {
        "生成喷漆并加入库"
    };
    let settings_head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            text("设置".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(button(
                    k,
                    "重置",
                    Some(&REFRESH),
                    BtnKind::Ghost,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        s.sp_mode = 0;
                        s.sp_size = 1;
                        s.sp_fmt = 0;
                        s.sp_ver = 1;
                        s.sp_fit = 0;
                        s.sp_mips = true;
                        s.sp_trans = true;
                        s.sp_ignorez = false;
                        s.sp_vmt = true;
                        s.sp_cover = true;
                        s.sp_shader = 0;
                        s.sp_detail = 0;
                        s.sp_file = TextEdit::new("");
                        s.toast("已恢复默认设置");
                    },
                ))
                .child({
                    let mut b = button(k, "生成", Some(&WRENCH), BtnKind::Primary, true, do_build);
                    if s.sp_src.is_none() {
                        b = b.opacity(0.55);
                    }
                    b
                }),
        );

    // 输出
    let mut mode_btns = Vec::new();
    for (i, label) in ["输出到库", "VPK 到文件夹", "VTF + VMT"].iter().enumerate() {
        mode_btns.push(spray_seg_btn(k, label, s.sp_mode == i, move |s: &mut App, _tx: &mut Tx| {
            s.sp_mode = i
        }));
    }
    let pick_dir = |_s: &mut App, tx: &mut Tx| {
        let options = rune::FileDialogOptions {
            title: "选择目录".to_owned(),
            ..Default::default()
        };
        tx.open_folder(options, |s: &mut App, result, _tx| {
            if let Ok(Some(path)) = result {
                s.sp_out = TextEdit::new(path.to_string_lossy().as_ref());
            }
        });
    };
    let dir_row = |ph: &str| {
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    TextInput::new(&s.sp_out)
                        .placeholder(ph)
                        .width(None)
                        .height(34.0)
                        .text_style(TextStyle::new(12.5, 400.0).mono())
                        .on_edit(|s: &mut App| &mut s.sp_out)
                        .build(k)
                        .key("spray-out"),
                ),
            )
            .child(button(
                k,
                "选择",
                Some(&FOLDER),
                BtnKind::Ghost,
                true,
                pick_dir,
            ))
    };
    let vpk_name_field = spray_field(
        k,
        "VPK 文件名",
        TextInput::new(&s.sp_file)
            .placeholder("留空用贴图名")
            .width(None)
            .height(34.0)
            .on_edit(|s: &mut App| &mut s.sp_file)
            .build(k)
            .key("spray-vpk-name"),
    );
    let mut out_body = col()
        .w_full()
        .gap(12.0)
        .child(spray_field(k, "输出方式", spray_seg(k, mode_btns)));
    match s.sp_mode {
        // 输出到库
        0 => {
            out_body = out_body.child(vpk_name_field).child(spray_switch_row(
                k,
                "生成封面",
                "在 VPK 根目录写 addonimage.jpg，MOD 列表显示缩略图",
                s.sp_cover,
                |s: &mut App, _tx: &mut Tx| s.sp_cover = !s.sp_cover,
            ));
        }
        // VPK 到文件夹
        1 => {
            out_body = out_body
                .child(
                    spray_field(k, "保存目录", dir_row("选一个目录，只会写入 .vpk")).child(
                        text("会生成 <目录>/<贴图名>.vpk，不进库。".to_owned())
                            .font(TextStyle::new(10.5, 400.0).lh(14.0))
                            .color(c.text_faint)
                            .wrap()
                            .mt(7.0),
                    ),
                )
                .child(vpk_name_field)
                .child(spray_switch_row(
                    k,
                    "生成封面",
                    "在 VPK 根目录写 addonimage.jpg，MOD 列表显示缩略图",
                    s.sp_cover,
                    |s: &mut App, _tx: &mut Tx| s.sp_cover = !s.sp_cover,
                ));
        }
        // VTF + VMT 散文件
        _ => {
            out_body = out_body.child(
                spray_field(
                    k,
                    "导出目录",
                    dir_row("选一个目录，只写 <贴图名>.vtf 与 .vmt"),
                )
                .child(
                    text("只在所选目录生成 <贴图名>.vtf 与 .vmt 两个文件，不建子目录。".to_owned())
                        .font(TextStyle::new(10.5, 400.0).lh(14.0))
                        .color(c.text_faint)
                        .wrap()
                        .mt(7.0),
                ),
            );
        }
    }
    let g_output = spray_group(k, "输出", out_body, true);

    // 打包信息
    let pack_body = row()
        .w_full()
        .gap(10.0)
        .items_start()
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(5.0)
                .child(
                    text("合集名称".to_owned())
                        .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                        .color(c.text_faint),
                )
                .child(
                    TextInput::new(&s.sp_title)
                        .placeholder("我的喷漆")
                        .width(None)
                        .height(34.0)
                        .on_edit(|s: &mut App| &mut s.sp_title)
                        .build(k)
                        .key("spray-title"),
                )
                .child(
                    row().w_full().mt(4.0).child(
                        text("写进 addoninfo.txt，也是 MOD 列表里显示的名字。".to_owned())
                            .font(TextStyle::new(10.5, 400.0).lh(14.0))
                            .color(c.text_faint)
                            .wrap(),
                    ),
                ),
        )
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(5.0)
                .child(
                    text("作者".to_owned())
                        .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                        .color(c.text_faint),
                )
                .child(
                    TextInput::new(&s.sp_author)
                        .placeholder("留空则写 SafeRoom")
                        .width(None)
                        .height(34.0)
                        .on_edit(|s: &mut App| &mut s.sp_author)
                        .build(k)
                        .key("spray-author"),
                ),
        );
    let g_pack = spray_group(k, "打包信息", pack_body, false);

    // ---- 动图喷漆（对齐主线「这一张 · 动图喷漆」） ----
    let hd_mode = s.sp_size == 3;
    let budget = s.sp_budget();
    let anim_on = s.sp_animated && !hd_mode;
    let mut anim_body = col()
        .w_full()
        .gap(10.0)
        .child(spray_switch_row(
            k,
            "动图喷漆 实验性",
            if hd_mode {
                "高清档单帧就顶满 512 KB，放不下动画"
            } else {
                "多帧 VTF + AnimatedTexture 代理；只对这一张生效"
            },
            anim_on,
            move |s: &mut App, _tx: &mut Tx| {
                if s.sp_size == 3 {
                    return;
                }
                s.sp_animated = !s.sp_animated;
                s.sp_error = None;
                if s.sp_animated {
                    s.sp_extract_sig.clear();
                    s.sp_extract();
                }
            },
        ));
    if anim_on {
        let raw = s.sp_img.text.trim().to_owned();
        let is_anim = crate::spray::is_animated_file(&raw);
        let kept = s.sp_frame_keep.iter().filter(|k| **k).count();
        if !is_anim {
            anim_body = anim_body.child(
                text("动图抽帧需要 GIF / WebP / APNG 源文件；当前选的是静态图，将按单帧生成。".to_owned())
                    .font(TextStyle::new(10.5, 400.0).lh(15.0))
                    .color(crate::theme::tok::warn_text())
                    .wrap(),
            );
        }
        let mut mode_btns = Vec::new();
        for (i, label) in ["自动", "手动"].iter().enumerate() {
            mode_btns.push(spray_seg_btn(
                k,
                label,
                s.sp_extract_mode == i,
                move |s: &mut App, _tx: &mut Tx| s.sp_extract_mode = i,
            ));
        }
        anim_body = anim_body
            .child(spray_field(k, "抽帧方式", spray_seg(k, mode_btns)))
            .child(if s.sp_extract_mode == 0 {
                row()
                    .w_full()
                    .gap(10.0)
                    .items_end()
                    .child(
                        spray_num_field(
                            k,
                            "最大帧数",
                            &s.sp_max_frames,
                            |s: &mut App| &mut s.sp_max_frames,
                        )
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        spray_num_field(k, "帧率 (fps)", &s.sp_fps, |s: &mut App| {
                            s.sp_fps_dirty = true;
                            &mut s.sp_fps
                        })
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0),
                    )
            } else {
                row()
                    .w_full()
                    .gap(8.0)
                    .items_end()
                    .child(
                        spray_num_field(
                            k,
                            "起始帧",
                            &s.sp_manual_start,
                            |s: &mut App| &mut s.sp_manual_start,
                        )
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        spray_num_field(
                            k,
                            "帧数",
                            &s.sp_manual_count,
                            |s: &mut App| &mut s.sp_manual_count,
                        )
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        spray_num_field(
                            k,
                            "步进",
                            &s.sp_manual_step,
                            |s: &mut App| &mut s.sp_manual_step,
                        )
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        spray_num_field(
                            k,
                            "fps",
                            &s.sp_fps,
                            |s: &mut App| {
                                s.sp_fps_dirty = true;
                                &mut s.sp_fps
                            },
                        )
                        .w(60.0),
                    )
            })
            .child(
                text(format!(
                    "按 512 KB 上限约 {budget} 帧{}",
                    if s.sp_source_fps > 0 {
                        format!(" · 源动画 {} fps", s.sp_source_fps)
                    } else {
                        String::new()
                    }
                ))
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint)
                .wrap(),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(
                        text(format!(
                            "源动画 {} 帧，将写入 {} 帧{}",
                            s.sp_source_frames,
                            if s.sp_frames.is_empty() { 0 } else { kept },
                            if s.sp_extract_busy { "（抽帧中…）" } else { "" }
                        ))
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted)
                        .wrap(),
                    )
                    .child(button(
                        k,
                        "重新抽帧",
                        Some(&REFRESH),
                        BtnKind::Ghost,
                        !s.sp_extract_busy && is_anim,
                        |s: &mut App, _tx: &mut Tx| {
                            s.sp_extract_sig.clear();
                            s.sp_extract();
                        },
                    ))
                    .child(button(
                        k,
                        "逐帧挑选",
                        Some(&IMAGE),
                        BtnKind::Ghost,
                        !s.sp_frames.is_empty() && !s.sp_extract_busy,
                        |s: &mut App, _tx: &mut Tx| s.sp_frame_picker = !s.sp_frame_picker,
                    )),
            );
        if s.sp_frame_picker && !s.sp_frames.is_empty() {
            let mut grid = row().w_full().gap(4.0).flex_wrap();
            for (i, keep) in s.sp_frame_keep.iter().enumerate() {
                let idx = i;
                grid = grid.child(
                    row()
                        .size(28.0, 28.0)
                        .center()
                        .radius(5.0)
                        .fill(if *keep {
                            crate::theme::tok::accent_soft()
                        } else {
                            crate::theme::tok::panel2()
                        })
                        .border(
                            1.0,
                            if *keep {
                                crate::theme::tok::accent()
                            } else {
                                c.border_base
                            },
                        )
                        .cursor(rune::Cursor::Pointer)
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            if let Some(v) = s.sp_frame_keep.get_mut(idx) {
                                *v = !*v;
                            }
                        })
                        .child(
                            text(format!("{}", idx + 1))
                                .font(TextStyle::new(10.5, 600.0))
                                .color(if *keep {
                                    crate::theme::tok::accent_text()
                                } else {
                                    c.text_faint
                                }),
                        ),
                );
            }
            anim_body = anim_body.child(grid);
        }
    }
    let g_anim = spray_group(k, "动图喷漆", anim_body, false);

    // 贴图
    let hd = s.sp_size == 3;
    let mut size_btns = Vec::new();
    for (i, sz) in SPRAY_SIZES.iter().enumerate() {
        let active = s.sp_size == i;
        let mut b = spray_seg_btn_d(
            k,
            &format!("{sz} × {sz}"),
            active,
            false,
            move |s: &mut App, _tx: &mut Tx| {
                s.sp_size = i;
                // 高清档强制 DXT1 + 关闭 mipmap
                if !SPRAY_SIZES[i].is_power_of_two() {
                    s.sp_fmt = 1;
                    s.sp_mips = false;
                }
            },
        );
        if i == 3 {
            b = b.child(spray_hd_tag(k, active));
        }
        size_btns.push(b);
    }
    let mut fit_btns = Vec::new();
    for (i, (_, label)) in SPRAY_FITS.iter().enumerate() {
        fit_btns.push(spray_seg_btn(k, label, s.sp_fit == i, move |s: &mut App, _tx: &mut Tx| {
            s.sp_fit = i
        }));
    }
    let mut fmt_btns = Vec::new();
    for (i, (_, label)) in SPRAY_FMTS.iter().enumerate() {
        fmt_btns.push(spray_seg_btn_d(
            k,
            label,
            s.sp_fmt == i,
            hd && i != 1,
            move |s: &mut App, _tx: &mut Tx| {
                if s.sp_size == 3 && i != 1 {
                    return;
                }
                s.sp_fmt = i
            },
        ));
    }
    let mut ver_btns = Vec::new();
    for (i, v) in SPRAY_VERS.iter().enumerate() {
        ver_btns.push(spray_seg_btn(k, v, s.sp_ver == i, move |s: &mut App, _tx: &mut Tx| {
            s.sp_ver = i
        }));
    }
    let mip_desc = if hd {
        "高清档必须关闭：1020 没法逐级减半"
    } else {
        "远处不闪烁，体积约 +33%；链明细见左侧「打包明细 · mip」"
    };
    let tex_body = col()
        .w_full()
        .gap(12.0)
        .child(spray_field(k, "尺寸", spray_seg(k, size_btns)))
        .child(spray_field(k, "缩放方式", spray_seg(k, fit_btns)))
        .child(spray_field(k, "像素格式", spray_seg(k, fmt_btns)))
        .child(spray_switch_row(
            k,
            "生成 mipmap",
            mip_desc,
            s.sp_mips && !hd,
            move |s: &mut App, _tx: &mut Tx| {
                if s.sp_size == 3 {
                    return;
                }
                s.sp_mips = !s.sp_mips;
            },
        ))
        .child(spray_field(k, "VTF 版本", spray_seg(k, ver_btns)));
    let g_tex = spray_group(k, "贴图", tex_body, false);

    // 材质 VMT
    let mut shader_btns = Vec::new();
    for (i, (_, label)) in SPRAY_SHADERS.iter().enumerate() {
        shader_btns.push(spray_seg_btn(
            k,
            label,
            s.sp_shader == i,
            move |s: &mut App, _tx: &mut Tx| s.sp_shader = i,
        ));
    }
    let mut vmt_body = col().w_full().gap(12.0).child(spray_switch_row(
        k,
        "生成材质 VMT",
        if s.sp_vmt {
            "定义贴图怎么渲染：$basetexture、透明、动画代理"
        } else {
            "已关闭：只输出贴图，需要你自己写一份 VMT"
        },
        s.sp_vmt,
        |s: &mut App, _tx: &mut Tx| s.sp_vmt = !s.sp_vmt,
    ));
    vmt_body = vmt_body.child(spray_field(k, "着色器", spray_seg(k, shader_btns)));
    if s.sp_vmt {
        vmt_body = vmt_body.child(
            col()
                .w_full()
                .px(12.0)
                .pt(10.0)
                .pb(12.0)
                .radius(10.0)
                .fill(crate::theme::tok::panel2())
                .border(1.0, c.border_base)
                .border_layout()
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(8.0)
                        .mb(9.0)
                        .child(
                            text("VMT 相关设置".to_owned())
                                .font(TextStyle::new(12.0, 600.0))
                                .color(c.text_base),
                        )
                        .child(
                            text("写进材质参数".to_owned())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint),
                        ),
                )
                .child(spray_switch_row(
                    k,
                    "半透明",
                    "写入 $translucent / $vertexalpha",
                    s.sp_trans,
                    |s: &mut App, _tx: &mut Tx| s.sp_trans = !s.sp_trans,
                ))
                .child(spray_switch_row(
                    k,
                    "穿透显示",
                    "加 $ignorez，隔墙也能看到",
                    s.sp_ignorez,
                    |s: &mut App, _tx: &mut Tx| s.sp_ignorez = !s.sp_ignorez,
                )),
        );
    } else {
        vmt_body = vmt_body.child(
            text("没有 .vmt 时包里只有一张贴图：游戏不会自己找到它，透明 / 着色器 / 动图代理也全部失效。只有「已经有现成 VMT，只想换一张贴图」时才建议关掉。".to_owned())
                .font(TextStyle::new(10.5, 400.0).lh(14.0))
                .color(crate::theme::tok::warn_text())
                .wrap(),
        );
    }
    let g_vmt = spray_group(k, "材质 VMT", vmt_body, false);

    // ---- 结果 / 错误 ----
    let mut tail: Vec<El> = Vec::new();
    if let Some(err) = &s.sp_error {
        tail.push(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(crate::theme::tok::danger().alpha(0.07))
                .border(1.0, crate::theme::tok::danger().alpha(0.28))
                .child(icon(&ALERT, 15.0).color(crate::theme::tok::accent_text()))
                .child(
                    col().w(0.0).grow(1.0).min_w(0.0).child(
                        text(err.clone())
                            .font(TextStyle::new(12.0, 500.0))
                            .color(crate::theme::tok::accent_text())
                            .wrap(),
                    ),
                ),
        );
    }
    if let Some(res) = &s.sp_result {
        let mut box_col = col()
            .w_full()
            .gap(9.0)
            .px(14.0)
            .py(12.0)
            .radius(10.0)
            .fill(crate::theme::tok::ok().alpha(0.06))
            .border(1.0, crate::theme::tok::ok().alpha(0.28))
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(7.0)
                    .child(icon(&CHECK, 15.0).color(crate::theme::tok::ok_text()))
                    .child(
                        text(format!("已生成喷漆（{} 个文件）", res.entries))
                            .font(TextStyle::new(12.5, 600.0))
                            .color(crate::theme::tok::ok_text()),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .child(sc_stat(k, &fmt_size(res.bytes as u64), "输出大小"))
                    .child(sc_stat(k, &res.entries.to_string(), "个文件"))
                    .child(sc_stat(k, &fmt_size(res.vtf_bytes as u64), "VTF 大小")),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        text("输出".to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    )
                    .child(
                        row().w(0.0).grow(1.0).min_w(0.0).child(
                            text(res.path.clone())
                                .font(TextStyle::new(11.0, 500.0))
                                .color(c.text_muted)
                                .truncate(),
                        ),
                    )
                    .child(button(
                        k,
                        "打开所在目录",
                        Some(&FOLDER),
                        BtnKind::Ghost,
                        true,
                        {
                            let p = res.path.clone();
                            move |_s: &mut App, tx: &mut Tx| {
                                let dir = if p.to_lowercase().ends_with(".vpk") {
                                    std::path::Path::new(&p)
                                        .parent()
                                        .map(|d| d.display().to_string())
                                        .unwrap_or_else(|| p.clone())
                                } else {
                                    p.clone()
                                };
                                let _ = tx.open_path(dir);
                            }
                        },
                    )),
            );
        for w in &res.warnings {
            box_col = box_col.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .child(icon(&ALERT, 13.0).color(crate::theme::tok::warn_text()))
                    .child(
                        col().w(0.0).grow(1.0).min_w(0.0).child(
                            text(w.clone())
                                .font(TextStyle::new(11.0, 500.0))
                                .color(crate::theme::tok::warn_text())
                                .wrap(),
                        ),
                    ),
            );
        }
        if let Some(vmt) = &s.sp_vmt_text {
            box_col = box_col.child(
                col()
                    .w_full()
                    .gap(4.0)
                    .pt(6.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::ok().alpha(0.28))
                    .child(
                        text("材质定义 VMT".to_owned())
                            .font(TextStyle::new(11.5, 600.0))
                            .color(c.text_muted),
                    )
                    .child(
                        col()
                            .w_full()
                            .px(10.0)
                            .py(8.0)
                            .radius(8.0)
                            .fill(crate::theme::tok::panel())
                            .border(1.0, c.border_base)
                            .child(
                                text(vmt.clone())
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(c.text_muted)
                                    .wrap(),
                            ),
                    ),
            );
        }
        tail.push(box_col);
    }

    // 底部主按钮
    let build_btn = button(
        k,
        build_label,
        Some(&WRENCH),
        BtnKind::Primary,
        false,
        do_build,
    )
    .w_full()
    .justify_center();
    let build_btn = if s.sp_src.is_none() {
        build_btn.opacity(0.55)
    } else {
        build_btn
    };

    let right_card = col()
        .key("spray-card")
        .w(0.0)
        .grow(0.88)
        .min_w(300.0)
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(settings_head)
        .child(g_output)
        .child(g_pack)
        .child(g_anim)
        .child(g_tex)
        .child(g_vmt)
        .children(tail)
        .child(
            col()
                .w_full()
                .mt(2.0)
                .pt(12.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::line_soft())
                .child(build_btn),
        );

    // ---- 左栏：打包明细（体积 / VMT / mip 三段共用一张卡） ----
    let mut mini = row()
        .gap(2.0)
        .px(2.0)
        .py(2.0)
        .radius(7.0)
        .fill(crate::theme::tok::fill())
        .border(1.0, c.border_base)
        .border_layout();
    for (i, label) in ["体积", "VMT", "mip"].iter().enumerate() {
        let active = s.sp_detail == i;
        mini = mini.child(
            row()
                .h(22.0)
                .px(9.0)
                .center_y()
                .radius(5.0)
                .fill(if active {
                    crate::theme::tok::accent_soft()
                } else {
                    Color::TRANSPARENT
                })
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| s.sp_detail = i)
                .child(
                    text(label.to_string())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(if active {
                            crate::theme::tok::accent_text()
                        } else {
                            c.text_faint
                        }),
                ),
        );
    }
    let detail_head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            text("打包明细".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(mini);

    let files_mode = s.sp_mode == 2;
    let fmt = crate::spray::PixelFormat::from_key(SPRAY_FMTS[s.sp_fmt.min(SPRAY_FMTS.len() - 1)].0)
        .unwrap_or(crate::spray::PixelFormat::Dxt5);
    let hint_font = TextStyle::new(11.0, 400.0).lh(17.6);
    let detail_body: El = match s.sp_detail {
        1 => {
            let mut b = col().w_full().gap(10.0);
            if s.sp_vmt {
                b = b
                    .child(
                        col()
                            .w_full()
                            .px(11.0)
                            .py(9.0)
                            .min_h(96.0)
                            .max_h(180.0)
                            .radius(9.0)
                            .fill(crate::theme::tok::panel2())
                            .border(1.0, c.border_base)
                            .border_layout()
                            .scroll(ScrollSpec { stick_bottom: false })
                            .child(
                                text(
                                    s.sp_vmt_text
                                        .clone()
                                        .unwrap_or_else(|| "（预览生成中…）".to_owned()),
                                )
                                .font(TextStyle::new(10.5, 400.0).lh(16.8).mono())
                                .color(c.text_muted)
                                .wrap(),
                            ),
                    )
                    .child(
                        text("显示的是当前选中那张的 VMT，内容与最终成品里的完全一致。".to_owned())
                            .font(hint_font)
                            .color(c.text_faint)
                            .wrap(),
                    );
            } else {
                b = b.child(
                    text("已关闭「生成材质 VMT」，只会输出贴图 .vtf。".to_owned())
                        .font(hint_font)
                        .color(c.text_faint)
                        .wrap(),
                );
            }
            b
        }
        2 => {
            if !s.sp_mips || s.sp_size == 3 {
                col().w_full().child(
                    text("已关闭 mipmap：只写最大一级，远处会闪烁。可以在右边「贴图」里打开。".to_owned())
                        .font(hint_font)
                        .color(c.text_faint)
                        .wrap(),
                )
            } else if s.sp_src.is_none() {
                col().w_full().child(
                    text("先导入一张图片，这里才会按当前设置列出每一级 mip 的实际体积。".to_owned())
                        .font(hint_font)
                        .color(c.text_faint)
                        .wrap(),
                )
            } else {
                let sz = SPRAY_SIZES[s.sp_size.min(SPRAY_SIZES.len() - 1)] as usize;
                let count = (sz.max(sz).ilog2() as usize) + 1;
                let mut g = col().w_full().gap(0.0);
                for m in 0..count {
                    let lw = (sz >> m).max(1);
                    let bytes = fmt.level_bytes(lw, lw);
                    let mut r = row()
                        .w_full()
                        .h(26.0)
                        .center_y()
                        .justify_between()
                        .gap(10.0)
                        .child(
                            text(if m == 0 {
                                "原图".to_owned()
                            } else {
                                format!("mip {m}")
                            })
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint),
                        )
                        .child(
                            text(format!("{lw} × {lw}   {}", fmt_size(bytes as u64)))
                                .font(TextStyle::new(11.0, 600.0).mono())
                                .color(c.text_muted),
                        );
                    if m + 1 < count {
                        r = r.border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft());
                    }
                    g = g.child(r);
                }
                g
            }
        }
        _ => {
            let (sz, sfmt, sver, _, smips) = s.sp_cfg();
            let frames = if s.sp_animated && s.sp_size != 3 {
                s.sp_frame_keep.iter().filter(|v| **v).count().max(1)
            } else {
                1
            };
            let vtf_est = crate::spray::vtf_size_estimate(sz, sz, frames as u32, sfmt, smips, sver);
            let opts = s.sp_opts().ok();
            let vmt_est = match &opts {
                Some(o) if s.sp_vmt => crate::spray::build_vmt(o, &o.name).len(),
                _ => 0,
            };
            let manifest_est = opts.as_ref().map(|o| {
                let label = if o.title.is_empty() { o.name.clone() } else { o.title.clone() };
                crate::spray::build_manifest(&label, &o.name).len()
            }).unwrap_or(0);
            let addoninfo_est = opts.as_ref().map(|o| {
                let title = if o.title.is_empty() { o.name.clone() } else { o.title.clone() };
                let author = if o.author.is_empty() { "安全屋 SafeRoom".to_owned() } else { o.author.clone() };
                crate::spray::build_addoninfo(&title, &author).len()
            }).unwrap_or(0);
            let total_est = if files_mode {
                vtf_est + vmt_est
            } else {
                vtf_est + vmt_est + manifest_est + addoninfo_est
            };
            let mip_levels = if smips { (sz.max(sz).ilog2() as usize) + 1 } else { 1 };
            let rows: [(&str, String); 8] = [
                ("贴图 VTF（1 张合计）", if s.sp_src.is_some() || !s.sp_frames.is_empty() { fmt_size(vtf_est as u64) } else { "—".to_owned() }),
                ("像素格式", sfmt.label().to_owned()),
                (
                    "材质 VMT",
                    if !s.sp_vmt {
                        "不生成".to_owned()
                    } else if opts.is_some() {
                        fmt_size(vmt_est as u64)
                    } else {
                        "—".to_owned()
                    },
                ),
                (
                    "addoninfo.txt",
                    if files_mode {
                        "不生成".to_owned()
                    } else if opts.is_some() {
                        fmt_size(addoninfo_est as u64)
                    } else {
                        "—".to_owned()
                    },
                ),
                (
                    "喷漆清单 manifest",
                    if files_mode {
                        "不生成".to_owned()
                    } else if opts.is_some() {
                        fmt_size(manifest_est as u64)
                    } else {
                        "—".to_owned()
                    },
                ),
                (
                    "封面 addonimage",
                    if files_mode || !s.sp_cover {
                        "不生成".to_owned()
                    } else {
                        "—".to_owned()
                    },
                ),
                ("动画帧数", frames.to_string()),
                ("mipmap 级数", mip_levels.to_string()),
            ];
            let mut est = col()
                .w_full()
                .gap(3.0)
                .px(12.0)
                .py(12.0)
                .mb(10.0)
                .radius(9.0)
                .border(1.0, crate::theme::tok::accent_line())
                .border_layout()
                .fill(crate::theme::tok::accent_soft())
                .child(
                    text(if files_mode { "预估 VTF + VMT" } else { "预估成品 VPK" }.to_owned())
                        .font(TextStyle::new(10.5, 400.0).tracking(0.3))
                        .color(c.text_faint),
                )
                .child(
                    text(if s.sp_src.is_some() || !s.sp_frames.is_empty() {
                        fmt_size(total_est as u64)
                    } else {
                        "—".to_owned()
                    })
                    .font(TextStyle::new(21.0, 700.0))
                    .color(if vtf_est > crate::spray::L4D2_SPRAY_LIMIT {
                        crate::theme::tok::danger_text()
                    } else {
                        crate::theme::tok::accent_text()
                    }),
                )
                .child(
                    text(format!(
                        "{} · {} {} KB",
                        if files_mode {
                            "只含两个导出文件"
                        } else {
                            "各文件原始数据之和，未压缩"
                        },
                        if vtf_est > crate::spray::L4D2_SPRAY_LIMIT { "超出" } else { "未超" },
                        crate::spray::L4D2_SPRAY_LIMIT / 1024
                    ))
                    .font(TextStyle::new(10.0, 400.0))
                    .color(c.text_faint),
                );
            for (i, (label, value)) in rows.iter().enumerate() {
                let mut r = row()
                    .w_full()
                    .h(26.0)
                    .center_y()
                    .justify_between()
                    .gap(10.0)
                    .child(
                        text((*label).to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint),
                    )
                    .child(
                        text(value.clone())
                            .font(TextStyle::new(11.0, 600.0).mono())
                            .color(c.text_muted),
                    );
                if i + 1 < rows.len() {
                    r = r.border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft());
                }
                est = est.child(r);
            }
            col()
                .w_full()
                .child(est)
                .child(
                    text("按当前设置实时估算，不含 VPK 目录索引的几十字节。".to_owned())
                        .font(TextStyle::new(11.0, 400.0).lh(17.6))
                        .color(c.text_faint)
                        .wrap(),
                )
        }
    };

    let detail_card = col()
        .key("spray-detail")
        .w_full()
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(detail_head)
        .child(detail_body);

    let left_col = col()
        .w(0.0)
        .grow(1.12)
        .min_w(340.0)
        .gap(14.0)
        .child(material_card)
        .child(preview_card)
        .child(detail_card);

    row()
        .key("spray-split")
        .w_full()
        .gap(14.0)
        .items_start()
        .child(left_col)
        .child(right_card)
}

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

fn srv_seg_btn(
    k: &Kit,
    label: &str,
    ic: Option<&'static Icon>,
    active: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    let fg = if active {
        crate::theme::tok::accent_text()
    } else {
        c.text_faint
    };
    let mut b = row()
        .h(26.0)
        .px(10.0)
        .gap(4.0)
        .center_y()
        .justify_center()
        .radius(6.0);
    if let Some(ic) = ic {
        b = b.child(icon(ic, 12.0).color(fg));
    }
    b = b.child(
        text(label.to_owned())
            .font(TextStyle::new(11.5, 400.0))
            .color(fg),
    );
    if active {
        b = b
            .fill(crate::theme::tok::seg_active())
            .box_shadow(rune::Shadow {
                x: 0.0,
                y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: crate::theme::tok::shadow().alpha(0.10),
                inset: false,
            })
            .box_shadow(rune::Shadow {
                x: 0.0,
                y: 0.0,
                blur: 0.0,
                spread: 1.0,
                color: crate::theme::tok::accent_line(),
                inset: true,
            });
    } else {
        b = b.hover_fill(crate::theme::tok::hover());
    }
    b.cursor(rune::Cursor::Pointer).on_press(press)
}

/// 主线 `.input` + `.region/.f-map/.f-num/.f-vac` 的原生 `<select>` 外观：
/// 28px 高、8px 横向内边距、11.5px 字号、白底细边，右端下拉箭头。
fn srv_select(
    k: &Kit,
    label: &str,
    width: f32,
    menu: u8,
    open: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    row()
        .h(28.0)
        .w(width)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .justify_between()
        .radius(8.0)
        .fill(crate::theme::tok::panel())
        .border(
            1.0,
            if open {
                crate::theme::tok::accent_line()
            } else {
                c.border_base
            },
        )
        .border_layout()
        .cursor(rune::Cursor::Pointer)
        .on_press(press)
        .on_layout_tx(move |s: &mut App, r: [f32; 4], _tx: &mut Tx| {
            s.srv_menu_rect[menu as usize] = r;
        })
        .child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                text(label.to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_base)
                    .truncate(),
            ),
        )
        .child(icon(&CHEVRON_DOWN, 12.0).color(c.text_faint))
}

fn srv_mark_chip(label: &str, fg: Color, bg: Color, bd: Color) -> El {
    row()
        .h(22.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(999.0)
        .fill(bg)
        .border(1.0, bd)
        .border_layout()
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0).tracking(0.2))
                .color(fg)
                .truncate(),
        )
}

fn srv_alert(k: &Kit, msg: &str) -> El {
    row()
        .w_full()
        .center_y()
        .gap(8.0)
        .px(11.0)
        .py(9.0)
        .mb(10.0)
        .radius(8.0)
        .fill(crate::theme::tok::danger_soft())
        .border(1.0, crate::theme::tok::danger_line())
        .border_layout()
        .child(icon(&ALERT, 15.0).color(crate::theme::tok::danger_text()))
        .child(
            col().w(0.0).grow(1.0).min_w(0.0).child(
                text(msg.to_owned())
                    .font(TextStyle::new(11.5, 400.0).lh(17.8))
                    .color(crate::theme::tok::danger_text())
                    .wrap(),
            ),
        )
}

fn srv_empty_mini(
    k: &Kit,
    ic: &'static Icon,
    title: &str,
    desc: &str,
    action: Option<El>,
) -> El {
    let c = &k.c;
    let mut e = col()
        .w_full()
        .min_h(220.0)
        .center()
        .gap(5.0)
        .px(6.0)
        .child(icon(ic, 22.0).color(c.text_faint))
        .child(
            text(title.to_owned())
                .font(TextStyle::new(12.5, 400.0))
                .color(c.text_muted)
                .w_full()
                .wrap()
                .align(rune::Align::Center),
        )
        .child(
            text(desc.to_owned())
                .font(TextStyle::new(14.0, 400.0))
                .color(c.text_faint)
                .w_full()
                .wrap()
                .align(rune::Align::Center),
        );
    if let Some(a) = action {
        e = e.child(a);
    }
    e
}

/// 「直连」/「进服」：走 Steam 的 `steam://connect/<addr>`（Windows 下 `start` 交给 Shell 打开）。
pub(crate) fn srv_connect_with(addr: String) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |s: &mut App, _tx: &mut Tx| {
        let a = addr.trim().to_owned();
        if a.is_empty() {
            s.srv_one_error = Some("请先填入服务器地址，例如 1.2.3.4:27015".to_owned());
            return;
        }
        s.srv_one_error = None;
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let url = format!("steam://connect/{a}");
            let _ = std::process::Command::new("cmd")
                .arg("/C")
                .arg("start")
                .arg("")
                .arg(&url)
                .creation_flags(0x0800_0000)
                .spawn();
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = _tx.copy(format!("connect {a}"));
        }
    }
}

fn srv_is_official_map(map: &str) -> bool {
    let m = map.trim().to_ascii_lowercase();
    let b = m.as_bytes();
    if b.first() != Some(&b'c') {
        return false;
    }
    let mut i = 1;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    i > 1
        && i + 1 < b.len()
        && b[i] == b'm'
        && b[i + 1].is_ascii_digit()
}

/// 当前列表里出现过的地图（官方在前按名字、第三方在后按台数），带每张图的台数。
fn srv_map_list(list: &[crate::servers::ServerInfo]) -> Vec<(String, usize, bool)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for x in list {
        let m = x.map.trim();
        if m.is_empty() {
            continue;
        }
        if let Some(e) = counts.iter_mut().find(|(k, _)| k.as_str() == m) {
            e.1 += 1;
        } else {
            counts.push((m.to_owned(), 1));
        }
    }
    let mut official: Vec<(String, usize, bool)> = counts
        .iter()
        .filter(|(m, _)| srv_is_official_map(m))
        .map(|(m, n)| (m.clone(), *n, true))
        .collect();
    let mut custom: Vec<(String, usize, bool)> = counts
        .iter()
        .filter(|(m, _)| !srv_is_official_map(m))
        .map(|(m, n)| (m.clone(), *n, false))
        .collect();
    official.sort_by(|a, b| a.0.cmp(&b.0));
    custom.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    official.extend(custom);
    official
}

const SRV_PLAYER_FILTERS: [&str; 6] = [
    "人数不限",
    "无人游玩",
    "有人在玩",
    "8 人以上",
    "还有空位",
    "已满员",
];
const SRV_PING_FILTERS: [&str; 5] = ["延迟不限", "≤50ms", "≤100ms", "≤200ms", ">200ms"];
const SRV_VAC_FILTERS: [&str; 3] = ["VAC 不限", "仅 VAC", "仅免 VAC"];

fn servers_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;

    // ---- 卡片头：标题 + 页签 seg + 区域下拉 + 搜索 ----
    let all_count = s.srv_list.len();
    let fav_count = s
        .srv_list
        .iter()
        .filter(|x| s.srv_favs.iter().any(|a| a == &x.addr))
        .count();
    let hits: Vec<Option<&'static str>> = s
        .srv_list
        .iter()
        .map(|x| {
            crate::servers::block_hit(
                x,
                &s.settings.server_blocks,
                &s.settings.server_blacklist,
            )
        })
        .collect();
    let blocked_count = hits.iter().filter(|k| matches!(k, Some("addr" | "name" | "map"))).count();
    let black_count = hits.iter().filter(|k| matches!(k, Some("black"))).count();
    // 命中的服务器不进「全部」，但收藏夹里的照样能进；已屏蔽/黑名单分开统计
    let normal_count = all_count - blocked_count - black_count;
    let tab_counts = [normal_count + fav_count, fav_count, blocked_count, black_count];
    let tab_labels = ["全部", "收藏", "已屏蔽", "黑名单"];
    let tab_icons: [Option<&'static Icon>; 4] =
        [None, Some(&STAR), Some(&SHIELD), Some(&BAN)];
    let mut seg = row()
        .gap(3.0)
        .px(3.0)
        .py(3.0)
        .radius(8.0)
        .fill(crate::theme::tok::fill())
        .border(1.0, c.border_base)
        .border_layout();
    for i in 0..4usize {
        let label = if tab_counts[i] > 0 {
            format!("{} {}", tab_labels[i], tab_counts[i])
        } else {
            tab_labels[i].to_owned()
        };
        seg = seg.child(srv_seg_btn(
            k,
            &label,
            tab_icons[i],
            s.srv_tab == i,
            move |s: &mut App, _tx: &mut Tx| {
                s.srv_tab = i;
                s.srv_shown = 200;
            },
        ));
    }

    let region_label = SERVER_REGIONS
        .get(s.srv_region)
        .map(|r| r.1)
        .unwrap_or("亚洲");
    let region_sel = srv_select(
        k,
        region_label,
        92.0,
        0,
        s.srv_menu == Some(0),
        |s: &mut App, _tx: &mut Tx| {
            s.srv_menu = if s.srv_menu == Some(0) { None } else { Some(0) };
        },
    );

    let mut search_btn = button_ic(
        k,
        if s.srv_busy { "搜索中…" } else { "搜索" },
        Some(&REFRESH),
        14.0,
        BtnKind::Ghost,
        true,
        |s: &mut App, _tx: &mut Tx| {
            if !s.srv_busy {
                s.srv_search();
            }
        },
    );
    if s.srv_busy {
        search_btn = search_btn.opacity(0.45);
    }

    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .flex_wrap()
        .mb(12.0)
        .child(
            text("服务器搜索".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .flex_wrap()
                .child(seg)
        .child(region_sel)
        .child(search_btn)
        .child(button_ic(
            k,
            "屏蔽规则",
            Some(&SHIELD),
            14.0,
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| s.open_srv_block_dialog(),
        ))
        .child(button_ic(
            k,
            "导出黑名单",
            Some(&FILE),
            14.0,
            BtnKind::Ghost,
            true,
            |s: &mut App, tx: &mut Tx| {
                let list: Vec<String> = s
                    .settings
                    .server_blacklist
                    .iter()
                    .map(|a| a.trim().to_owned())
                    .filter(|a| !a.is_empty())
                    .collect();
                if list.is_empty() {
                    s.toast("黑名单是空的，没有可导出的地址");
                    return;
                }
                let options = rune::FileDialogOptions {
                    title: "导出黑名单".to_owned(),
                    file_name: Some("ipblacklist.json".to_owned()),
                    filters: vec![("JSON".to_owned(), vec!["json".to_owned()])],
                    ..Default::default()
                };
                let payload = serde_json::json!({
                    "ver": "6.0",
                    "tag": "ipblacklist",
                    "data": list.iter().enumerate().map(|(i, addr)| serde_json::json!({
                        "id": i + 1,
                        "tmp_field_sel": true,
                        "raddr": addr,
                        "memo": "",
                    })).collect::<Vec<_>>(),
                });
                tx.save_file(options, move |s: &mut App, result, _tx| {
                    if let Ok(Some(path)) = result {
                        match std::fs::write(&path, serde_json::to_string_pretty(&payload).unwrap_or_default()) {
                            Ok(_) => s.toast(format!("已导出 {} 条黑名单 → {}", list.len(), path.display())),
                            Err(e) => s.toast_err(format!("导出黑名单失败：{e}")),
                        }
                    }
                });
            },
        )),
    );

    // ---- 直接查某台 ----
    let mut manual = row()
        .w_full()
        .center_y()
        .gap(7.0)
        .mb(12.0)
        .child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                TextInput::new(&s.srv_input)
                    .placeholder("直接查某台：1.2.3.4:27015")
                    .width(None)
                    .height(28.0)
                    .text_style(TextStyle::new(12.0, 400.0).mono())
                    .on_edit(|s: &mut App| &mut s.srv_input)
                    .on_submit(|s: &mut App, _tx: &mut Tx| {
                        let a = s.srv_input.text.clone();
                        s.srv_query_one(&a);
                    })
                    .build(k)
                    .fill(crate::theme::tok::panel())
                    .key("srv-addr"),
            ),
        )
        .child(button(
            k,
            "查询",
            None,
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| {
                let a = s.srv_input.text.clone();
                s.srv_query_one(&a);
            },
        ))
        .child(button(
            k,
            "直连",
            None,
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| {
                srv_connect_with(s.srv_input.text.clone())(s, _tx);
            },
        ));
    if all_count > 0 {
        manual = manual.child(
            text(format!("已获取 {all_count} 台服务器"))
                .font(TextStyle::new(11.0, 400.0).features("'tnum' 1"))
                .color(c.text_faint)
                .truncate(),
        );
    }

    // ---- 数据：页签 / 筛选 / 排序 ----
    let favs = &s.srv_favs;
    let tab_rows: Vec<usize> = s
        .srv_list
        .iter()
        .enumerate()
        .filter(|(i, x)| {
            let is_fav = favs.iter().any(|a| a == &x.addr);
            let kind = hits[*i];
            match s.srv_tab {
                1 => is_fav,
                2 => matches!(kind, Some("addr" | "name" | "map")),
                3 => matches!(kind, Some("black")),
                _ => kind.is_none() || is_fav,
            }
        })
        .map(|(i, _)| i)
        .collect();

    let map_list = srv_map_list(&s.srv_list);
    let fm = s.srv_f_map;
    let fp = s.srv_f_players.min(SRV_PLAYER_FILTERS.len() - 1);
    let fping = s.srv_f_ping.min(SRV_PING_FILTERS.len() - 1);
    let fvac = s.srv_f_vac.min(SRV_VAC_FILTERS.len() - 1);
    let filter_active = fm != 0 || fp != 0 || fping != 0 || fvac != 0;

    let filtered: Vec<usize> = tab_rows
        .iter()
        .copied()
        .filter(|&i| {
            let x = &s.srv_list[i];
            let map_ok = match fm {
                1 => srv_is_official_map(&x.map),
                2 => !srv_is_official_map(&x.map),
                n if n >= 3 => map_list
                    .get(n - 3)
                    .map(|(m, _, _)| m.as_str() == x.map.trim())
                    .unwrap_or(true),
                _ => true,
            };
            let players_ok = match fp {
                1 => x.players == 0,
                2 => x.players >= 1,
                3 => x.players >= 8,
                4 => x.max_players >= 1 && x.players < x.max_players,
                5 => x.max_players >= 1 && x.players >= x.max_players,
                _ => true,
            };
            let ping_ok = match fping {
                1 => x.ping_ms > 0 && x.ping_ms <= 50,
                2 => x.ping_ms > 0 && x.ping_ms <= 100,
                3 => x.ping_ms > 0 && x.ping_ms <= 200,
                4 => x.ping_ms > 200,
                _ => true,
            };
            let vac_ok = match fvac {
                1 => x.vac,
                2 => !x.vac,
                _ => true,
            };
            map_ok && players_ok && ping_ok && vac_ok
        })
        .collect();

    let is_dead = |x: &crate::servers::ServerInfo| -> bool {
        !x.online || (x.pinged && x.ping_ms == 0)
    };
    let mut alive: Vec<usize> = filtered
        .iter()
        .copied()
        .filter(|&i| !is_dead(&s.srv_list[i]))
        .collect();
    let dead: Vec<usize> = filtered
        .iter()
        .copied()
        .filter(|&i| is_dead(&s.srv_list[i]))
        .collect();
    if let Some(field) = s.srv_sort {
        let desc = s.srv_sort_desc;
        alive.sort_by(|&a, &b| {
            let (xa, xb) = (&s.srv_list[a], &s.srv_list[b]);
            let ord = match field {
                0 => xa.name.to_lowercase().cmp(&xb.name.to_lowercase()),
                1 => xa.map.cmp(&xb.map),
                2 => xa
                    .players
                    .cmp(&xb.players)
                    .then(xa.max_players.cmp(&xb.max_players)),
                3 => {
                    if xa.ping_ms == 0 && xb.ping_ms == 0 {
                        return std::cmp::Ordering::Equal;
                    }
                    if xa.ping_ms == 0 {
                        return std::cmp::Ordering::Greater;
                    }
                    if xb.ping_ms == 0 {
                        return std::cmp::Ordering::Less;
                    }
                    xa.ping_ms.cmp(&xb.ping_ms)
                }
                _ => std::cmp::Ordering::Equal,
            };
            if field == 3 {
                ord
            } else if desc {
                ord.reverse()
            } else {
                ord
            }
        });
    }
    let visible: Vec<usize> = alive.into_iter().chain(dead).collect();
    let visible_len = visible.len();
    let tab_rows_len = tab_rows.len();
    let shown = s.srv_shown.max(200);
    let page_rows: &[usize] = &visible[..visible_len.min(shown)];

    let mut card = col()
        .key("srv-card")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(0.0)
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .border_layout()
        .child(head)
        .child(manual);

    // ---- 筛选条（有列表才出现）----
    if !s.srv_list.is_empty() {
        let map_label = match fm {
            0 => "全部地图".to_owned(),
            1 => "只看官方图".to_owned(),
            2 => "只看第三方图".to_owned(),
            n => map_list
                .get(n - 3)
                .map(|(m, cnt, _)| format!("{m}（{cnt}）"))
                .unwrap_or_else(|| "全部地图".to_owned()),
        };
        let mut filters = row()
            .w_full()
            .center_y()
            .gap(7.0)
            .flex_wrap()
            .mb(12.0)
            .child(icon(&FILTER, 13.0).color(c.text_faint))
            .child(srv_select(
                k,
                &map_label,
                200.0,
                1,
                s.srv_menu == Some(1),
                |s: &mut App, _tx: &mut Tx| {
                    s.srv_menu = if s.srv_menu == Some(1) { None } else { Some(1) };
                },
            ))
            .child(srv_select(
                k,
                SRV_PLAYER_FILTERS[fp],
                104.0,
                2,
                s.srv_menu == Some(2),
                |s: &mut App, _tx: &mut Tx| {
                    s.srv_menu = if s.srv_menu == Some(2) { None } else { Some(2) };
                },
            ))
            .child(srv_select(
                k,
                SRV_PING_FILTERS[fping],
                104.0,
                3,
                s.srv_menu == Some(3),
                |s: &mut App, _tx: &mut Tx| {
                    s.srv_menu = if s.srv_menu == Some(3) { None } else { Some(3) };
                },
            ))
            .child(srv_select(
                k,
                SRV_VAC_FILTERS[fvac],
                104.0,
                4,
                s.srv_menu == Some(4),
                |s: &mut App, _tx: &mut Tx| {
                    s.srv_menu = if s.srv_menu == Some(4) { None } else { Some(4) };
                },
            ));
        if filter_active {
            filters = filters.child(
                row()
                    .h(26.0)
                    .px(9.0)
                    .gap(3.0)
                    .center_y()
                    .radius(7.0)
                    .fill(crate::theme::tok::panel2())
                    .border(1.0, c.border_base)
                    .border_layout()
                    .hover_fill(crate::theme::tok::hover())
                    .cursor(rune::Cursor::Pointer)
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.srv_f_map = 0;
                        s.srv_f_players = 0;
                        s.srv_f_ping = 0;
                        s.srv_f_vac = 0;
                    })
                    .child(icon(&X, 11.0).color(c.text_muted))
                    .child(
                        text("清除".to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_muted),
                    ),
            );
        }
        let mut right = row().center_y().gap(8.0);
        if filter_active {
            right = right.child(
                text(format!("{visible_len} / {tab_rows_len} 台"))
                    .font(TextStyle::new(11.0, 400.0).features("'tnum' 1"))
                    .color(c.text_faint),
            );
        }
        let mut refresh_btn = row()
            .h(26.0)
            .px(10.0)
            .gap(4.0)
            .center_y()
            .radius(7.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .border_layout();
        if s.srv_busy {
            refresh_btn = refresh_btn.opacity(0.6);
        } else {
            refresh_btn = refresh_btn
                .hover_fill(crate::theme::tok::hover())
                .hover_border(crate::theme::tok::border_strong())
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut App, _tx: &mut Tx| s.srv_search());
        }
        refresh_btn = refresh_btn
            .child(icon(&REFRESH, 12.0).color(c.text_muted))
            .child(
                text(if s.srv_busy { "刷新中…" } else { "刷新" }.to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_muted),
            );
        right = right.child(refresh_btn);
        filters = filters
            .child(row().w(0.0).grow(1.0))
            .child(right);
        card = card.child(filters);
    }

    // ---- 错误条 ----
    let mut errors: Vec<String> = Vec::new();
    if let Some(e) = &s.srv_error {
        errors.push(e.clone());
    }
    if let Some(e) = &s.srv_one_error {
        if !errors.iter().any(|x| x == e) {
            errors.push(e.clone());
        }
    }
    let has_err = !errors.is_empty();
    for e in &errors {
        card = card.child(srv_alert(k, e));
    }

    // ---- 空态 / 表格 ----
    if s.srv_tab == 1 && tab_rows_len == 0 {
        card = card.child(srv_empty_mini(
            k,
            &STAR,
            "还没有收藏的服务器",
            "在列表里点星标就能收藏，下次直接从这里进服",
            None,
        ));
    } else if s.srv_tab == 2 {
        card = card.child(srv_empty_mini(
            k,
            &SHIELD,
            "当前列表里没有命中屏蔽规则的服务器",
            "这个列表完全由规则推出来：被地址 / 服务器名 / 地图规则命中的服务器 会自动出现在这里，并从「全部」里消失",
            None,
        ));
    } else if s.srv_tab == 3 {
        card = card.child(srv_empty_mini(
            k,
            &BAN,
            "黑名单还是空的",
            "在列表里点禁止图标是「明确拉黑」某一台，只有这种操作才会进这里",
            None,
        ));
    } else if tab_rows_len == 0 && !s.srv_busy && !has_err {
        card = card.child(srv_empty_mini(
            k,
            &SERVERS,
            "点「搜索」拉一批 L4D2 服务器",
            "列表来自自建的中转接口（Steam 的 key 在那边，不用自己申请）； 单台服务器随时可以直接查 ip:port",
            None,
        ));
    } else if visible_len == 0 && !s.srv_busy && !has_err {
        card = card.child(srv_empty_mini(
            k,
            &FILTER,
            "没有符合筛选条件的服务器",
            &format!("当前 {tab_rows_len} 台里一台都不满足；放宽延迟阈值或点「清除」看全部"),
            Some(
                button(
                    k,
                    "清除筛选",
                    None,
                    BtnKind::Ghost,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        s.srv_f_map = 0;
                        s.srv_f_players = 0;
                        s.srv_f_ping = 0;
                        s.srv_f_vac = 0;
                    },
                )
                .mt(6.0),
            ),
        ));
    } else if visible_len > 0 || s.srv_busy {
        let sort_cell = |label: &str, field: usize| -> El {
            let active = s.srv_sort == Some(field);
            let mut b = row()
                .min_w(0.0)
                .center_y()
                .gap(3.0)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if s.srv_sort == Some(field) {
                        s.srv_sort_desc = !s.srv_sort_desc;
                    } else {
                        s.srv_sort = Some(field);
                        s.srv_sort_desc = field == 2;
                    }
                })
                .child(
                    text(label.to_owned())
                        .font(TextStyle::new(10.5, if active { 600.0 } else { 400.0 }).tracking(0.3))
                        .color(if active {
                            crate::theme::tok::accent_text()
                        } else {
                            c.text_faint
                        }),
                );
            if active {
                b = b.child(
                    icon(
                        if s.srv_sort_desc {
                            &ARROW_DOWN
                        } else {
                            &ARROW_UP
                        },
                        10.0,
                    )
                    .color(crate::theme::tok::accent_text()),
                );
            }
            b
        };
        let reset_cell = row().w(112.0).justify_end().child(if s.srv_sort.is_some() {
            row()
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut App, _tx: &mut Tx| s.srv_sort = None)
                .child(
                    text("默认序".to_owned())
                        .font(TextStyle::new(10.5, 400.0).tracking(0.3))
                        .color(c.text_faint),
                )
        } else {
            row()
        });
        let head_row = row()
            .w_full()
            .h(30.0)
            .px(12.0)
            .gap(8.0)
            .center_y()
            .fill(crate::theme::tok::panel())
            .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
            .child(row().w(24.0))
            .child(sort_cell("服务器", 0).w(0.0).grow(1.6).min_w(0.0))
            .child(sort_cell("地图", 1).w(0.0).grow(1.1).min_w(0.0))
            .child(sort_cell("人数", 2).w(54.0))
            .child(sort_cell("延迟", 3).w(66.0))
            .child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    text("标记".to_owned())
                        .font(TextStyle::new(10.5, 400.0).tracking(0.3))
                        .color(c.text_faint),
                ),
            )
            .child(reset_cell);

        let mut rows_col = col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            });
        if page_rows.is_empty() && s.srv_busy {
            rows_col = rows_col.child(
                row()
                    .w_full()
                    .h(72.0)
                    .center_y()
                    .justify_center()
                    .gap(7.0)
                    .child(icon(&REFRESH, 14.0).color(c.text_faint))
                    .child(
                        text("正在获取服务器列表…".to_owned())
                            .font(TextStyle::new(12.0, 400.0))
                            .color(c.text_faint),
                    ),
            );
        }
        for (ri, &idx) in page_rows.iter().enumerate() {
            let x = &s.srv_list[idx];
            let last = ri + 1 == page_rows.len();
            let picking = s.srv_sel.as_deref() == Some(x.addr.as_str());
            let offline = !x.online || x.name.is_empty() || x.name == "（未响应）";

            let addr = x.addr.clone();
            let mut r = row()
                .w_full()
                .h(44.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .border_sides(
                    [0.0, 0.0, if last { 0.0 } else { 1.0 }, 0.0],
                    crate::theme::tok::line_soft(),
                )
                .cursor(rune::Cursor::Pointer)
                .hover_fill(crate::theme::tok::hover())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    // 主线：点整行打开服务器详情抽屉（玩家 / 规则 / 收藏 / 拉黑 / 进服）
                    s.open_srv_detail(&addr);
                });
            if picking {
                r = r.fill(crate::theme::tok::seg_active());
            }

            // 收藏星标
            let is_fav = s.srv_favs.iter().any(|a| a == &x.addr);
            let fav_addr = x.addr.clone();
            r = r.child(
                row().w(24.0).child(
                    row()
                        .size(22.0, 22.0)
                        .center()
                        .radius(6.0)
                        .cursor(rune::Cursor::Pointer)
                        .opacity(if is_fav { 1.0 } else { 0.55 })
                        .hover_fill(crate::theme::tok::hover())
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            if let Some(pos) = s.srv_favs.iter().position(|a| a == &fav_addr) {
                                s.srv_favs.remove(pos);
                            } else {
                                s.srv_favs.push(fav_addr.clone());
                            }
                        })
                        .child(icon(&STAR, 14.0).color(if is_fav {
                            crate::theme::tok::accent_text()
                        } else {
                            c.text_faint
                        })),
                ),
            );

            // 名称 + 地址
            let name = if x.name.is_empty() {
                "（未响应）".to_owned()
            } else {
                x.name.clone()
            };
            r = r.child(
                col()
                    .w(0.0)
                    .grow(1.6)
                    .min_w(0.0)
                    .gap(0.0)
                    .child(
                        text(name)
                            .font(TextStyle::new(12.0, if offline { 500.0 } else { 600.0 }).lh(15.6))
                            .color(if offline { c.text_faint } else { c.text_base })
                            .truncate(),
                    )
                    .child(
                        text(x.addr.clone())
                            .font(TextStyle::new(10.0, 400.0).lh(13.0).mono())
                            .color(c.text_faint)
                            .truncate(),
                    ),
            );

            // 地图
            r = r.child(
                row().w(0.0).grow(1.1).min_w(0.0).child(
                    text(if x.map.is_empty() {
                        "—".to_owned()
                    } else {
                        x.map.clone()
                    })
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint)
                    .truncate(),
                ),
            );

            // 人数（右对齐）
            let full = x.players >= x.max_players;
            r = r.child(
                row()
                    .w(54.0)
                    .justify_end()
                    .center_y()
                    .child(
                        text(format!("{}", x.players))
                            .font(TextStyle::new(11.5, 700.0).features("'tnum' 1"))
                            .color(if full {
                                crate::theme::tok::danger_text()
                            } else {
                                c.text_base
                            }),
                    )
                    .child(
                        text(format!("/{}", x.max_players))
                            .font(TextStyle::new(11.5, 400.0).features("'tnum' 1"))
                            .color(c.text_base),
                    ),
            );

            // 延迟（右对齐）
            let (ping_txt, ping_color, ping_size) = if x.ping_ms > 0 {
                let col_ = if x.ping_ms > 120 {
                    crate::theme::tok::danger_text()
                } else if x.ping_ms > 60 {
                    crate::theme::tok::warn_text()
                } else {
                    crate::theme::tok::ok_text()
                };
                (format!("{}ms", x.ping_ms), col_, 11.5)
            } else if x.pinged {
                ("无响应".to_owned(), crate::theme::tok::danger_text(), 11.0)
            } else {
                ("—".to_owned(), c.text_faint, 11.5)
            };
            r = r.child(
                row().w(66.0).justify_end().center_y().child(
                    text(ping_txt)
                        .font(TextStyle::new(ping_size, 400.0).features("'tnum' 1"))
                        .color(ping_color),
                ),
            );

            // 标记
            let mut marks = row().w(0.0).grow(1.0).min_w(0.0).center_y().gap(4.0);
            if let Some(kind) = hits[idx] {
                let label = match kind {
                    "black" => "黑名单",
                    "name" => "按名屏蔽",
                    "map" => "按图屏蔽",
                    _ => "按址屏蔽",
                };
                marks = marks.child(srv_mark_chip(
                    label,
                    crate::theme::tok::danger_text(),
                    crate::theme::tok::danger_soft(),
                    crate::theme::tok::danger_line(),
                ));
            }
            if x.password {
                marks = marks.child(srv_mark_chip(
                    "密码",
                    crate::theme::tok::warn_text(),
                    crate::theme::tok::warn_soft(),
                    crate::theme::tok::warn_line(),
                ));
            }
            if x.vac {
                marks = marks.child(srv_mark_chip(
                    "VAC",
                    crate::theme::tok::ok_text(),
                    crate::theme::tok::ok_soft(),
                    crate::theme::tok::ok_line(),
                ));
            }
            if x.bots > 0 {
                marks = marks.child(crate::theme::neutral_chip(
                    &format!("{} bot", x.bots),
                    k,
                ));
            }
            r = r.child(marks);

            // 行尾动作：单台刷新 + 进服
            let r_addr = x.addr.clone();
            let row_busy = s.srv_one_busy && s.srv_sel.as_deref() == Some(x.addr.as_str());
            let mut row_refresh = row()
                .size(26.0, 26.0)
                .center()
                .radius(7.0)
                .opacity(if row_busy { 0.3 } else { 0.55 })
                .child(icon(&REFRESH, 14.0).color(c.text_faint));
            if !row_busy {
                row_refresh = row_refresh
                    .hover_fill(crate::theme::tok::hover())
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        if s.srv_one_busy {
                            return;
                        }
                        s.srv_sel = Some(r_addr.clone());
                        let a = r_addr.clone();
                        s.srv_query_one(&a);
                    });
            }
            r = r.child(
                row()
                    .w(112.0)
                    .center_y()
                    .justify_end()
                    .gap(6.0)
                    .child(row_refresh)
                    .child(button_ic(
                        k,
                        "进服",
                        Some(&PLAY),
                        13.0,
                        BtnKind::Primary,
                        true,
                        srv_connect_with(x.addr.clone()),
                    )),
            );
            rows_col = rows_col.child(r);
        }

        let table = col()
            .key("srv-table")
            .w_full()
            .grow(1.0)
            .min_h(200.0)
            .gap(0.0)
            .radius(9.0)
            .border(1.0, c.border_base)
            .border_layout()
            .clip_rounded(9.0)
            .child(head_row)
            .child(rows_col);
        card = card.child(table);
    }

    // ---- 列表底栏 ----
    if visible_len > 0 {
        let mut foot_txt = format!("共 {visible_len} 台");
        if visible_len > page_rows.len() {
            foot_txt.push_str(&format!("，已显示 {}", page_rows.len()));
        }
        foot_txt.push_str("； 延迟只测了已经放出来的那批，其余显示「—」，行尾 ↻ 可以单独探一台");
        let mut foot = row()
            .w_full()
            .center_y()
            .gap(10.0)
            .mt(9.0)
            .child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    text(foot_txt)
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                        .truncate(),
                ),
            );
        if visible_len > page_rows.len() {
            foot = foot.child(button(
                k,
                &format!("再显示 {} 台", (visible_len - page_rows.len()).min(200)),
                None,
                BtnKind::Ghost,
                true,
                |s: &mut App, _tx: &mut Tx| {
                    s.srv_shown = s.srv_shown.saturating_add(200);
                },
            ));
        }
        card = card.child(foot);
    }

    row()
        .key("srv-pane")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(card)
}

/// 服务器页各下拉（区域 / 地图 / 人数 / 延迟 / VAC）展开后的菜单层，挂在根节点上。
pub fn srv_menu_popover(s: &App, k: &Kit) -> Option<El> {
    let m = s.srv_menu?;
    let c = &k.c;
    let (w, items, selected): (f32, Vec<(String, usize)>, usize) = match m {
        0 => (
            132.0,
            SERVER_REGIONS
                .iter()
                .enumerate()
                .map(|(i, (_, label))| ((*label).to_owned(), i))
                .collect(),
            s.srv_region,
        ),
        1 => {
            let mut items: Vec<(String, usize)> = vec![
                ("全部地图".to_owned(), 0),
                ("只看官方图".to_owned(), 1),
                ("只看第三方图".to_owned(), 2),
            ];
            for (i, (map, cnt, _)) in srv_map_list(&s.srv_list).iter().enumerate() {
                items.push((format!("{map}（{cnt}）"), 3 + i));
            }
            (236.0, items, s.srv_f_map)
        }
        2 => (
            132.0,
            SRV_PLAYER_FILTERS
                .iter()
                .enumerate()
                .map(|(i, l)| ((*l).to_owned(), i))
                .collect(),
            s.srv_f_players,
        ),
        3 => (
            120.0,
            SRV_PING_FILTERS
                .iter()
                .enumerate()
                .map(|(i, l)| ((*l).to_owned(), i))
                .collect(),
            s.srv_f_ping,
        ),
        _ => (
            120.0,
            SRV_VAC_FILTERS
                .iter()
                .enumerate()
                .map(|(i, l)| ((*l).to_owned(), i))
                .collect(),
            s.srv_f_vac,
        ),
    };
    let r = s
        .srv_menu_rect
        .get(m as usize)
        .copied()
        .unwrap_or([0.0; 4]);
    let mut x = if r[2] > 1.0 { r[0] } else { 300.0 };
    if x + w > s.win_w - 8.0 {
        x = (s.win_w - w - 8.0).max(8.0);
    }
    let y = if r[3] > 1.0 { r[1] + r[3] + 4.0 } else { 150.0 };
    let y = y.min((s.win_h - 220.0).max(8.0));

    let mut panel = col()
        .key("srv-menu")
        .w(w)
        .max_h(320.0)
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
            s.srv_menu = None;
        });

    let mut list = col()
        .w_full()
        .gap(1.0)
        .px(5.0)
        .py(5.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (label, val) in items {
        let sel = val == selected;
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
                match m {
                    0 => {
                        s.srv_region = val;
                        s.srv_menu = None;
                        if !s.srv_busy {
                            s.srv_search();
                        }
                    }
                    1 => {
                        s.srv_f_map = val;
                        s.srv_f_map_name = if val >= 3 {
                            srv_map_list(&s.srv_list)
                                .get(val - 3)
                                .map(|(m, _, _)| m.clone())
                                .unwrap_or_default()
                        } else {
                            String::new()
                        };
                    }
                    2 => s.srv_f_players = val,
                    3 => s.srv_f_ping = val,
                    _ => s.srv_f_vac = val,
                }
                s.srv_menu = None;
            })
            .child(
                text(label)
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

fn sc_stat(k: &Kit, value: &str, label: &str) -> El {
    let c = &k.c;
    col()
        .gap(2.0)
        .px(12.0)
        .py(8.0)
        .radius(9.0)
        .fill(crate::theme::tok::panel2())
        .border(1.0, c.border_base)
        .child(
            text(value.to_owned())
                .font(TextStyle::new(14.0, 650.0))
                .color(c.text_base),
        )
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint),
        )
}

fn sc_date(ms: u64) -> String {
    let secs = ms / 1000 + 8 * 3600;
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn fmt_dur(sec: f32) -> String {
    if !(sec > 0.0) {
        return "—".to_owned();
    }
    if sec < 1.0 {
        return format!("{} ms", (sec * 1000.0).round() as u32);
    }
    if sec < 60.0 {
        format!("{sec:.2} s")
    } else {
        let m = (sec / 60.0).floor() as u32;
        let s = sec - m as f32 * 60.0;
        format!("{m} 分 {s:.1} 秒")
    }
}

fn fmt_total_dur(sec: f32) -> String {
    if !(sec > 0.0) {
        return "—".to_owned();
    }
    let total = sec.round() as u32;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h} 小时 {m} 分")
    } else if m > 0 {
        format!("{m} 分 {s} 秒")
    } else {
        format!("{s} 秒")
    }
}

fn sc_filtered(a: &crate::soundcache::Analysis, kw: &str, filter: usize) -> Vec<usize> {
    let kw = kw.trim().to_lowercase();
    let mut out = Vec::new();
    for (i, e) in a.entries.iter().enumerate() {
        if !kw.is_empty() && !e.path.to_lowercase().contains(&kw) {
            continue;
        }
        let ok = match filter {
            1 => e.has_extra,
            2 => !e.has_extra,
            3 => !e.is_mp3 && e.format_label.starts_with("PCM"),
            4 => e.is_mp3,
            _ => true,
        };
        if ok {
            out.push(i);
        }
    }
    out
}

fn sc_field(k: &Kit, label: &str, value: &str) -> El {
    let c = &k.c;
    row()
        .w_full()
        .gap(8.0)
        .py(3.0)
        .child(
            col().w(86.0).child(
                text(label.to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
            ),
        )
        .child(
            col().w(0.0).grow(1.0).min_w(0.0).child(
                text(value.to_owned())
                    .font(TextStyle::new(11.5, 500.0))
                    .color(c.text_base)
                    .wrap(),
            ),
        )
}

fn sc_ghost_full(
    k: &Kit,
    label: &str,
    ic: &'static Icon,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let t = crate::theme::cur();
    let _ = k;
    row()
        .w_full()
        .h(28.0)
        .center_y()
        .center()
        .gap(7.0)
        .radius(8.0)
        .hover_fill(t.hover)
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(icon(ic, 13.0).color(t.text2))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 500.0))
                .color(t.text2),
        )
}

fn sc_stat_chip(k: &Kit, value: &str, label: &str, warn: bool) -> El {
    let t = crate::theme::cur();
    let _ = k;
    row()
        .px(9.0)
        .py(4.0)
        .gap(4.0)
        .center_y()
        .radius(7.0)
        .fill(t.panel)
        .border(1.0, t.border)
        .border_layout()
        .child(
            text(value.to_owned())
                .font(TextStyle::new(11.0, 600.0))
                .color(if warn { t.danger } else { t.text2 }),
        )
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(t.text3),
        )
}

fn soundcache_pane(s: &App, k: &Kit) -> El {
    let t = crate::theme::cur();

    // ---- 顶部标题 + 构建 / 分析切换 ----
    let h2 = row()
        .center_y()
        .gap(6.0)
        .child(icon(&AUDIO, 15.0).color(t.text3))
        .child(
            text("音效缓存".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(t.text),
        );
    let mut tabs = row()
        .px(3.0)
        .py(3.0)
        .gap(0.0)
        .radius(8.0)
        .fill(t.panel2)
        .border(1.0, t.border)
        .border_layout();
    for (idx, label, ic) in [(0u8, "构建", &REFRESH), (1u8, "分析", &SEARCH)] {
        let active = s.sc_view == idx;
        let mut tb = row()
            .h(26.0)
            .px(14.0)
            .gap(5.0)
            .center_y()
            .center()
            .radius(6.0)
            .fill(if active { t.panel } else { Color::TRANSPARENT })
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.sc_view = idx;
                if idx == 1
                    && s.sc_analysis.is_none()
                    && s.sc_analyze_error.is_none()
                    && !s.sc_dir.text.trim().is_empty()
                {
                    s.sc_analyze();
                }
            })
            .child(icon(
                ic,
                13.0,
            )
            .color(if active { t.accent_text } else { t.text2 }))
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(12.0, if active { 500.0 } else { 400.0 }))
                    .color(if active { t.accent_text } else { t.text2 }),
            );
        if active {
            tb = tb.box_shadow(cr_shadow());
        }
        tabs = tabs.child(tb);
    }
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .flex_wrap()
        .mb(10.0)
        .child(row().center_y().gap(14.0).flex_wrap().child(h2).child(tabs));

    // ---- 共用来源行：只读路径框 + 选择目录 / 清除 ----
    let has_dir = !s.sc_dir.text.trim().is_empty();
    let mut path_box = row()
        .w(0.0)
        .grow(1.0)
        .min_w(300.0)
        .h(32.0)
        .px(10.0)
        .gap(7.0)
        .center_y()
        .radius(8.0)
        .fill(t.input_bg)
        .border(1.0, t.border)
        .border_layout()
        .child(icon(&FOLDER, 14.0).color(t.text3));
    if has_dir {
        path_box = path_box.child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                text(s.sc_dir.text.clone())
                    .font(TextStyle::new(12.0, 400.0).mono().tracking(-0.2))
                    .color(t.text2)
                    .truncate(),
            ),
        );
    } else {
        path_box = path_box.child(
            text("还没有选择目录".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(t.text3),
        );
    }
    let choose_btn = button_ic(
        k,
        "选择目录",
        Some(&FOLDER),
        13.0,
        BtnKind::Ghost,
        true,
        |_s: &mut App, tx: &mut Tx| {
            let options = rune::FileDialogOptions {
                title: "选择目录".to_owned(),
                ..Default::default()
            };
            tx.open_folder(options, |s: &mut App, result, _tx| {
                if let Ok(Some(path)) = result {
                    let p = path.to_string_lossy().to_string();
                    s.sc_dir = TextEdit::new(&p);
                    s.sc_result = None;
                    s.sc_error = None;
                    s.sc_analysis = None;
                    s.sc_analyze_error = None;
                    s.sc_sel = None;
                    s.sc_refresh_overview();
                }
            });
        },
    );
    let mut pick = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .mb(12.0)
        .child(path_box)
        .child(choose_btn);
    if has_dir {
        pick = pick.child(button_ic(
            k,
            "清除",
            Some(&X),
            13.0,
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| {
                s.sc_dir = TextEdit::new("");
                s.sc_result = None;
                s.sc_error = None;
                s.sc_overview = None;
                s.sc_overview_error = None;
                s.sc_analysis = None;
                s.sc_analyze_error = None;
                s.sc_sel = None;
                s.sc_page = 0;
                s.sc_filter = 0;
                s.sc_keyword = TextEdit::new("");
            },
        ));
    }

    let mut card = col()
        .key("sc-card")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(16.0)
        .pt(15.0)
        .pb(16.0)
        .gap(0.0)
        .radius(12.0)
        .fill(t.panel)
        .border(1.0, t.border)
        .border_layout()
        .clip_rounded(12.0)
        .child(head)
        .child(pick);

    if s.sc_view == 0 {
        // ================= 构建 =================
        let lead = text("选一个 MOD 根目录（下面有 sound 子目录），或直接选 sound 目录。 扫描其中的 .wav / .mp3，按 L4D2 的二进制格式重建 sound.cache；只写缓存文件，不会改动音频本身。口型数据从 WAV 内嵌的 VDAT 块解析写入，不读取旧缓存。")
            .font(TextStyle::new(11.0, 400.0).lh(19.25))
            .color(t.text3)
            .wrap()
            .mb(12.0);

        let mut rebuild_btn = button_ic(
            k,
            "重建 sound.cache",
            Some(&REFRESH),
            14.0,
            BtnKind::Normal,
            true,
            |s: &mut App, _tx: &mut Tx| {
                if s.sc_dir.text.trim().is_empty() {
                    return;
                }
                s.sc_rebuild();
            },
        );
        if !has_dir {
            rebuild_btn = rebuild_btn.opacity(0.45);
        }
        let actions = row()
            .w_full()
            .center_y()
            .gap(10.0)
            .flex_wrap()
            .mb(12.0)
            .child(rebuild_btn)
            .child(
                text("支持 8/16-bit PCM WAV 与 MP3；不支持的音频会列在结果里".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(t.text3),
            );

        let mut main = col()
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .gap(0.0)
            .child(lead)
            .child(actions);

        if let Some(err) = &s.sc_error {
            main = main.child(
                row()
                    .w_full()
                    .items_start()
                    .gap(7.0)
                    .mb(12.0)
                    .px(11.0)
                    .py(9.0)
                    .radius(9.0)
                    .fill(t.danger_soft)
                    .border(1.0, t.danger.alpha(0.35))
                    .border_layout()
                    .child(icon(&ALERT, 14.0).color(t.danger))
                    .child(
                        row().w(0.0).grow(1.0).min_w(0.0).child(
                            text(err.clone())
                                .font(TextStyle::new(11.5, 400.0).lh(18.4))
                                .color(t.danger)
                                .wrap(),
                        ),
                    ),
            );
        }

        if let Some(res) = &s.sc_result {
            let mut res_box = col()
                .w_full()
                .mb(12.0)
                .gap(0.0)
                .px(13.0)
                .py(12.0)
                .radius(10.0)
                .fill(t.panel2)
                .border(1.0, t.border)
                .border_layout()
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .mb(10.0)
                        .child(icon(&CHECK, 15.0).color(t.ok))
                        .child(
                            text(format!("已生成 {} 条缓存记录", res.entries))
                                .font(TextStyle::new(12.0, 600.0))
                                .color(t.text),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .gap(8.0)
                        .mb(10.0)
                        .child(sc_stat_chip(k, &res.wav_files.to_string(), "个 WAV", false))
                        .child(sc_stat_chip(k, &res.mp3_files.to_string(), "个 MP3", false))
                        .child(sc_stat_chip(k, &res.entries.to_string(), "条写入", false))
                        .child(sc_stat_chip(k, &fmt_size(res.bytes as u64), "缓存大小", false))
                        .child(sc_stat_chip(
                            k,
                            &res.skipped.len().to_string(),
                            "个跳过",
                            true,
                        )),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .child(
                            text("输出".to_owned())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(t.text3),
                        )
                        .child(
                            row().w(0.0).grow(1.0).min_w(0.0).child(
                                text(res.cache_path.clone())
                                    .font(TextStyle::new(10.5, 400.0).mono())
                                    .color(t.text2)
                                    .truncate(),
                            ),
                        ),
                );
            if res.generated_extras > 0 {
                res_box = res_box.child(
                    text(format!(
                        "已从 WAV 内嵌 VDAT 写入 {} 条口型附加数据。",
                        res.generated_extras
                    ))
                    .mt(8.0)
                    .font(TextStyle::new(11.0, 400.0))
                    .color(t.text3)
                    .wrap(),
                );
            }
            if !res.skipped.is_empty() {
                let mut sk = col()
                    .w_full()
                    .mt(10.0)
                    .pt(9.0)
                    .gap(0.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], t.border)
                    .child(
                        text("跳过的文件".to_owned())
                            .mb(6.0)
                            .font(TextStyle::new(11.0, 600.0))
                            .color(t.text2),
                    );
                for item in res.skipped.iter().take(40) {
                    sk = sk.child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(8.0)
                            .py(2.0)
                            .child(
                                row().w(0.0).grow(1.0).min_w(0.0).child(
                                    text(item.path.clone())
                                        .font(TextStyle::new(10.5, 400.0).mono())
                                        .color(t.text2)
                                        .truncate(),
                                ),
                            )
                            .child(
                                text(item.reason.clone())
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(t.text3),
                            ),
                    );
                }
                if res.skipped.len() > 40 {
                    sk = sk.child(
                        text(format!("… 还有 {} 个未显示", res.skipped.len() - 40))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(t.text3),
                    );
                }
                res_box = res_box.child(sk);
            }
            res_box = res_box.child(
                row()
                    .w_full()
                    .mt(10.0)
                    .pt(9.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], t.border)
                    .child(button_ic(
                        k,
                        "去「分析」查看缓存内容",
                        Some(&SEARCH),
                        13.0,
                        BtnKind::Ghost,
                        true,
                        |s: &mut App, _tx: &mut Tx| {
                            s.sc_view = 1;
                            s.sc_analyze();
                        },
                    )),
            );
            main = main.child(res_box);
        } else if s.sc_error.is_none() {
            // 空闲引导：三步卡
            let steps = [
                (
                    "1",
                    "选择目录",
                    "选 MOD 根目录或 sound 目录，右侧会读取现有 sound.cache 概览。",
                ),
                (
                    "2",
                    "重建缓存",
                    "逐个解析 WAV / MP3 并编译口型数据，进度条会显示当前处理的文件。",
                ),
                (
                    "3",
                    "分析验证",
                    "切到「分析」解码生成的缓存，按条目查看格式、时长与音素时间轴。",
                ),
            ];
            let mut col_steps = col().w_full().gap(8.0);
            for (no, title, desc) in steps {
                col_steps = col_steps.child(
                    row()
                        .w_full()
                        .items_start()
                        .gap(10.0)
                        .px(11.0)
                        .py(9.0)
                        .radius(9.0)
                        .fill(t.panel2.alpha(0.6))
                        .border(1.0, t.border)
                        .border_layout()
                        .child(
                            row()
                                .size(20.0, 20.0)
                                .center()
                                .radius(999.0)
                                .fill(t.panel)
                                .border(1.0, t.border)
                                .border_layout()
                                .child(
                                    text(no.to_owned())
                                        .font(TextStyle::new(10.5, 400.0).mono())
                                        .color(t.text3),
                                ),
                        )
                        .child(
                            col()
                                .w(0.0)
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(
                                    text(title.to_owned())
                                        .font(TextStyle::new(11.5, 600.0))
                                        .color(t.text2),
                                )
                                .child(
                                    text(desc.to_owned())
                                        .font(TextStyle::new(11.0, 400.0).lh(17.6))
                                        .color(t.text3)
                                        .wrap(),
                                ),
                        ),
                );
            }
            main = main.child(col_steps);
        }

        // 右侧栏
        let mut ov_card = col()
            .w_full()
            .px(12.0)
            .py(11.0)
            .gap(0.0)
            .radius(10.0)
            .fill(t.panel2)
            .border(1.0, t.border)
            .border_layout()
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .mb(8.0)
                    .child(icon(&FILE, 13.0).color(t.text2))
                    .child(
                        text("当前目录缓存".to_owned())
                            .font(TextStyle::new(11.5, 600.0))
                            .color(t.text2),
                    ),
            );
        let side_empty = |msg: String| -> El {
            text(msg)
                .font(TextStyle::new(11.0, 400.0).lh(18.15))
                .color(t.text3)
                .wrap()
        };
        if !has_dir {
            ov_card = ov_card.child(side_empty("还没有选择目录。".to_owned()));
        } else if let Some(ov) = &s.sc_overview {
            ov_card = ov_card.child(
                text(ov.cache_path.clone())
                    .mb(8.0)
                    .font(TextStyle::new(10.5, 400.0).mono().tracking(-0.2))
                    .color(t.text3)
                    .truncate(),
            );
            let mut grid = row().w_full().gap(6.0).mb(8.0);
            for (v, l) in [
                (ov.entry_count.to_string(), "条目"),
                (ov.wav_count.to_string(), "WAV"),
                (ov.mp3_count.to_string(), "MP3"),
                (ov.extra_count.to_string(), "带口型"),
            ] {
                grid = grid.child(
                    col()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .center()
                        .px(2.0)
                        .py(6.0)
                        .radius(7.0)
                        .fill(t.panel)
                        .border(1.0, t.border)
                        .border_layout()
                        .child(
                            text(v)
                                .font(TextStyle::new(12.0, 600.0))
                                .color(t.text),
                        )
                        .child(
                            text(l.to_owned())
                                .font(TextStyle::new(10.0, 400.0))
                                .color(t.text3),
                        ),
                );
            }
            let mut meta = row().w_full().gap(8.0).mb(8.0).center_y().child(
                text(fmt_size(ov.cache_size))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(t.text3),
            );
            if let Some(ms) = ov.modified_ms {
                meta = meta.child(
                    text(sc_date(ms))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(t.text3),
                );
            }
            ov_card = ov_card
                .child(grid)
                .child(meta)
                .child(sc_ghost_full(
                    k,
                    "在「分析」里查看",
                    &SEARCH,
                    |s: &mut App, _tx: &mut Tx| {
                        s.sc_view = 1;
                        s.sc_analyze();
                    },
                ));
        } else if let Some(err) = &s.sc_overview_error {
            let msg = if err.contains("找不到 sound.cache") {
                "该目录还没有 sound.cache，重建后会生成。".to_owned()
            } else {
                err.clone()
            };
            ov_card = ov_card.child(side_empty(msg));
        } else {
            ov_card = ov_card.child(side_empty("读取失败".to_owned()));
        }

        let tips = [
            "扫描目录里的 .wav / .mp3，按路径 ASCII 升序写入缓存。",
            "支持 8/16-bit PCM WAV 与 MP3；不支持的音频会被跳过并列在结果里。",
            "口型数据从 WAV 内嵌的 VDAT 块编译，不读取旧缓存。",
            "只写入 sound.cache，不会改动音频文件本身。",
            "写入采用临时文件替换，中途失败不会破坏原有缓存。",
        ];
        let mut tips_list = col().w_full().gap(5.0);
        for tip in tips {
            tips_list = tips_list.child(
                row()
                    .w_full()
                    .items_start()
                    .gap(5.0)
                    .child(
                        text("•".to_owned())
                            .font(TextStyle::new(11.0, 400.0).lh(17.6))
                            .color(t.text3),
                    )
                    .child(
                        col().w(0.0).grow(1.0).min_w(0.0).child(
                            text(tip.to_owned())
                                .font(TextStyle::new(11.0, 400.0).lh(17.6))
                                .color(t.text3)
                                .wrap(),
                        ),
                    ),
            );
        }
        let tips_card = col()
            .w_full()
            .px(12.0)
            .py(11.0)
            .gap(0.0)
            .radius(10.0)
            .fill(t.panel2)
            .border(1.0, t.border)
            .border_layout()
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .mb(8.0)
                    .child(icon(&INFO, 13.0).color(t.text2))
                    .child(
                        text("重建说明".to_owned())
                            .font(TextStyle::new(11.5, 600.0))
                            .color(t.text2),
                    ),
            )
            .child(tips_list);

        let side = col()
            .w(270.0)
            .gap(10.0)
            .child(ov_card)
            .child(tips_card);

        let sc_view = col()
            .key("sc-view")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(
                row()
                    .w_full()
                    .gap(14.0)
                    .items_start()
                    .child(main)
                    .child(side),
            );
        card = card.child(sc_view);
    } else {
        // ================= 分析 =================
        const PAGE: usize = 100;
        let mut body = col()
            .key("sc-analyze-view")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(12.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            });
        let mut toolbar = row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(10.0)
            .flex_wrap()
            .child(
                row()
                    .center_y()
                    .gap(10.0)
                    .flex_wrap()
                    .child(button(
                        k,
                        if s.sc_analysis.is_some() {
                            "重新分析"
                        } else {
                            "分析 sound.cache"
                        },
                        Some(&SEARCH),
                        BtnKind::Primary,
                        true,
                        |s: &mut App, _tx: &mut Tx| s.sc_analyze(),
                    ))
                    .child(match &s.sc_analysis {
                        Some(a) => text(a.cache_path.clone())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(t.text2)
                            .truncate(),
                        None => text(if has_dir {
                            "点右侧按钮解码该目录里的 sound.cache".to_owned()
                        } else {
                            "先在上方填入目录".to_owned()
                        })
                        .font(TextStyle::new(11.0, 400.0))
                        .color(t.text3),
                    }),
            )
            .child(match &s.sc_analysis {
                Some(a) => row()
                    .center_y()
                    .gap(10.0)
                    .child(
                        text(fmt_size(a.cache_size))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(t.text3),
                    )
                    .child(
                        text(match a.modified_ms {
                            Some(ms) => format!("修改于 {}", sc_date(ms)),
                            None => String::new(),
                        })
                        .font(TextStyle::new(10.5, 400.0))
                        .color(t.text3),
                    ),
                None => row(),
            });
        body = body.child(toolbar);

        if let Some(err) = &s.sc_analyze_error {
            body = body.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .px(12.0)
                    .py(9.0)
                    .radius(9.0)
                    .fill(crate::theme::tok::danger().alpha(0.07))
                    .border(1.0, crate::theme::tok::danger().alpha(0.28))
                    .child(icon(&ALERT, 15.0).color(crate::theme::tok::accent_text()))
                    .child(
                        text(err.clone())
                            .font(TextStyle::new(12.0, 500.0))
                            .color(crate::theme::tok::accent_text())
                            .wrap(),
                    ),
            );
        }

        let Some(a) = &s.sc_analysis else {
            let (t1, t2) = if has_dir {
                (
                    "还没分析这个目录的 sound.cache",
                    "点上方「分析 sound.cache」解码缓存文件",
                )
            } else {
                (
                    "还没有选择目录",
                    "在上方填入 MOD 根目录或 sound 目录，就能解码里面的 sound.cache",
                )
            };
            body = body.child(
                col()
                    .w_full()
                    .h(170.0)
                    .center()
                    .gap(6.0)
                    .child(icon(&FILE, 24.0).color(t.text3))
                    .child(
                        text(t1.to_owned())
                            .font(TextStyle::new(12.5, 500.0))
                            .color(t.text2),
                    )
                    .child(
                        text(t2.to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(t.text3),
                    ),
            );
            card = card.child(body);
            return card;
        };

        // 汇总
        let mut stats = row().w_full().gap(8.0).flex_wrap();
        for (v, l) in [
            (a.entry_count.to_string(), "条目总数"),
            (a.wav_count.to_string(), "WAV"),
            (a.mp3_count.to_string(), "MP3"),
            (a.extra_count.to_string(), "带口型"),
            (a.total_phonemes.to_string(), "音素记录"),
            (fmt_size(a.cache_size), "缓存大小"),
            (fmt_total_dur(a.total_duration), "PCM 总时长"),
        ] {
            stats = stats.child(sc_stat(k, &v, l));
        }
        body = body.child(stats);

        // 筛选
        let kw = s.sc_keyword.text.clone();
        let all_idx = sc_filtered(a, &kw, 0);
        let cnt_extra = all_idx.iter().filter(|&&i| a.entries[i].has_extra).count();
        let cnt_wav = all_idx
            .iter()
            .filter(|&&i| !a.entries[i].is_mp3 && a.entries[i].format_label.starts_with("PCM"))
            .count();
        let cnt_mp3 = all_idx.iter().filter(|&&i| a.entries[i].is_mp3).count();

        let cnt_noextra = all_idx.len().saturating_sub(cnt_extra);
        let mut chips = row().gap(6.0).center_y().flex_wrap();
        for (fi, label, cnt) in [
            (0usize, "全部", all_idx.len()),
            (1, "带口型", cnt_extra),
            (2, "无口型", cnt_noextra),
            (3, "WAV", cnt_wav),
            (4, "MP3", cnt_mp3),
        ] {
            let active = s.sc_filter == fi;
            chips = chips.child(
                row()
                    .h(26.0)
                    .px(9.0)
                    .gap(5.0)
                    .center_y()
                    .radius(7.0)
                    .fill(if active {
                        crate::theme::tok::accent().alpha(0.08)
                    } else {
                        crate::theme::tok::panel2()
                    })
                    .border(
                        1.0,
                        if active {
                            crate::theme::tok::accent().alpha(0.3)
                        } else {
                            t.border
                        },
                    )
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.sc_filter = fi;
                        s.sc_page = 0;
                    })
                    .child(
                        text(label.to_owned())
                            .font(TextStyle::new(11.0, if active { 600.0 } else { 500.0 }))
                            .color(if active {
                                crate::theme::tok::accent_text()
                            } else {
                                t.text2
                            }),
                    )
                    .child(
                        text(cnt.to_string())
                            .font(TextStyle::new(10.5, 500.0))
                            .color(t.text3),
                    ),
            );
        }

        let filters = row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .flex_wrap()
            .child(
                row()
                    .center_y()
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        TextInput::new(&s.sc_keyword)
                            .placeholder("按路径筛选，如 voice / ambient / .mp3")
                            .leading_icon(&SEARCH)
                            .width(Some(300.0))
                            .on_edit(|s: &mut App| &mut s.sc_keyword)
                            .on_change(|s: &mut App, _tx: &mut Tx| s.sc_page = 0)
                            .build(k)
                            .key("sc-filter"),
                    )
                    .child(chips),
            )
            .child(
                text(format!("筛选出 {} 条", all_idx.len()))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(t.text3),
            );
        body = body.child(filters);

        let filtered = sc_filtered(a, &kw, s.sc_filter);
        let page_count = ((filtered.len() + PAGE - 1) / PAGE).max(1);
        let page = s.sc_page.min(page_count - 1);
        let start = page * PAGE;
        let slice: Vec<usize> = filtered
            .iter()
            .skip(start)
            .take(PAGE)
            .copied()
            .collect();

        // 表头
        let mut header = row()
            .w_full()
            .h(26.0)
            .center_y()
            .gap(8.0)
            .px(8.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.border)
            .child(col().w(40.0).child(
                text("#".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(t.text3),
            ))
            .child(col().w(0.0).grow(1.0).min_w(0.0).child(
                text("路径".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(t.text3),
            ))
            .child(col().w(170.0).child(
                text("格式".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(t.text3),
            ))
            .child(col().w(64.0).child(
                text("时长".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(t.text3),
            ))
            .child(col().w(96.0).child(
                text("口型".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(t.text3),
            ));
        header = header.w_full();
        let mut list = col().w(0.0).grow(1.0).min_w(0.0).gap(2.0).child(header);
        if slice.is_empty() {
            list = list.child(
                col()
                    .w_full()
                    .py(30.0)
                    .center()
                    .child(
                        text("没有匹配的条目".to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(t.text3),
                    ),
            );
        }
        for &i in &slice {
            let e = &a.entries[i];
            let active = s.sc_sel == Some(e.index);
            let mut extra_cell = row().w(96.0).gap(4.0).center_y();
            if e.has_extra {
                extra_cell = extra_cell.child(
                    row()
                        .px(5.0)
                        .py(1.0)
                        .radius(5.0)
                        .fill(if e.extra_valid {
                            crate::theme::tok::ok().alpha(0.1)
                        } else {
                            crate::theme::tok::danger().alpha(0.1)
                        })
                        .child(
                            text(format!("{} 音素", e.phoneme_count))
                                .font(TextStyle::new(10.0, 500.0))
                                .color(if e.extra_valid {
                                    crate::theme::tok::ok_text()
                                } else {
                                    crate::theme::tok::accent_text()
                                }),
                        ),
                );
                if e.emphasis_count > 0 {
                    extra_cell = extra_cell.child(
                        text(format!("{} 强调", e.emphasis_count))
                            .font(TextStyle::new(9.5, 400.0))
                            .color(t.text3),
                    );
                }
            } else {
                extra_cell = extra_cell.child(
                    text("—".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(t.text3),
                );
            }
            let idx = e.index;
            list = list.child(
                row()
                    .w_full()
                    .h(28.0)
                    .center_y()
                    .gap(8.0)
                    .px(8.0)
                    .radius(6.0)
                    .fill(if active {
                        crate::theme::tok::accent().alpha(0.08)
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover_fill(crate::theme::tok::text().alpha(0.03))
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |s: &mut App, _tx: &mut Tx| s.sc_sel = Some(idx))
                    .child(
                        col().w(40.0).child(
                            text(idx.to_string())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(t.text3),
                        ),
                    )
                    .child(
                        col().w(0.0).grow(1.0).min_w(0.0).child(
                            text(e.path.clone())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(if active {
                                    crate::theme::tok::accent_text()
                                } else {
                                    t.text
                                })
                                .truncate(),
                        ),
                    )
                    .child(
                        col().w(170.0).child(
                            text(e.format_label.clone())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(t.text2)
                                .truncate(),
                        ),
                    )
                    .child(
                        col().w(64.0).child(
                            text(fmt_dur(e.duration))
                                .font(TextStyle::new(10.5, 400.0))
                                .color(t.text2),
                        ),
                    )
                    .child(extra_cell),
            );
        }

        let pager = row()
            .w_full()
            .center_y()
            .gap(8.0)
            .pt(8.0)
            .child(button(
                k,
                "上一页",
                None,
                BtnKind::Ghost,
                true,
                move |s: &mut App, _tx: &mut Tx| {
                    s.sc_page = s.sc_page.saturating_sub(1);
                },
            ))
            .child(
                text(format!("{} / {}", page + 1, page_count))
                    .font(TextStyle::new(11.0, 500.0))
                    .color(t.text2),
            )
            .child(button(
                k,
                "下一页",
                None,
                BtnKind::Ghost,
                true,
                move |s: &mut App, _tx: &mut Tx| {
                    s.sc_page = s.sc_page.saturating_add(1);
                },
            ))
            .child(
                text(format!("每页 {PAGE} 条 · 共 {} 条", filtered.len()))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(t.text3),
            );
        list = list.child(pager);

        // 详情
        let mut detail = col()
            .w(380.0)
            .gap(6.0)
            .px(10.0)
            .border_sides([0.0, 0.0, 0.0, 1.0], t.border)
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(icon(&FILE, 13.0).color(t.text2))
                    .child(
                        text("条目详情".to_owned())
                            .font(TextStyle::new(11.5, 600.0))
                            .color(t.text2),
                    ),
            );
        let sel_entry = s
            .sc_sel
            .and_then(|i| a.entries.iter().find(|e| e.index == i));
        match sel_entry {
            None => {
                detail = detail.child(
                    col()
                        .w_full()
                        .py(26.0)
                        .center()
                        .gap(4.0)
                        .child(icon(&FILE, 20.0).color(t.text3))
                        .child(
                            text("点左侧条目查看解码详情".to_owned())
                                .font(TextStyle::new(11.5, 500.0))
                                .color(t.text2),
                        )
                        .child(
                            text("字段、口型音素时间轴与原始字节".to_owned())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(t.text3),
                        ),
                );
            }
            Some(e) => {
                let p_copy = e.path.clone();
                detail = detail.child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(
                            row()
                                .w(0.0)
                                .grow(1.0)
                                .min_w(0.0)
                                .cursor(rune::Cursor::Pointer)
                                .label("点击复制路径".to_owned())
                                .on_press(move |_s: &mut App, tx: &mut Tx| tx.copy(p_copy.clone()))
                                .child(
                                    text(e.path.clone())
                                        .font(TextStyle::new(11.0, 600.0))
                                        .color(crate::theme::tok::accent_text())
                                        .truncate(),
                                ),
                        )
                        .child(crate::theme::neutral_chip(&format!("#{}", e.index), k)),
                );
                detail = detail
                    .child(sc_field(k, "格式", &e.format_label))
                    .child(sc_field(k, "格式标志", &format!("0x{:08x}", e.flags)))
                    .child(sc_field(k, "文件大小", &fmt_size(e.file_size as u64)))
                    .child(sc_field(
                        k,
                        "数据区",
                        &format!("偏移 {} · {}", e.data_offset, fmt_size(e.data_size as u64)),
                    ))
                    .child(sc_field(k, "采样帧", &e.frames.to_string()))
                    .child(sc_field(k, "时长", &fmt_dur(e.duration)))
                    .child(sc_field(
                        k,
                        "循环点",
                        &if e.loop_start < 0 {
                            "不循环".to_owned()
                        } else {
                            format!("{}", e.loop_start)
                        },
                    ))
                    .child(sc_field(
                        k,
                        "附加数据",
                        &if e.has_extra {
                            format!("{} 字节", e.extra_size)
                        } else {
                            "无".to_owned()
                        },
                    ));
                if !e.is_mp3 {
                    detail = detail
                        .child(sc_field(
                            k,
                            "声道 / 位深",
                            &format!("{} 声道 / {}-bit", e.channels, e.bits),
                        ))
                        .child(sc_field(k, "采样率", &format!("{} Hz", e.sample_rate)));
                }
                if e.has_extra {
                    let x = crate::soundcache::entry_extra(e);
                    if !x.valid {
                        detail = detail.child(
                            text("附加块无法解码（长度不足或已损坏）".to_owned())
                                .font(TextStyle::new(11.0, 500.0))
                                .color(crate::theme::tok::accent_text())
                                .wrap(),
                        );
                    }
                    if !x.phonemes.is_empty() {
                        let mut ph = col()
                            .w_full()
                            .gap(3.0)
                            .pt(6.0)
                            .border_sides([1.0, 0.0, 0.0, 0.0], t.border)
                            .child(
                                text(format!("口型音素 · {}", x.phonemes.len()))
                                    .font(TextStyle::new(11.5, 600.0))
                                    .color(t.text2),
                            );
                        for p in x.phonemes.iter().take(80) {
                            ph = ph.child(
                                row()
                                    .w_full()
                                    .h(22.0)
                                    .center_y()
                                    .gap(8.0)
                                    .child(
                                        row()
                                            .w(30.0)
                                            .center()
                                            .child(
                                                text(p.ipa.clone())
                                                    .font(TextStyle::new(12.0, 600.0))
                                                    .color(crate::theme::tok::accent_text()),
                                            ),
                                    )
                                    .child(
                                        text(format!("0x{:04x}", p.code))
                                            .font(TextStyle::new(10.0, 400.0))
                                            .color(t.text3),
                                    )
                                    .child(
                                        text(format!("{:.3}s – {:.3}s", p.start, p.end))
                                            .font(TextStyle::new(10.5, 400.0))
                                            .color(t.text2),
                                    ),
                            );
                        }
                        if x.phonemes.len() > 80 {
                            ph = ph.child(
                                text(format!("… 还有 {} 个未显示", x.phonemes.len() - 80))
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(t.text3),
                            );
                        }
                        detail = detail.child(ph);
                    }
                    if !x.emphasis.is_empty() {
                        let mut em = col()
                            .w_full()
                            .gap(3.0)
                            .pt(6.0)
                            .border_sides([1.0, 0.0, 0.0, 0.0], t.border)
                            .child(
                                text(format!("强调点 · {}", x.emphasis.len()))
                                    .font(TextStyle::new(11.5, 600.0))
                                    .color(t.text2),
                            );
                        for m in x.emphasis.iter().take(40) {
                            em = em.child(
                                text(format!("{:.3}s · 权重 {}", m.time, m.weight))
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(t.text2),
                            );
                        }
                        detail = detail.child(em);
                    }
                    if x.voice_duck {
                        detail = detail.child(
                            text("voice_duck = 1（播放时压低其他语音）".to_owned())
                                .font(TextStyle::new(10.5, 500.0))
                                .color(t.text2),
                        );
                    }
                    if !x.extra_hex.is_empty() {
                        let mut hex_s = x.extra_hex.clone();
                        if hex_s.len() > 360 {
                            hex_s.truncate(360);
                            hex_s.push_str(" …");
                        }
                        detail = detail.child(
                            col()
                                .w_full()
                                .gap(3.0)
                                .pt(6.0)
                                .border_sides([1.0, 0.0, 0.0, 0.0], t.border)
                                .child(
                                    text(format!("原始附加字节（{} B）", x.extra_size))
                                        .font(TextStyle::new(11.5, 600.0))
                                        .color(t.text2),
                                )
                                .child(
                                    text(hex_s)
                                        .font(TextStyle::new(10.0, 400.0))
                                        .color(t.text3)
                                        .wrap(),
                                ),
                        );
                    }
                }
            }
        }

        body = body.child(
            row()
                .w_full()
                .gap(14.0)
                .child(list)
                .child(detail),
        );
        card = card.child(body);
    }

    card
}

fn accent_text_color() -> Color {
    crate::theme::tok::accent_text()
}

fn grid_has_children(counts: &[[usize; 4]]) -> bool {
    counts.iter().any(|c| c.iter().sum::<usize>() > 0)
}

fn placeholder_pane(k: &Kit, idx: usize) -> El {
    let c = &k.c;
    let t = &tabs()[idx];
    row().w_full().child(
        panel(k, t.label)
            .child(
                text(t.hint.to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_faint),
            )
            .child(
                col()
                    .w_full()
                    .h(180.0)
                    .center()
                    .gap(6.0)
                    .child(icon(t.icon, 26.0).color(c.text_faint))
                    .child(
                        text("此工具正在复刻中…".to_owned())
                            .font(TextStyle::new(12.5, 500.0))
                            .color(c.text_faint),
                    ),
            ),
    )
}

pub fn toolbox_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let exp = s.settings.experimental_features != Some(false);
    let active_tab = if !exp && matches!(s.tool_tab, 6 | 7) { 0 } else { s.tool_tab };
    let pane = match active_tab {
        0 => spray_pane(s, k),
        1 => vpk_pane(s, k),
        2 => vtf_pane(s, k),
        3 => crosshair_pane(s, k),
        4 => steamid_pane(s, k),
        5 => servers_pane(s, k),
        6 => vanilla_pane(s, k),
        7 => characters_pane(s, k),
        8 => soundcache_pane(s, k),
        i => placeholder_pane(k, i),
    };
    let fill_pane = matches!(active_tab, 1 | 2 | 5 | 6 | 7 | 8);
    let body = if fill_pane {
        col()
            .key("tool-pane")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(pane)
    } else {
        col()
            .key("tool-pane")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .pb(if crate::theme::tok::wuli() { 12.0 } else { 30.0 })
            .child(pane)
    };
    let wuli = crate::theme::tok::wuli();
    let mut root = col()
        .key("toolbox-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .px(if wuli { 25.0 } else { 26.0 })
        .pt(if wuli { 25.0 } else { 22.0 })
        .child(head(k))
        .child(tab_bar(s, k))
        .child(body);
    if fill_pane {
        root = root.pb(if wuli { 25.0 } else { 30.0 });
    } else {
        root = root.pb(0.0);
    }
    root
}
