//! 工具箱（对应原版 `src/views/ToolboxView.vue`）：9 个子页签。
//! 当前已实现：SteamID 转换、自定义准星、游戏路径；其余页签保留入口与占位。

use rune::{Color, El, Icon, ScrollSpec, TextStyle, TextEdit, Tx, col, el, hex, icon, row, text};
use rune_kit::{Kit, Slider, TextInput};

use crate::icons::{
    ALERT, AUDIO, CHECK, COPY, CROSSHAIR, DOWNLOAD, EXTERNAL, FILE, FOLDER, IMAGE, INFO, LAYERS,
    PACKAGE,
    PENCIL, PLUS, REFRESH, SEARCH, SPRAY, STEAMID, TRASH, USER, VPK, WRENCH, X,
};
use super::library::toggle_switch;
use crate::theme::{BtnKind, button, fmt_size};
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
        .gap(3.0)
        .mb(14.0)
        .child(
            text("工具箱")
                .font(TextStyle::new(21.0, 650.0).tracking(0.4))
                .color(c.text_base),
        )
        .child(
            text("喷漆制作、VPK 拆包封包、服务器查询都在这里")
                .font(TextStyle::new(12.0, 400.0))
                .color(c.text_faint),
        )
}

fn tab_bar(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let mut bar = row()
        .key("tool-tabs")
        .w_full()
        .gap(2.0)
        .px(3.0)
        .py(3.0)
        .radius(10.0)
        .fill(crate::theme::tok::text().alpha(0.045))
        .border(1.0, c.border_base)
        .flex_wrap()
        .mb(14.0);
    for (i, t) in tabs().iter().enumerate() {
        let active = s.tool_tab == i;
        bar = bar.child(
            row()
                .h(30.0)
                .px(13.0)
                .gap(6.0)
                .center_y()
                .radius(7.0)
                .fill(if active { crate::theme::tok::panel() } else { Color::TRANSPARENT })
                .border(1.0, if active { c.border_base } else { Color::TRANSPARENT })
                .cursor(rune::Cursor::Pointer)
                .label(t.hint.to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| s.enter_tool_tab(i))
                .child(icon(t.icon, 14.0).color(if active { crate::theme::tok::accent_text() } else { c.text_faint }))
                .child(
                    text(t.label.to_owned())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(if active { crate::theme::tok::accent_text() } else { c.text_faint }),
                ),
        );
    }
    bar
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
        .fill(Color::TRANSPARENT)
        .border(1.0, c.border_base)
        .hover_fill(crate::theme::tok::text().alpha(0.05))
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
        .gap(12.0)
        .px(16.0)
        .py(14.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            text("SteamID 转换")
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(
            col()
                .gap(5.0)
                .child(
                    text("任意一种都能认")
                        .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                        .color(c.text_faint),
                )
                .child(
                    TextInput::new(&s.sid_input)
                        .placeholder("SteamID64 / STEAM_1:0:11101 / [U:1:22202] / 好友代码 / 主页链接")
                        .width(Some(748.0))
                        .large()
                        .clear_button()
                        .on_edit(|s: &mut App| &mut s.sid_input)
                        .build(k)
                        .key("sid-input"),
                )
                .child(
                    text("支持 SteamID64（7656…）、旧版 STEAM_X:Y:Z、Steam3 [U:1:…]、纯好友代码、steamcommunity.com/profiles/… 链接和 steam://url/SteamIDPage/… 深链。")
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint)
                        .wrap(),
                ),
        );

    if let Some(id) = &res.id {
        card = card.child(
            row()
                .gap(4.0)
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
        let mut list = col().w_full().gap(2.0);
        for (label, value, is_url) in rows {
            let v_copy = value.clone();
            let v_open = value.clone();
            let mut r = row()
                .w_full()
                .h(36.0)
                .center_y()
                .gap(8.0)
                .px(8.0)
                .radius(7.0)
                .hover_fill(crate::theme::tok::text().alpha(0.035))
                .child(
                    text(label.to_owned())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint)
                        .w(170.0),
                )
                .child(
                    text(value.clone())
                        .font(TextStyle::new(12.5, 500.0))
                        .color(c.text_base)
                        .truncate(),
                )
                .child(row().w(0.0).grow(1.0));
            if is_url {
                r = r.child(mini_btn(k, &EXTERNAL, "在浏览器里打开").on_press(
                    move |_s: &mut App, tx: &mut Tx| {
                        let _ = tx.open_url(&v_open);
                    },
                ));
            }
            r = r.child(mini_btn(k, &COPY, &format!("复制{label}")).on_press(
                move |_s: &mut App, tx: &mut Tx| tx.copy(v_copy.clone()),
            ));
            list = list.child(r);
        }
        card = card.child(list);
    } else if !s.sid_input.text.trim().is_empty() {
        let mut bad = col()
            .gap(4.0)
            .px(11.0)
            .py(9.0)
            .radius(8.0)
            .fill(crate::theme::tok::danger().alpha(0.07))
            .border(1.0, crate::theme::tok::danger().alpha(0.28))
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(icon(&ALERT, 13.0).color(crate::theme::tok::accent_text()))
                    .child(
                        text(res.error.clone().unwrap_or_default())
                            .font(TextStyle::new(11.5, 500.0))
                            .color(crate::theme::tok::accent_text()),
                    ),
            );
        if let Some(hint) = &res.hint {
            bad = bad.child(
                text(hint.clone())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint)
                    .wrap(),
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

fn stepper_row(
    k: &Kit,
    label: &str,
    value: String,
    dec: impl Fn(&mut App) + 'static,
    inc: impl Fn(&mut App) + 'static,
) -> El {
    let c = &k.c;
    row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_muted)
                .w(90.0),
        )
        .child(
            text(value)
                .font(TextStyle::new(12.0, 600.0))
                .color(c.text_base)
                .w(44.0),
        )
        .child(
            mini_btn(k, &crate::icons::MINUS, "减小").on_press(move |s: &mut App, _tx: &mut Tx| dec(s)),
        )
        .child(
            mini_btn(k, &crate::icons::PLUS, "增大").on_press(move |s: &mut App, _tx: &mut Tx| inc(s)),
        )
}

fn xh_num(
    k: &Kit,
    val: String,
    dec: impl Fn(&mut App) + 'static,
    inc: impl Fn(&mut App) + 'static,
) -> El {
    let c = &k.c;
    row()
        .h(30.0)
        .w(74.0)
        .center_y()
        .radius(6.0)
        .fill(crate::theme::tok::panel2())
        .border(1.0, c.border_base)
        .child(
            row()
                .w(18.0)
                .h(30.0)
                .center()
                .cursor(rune::Cursor::Pointer)
                .label("减少")
                .on_press(move |s: &mut App, _tx: &mut Tx| dec(s))
                .child(
                    text("−".to_owned())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(c.text_faint),
                ),
        )
        .child(
            row()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .center()
                .child(
                    text(val)
                        .font(TextStyle::new(12.0, 500.0))
                        .color(c.text_base),
                ),
        )
        .child(
            row()
                .w(18.0)
                .h(30.0)
                .center()
                .cursor(rune::Cursor::Pointer)
                .label("增加")
                .on_press(move |s: &mut App, _tx: &mut Tx| inc(s))
                .child(
                    text("+".to_owned())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(c.text_faint),
                ),
        )
}

fn xh_card(k: &Kit, head: El) -> El {
    let c = &k.c;
    col()
        .w(0.0)
        .min_w(0.0)
        .px(16.0)
        .pt(14.0)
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

    // 准星四臂（取景框 120 像素 → 舞台高 198）
    let scale = 198.0 / 120.0;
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
        .h(198.0)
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
                .on_press(move |s: &mut App, _tx: &mut Tx| s.xh = st)
                .child(
                    row()
                        .size(12.0, 12.0)
                        .radius(6.0)
                        .fill(dot_col)
                        .border(1.0, hex("#000000").unwrap().alpha(0.35)),
                )
                .child(
                    text(name.to_owned())
                        .font(TextStyle::new(12.0, 500.0))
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
            |s: &mut App, _tx: &mut Tx| s.xh = Crosshair::default(),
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

    let rgb_row = row()
        .w_full()
        .gap(8.0)
        .items_end()
        .child(
            col()
                .gap(4.0)
                .child(
                    text("R".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted),
                )
                .child(xh_num(
                    k,
                    xh.r.to_string(),
                    move |s| s.xh.r = clamp_u8(s.xh.r as i32 - 1),
                    move |s| s.xh.r = clamp_u8(s.xh.r as i32 + 1),
                )),
        )
        .child(
            col()
                .gap(4.0)
                .child(
                    text("G".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted),
                )
                .child(xh_num(
                    k,
                    xh.g.to_string(),
                    move |s| s.xh.g = clamp_u8(s.xh.g as i32 - 1),
                    move |s| s.xh.g = clamp_u8(s.xh.g as i32 + 1),
                )),
        )
        .child(
            col()
                .gap(4.0)
                .child(
                    text("B".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted),
                )
                .child(xh_num(
                    k,
                    xh.b.to_string(),
                    move |s| s.xh.b = clamp_u8(s.xh.b as i32 - 1),
                    move |s| s.xh.b = clamp_u8(s.xh.b as i32 + 1),
                )),
        )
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
                        .w(74.0)
                        .h(30.0)
                        .px(3.0)
                        .py(3.0)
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
            move |_s: &mut App, tx: &mut Tx| tx.copy(code_console.clone()),
        ));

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
                    .font(TextStyle::new(12.0, 400.0))
                    .color(c.text_base)
                    .wrap(),
            )
    };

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
                    move |_s: &mut App, tx: &mut Tx| tx.copy(code_autoexec.clone()),
                )),
        )
        .child(
            text("粘到 left4dead2\\cfg\\autoexec.cfg，每次开游戏自动生效。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint)
                .wrap(),
        )
        .child(code_box(autoexec));

    row()
        .w_full()
        .gap(14.0)
        .items_start()
        .child(col1.grow(1.0))
        .child(col2.grow(0.9))
        .child(col3.grow(1.15))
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
                crate::theme::tok::warn_text().alpha(0.30)
            } else {
                c.border_base
            },
        )
        .fill(if warn {
            crate::theme::tok::warn_text().alpha(0.08)
        } else {
            crate::theme::tok::panel2()
        })
        .child(
            text(num.to_owned())
                .font(TextStyle::new(12.0, 600.0))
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
                .center_y()
                .gap(4.0)
                .px(6.0)
                .py(2.0)
                .radius(6.0)
                .child(icon(&INFO, 13.0).color(c.text_faint))
                .child(
                    text("说明".to_owned())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.text_faint),
                ),
        );
    let mut card = col()
        .key("vn-card")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(16.0)
        .pt(14.0)
        .pb(14.0)
        .gap(10.0)
        .radius(12.0)
        .fill(c.layer_01)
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
    let search = TextInput::new(&s.vn_kw)
        .placeholder("按路径关键字过滤，例如 sound/weapons/katana")
        .leading_icon(&SEARCH)
        .width(Some(420.0))
        .clear_button()
        .on_edit(|s: &mut App| &mut s.vn_kw)
        .on_change(|s: &mut App, _tx: &mut Tx| s.vn_page = 0)
        .build(k)
        .key("vn-search");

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
        .px(9.0)
        .gap(6.0)
        .center_y()
        .radius(8.0)
        .label(label.to_owned())
        .child(icon(ic, 13.0).color(fg))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 500.0))
                .color(fg),
        );
    if disabled {
        b = b.opacity(0.42);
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
                .font(TextStyle::new(13.5, 600.0))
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
        .gap(2.0)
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
        .px(16.0)
        .py(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(left_title)
        .child(left_actions);

    let mut left_body = col().w_full().grow(1.0).min_h(0.0);
    if let Some(err) = &s.vpk_error {
        left_body = left_body.child(
            row()
                .w_full()
                .mx(16.0)
                .mt(10.0)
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
                .mx(16.0)
                .mt(10.0)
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
                .gap(7.0)
                .child(icon(&PACKAGE, 28.0).color(crate::theme::tok::text3()))
                .child(
                    text("选一个 vpk 文件看它的内部结构".to_owned())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(crate::theme::tok::text2()),
                )
                .child(
                    text("只读目录树，不会解压出文件".to_owned())
                        .font(TextStyle::new(11.5, 400.0))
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
                .gap(10.0)
                .flex_wrap()
                .px(16.0)
                .pt(10.0)
                .pb(8.0)
                .child(
                    TextInput::new(&s.vpk_filter)
                        .placeholder("筛选文件名，可带目录（hud/vgui）")
                        .leading_icon(&SEARCH)
                        .width(Some(300.0))
                        .clear_button()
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
                        .px(10.0)
                        .pb(10.0)
                        .child(list),
                )
        }
    };
    let left_card = col()
        .key("vpk-card")
        .w(0.0)
        .grow(1.42)
        .h_full()
        .min_h(0.0)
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
        .px(16.0)
        .py(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            row().center_y().gap(8.0).min_w(0.0).child(
                text("预览")
                    .font(TextStyle::new(13.5, 600.0))
                    .color(c.text_base),
            ),
        )
        .child(
            row()
                .gap(2.0)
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
            .gap(7.0)
            .child(icon(&FILE, 28.0).color(crate::theme::tok::text3()))
            .child(
                text("左边点一个文件看内容".to_owned())
                    .font(TextStyle::new(13.0, 600.0))
                    .color(crate::theme::tok::text2()),
            )
            .child(
                text("图片、音效、addoninfo.txt、.vtf 都在这里预览".to_owned())
                    .font(TextStyle::new(11.5, 400.0))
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
        .grow(1.0)
        .h_full()
        .min_h(0.0)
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
        .gap(12.0)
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
        .gap(10.0)
        .px(14.0)
        .py(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            row().center_y().gap(10.0).child(card_ghost(
                "导入 VTF",
                &FOLDER,
                false,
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
                    .font(TextStyle::new(11.5, 400.0))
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
            .gap(12.0)
            .child(top)
            .child(
                col()
                    .key("vtf-empty")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .center()
                    .gap(6.0)
                    .radius(12.0)
                    .fill(c.layer_01)
                    .border(1.0, c.border_base)
                    .child(icon(&LAYERS, 22.0).color(c.text_faint))
                    .child(
                        text("还没有导入贴图".to_owned())
                            .font(TextStyle::new(12.5, 600.0))
                            .color(c.text_muted),
                    )
                    .child(
                        text("只读解析：不会改动文件，也不会写回 VPK".to_owned())
                            .font(TextStyle::new(11.0, 400.0))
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

fn cr_ext_badge(k: &Kit, ext: &str, cat: u8) -> El {
    let c = &k.c;
    let (bg, bd, fg) = match cat {
        0 => (
            crate::theme::tok::warn_text().alpha(0.10),
            crate::theme::tok::warn_text().alpha(0.30),
            crate::theme::tok::warn_text(),
        ),
        1 => (
            crate::theme::tok::info_text().alpha(0.10),
            crate::theme::tok::info_text().alpha(0.30),
            crate::theme::tok::info_text(),
        ),
        2 => (
            crate::theme::tok::ok_text().alpha(0.10),
            crate::theme::tok::ok_text().alpha(0.30),
            crate::theme::tok::ok_text(),
        ),
        _ => (
            crate::theme::tok::accent().alpha(0.08),
            crate::theme::tok::accent().alpha(0.30),
            crate::theme::tok::accent_text(),
        ),
    };
    let _ = c;
    row()
        .w(40.0)
        .h(17.0)
        .center()
        .radius(4.0)
        .fill(bg)
        .border(1.0, bd)
        .child(
            text(ext.to_uppercase())
                .font(TextStyle::new(9.5, 600.0).tracking(0.2))
                .color(fg),
        )
}

fn characters_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let lead = "官方游戏资源按人物归档：模型、贴图、脚本、语音。点开右侧可预览贴图、脚本与语音；模型等二进制文件显示体积与来源，并可一键定位。";

    // ---- 人物选择卡 ----
    let mut pick = col()
        .key("char-pick")
        .w_full()
        .px(16.0)
        .pt(14.0)
        .pb(14.0)
        .gap(8.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(
            text("人物资源".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(
            text(lead.to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint)
                .wrap(),
        );

    if let Some(err) = &s.char_error {
        pick = pick.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(icon(&ALERT, 15.0).color(crate::theme::tok::accent_text()))
                .child(
                    col().w(0.0).grow(1.0).min_w(0.0).child(
                        text(err.clone())
                            .font(TextStyle::new(11.5, 500.0))
                            .color(crate::theme::tok::accent_text())
                            .wrap(),
                    ),
                )
                .child(
                    row()
                        .cursor(rune::Cursor::Pointer)
                        .on_press(|s: &mut App, _tx: &mut Tx| s.scan_characters())
                        .child(
                            text("重试".to_owned())
                                .font(TextStyle::new(11.5, 600.0))
                                .color(crate::theme::tok::accent_text()),
                        ),
                ),
        );
    }

    let Some(cat) = &s.char_catalog else {
        let empty = col()
            .w_full()
            .py(18.0)
            .center()
            .gap(6.0)
            .cursor(rune::Cursor::Pointer)
            .on_press(|s: &mut App, _tx: &mut Tx| s.scan_characters())
            .child(icon(&USER, 22.0).color(c.text_faint))
            .child(
                text("点这里扫描官方资源，按人物归档模型、贴图、脚本与语音".to_owned())
                    .font(TextStyle::new(12.5, 600.0))
                    .color(c.text_muted),
            )
            .child(
                text("需要先在「设置 → 游戏目录」里定位 Left 4 Dead 2".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
            );
        return col()
            .key("char-pane")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(12.0)
            .child(pick.child(empty));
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
            if ch.faction != faction || counts[i] == 0 {
                continue;
            }
            any_chip = true;
            let active = s.char_sel == Some(i);
            chips = chips.child(
                row()
                    .h(28.0)
                    .px(7.0)
                    .gap(4.0)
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
                            crate::theme::tok::accent().alpha(0.30)
                        } else {
                            c.border_base
                        },
                    )
                    .hover_border(c.border_strong)
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("{} · {}（{} 项）", ch.name, ch.faction, counts[i]))
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.char_sel = Some(i);
                        s.char_page = 0;
                        s.char_ext.clear();
                        s.char_pick = None;
                        s.char_kw = TextEdit::new("");
                    })
                    .child(
                        row().min_w(48.0).child(
                            text(ch.name.to_owned())
                                .font(TextStyle::new(11.5, 600.0))
                                .color(if active {
                                    crate::theme::tok::accent_text()
                                } else {
                                    c.text_muted
                                }),
                        ),
                    )
                    .child(
                        text(fmt_num(counts[i]))
                            .font(TextStyle::new(10.0, 400.0))
                            .color(if active {
                                crate::theme::tok::accent_text()
                            } else {
                                c.text_faint
                            }),
                    ),
            );
        }
        if any_chip {
            pick = pick.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(10.0)
                    .child(
                        row().w(52.0).child(
                            text(label.to_owned())
                                .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                                .color(c.text_faint),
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

    // 人物标题行
    let faction_chip = {
        let (bg, bd, fg) = if ch.faction == "幸存者" {
            (
                crate::theme::tok::info_text().alpha(0.08),
                crate::theme::tok::info_text().alpha(0.28),
                crate::theme::tok::info_text(),
            )
        } else {
            (
                crate::theme::tok::warn_text().alpha(0.10),
                crate::theme::tok::warn_text().alpha(0.30),
                crate::theme::tok::warn_text(),
            )
        };
        row()
            .px(6.0)
            .py(1.0)
            .radius(4.0)
            .fill(bg)
            .border(1.0, bd)
            .child(
                text(ch.faction.to_owned())
                    .font(TextStyle::new(10.0, 500.0))
                    .color(fg),
            )
    };
    let char_head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            row()
                .center_y()
                .gap(7.0)
                .child(
                    text(ch.name.to_owned())
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_base),
                )
                .child(faction_chip),
        )
        .child(
            text(format!("{} 项资源", fmt_num(mine.len())))
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint),
        );

    // 分类 seg
    let mut cat_seg = row()
        .gap(0.0)
        .px(2.0)
        .py(2.0)
        .radius(8.0)
        .fill(crate::theme::tok::panel2())
        .border(1.0, c.border_base)
        .flex_wrap();
    for (ti, label) in tab_labels.iter().enumerate() {
        let cnt = if ti == 0 {
            mine.len()
        } else {
            cat_counts[ti - 1]
        };
        let active = s.char_tab == ti;
        cat_seg = cat_seg.child(
            row()
                .h(26.0)
                .px(10.0)
                .gap(4.0)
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
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    s.char_tab = ti;
                    s.char_ext.clear();
                    s.char_page = 0;
                    s.char_pick = None;
                })
                .child(
                    text((*label).to_owned())
                        .font(TextStyle::new(11.5, if active { 600.0 } else { 400.0 }))
                        .color(if active { c.text_base } else { c.text_faint }),
                )
                .child(
                    text(fmt_num(cnt))
                        .font(TextStyle::new(10.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    }

    // 按分类筛选后的集合（用于扩展名统计）
    let ctab = s.char_tab.min(4);
    let cat_ok = |r: &crate::characters::CharRes| -> bool {
        if ctab == 0 {
            true
        } else {
            r.category as usize == tab_cats[ctab]
        }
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

    // 扩展名 seg
    let mut ext_seg: Option<El> = None;
    if ext_counts.len() > 1 {
        let mut seg = row()
            .gap(0.0)
            .px(2.0)
            .py(2.0)
            .radius(8.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .flex_wrap();
        let cat_total: usize = ext_counts.iter().map(|(_, n)| *n).sum();
        let all_active = cur_ext.is_empty();
        seg = seg.child(
            row()
                .h(24.0)
                .px(8.0)
                .gap(4.0)
                .center_y()
                .radius(6.0)
                .fill(if all_active {
                    crate::theme::tok::panel()
                } else {
                    Color::TRANSPARENT
                })
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    s.char_ext.clear();
                    s.char_page = 0;
                    s.char_pick = None;
                })
                .child(
                    text("全部类型".to_owned())
                        .font(TextStyle::new(10.5, if all_active { 600.0 } else { 400.0 }))
                        .color(if all_active { c.text_base } else { c.text_faint }),
                )
                .child(
                    text(fmt_num(cat_total))
                        .font(TextStyle::new(10.0, 400.0))
                        .color(c.text_faint),
                ),
        );
        for (e, n) in &ext_counts {
            let active = cur_ext == *e;
            let ev = e.clone();
            let lab = format!("{}{}", e.to_uppercase(), ext_label(e));
            seg = seg.child(
                row()
                    .h(24.0)
                    .px(8.0)
                    .gap(4.0)
                    .center_y()
                    .radius(6.0)
                    .fill(if active {
                        crate::theme::tok::panel()
                    } else {
                        Color::TRANSPARENT
                    })
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.char_ext = ev.clone();
                        s.char_page = 0;
                        s.char_pick = None;
                    })
                    .child(
                        text(lab)
                            .font(TextStyle::new(10.5, if active { 600.0 } else { 400.0 }))
                            .color(if active { c.text_base } else { c.text_faint }),
                    )
                    .child(
                        text(fmt_num(*n))
                            .font(TextStyle::new(10.0, 400.0))
                            .color(c.text_faint),
                    ),
            );
        }
        ext_seg = Some(row().w_full().child(seg));
    }

    // 搜索框
    let search = TextInput::new(&s.char_kw)
        .placeholder("按文件名或路径筛选，例如 voice/coach 或 .wav")
        .leading_icon(&SEARCH)
        .width(Some(520.0))
        .clear_button()
        .on_edit(|s: &mut App| &mut s.char_kw)
        .on_change(|s: &mut App, _tx: &mut Tx| {
            s.char_page = 0;
            s.char_pick = None;
        })
        .build(k)
        .key("char-search");

    // 过滤 + 排序（按扩展名分组）
    let kw = s.char_kw.text.trim().to_lowercase();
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
            if !kw.is_empty() && !r.path.to_lowercase().contains(&kw) {
                return false;
            }
            true
        })
        .collect();
    filtered.sort_by(|&a, &b| {
        let ra = &cat.resources[a];
        let rb = &cat.resources[b];
        path_ext(&ra.path)
            .cmp(&path_ext(&rb.path))
            .then_with(|| ra.path.cmp(&rb.path))
    });

    const PAGE: usize = 60;
    let total = filtered.len();
    let page_count = ((total + PAGE - 1) / PAGE).max(1);
    let page = s.char_page.min(page_count - 1);
    let from = page * PAGE;
    let to = (from + PAGE).min(total);
    let slice = &filtered[from..to];

    // 列表行（按扩展名分组）
    let mut rows: Vec<El> = Vec::new();
    if slice.is_empty() {
        rows.push(
            col()
                .w_full()
                .py(28.0)
                .center()
                .gap(6.0)
                .child(icon(&USER, 18.0).color(c.text_faint))
                .child(
                    text("没有符合条件的资源".to_owned())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint),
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
            let glabel = {
                let l = ext_label(&ext);
                if l.is_empty() {
                    ext.to_uppercase()
                } else {
                    l.to_owned()
                }
            };
            rows.push(
                row()
                    .w_full()
                    .center_y()
                    .gap(6.0)
                    .px(6.0)
                    .py(5.0)
                    .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::text().alpha(0.05))
                    .child(cr_ext_badge(k, &ext, gcat))
                    .child(
                        row().w(0.0).grow(1.0).min_w(0.0).child(
                            text(glabel)
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_muted)
                                .truncate(),
                        ),
                    )
                    .child(
                        text(format!("{} 个", fmt_num(gtotal)))
                            .font(TextStyle::new(10.0, 400.0))
                            .color(c.text_faint),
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
                        .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::text().alpha(0.045))
                        .fill(if active {
                            crate::theme::tok::accent().alpha(0.08)
                        } else {
                            Color::TRANSPARENT
                        })
                        .hover_fill(crate::theme::tok::text().alpha(0.04))
                        .cursor(rune::Cursor::Pointer)
                        .label(r.path.clone())
                        .on_press(move |s: &mut App, _tx: &mut Tx| s.char_pick = Some(ri))
                        .child(
                            row().w(0.0).grow(1.0).min_w(0.0).child(
                                text(r.path.clone())
                                    .font(TextStyle::new(11.5, 400.0))
                                    .color(c.text_base)
                                    .truncate(),
                            ),
                        )
                        .child(
                            row()
                                .px(5.0)
                                .py(1.0)
                                .radius(4.0)
                                .fill(crate::theme::tok::info_text().alpha(0.08))
                                .border(1.0, crate::theme::tok::info_text().alpha(0.28))
                                .child(
                                    text("VPK".to_owned())
                                        .font(TextStyle::new(9.5, 500.0))
                                        .color(crate::theme::tok::info_text()),
                                ),
                        ),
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
        .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .children(rows);

    // 底部：范围 + 分页
    let range_text = if total == 0 {
        "没有匹配的资源".to_owned()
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
                    let cur = s.char_page as i32 + delta;
                    s.char_page = cur.max(0) as usize;
                    s.char_pick = None;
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

    let mut list_card = col()
        .key("char-list")
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .px(16.0)
        .pt(14.0)
        .pb(12.0)
        .gap(8.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(char_head)
        .child(row().w_full().child(cat_seg));
    if let Some(es) = ext_seg {
        list_card = list_card.child(es);
    }
    list_card = list_card
        .child(row().w_full().child(search))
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
        .child(
            text("预览".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        );
    if let Some(pi) = picked {
        let r = &cat.resources[pi];
        let p = r.path.clone();
        prev_head = prev_head.child(
            row()
                .center_y()
                .gap(4.0)
                .child(
                    row()
                        .size(24.0, 24.0)
                        .center()
                        .radius(6.0)
                        .hover_fill(crate::theme::tok::text().alpha(0.05))
                        .cursor(rune::Cursor::Pointer)
                        .label("复制资源路径")
                        .on_press(move |_s: &mut App, tx: &mut Tx| tx.copy(p.clone()))
                        .child(icon(&COPY, 13.0).color(c.text_faint)),
                )
                .child(
                    row()
                        .size(24.0, 24.0)
                        .center()
                        .radius(6.0)
                        .hover_fill(crate::theme::tok::text().alpha(0.05))
                        .cursor(rune::Cursor::Pointer)
                        .label("在 VPK 工具里打开")
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            s.toast_info("在「VPK 工具」里打开该文件");
                        })
                        .child(icon(&PACKAGE, 13.0).color(c.text_faint)),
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
        .pb(16.0)
        .gap(10.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(prev_head);

    if let Some(pi) = picked {
        let r = &cat.resources[pi];
        let kind_label = crate::characters::CAT_LABELS
            .get(r.category as usize)
            .copied()
            .unwrap_or("资源");
        let ext = path_ext(&r.path);
        prev_card = prev_card
            .child(
                col()
                    .w_full()
                    .gap(5.0)
                    .px(9.0)
                    .py(7.0)
                    .radius(8.0)
                    .fill(crate::theme::tok::panel2())
                    .border(1.0, c.border_base)
                    .child(
                        text(r.path.clone())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_base)
                            .wrap(),
                    )
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(6.0)
                            .flex_wrap()
                            .child(
                                row()
                                    .px(5.0)
                                    .py(1.0)
                                    .radius(4.0)
                                    .fill(crate::theme::tok::info_text().alpha(0.08))
                                    .border(1.0, crate::theme::tok::info_text().alpha(0.28))
                                    .child(
                                        text("VPK".to_owned())
                                            .font(TextStyle::new(9.5, 500.0))
                                            .color(crate::theme::tok::info_text()),
                                    ),
                            )
                            .child(
                                text(vpk_rel(&r.vpk).to_owned())
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(c.text_faint)
                                    .truncate(),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(
                        text(format!("类别：{kind_label}"))
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_muted),
                    )
                    .child(
                        text(format!("体积 {}", fmt_size(r.size)))
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_muted),
                    ),
            );
        if !ext.is_empty() {
            prev_card = prev_card.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(6.0)
                    .child(cr_ext_badge(k, &ext, r.category))
                    .child(
                        text(ext_label(&ext).to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_muted),
                    ),
            );
        }
        prev_card = prev_card.child(
            text("贴图、脚本、语音可在「VPK 工具」里打开该条目直接预览；模型等二进制文件在这里显示体积与来源。".to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint)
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
                .child(icon(&USER, 22.0).color(c.text_faint))
                .child(
                    text("点左边一条资源查看".to_owned())
                        .font(TextStyle::new(12.5, 600.0))
                        .color(c.text_muted),
                )
                .child(
                    col().w(270.0).child(
                        text("贴图、脚本、语音可直接预览；模型等二进制文件会显示体积与来源".to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint)
                            .wrap(),
                    ),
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
                .child(list_card.h_full())
                .child(prev_card),
        )
}

const SPRAY_SIZES: [u32; 4] = [128, 256, 512, 1024];
const SPRAY_FMTS: [(&str, &str); 5] = [
    ("dxt5", "DXT5"),
    ("dxt1", "DXT1"),
    ("dxt1a", "DXT1 单比特透明"),
    ("bgra8888", "BGRA8888"),
    ("bgr888", "BGR888"),
];
const SPRAY_VERS: [&str; 4] = ["7.1", "7.2", "7.3", "7.4"];
const SPRAY_FITS: [(&str, &str); 3] = [
    ("cover", "裁剪填满"),
    ("contain", "完整留白"),
    ("stretch", "拉伸铺满"),
];

fn spray_field(k: &Kit, label: &str, control: El) -> El {
    let c = &k.c;
    col()
        .w_full()
        .gap(5.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 500.0).tracking(0.3))
                .color(c.text_faint)
                .truncate(),
        )
        .child(control)
}

fn spray_seg_btn(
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
        .justify_center()
        .radius(6.0)
        .fill(if active {
            crate::theme::tok::accent().alpha(0.08)
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if active {
                crate::theme::tok::accent().alpha(0.30)
            } else {
                Color::TRANSPARENT
            },
        )
        .cursor(rune::Cursor::Pointer)
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, if active { 600.0 } else { 400.0 }))
                .color(if active {
                    crate::theme::tok::accent_text()
                } else {
                    c.text_faint
                }),
        )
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
        .fill(crate::theme::tok::text().alpha(0.045))
        .border(1.0, c.border_base)
        .children(children)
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
    let mut mat_actions = row().center_y().gap(6.0).child(crate::theme::neutral_chip(
        &format!("{} / 16", if s.sp_src.is_some() { 1 } else { 0 }),
        k,
    ));
    mat_actions = mat_actions.child(button(
        k,
        "添加图片",
        Some(&PLUS),
        BtnKind::Ghost,
        true,
        |s: &mut App, _tx: &mut Tx| s.sp_load(),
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

    let src_row = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .child(
            TextInput::new(&s.sp_img)
                .placeholder("输入图片路径（PNG / JPG / BMP），例如 D://pics//logo.png")
                .leading_icon(&FILE)
                .width(Some(300.0))
                .clear_button()
                .on_edit(|s: &mut App| &mut s.sp_img)
                .on_submit(|s: &mut App, _tx: &mut Tx| s.sp_load())
                .build(k)
                .key("spray-img"),
        )
        .child(button(
            k,
            "读取图片",
            Some(&FOLDER),
            BtnKind::Primary,
            true,
            |s: &mut App, _tx: &mut Tx| s.sp_load(),
        ));

    let drop_body = if let Some(src) = &s.sp_src {
        col()
            .w_full()
            .h(168.0)
            .center()
            .gap(6.0)
            .radius(10.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .cursor(rune::Cursor::Pointer)
            .on_press(|s: &mut App, _tx: &mut Tx| s.sp_load())
            .child(icon(&IMAGE, 22.0).color(c.text_faint))
            .child(
                text(format!("{} × {}", src.w, src.h))
                    .font(TextStyle::new(12.5, 600.0))
                    .color(c.text_muted),
            )
            .child(
                text("已读取图片，可在右侧设置输出参数".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
            )
    } else {
        col()
            .w_full()
            .h(168.0)
            .center()
            .gap(6.0)
            .radius(10.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .cursor(rune::Cursor::Pointer)
            .on_press(|s: &mut App, _tx: &mut Tx| s.sp_load())
            .child(icon(&IMAGE, 22.0).color(c.text_faint))
            .child(
                text("把图片拖进来，或点「添加图片」".to_owned())
                    .font(TextStyle::new(12.5, 600.0))
                    .color(c.text_muted),
            )
            .child(
                text("一次可多选，最多 16 张；格子顺序就是游戏喷漆菜单里的顺序".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
            )
    };
    let material_card = col()
        .key("spray-material")
        .w_full()
        .px(16.0)
        .pt(14.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(material_head)
        .child(src_row)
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
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut App, _tx: &mut Tx| s.sp_load());
    let preview_box = if let Some(src) = &s.sp_src {
        preview_box
            .child(icon(&IMAGE, 26.0).color(c.text_faint))
            .child(
                text(format!("{} × {}", src.w, src.h))
                    .font(TextStyle::new(12.5, 600.0))
                    .color(c.text_muted),
            )
            .child(
                text("已读取图片，可在右侧设置输出参数".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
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
                col().w(290.0).child(
                    text(format!(
                        "PNG / JPG / WebP / GIF，会自动缩放到 {}×{}；最多 16 张打成同一个包",
                        SPRAY_SIZES[s.sp_size], SPRAY_SIZES[s.sp_size]
                    ))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint)
                    .wrap(),
                ),
            )
    };
    let preview_card = col()
        .key("spray-preview")
        .w_full()
        .px(16.0)
        .pt(14.0)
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
        .pb(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            text("设置".to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(
            row()
                .center_y()
                .gap(6.0)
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
                        s.toast("已恢复默认设置");
                    },
                ))
                .child(button(
                    k,
                    "生成",
                    Some(&WRENCH),
                    BtnKind::Primary,
                    true,
                    do_build,
                )),
        );

    // 输出
    let mut mode_btns = Vec::new();
    for (i, label) in ["输出到库", "VPK 到文件夹", "VTF + VMT"].iter().enumerate() {
        mode_btns.push(spray_seg_btn(k, label, s.sp_mode == i, move |s: &mut App, _tx: &mut Tx| {
            s.sp_mode = i
        }));
    }
    let mut out_body = col()
        .w_full()
        .gap(12.0)
        .child(spray_field(k, "输出方式", spray_seg(k, mode_btns)));
    match s.sp_mode {
        2 => {
            out_body = out_body
                .child(spray_field(
                    k,
                    "导出目录",
                    TextInput::new(&s.sp_out)
                        .placeholder("留空写到当前库目录")
                        .leading_icon(&FOLDER)
                        .width(Some(430.0))
                        .clear_button()
                        .on_edit(|s: &mut App| &mut s.sp_out)
                        .build(k)
                        .key("spray-out"),
                ))
                .child(
                    text("只在所选目录生成 <贴图名>.vtf 与 .vmt 两个文件，不建子目录。".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint)
                        .wrap(),
                );
        }
        m => {
            let (label, ph) = if m == 1 {
                (
                    "保存目录（留空写到当前库目录）",
                    "选一个目录，只会写入 .vpk",
                )
            } else {
                (
                    "输出路径（留空写到当前库 spray_<贴图名>/ 下）",
                    "留空自动使用当前库目录",
                )
            };
            out_body = out_body
                .child(spray_field(
                    k,
                    label,
                    TextInput::new(&s.sp_out)
                        .placeholder(ph)
                        .leading_icon(&FOLDER)
                        .width(Some(430.0))
                        .clear_button()
                        .on_edit(|s: &mut App| &mut s.sp_out)
                        .build(k)
                        .key("spray-out"),
                ))
                .child(spray_switch_row(
                    k,
                    "生成封面",
                    "在 VPK 根目录写 addonimage.jpg，MOD 列表显示缩略图",
                    s.sp_cover,
                    |s: &mut App, _tx: &mut Tx| s.sp_cover = !s.sp_cover,
                ));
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
                        .font(TextStyle::new(11.0, 500.0).tracking(0.3))
                        .color(c.text_faint),
                )
                .child(
                    TextInput::new(&s.sp_title)
                        .placeholder("我的喷漆")
                        .width(Some(220.0))
                        .on_edit(|s: &mut App| &mut s.sp_title)
                        .build(k)
                        .key("spray-title"),
                )
                .child(
                    text("写进 addoninfo.txt，也是 MOD 列表里显示的名字。".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint)
                        .wrap(),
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
                        .font(TextStyle::new(11.0, 500.0).tracking(0.3))
                        .color(c.text_faint),
                )
                .child(
                    TextInput::new(&s.sp_author)
                        .placeholder("留空则写 SafeRoom")
                        .width(Some(220.0))
                        .on_edit(|s: &mut App| &mut s.sp_author)
                        .build(k)
                        .key("spray-author"),
                ),
        );
    let g_pack = spray_group(k, "打包信息", pack_body, false);

    // 贴图
    let mut size_btns = Vec::new();
    for (i, sz) in SPRAY_SIZES.iter().enumerate() {
        size_btns.push(spray_seg_btn(
            k,
            &format!("{sz} × {sz}"),
            s.sp_size == i,
            move |s: &mut App, _tx: &mut Tx| s.sp_size = i,
        ));
    }
    let mut fit_btns = Vec::new();
    for (i, (_, label)) in SPRAY_FITS.iter().enumerate() {
        fit_btns.push(spray_seg_btn(k, label, s.sp_fit == i, move |s: &mut App, _tx: &mut Tx| {
            s.sp_fit = i
        }));
    }
    let mut fmt_btns = Vec::new();
    for (i, (_, label)) in SPRAY_FMTS.iter().enumerate() {
        fmt_btns.push(spray_seg_btn(k, label, s.sp_fmt == i, move |s: &mut App, _tx: &mut Tx| {
            s.sp_fmt = i
        }));
    }
    let mut ver_btns = Vec::new();
    for (i, v) in SPRAY_VERS.iter().enumerate() {
        ver_btns.push(spray_seg_btn(
            k,
            &format!("VTF {v}"),
            s.sp_ver == i,
            move |s: &mut App, _tx: &mut Tx| s.sp_ver = i,
        ));
    }
    let est_line = {
        let sz = SPRAY_SIZES[s.sp_size];
        let fmt = crate::spray::PixelFormat::from_key(SPRAY_FMTS[s.sp_fmt].0)
            .unwrap_or(crate::spray::PixelFormat::Dxt5);
        let ver = crate::spray::VtfVersion::from_key(SPRAY_VERS[s.sp_ver])
            .unwrap_or(crate::spray::VtfVersion::V72);
        let est = crate::spray::vtf_size_estimate(sz, sz, fmt, s.sp_mips, ver);
        let over = est > crate::spray::L4D2_SPRAY_LIMIT;
        let mut line = row()
            .w_full()
            .center_y()
            .gap(8.0)
            .flex_wrap()
            .child(
                text(format!(
                    "预估 VTF 大小：{}（L4D2 喷漆上限 512 KB）",
                    fmt_size(est as u64)
                ))
                .font(TextStyle::new(11.0, 500.0))
                .color(if over {
                    crate::theme::tok::accent_text()
                } else {
                    c.text_faint
                }),
            );
        if over {
            line = line.child(
                text("超出上限，游戏可能不会加载；建议改用 DXT1/DXT5 或降低尺寸".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(crate::theme::tok::accent_text()),
            );
        }
        line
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
            "远处不闪烁，体积约 +33%",
            s.sp_mips,
            |s: &mut App, _tx: &mut Tx| s.sp_mips = !s.sp_mips,
        ))
        .child(spray_field(k, "VTF 版本", spray_seg(k, ver_btns)))
        .child(est_line);
    let g_tex = spray_group(k, "贴图", tex_body, false);

    // 材质 VMT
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
    if s.sp_vmt {
        vmt_body = vmt_body.child(
            col()
                .w_full()
                .px(12.0)
                .pt(10.0)
                .pb(4.0)
                .radius(10.0)
                .fill(crate::theme::tok::panel2())
                .border(1.0, c.border_base)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(8.0)
                        .mb(2.0)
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
                .font(TextStyle::new(10.5, 400.0))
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

    let right_card = col()
        .key("spray-card")
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .px(16.0)
        .pt(14.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(settings_head)
        .child(g_output)
        .child(g_pack)
        .child(g_tex)
        .child(g_vmt)
        .children(tail)
        .child(
            col()
                .w_full()
                .mt(2.0)
                .pt(12.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::text().alpha(0.05))
                .child(build_btn),
        );

    // 左侧说明（放在左栏底部，与原版左列的预估卡位置一致）
    let tips = [
        "默认 256×256、DXT5、VTF 7.2、生成 mipmap，与 VTFEdit / VTFLib 的默认行为一致。",
        "贴图放进 materials/vgui/logos/，材质引用 vgui/logos/<贴图名>。",
        "scripts/sprays_manifest.txt 是喷漆菜单清单，缺了它游戏里选不到这张喷漆。",
        "addoninfo.txt 放包根目录，L4D2 与 MOD 库都按这个路径读标题与作者。",
        "L4D2 喷漆上限 512 KB：DXT 压缩比未压缩小很多，尺寸越大越容易超。",
    ];
    let mut tips_col = col()
        .w_full()
        .gap(8.0)
        .px(12.0)
        .py(10.0)
        .radius(10.0)
        .fill(crate::theme::tok::panel2())
        .border(1.0, c.border_base)
        .child(
            row()
                .center_y()
                .gap(6.0)
                .child(icon(&ALERT, 13.0).color(c.text_faint))
                .child(
                    text("制作说明".to_owned())
                        .font(TextStyle::new(11.5, 600.0))
                        .color(c.text_muted),
                ),
        );
    for t in tips {
        tips_col = tips_col.child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    text("·".to_owned())
                        .font(TextStyle::new(11.0, 600.0))
                        .color(c.text_faint),
                )
                .child(
                    col().w(0.0).grow(1.0).min_w(0.0).child(
                        text(t.to_owned())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint)
                            .wrap(),
                    ),
                ),
        );
    }

    let left_col = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(14.0)
        .child(material_card)
        .child(preview_card)
        .child(tips_col);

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

fn srv_chip(k: &Kit, label: &str, active: bool, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let c = &k.c;
    row()
        .h(26.0)
        .px(9.0)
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
                c.border_base
            },
        )
        .cursor(rune::Cursor::Pointer)
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, if active { 600.0 } else { 500.0 }))
                .color(if active {
                    crate::theme::tok::accent_text()
                } else {
                    c.text_muted
                }),
        )
}

fn servers_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    const PAGE: usize = 100;

    // ---- 标题 + 区域选择 + 搜索 ----
    let mut regs = row().gap(4.0).center_y().flex_wrap();
    for (i, (_, label)) in SERVER_REGIONS.iter().enumerate() {
        regs = regs.child(srv_chip(k, label, s.srv_region == i, move |s, _tx| {
            s.srv_region = i;
        }));
    }
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .flex_wrap()
        .pb(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(icon(&crate::icons::SERVERS, 16.0).color(c.text_muted))
                .child(
                    text("服务器")
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_base),
                )
                .child(match s.srv_list.len() {
                    0 => crate::theme::neutral_chip("未搜索", k),
                    n => crate::theme::neutral_chip(&format!("{n} 台"), k),
                }),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .flex_wrap()
                .child(regs)
                .child(button(
                    k,
                    if s.srv_busy { "正在搜索…" } else { "搜索服务器" },
                    Some(&SEARCH),
                    BtnKind::Primary,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.srv_search(),
                )),
        );

    // ---- 直连查询 ----
    let direct = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .child(
            TextInput::new(&s.srv_input)
                .placeholder("输入服务器地址 ip:端口 直连查询")
                .leading_icon(&SEARCH)
                .width(Some(340.0))
                .clear_button()
                .on_edit(|s: &mut App| &mut s.srv_input)
                .on_submit(|s: &mut App, _tx: &mut Tx| {
                    let a = s.srv_input.text.clone();
                    s.srv_query_one(&a);
                })
                .build(k)
                .key("srv-addr"),
        )
        .child(button(
            k,
            "查询这台",
            Some(&crate::icons::SERVERS),
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| {
                let a = s.srv_input.text.clone();
                s.srv_query_one(&a);
            },
        ))
        .child(
            text("列表来自 Steam 服务器列表，延迟由 A2S 实时探测（只测人数最多的前 200 台）".to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint),
        );

    let mut card = col()
        .key("srv-card")
        .w_full()
        .px(16.0)
        .pt(14.0)
        .pb(16.0)
        .gap(10.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head)
        .child(direct);

    for err in [s.srv_error.as_ref(), s.srv_one_error.as_ref()]
        .into_iter()
        .flatten()
    {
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
                    text(err.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(crate::theme::tok::accent_text())
                        .wrap(),
                ),
        );
    }

    if s.srv_busy {
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(crate::theme::tok::info_text().alpha(0.07))
                .border(1.0, crate::theme::tok::info_text().alpha(0.25))
                .child(icon(&REFRESH, 14.0).color(crate::theme::tok::info_text()))
                .child(
                    text("正在获取服务器列表并探测实时延迟，请稍候…".to_owned())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(crate::theme::tok::info_text()),
                ),
        );
    }

    // ---- 筛选 ----
    let kw = s.srv_keyword.text.trim().to_lowercase();
    let by_kw: Vec<usize> = s
        .srv_list
        .iter()
        .enumerate()
        .filter(|(_, x)| {
            kw.is_empty()
                || x.name.to_lowercase().contains(&kw)
                || x.map.to_lowercase().contains(&kw)
                || x.addr.to_lowercase().contains(&kw)
        })
        .map(|(i, _)| i)
        .collect();
    let cnt_players = by_kw.iter().filter(|&&i| s.srv_list[i].players > 0).count();
    let cnt_open = by_kw
        .iter()
        .filter(|&&i| s.srv_list[i].players < s.srv_list[i].max_players)
        .count();
    let cnt_empty = by_kw.iter().filter(|&&i| s.srv_list[i].players == 0).count();
    let cnt_vac = by_kw.iter().filter(|&&i| s.srv_list[i].vac).count();

    let filtered: Vec<usize> = by_kw
        .iter()
        .copied()
        .filter(|&i| {
            let x = &s.srv_list[i];
            match s.srv_filter {
                1 => x.players > 0,
                2 => x.players < x.max_players,
                3 => x.players == 0,
                4 => x.vac,
                _ => true,
            }
        })
        .collect();

    if !s.srv_list.is_empty() {
        let live = s
            .srv_list
            .iter()
            .filter(|x| x.pinged && x.ping_ms > 0)
            .count();
        let mut chips = row().gap(6.0).center_y().flex_wrap();
        for (fi, label, cnt) in [
            (0usize, "全部", by_kw.len()),
            (1, "有玩家", cnt_players),
            (2, "未满", cnt_open),
            (3, "空服", cnt_empty),
            (4, "VAC", cnt_vac),
        ] {
            chips = chips.child(
                row()
                    .h(26.0)
                    .px(9.0)
                    .gap(5.0)
                    .center_y()
                    .radius(7.0)
                    .fill(if s.srv_filter == fi {
                        crate::theme::tok::accent().alpha(0.08)
                    } else {
                        crate::theme::tok::panel2()
                    })
                    .border(
                        1.0,
                        if s.srv_filter == fi {
                            crate::theme::tok::accent().alpha(0.3)
                        } else {
                            c.border_base
                        },
                    )
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.srv_filter = fi;
                        s.srv_page = 0;
                    })
                    .child(
                        text(label.to_owned())
                            .font(TextStyle::new(11.0, if s.srv_filter == fi { 600.0 } else { 500.0 }))
                            .color(if s.srv_filter == fi {
                                crate::theme::tok::accent_text()
                            } else {
                                c.text_muted
                            }),
                    )
                    .child(
                        text(cnt.to_string())
                            .font(TextStyle::new(10.5, 500.0))
                            .color(c.text_faint),
                    ),
            );
        }
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(10.0)
                .flex_wrap()
                .child(
                    text(format!(
                        "共 {} 台 · {} 台拿到实时延迟",
                        s.srv_list.len(),
                        live
                    ))
                    .font(TextStyle::new(11.0, 500.0))
                    .color(c.text_muted),
                ),
        );
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .flex_wrap()
                .child(
                    TextInput::new(&s.srv_keyword)
                        .placeholder("按名称 / 地图 / 地址筛选")
                        .leading_icon(&SEARCH)
                        .width(Some(260.0))
                        .clear_button()
                        .on_edit(|s: &mut App| &mut s.srv_keyword)
                        .on_change(|s: &mut App, _tx: &mut Tx| s.srv_page = 0)
                        .build(k)
                        .key("srv-filter"),
                )
                .child(chips)
                .child(
                    text(format!("筛出 {} 台", filtered.len()))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                ),
        );
    }

    // ---- 列表 + 详情 ----
    let page_count = ((filtered.len() + PAGE - 1) / PAGE).max(1);
    let page = s.srv_page.min(page_count - 1);
    let slice: Vec<usize> = filtered
        .iter()
        .skip(page * PAGE)
        .take(PAGE)
        .copied()
        .collect();

    let mut list = col().w(0.0).grow(1.0).min_w(0.0).gap(2.0);
    if s.srv_list.is_empty() {
        list = list.child(
            col()
                .w_full()
                .py(46.0)
                .center()
                .gap(6.0)
                .child(icon(&crate::icons::SERVERS, 24.0).color(c.text_faint))
                .child(
                    text("点右上角「搜索服务器」按区域拉取 L4D2 服务器列表".to_owned())
                        .font(TextStyle::new(12.5, 500.0))
                        .color(c.text_muted),
                )
                .child(
                    text("也可以在上方直接输入 ip:端口 查询单台服务器".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    } else {
        let header = row()
            .w_full()
            .h(26.0)
            .center_y()
            .gap(8.0)
            .px(8.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
            .child(
                col().w(0.0).grow(1.0).min_w(0.0).child(
                    text("名称".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint),
                ),
            )
            .child(
                col().w(140.0).child(
                    text("地图".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint),
                ),
            )
            .child(
                col().w(60.0).child(
                    text("玩家".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint),
                ),
            )
            .child(
                col().w(64.0).child(
                    text("延迟".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint),
                ),
            )
            .child(
                col().w(160.0).child(
                    text("地址".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint),
                ),
            );
        list = list.child(header);
        if slice.is_empty() {
            list = list.child(
                col()
                    .w_full()
                    .py(30.0)
                    .center()
                    .child(
                        text("没有匹配的服务器".to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint),
                    ),
            );
        }
        for &i in &slice {
            let x = &s.srv_list[i];
            let active = s.srv_sel.as_deref() == Some(x.addr.as_str());
            let addr = x.addr.clone();
            let ping_txt = if x.pinged {
                if x.ping_ms > 0 {
                    format!("{} ms", x.ping_ms)
                } else {
                    "无响应".to_owned()
                }
            } else {
                "—".to_owned()
            };
            let ping_color = if x.pinged && x.ping_ms > 0 {
                if x.ping_ms < 80 {
                    crate::theme::tok::ok_text()
                } else if x.ping_ms < 160 {
                    crate::theme::tok::warn_text()
                } else {
                    crate::theme::tok::accent_text()
                }
            } else {
                c.text_faint
            };
            list = list.child(
                row()
                    .w_full()
                    .h(30.0)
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
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.srv_sel = Some(addr.clone());
                        s.srv_players = None;
                        s.srv_one_error = None;
                        if !s.srv_one_busy {
                            let a = addr.clone();
                            s.srv_query_one(&a);
                        }
                    })
                    .child(
                        row()
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .center_y()
                            .gap(6.0)
                            .child(
                                row().w(0.0).grow(1.0).min_w(0.0).child(
                                    text(x.name.clone())
                                        .font(TextStyle::new(11.0, 500.0))
                                        .color(if active {
                                            crate::theme::tok::accent_text()
                                        } else {
                                            c.text_base
                                        })
                                        .truncate(),
                                ),
                            )
                            .child(if x.password {
                                crate::theme::neutral_chip("密码", k)
                            } else {
                                row()
                            })
                            .child(if x.vac {
                                crate::theme::neutral_chip("VAC", k)
                            } else {
                                row()
                            }),
                    )
                    .child(
                        col().w(140.0).child(
                            text(x.map.clone())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_muted)
                                .truncate(),
                        ),
                    )
                    .child(
                        col().w(60.0).child(
                            text(format!("{}/{}", x.players, x.max_players))
                                .font(TextStyle::new(10.5, 500.0))
                                .color(if x.players > 0 {
                                    c.text_base
                                } else {
                                    c.text_faint
                                }),
                        ),
                    )
                    .child(
                        col().w(64.0).child(
                            text(ping_txt)
                                .font(TextStyle::new(10.5, 500.0))
                                .color(ping_color),
                        ),
                    )
                    .child(
                        col().w(160.0).child(
                            text(x.addr.clone())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint)
                                .truncate(),
                        ),
                    ),
            );
        }
        list = list.child(
            row()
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
                        s.srv_page = s.srv_page.saturating_sub(1);
                    },
                ))
                .child(
                    text(format!("{} / {}", page + 1, page_count))
                        .font(TextStyle::new(11.0, 500.0))
                        .color(c.text_muted),
                )
                .child(button(
                    k,
                    "下一页",
                    None,
                    BtnKind::Ghost,
                    true,
                    move |s: &mut App, _tx: &mut Tx| {
                        s.srv_page = s.srv_page.saturating_add(1);
                    },
                ))
                .child(
                    text(format!("每页 {PAGE} 台 · 共 {} 台", filtered.len()))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                ),
        );
    }

    // 详情面板：优先用 A2S 实时查询结果，否则用列表里的那行
    let detail: Option<crate::servers::ServerInfo> = match &s.srv_sel {
        Some(addr) => match &s.srv_one {
            Some(o) if &o.addr == addr => Some(o.clone()),
            _ => s.srv_list.iter().find(|x| &x.addr == addr).cloned(),
        },
        None => s.srv_one.clone(),
    };

    let mut panel = col()
        .w(360.0)
        .gap(6.0)
        .px(10.0)
        .border_sides([0.0, 0.0, 0.0, 1.0], c.border_base)
        .child(
            row()
                .center_y()
                .gap(6.0)
                .child(icon(&crate::icons::SERVERS, 13.0).color(c.text_muted))
                .child(
                    text("服务器详情")
                        .font(TextStyle::new(11.5, 600.0))
                        .color(c.text_muted),
                ),
        );
    match detail {
        None => {
            panel = panel.child(
                col()
                    .w_full()
                    .py(26.0)
                    .center()
                    .gap(4.0)
                    .child(icon(&crate::icons::SERVERS, 20.0).color(c.text_faint))
                    .child(
                        text("点左侧列表里的服务器查看详情".to_owned())
                            .font(TextStyle::new(11.5, 500.0))
                            .color(c.text_muted),
                    )
                    .child(
                        text("也可以在上方输入地址直连查询".to_owned())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint),
                    ),
            );
        }
        Some(x) => {
            panel = panel
                .child(
                    text(x.name.clone())
                        .font(TextStyle::new(12.5, 600.0))
                        .color(c.text_base)
                        .wrap(),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .flex_wrap()
                        .child(crate::theme::neutral_chip(&x.addr, k))
                        .child(crate::theme::neutral_chip(
                            &format!("{}/{} 人", x.players, x.max_players),
                            k,
                        ))
                        .child(crate::theme::neutral_chip(&x.map, k)),
                )
                .child(sc_field(k, "地址", &x.addr))
                .child(sc_field(k, "地图", &x.map))
                .child(sc_field(
                    k,
                    "人数",
                    &format!(
                        "{}/{} · 机器人 {}",
                        x.players, x.max_players, x.bots
                    ),
                ))
                .child(sc_field(
                    k,
                    "延迟",
                    &if x.pinged {
                        if x.ping_ms > 0 {
                            format!("{} ms", x.ping_ms)
                        } else {
                            "无响应".to_owned()
                        }
                    } else {
                        "未探测".to_owned()
                    },
                ))
                .child(sc_field(
                    k,
                    "类型 / 系统",
                    &format!(
                        "{} / {}",
                        match x.dedicated.as_str() {
                            "d" => "专用",
                            "l" => "监听",
                            "p" => "SourceTV",
                            _ => "未知",
                        },
                        match x.os.as_str() {
                            "l" => "Linux",
                            "w" => "Windows",
                            "m" => "macOS",
                            _ => "未知",
                        }
                    ),
                ))
                .child(sc_field(
                    k,
                    "VAC / 密码",
                    &format!(
                        "{} / {}",
                        if x.vac { "开启" } else { "关闭" },
                        if x.password { "有" } else { "无" }
                    ),
                ))
                .child(sc_field(
                    k,
                    "版本",
                    if x.version.is_empty() {
                        "—"
                    } else {
                        x.version.as_str()
                    },
                ))
                .child(sc_field(k, "游戏", &x.game))
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .flex_wrap()
                        .pt(4.0)
                        .child(button(
                            k,
                            "复制 connect 指令",
                            Some(&COPY),
                            BtnKind::Primary,
                            true,
                            move |s: &mut App, tx: &mut Tx| {
                                if let Some(addr) = s.srv_sel.clone().or_else(|| {
                                    s.srv_one.as_ref().map(|o| o.addr.clone())
                                }) {
                                    tx.copy(format!("connect {addr}"));
                                }
                            },
                        ))
                        .child(button(
                            k,
                            "刷新",
                            Some(&REFRESH),
                            BtnKind::Ghost,
                            true,
                            move |s: &mut App, _tx: &mut Tx| {
                                let a = s
                                    .srv_sel
                                    .clone()
                                    .or_else(|| s.srv_one.as_ref().map(|o| o.addr.clone()))
                                    .unwrap_or_default();
                                s.srv_query_one(&a);
                            },
                        )),
                );
            // 玩家列表
            panel = panel.child(
                col()
                    .w_full()
                    .gap(3.0)
                    .pt(8.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                    .child(
                        text("在线玩家".to_owned())
                            .font(TextStyle::new(11.5, 600.0))
                            .color(c.text_muted),
                    ),
            );
            if s.srv_one_busy {
                panel = panel.child(
                    text("正在通过 A2S 查询实时信息…".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                );
            } else if let Some(res) = &s.srv_players {
                let pl: &[crate::servers::PlayerInfo] = match res {
                    Ok(v) => v.as_slice(),
                    Err(e) => {
                        panel = panel.child(
                            text(format!("查询玩家失败：{e}"))
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint)
                                .wrap(),
                        );
                        &[]
                    }
                };
                if let Err(_) = res {
                    // 错误已显示
                } else if pl.is_empty() {
                    panel = panel.child(
                        text("服务器没有返回玩家（空服，或未开放玩家查询）".to_owned())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint)
                            .wrap(),
                    );
                } else {
                    for p in pl.iter().take(32) {
                        let m = (p.time / 60.0).floor() as i64;
                        let s_ = (p.time - m as f32 * 60.0).floor() as i64;
                        panel = panel.child(
                            row()
                                .w_full()
                                .h(22.0)
                                .center_y()
                                .gap(6.0)
                                .child(
                                    text(p.name.clone())
                                        .font(TextStyle::new(10.5, 500.0))
                                        .color(c.text_base)
                                        .truncate(),
                                )
                                .child(
                                    row().w(0.0).grow(1.0).min_w(0.0),
                                )
                                .child(
                                    text(format!("{}", p.score))
                                        .font(TextStyle::new(10.0, 400.0))
                                        .color(c.text_faint),
                                )
                                .child(
                                    text(format!("{m}:{s_:02}"))
                                        .font(TextStyle::new(10.0, 400.0))
                                        .color(c.text_faint),
                                ),
                        );
                    }
                    if pl.len() > 32 {
                        panel = panel.child(
                            text(format!("… 还有 {} 人未显示", pl.len() - 32))
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint),
                        );
                    }
                }
            } else {
                panel = panel.child(
                    text("点左侧服务器或「刷新」后通过 A2S 查询玩家列表".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint)
                        .wrap(),
                );
            }
        }
    }

    card = card.child(row().w_full().gap(14.0).child(list).child(panel));
    row().w_full().child(card)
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

fn soundcache_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    const PAGE: usize = 100;

    // ---- 顶部标题 + 构建/分析切换 ----
    let mut seg = row()
        .gap(2.0)
        .px(3.0)
        .py(3.0)
        .radius(9.0)
        .fill(crate::theme::tok::text().alpha(0.045))
        .border(1.0, c.border_base);
    for (idx, label, ic) in [(0u8, "构建", &REFRESH), (1u8, "分析", &SEARCH)] {
        let active = s.sc_view == idx;
        seg = seg.child(
            row()
                .h(26.0)
                .px(12.0)
                .gap(5.0)
                .center_y()
                .radius(7.0)
                .fill(if active {
                    crate::theme::tok::panel()
                } else {
                    Color::TRANSPARENT
                })
                .border(1.0, if active { c.border_base } else { Color::TRANSPARENT })
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    s.sc_view = idx;
                    if idx == 1 && s.sc_analysis.is_none() && s.sc_analyze_error.is_none() {
                        s.sc_analyze();
                    }
                })
                .child(
                    icon(ic, 13.0).color(if active {
                        crate::theme::tok::accent_text()
                    } else {
                        c.text_muted
                    }),
                )
                .child(
                    text(label.to_owned())
                        .font(TextStyle::new(12.0, if active { 600.0 } else { 500.0 }))
                        .color(if active {
                            crate::theme::tok::accent_text()
                        } else {
                            c.text_muted
                        }),
                ),
        );
    }

    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .flex_wrap()
        .pb(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            row()
                .center_y()
                .gap(12.0)
                .flex_wrap()
                .child(
                    row()
                        .center_y()
                        .gap(8.0)
                        .child(icon(&AUDIO, 16.0).color(c.text_muted))
                        .child(
                            text("音效缓存")
                                .font(TextStyle::new(13.5, 600.0))
                                .color(c.text_base),
                        ),
                )
                .child(seg),
        )
        .child(row());

    // ---- 共用来源行 ----
    let has_dir = !s.sc_dir.text.trim().is_empty();
    let pick = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            TextInput::new(&s.sc_dir)
                .placeholder("输入目录：MOD 根目录（含 sound/），或直接 sound 目录")
                .width(Some(600.0))
                .clear_button()
                .on_edit(|s: &mut App| &mut s.sc_dir)
                .on_submit(|s: &mut App, _tx: &mut Tx| s.sc_refresh_overview())
                .build(k)
                .key("sc-dir"),
        )
        .child(button(
            k,
            "读取概览",
            Some(&REFRESH),
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| s.sc_refresh_overview(),
        ))
        .child(button(
            k,
            "清除",
            Some(&X),
            BtnKind::Ghost,
            has_dir,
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

    let mut card = col()
        .key("sc-card")
        .w_full()
        .px(16.0)
        .pt(14.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head)
        .child(pick);

    if s.sc_view == 0 {
        // ================= 构建 =================
        let lead = text("选一个 MOD 根目录（下面有 sound 子目录），或直接选 sound 目录。扫描其中的 .wav / .mp3，按 L4D2 的二进制格式重建 sound.cache；只写缓存文件，不会改动音频本身。口型数据从 WAV 内嵌的 VDAT 块解析写入，不读取旧缓存。")
            .font(TextStyle::new(11.5, 400.0))
            .color(c.text_faint)
            .wrap();

        let actions = row()
            .w_full()
            .center_y()
            .gap(10.0)
            .flex_wrap()
            .child(button(
                k,
                "重建 sound.cache",
                Some(&REFRESH),
                BtnKind::Primary,
                true,
                |s: &mut App, _tx: &mut Tx| s.sc_rebuild(),
            ))
            .child(
                text("支持 8/16-bit PCM WAV 与 MP3；不支持的音频会列在结果里".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
            );

        let mut main = col().w(0.0).grow(1.0).min_w(0.0).gap(12.0).child(lead).child(actions);

        if let Some(err) = &s.sc_error {
            main = main.child(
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

        if let Some(res) = &s.sc_result {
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
                            text(format!("已生成 {} 条缓存记录", res.entries))
                                .font(TextStyle::new(12.5, 600.0))
                                .color(crate::theme::tok::ok_text()),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .flex_wrap()
                        .child(sc_stat(k, &res.wav_files.to_string(), "个 WAV"))
                        .child(sc_stat(k, &res.mp3_files.to_string(), "个 MP3"))
                        .child(sc_stat(k, &res.entries.to_string(), "条写入"))
                        .child(sc_stat(k, &fmt_size(res.bytes as u64), "缓存大小"))
                        .child(sc_stat(k, &res.skipped.len().to_string(), "个跳过")),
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
                                text(res.cache_path.clone())
                                    .font(TextStyle::new(11.0, 500.0))
                                    .color(c.text_muted)
                                    .truncate(),
                            ),
                        ),
                );
            if res.generated_extras > 0 {
                box_col = box_col.child(
                    text(format!(
                        "已从 WAV 内嵌 VDAT 写入 {} 条口型附加数据。",
                        res.generated_extras
                    ))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_muted)
                    .wrap(),
                );
            }
            if !res.skipped.is_empty() {
                let mut sk = col()
                    .w_full()
                    .gap(4.0)
                    .pt(6.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::ok().alpha(0.28))
                    .child(
                        text(format!("跳过的文件（{}）", res.skipped.len()))
                            .font(TextStyle::new(11.5, 600.0))
                            .color(c.text_muted),
                    );
                for item in res.skipped.iter().take(40) {
                    sk = sk.child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(10.0)
                            .child(
                                row().w(0.0).grow(1.0).min_w(0.0).child(
                                    text(item.path.clone())
                                        .font(TextStyle::new(10.5, 400.0))
                                        .color(c.text_muted)
                                        .truncate(),
                                ),
                            )
                            .child(
                                text(item.reason.clone())
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(c.text_faint),
                            ),
                    );
                }
                if res.skipped.len() > 40 {
                    sk = sk.child(
                        text(format!("… 还有 {} 个未显示", res.skipped.len() - 40))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint),
                    );
                }
                box_col = box_col.child(sk);
            }
            box_col = box_col.child(row().w_full().child(button(
                k,
                "去「分析」查看缓存内容",
                Some(&SEARCH),
                BtnKind::Ghost,
                true,
                |s: &mut App, _tx: &mut Tx| {
                    s.sc_view = 1;
                    s.sc_analyze();
                },
            )));
            main = main.child(box_col);
        } else if s.sc_error.is_none() {
            // 空闲引导
            let steps = [
                ("1", "选择目录", "在上方填入 MOD 根目录或 sound 目录，右侧会读取现有 sound.cache 概览。"),
                ("2", "重建缓存", "逐个解析 WAV / MP3 并编译口型数据，只写 sound.cache。"),
                ("3", "分析验证", "切到「分析」解码生成的缓存，按条目查看格式、时长与音素时间轴。"),
            ];
            let mut col_steps = col().w_full().gap(8.0);
            for (no, title, desc) in steps {
                col_steps = col_steps.child(
                    row()
                        .w_full()
                        .gap(10.0)
                        .px(12.0)
                        .py(9.0)
                        .radius(9.0)
                        .fill(crate::theme::tok::panel2())
                        .border(1.0, c.border_base)
                        .child(
                            row()
                                .size(22.0, 22.0)
                                .center()
                                .radius(999.0)
                                .fill(crate::theme::tok::accent().alpha(0.08))
                                .child(
                                    text(no.to_owned())
                                        .font(TextStyle::new(11.0, 650.0))
                                        .color(crate::theme::tok::accent_text()),
                                ),
                        )
                        .child(
                            col().w(0.0).grow(1.0).min_w(0.0).gap(2.0).child(
                                text(title.to_owned())
                                    .font(TextStyle::new(12.0, 600.0))
                                    .color(c.text_base),
                            ).child(
                                text(desc.to_owned())
                                    .font(TextStyle::new(11.0, 400.0))
                                    .color(c.text_faint)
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
            .gap(8.0)
            .px(12.0)
            .py(10.0)
            .radius(10.0)
            .fill(c.layer_01)
            .border(1.0, c.border_base)
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(icon(&FILE, 13.0).color(c.text_muted))
                    .child(
                        text("当前目录缓存")
                            .font(TextStyle::new(11.5, 600.0))
                            .color(c.text_muted),
                    ),
            );
        if !has_dir {
            ov_card = ov_card.child(
                text("还没有选择目录。".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
            );
        } else if let Some(ov) = &s.sc_overview {
            let mut grid = row().w_full().gap(6.0).flex_wrap();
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
                        .gap(1.0)
                        .center()
                        .px(4.0)
                        .py(5.0)
                        .radius(7.0)
                        .fill(crate::theme::tok::panel2())
                        .child(
                            text(v)
                                .font(TextStyle::new(13.0, 650.0))
                                .color(c.text_base),
                        )
                        .child(
                            text(l.to_owned())
                                .font(TextStyle::new(10.0, 400.0))
                                .color(c.text_faint),
                        ),
                );
            }
            let mut meta = row().w_full().gap(8.0).center_y().child(
                text(fmt_size(ov.cache_size))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint),
            );
            if let Some(ms) = ov.modified_ms {
                meta = meta.child(
                    text(sc_date(ms))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                );
            }
            ov_card = ov_card
                .child(
                    text(ov.cache_path.clone())
                        .font(TextStyle::new(10.0, 400.0))
                        .color(c.text_muted)
                        .truncate(),
                )
                .child(grid)
                .child(meta)
                .child(row().w_full().child(button(
                    k,
                    "在「分析」里查看",
                    Some(&SEARCH),
                    BtnKind::Ghost,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        s.sc_view = 1;
                        s.sc_analyze();
                    },
                )));
        } else if let Some(err) = &s.sc_overview_error {
            let msg = if err.contains("找不到 sound.cache") {
                "该目录还没有 sound.cache，重建后会生成。".to_owned()
            } else {
                err.clone()
            };
            ov_card = ov_card.child(
                text(msg)
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint)
                    .wrap(),
            );
        } else {
            ov_card = ov_card.child(
                text("点「读取概览」查看该目录的 sound.cache。".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
            );
        }

        let tips = [
            "扫描目录里的 .wav / .mp3，按路径 ASCII 升序写入缓存。",
            "支持 8/16-bit PCM WAV 与 MP3；不支持的音频会被跳过并列在结果里。",
            "口型数据从 WAV 内嵌的 VDAT 块编译，不读取旧缓存。",
            "只写入 sound.cache，不会改动音频文件本身。",
            "写入采用临时文件替换，中途失败不会破坏原有缓存。",
        ];
        let mut tips_col = col()
            .w_full()
            .gap(8.0)
            .px(12.0)
            .py(10.0)
            .radius(10.0)
            .fill(c.layer_01)
            .border(1.0, c.border_base)
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(icon(&ALERT, 13.0).color(c.text_muted))
                    .child(
                        text("重建说明")
                            .font(TextStyle::new(11.5, 600.0))
                            .color(c.text_muted),
                    ),
            );
        for t in tips {
            tips_col = tips_col.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .child(
                        text("·".to_owned())
                            .font(TextStyle::new(11.0, 600.0))
                            .color(c.text_faint),
                    )
                    .child(
                        col().w(0.0).grow(1.0).min_w(0.0).child(
                            text(t.to_owned())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint)
                                .wrap(),
                        ),
                    ),
            );
        }

        card = card.child(
            row()
                .w_full()
                .gap(14.0)
                .child(main)
                .child(
                    col()
                        .w(250.0)
                        .gap(10.0)
                        .child(ov_card)
                        .child(tips_col),
                ),
        );
    } else {
        // ================= 分析 =================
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
                            .color(c.text_muted)
                            .truncate(),
                        None => text(if has_dir {
                            "点右侧按钮解码该目录里的 sound.cache".to_owned()
                        } else {
                            "先在上方填入目录".to_owned()
                        })
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                    }),
            )
            .child(match &s.sc_analysis {
                Some(a) => row()
                    .center_y()
                    .gap(10.0)
                    .child(
                        text(fmt_size(a.cache_size))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint),
                    )
                    .child(
                        text(match a.modified_ms {
                            Some(ms) => format!("修改于 {}", sc_date(ms)),
                            None => String::new(),
                        })
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                    ),
                None => row(),
            });
        card = card.child(toolbar);

        if let Some(err) = &s.sc_analyze_error {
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
            card = card.child(
                col()
                    .w_full()
                    .h(170.0)
                    .center()
                    .gap(6.0)
                    .child(icon(&FILE, 24.0).color(c.text_faint))
                    .child(
                        text(t1.to_owned())
                            .font(TextStyle::new(12.5, 500.0))
                            .color(c.text_muted),
                    )
                    .child(
                        text(t2.to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
            );
            return row().w_full().child(card);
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
        card = card.child(stats);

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
                            c.border_base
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
                                c.text_muted
                            }),
                    )
                    .child(
                        text(cnt.to_string())
                            .font(TextStyle::new(10.5, 500.0))
                            .color(c.text_faint),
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
                            .clear_button()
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
                    .color(c.text_faint),
            );
        card = card.child(filters);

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
            .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
            .child(col().w(40.0).child(
                text("#".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(c.text_faint),
            ))
            .child(col().w(0.0).grow(1.0).min_w(0.0).child(
                text("路径".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(c.text_faint),
            ))
            .child(col().w(170.0).child(
                text("格式".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(c.text_faint),
            ))
            .child(col().w(64.0).child(
                text("时长".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(c.text_faint),
            ))
            .child(col().w(96.0).child(
                text("口型".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(c.text_faint),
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
                            .color(c.text_faint),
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
                            .color(c.text_faint),
                    );
                }
            } else {
                extra_cell = extra_cell.child(
                    text("—".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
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
                                .color(c.text_faint),
                        ),
                    )
                    .child(
                        col().w(0.0).grow(1.0).min_w(0.0).child(
                            text(e.path.clone())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(if active {
                                    crate::theme::tok::accent_text()
                                } else {
                                    c.text_base
                                })
                                .truncate(),
                        ),
                    )
                    .child(
                        col().w(170.0).child(
                            text(e.format_label.clone())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_muted)
                                .truncate(),
                        ),
                    )
                    .child(
                        col().w(64.0).child(
                            text(fmt_dur(e.duration))
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_muted),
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
                    .color(c.text_muted),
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
                    .color(c.text_faint),
            );
        list = list.child(pager);

        // 详情
        let mut detail = col()
            .w(380.0)
            .gap(6.0)
            .px(10.0)
            .border_sides([0.0, 0.0, 0.0, 1.0], c.border_base)
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(icon(&FILE, 13.0).color(c.text_muted))
                    .child(
                        text("条目详情")
                            .font(TextStyle::new(11.5, 600.0))
                            .color(c.text_muted),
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
                        .child(icon(&FILE, 20.0).color(c.text_faint))
                        .child(
                            text("点左侧条目查看解码详情".to_owned())
                                .font(TextStyle::new(11.5, 500.0))
                                .color(c.text_muted),
                        )
                        .child(
                            text("字段、口型音素时间轴与原始字节".to_owned())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint),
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
                            .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                            .child(
                                text(format!("口型音素 · {}", x.phonemes.len()))
                                    .font(TextStyle::new(11.5, 600.0))
                                    .color(c.text_muted),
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
                                            .color(c.text_faint),
                                    )
                                    .child(
                                        text(format!("{:.3}s – {:.3}s", p.start, p.end))
                                            .font(TextStyle::new(10.5, 400.0))
                                            .color(c.text_muted),
                                    ),
                            );
                        }
                        if x.phonemes.len() > 80 {
                            ph = ph.child(
                                text(format!("… 还有 {} 个未显示", x.phonemes.len() - 80))
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(c.text_faint),
                            );
                        }
                        detail = detail.child(ph);
                    }
                    if !x.emphasis.is_empty() {
                        let mut em = col()
                            .w_full()
                            .gap(3.0)
                            .pt(6.0)
                            .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                            .child(
                                text(format!("强调点 · {}", x.emphasis.len()))
                                    .font(TextStyle::new(11.5, 600.0))
                                    .color(c.text_muted),
                            );
                        for m in x.emphasis.iter().take(40) {
                            em = em.child(
                                text(format!("{:.3}s · 权重 {}", m.time, m.weight))
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(c.text_muted),
                            );
                        }
                        detail = detail.child(em);
                    }
                    if x.voice_duck {
                        detail = detail.child(
                            text("voice_duck = 1（播放时压低其他语音）".to_owned())
                                .font(TextStyle::new(10.5, 500.0))
                                .color(c.text_muted),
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
                                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                                .child(
                                    text(format!("原始附加字节（{} B）", x.extra_size))
                                        .font(TextStyle::new(11.5, 600.0))
                                        .color(c.text_muted),
                                )
                                .child(
                                    text(hex_s)
                                        .font(TextStyle::new(10.0, 400.0))
                                        .color(c.text_faint)
                                        .wrap(),
                                ),
                        );
                    }
                }
            }
        }

        card = card.child(
            row()
                .w_full()
                .gap(14.0)
                .child(list)
                .child(detail),
        );
    }

    row().w_full().child(card)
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
    let pane = match s.tool_tab {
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
    let body = if s.tool_tab == 1 || s.tool_tab == 2 || s.tool_tab == 6 || s.tool_tab == 7 {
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
            .pb(8.0)
            .child(pane)
    };
    col()
        .key("toolbox-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .gradient(crate::theme::tok::bg_top(), crate::theme::tok::bg_bottom())
        .px(26.0)
        .pt(22.0)
        .pb(26.0)
        .child(head(k))
        .child(tab_bar(s, k))
        .child(body)
}
