//! MOD 库页面：工具栏、网格/列表、详情面板。

use std::borrow::Cow;

use rune::{
    Color, El, GrowthSpec, ScrollSpec, TextEdit, TextStyle, col, el, hex, row, text,
};
use rune_kit::{Kit, TextInput};
use rune::{Icon, Tx, icon};

use crate::icons::{
    ARROW_DOWN, ARROW_UP, AUTHOR, CHECK, CHEVRON_DOWN, CHEVRON_RIGHT, CLOCK, CONFLICT, FILTER,
    FOLDER, GALLERY, GRID, INFO, LAYERS, LIST, LISTS, MINUS, PACKAGE, PENCIL, PLAY, PLUS, REFRESH,
    SEARCH, SHIELD, SWAP, TRASH, UPDATE, X,
};
use crate::theme::{BtnKind, button, chip, fmt_size, initial_of};
use crate::{App, CELL_H, CELL_W, COVER_H, LIST_PITCH, LIST_ROW_H};

// ---- 表格列宽（对齐原版 ModTable 的 --cols） ----
const COL_PICK: f32 = 22.0;
const COL_SIZE: f32 = 74.0;
const COL_TAGS: f32 = 150.0;
const COL_STATE: f32 = 102.0;
const COL_RANK: f32 = 54.0;
const COL_RANK_EDIT: f32 = 68.0;
const COL_ACT: f32 = 96.0;
const COL_GAP: f32 = 10.0;
const TABLE_PAD: f32 = 12.0;
/// 缩略图模式的格子与封面高度
const THUMB_W: f32 = 212.0;
const THUMB_H: f32 = 196.0;
const THUMB_COVER_H: f32 = 100.0;

fn accent() -> Color {
    crate::theme::tok::accent()
}
fn accent_text_c() -> Color {
    crate::theme::tok::accent_text()
}
fn faint_c() -> Color {
    crate::theme::tok::text3()
}
fn text2_c() -> Color {
    crate::theme::tok::text2()
}
fn border_c() -> Color {
    crate::theme::tok::border()
}

/// 压缩包徽章 + 安全警告（悬浮/无障碍标签里也有完整提示）
fn archive_tag(ext: &str) -> El {
    mini_tag(
        &format!("{} 压缩包", ext.to_ascii_uppercase()),
        crate::theme::tok::danger_text(),
        crate::theme::tok::danger().alpha(0.12),
        crate::theme::tok::danger().alpha(0.35),
    )
    .label(crate::archive::warning_of(ext))
}

/// 原版 `.mini` 小徽章（自定义 / 多版本 / 合集 / 无法解析 / 创意工坊 / 本地导入）
fn mini_tag(label: &str, fg: Color, bg: Color, border: Color) -> El {
    row()
        .h(15.0)
        .px(5.0)
        .center_y()
        .radius(4.0)
        .fill(bg)
        .border(1.0, border)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(9.0, 600.0).tracking(0.3))
                .color(fg),
        )
}

/// 粗略估算一段文字在 10px 字号下的宽度（中文按 10.5、ASCII 按 8）
fn est_text_w(label: &str) -> f32 {
    label
        .chars()
        .map(|ch| if ch.is_ascii() { 8.0 } else { 10.5 })
        .sum()
}

/// 原版 `.tag` 内容标签胶囊（固定宽度 + 省略号）；`danger` 是质检「无效」红标
fn tag_pill(label: &str, w: f32, danger: bool) -> El {
    let w = w.max(16.0);
    row()
        .h(16.4)
        .w(w)
        .px(6.0)
        .center_y()
        .radius(4.0)
        .fill(if danger {
            crate::theme::tok::danger_soft()
        } else {
            crate::theme::tok::fill()
        })
        .border(1.0, if danger {
            crate::theme::tok::danger_line()
        } else {
            border_c()
        })
        .child(
            text(label.to_owned())
                .w((w - 12.0).max(4.0))
                .font(TextStyle::new(10.0, if danger { 600.0 } else { 400.0 }))
                .color(if danger {
                    crate::theme::tok::danger_text()
                } else {
                    text2_c()
                })
                .truncate(),
        )
}

/// 标签列的内容：质检「无效」红标 + 前 2 个标签 + `+N`，放不下时按比例压缩，空时显示 `—`
fn tag_cells(tags: &[String], invalid: bool) -> Vec<El> {
    let total = tags.len();
    let show = total.min(2);
    if show == 0 && !invalid {
        return vec![text("—".to_owned())
            .font(TextStyle::new(11.0, 400.0))
            .color(faint_c())];
    }
    let more = total > 2;
    let danger_w = if invalid { 34.0 } else { 0.0 };
    let gaps = if show > 1 { 4.0 } else { 0.0 }
        + if more { 4.0 } else { 0.0 }
        + if invalid && (show > 0 || more) { 4.0 } else { 0.0 };
    let more_label = if more {
        Some(format!("+{}", total - 2))
    } else {
        None
    };
    let more_w = more_label
        .as_ref()
        .map(|l| est_text_w(l) + 12.0)
        .unwrap_or(0.0);
    let avail = (COL_TAGS - gaps - more_w - danger_w).max(24.0);
    let natural: Vec<f32> = tags.iter().take(show).map(|t| est_text_w(t) + 12.0).collect();
    let sum: f32 = natural.iter().sum();
    let scale = if sum > avail { avail / sum } else { 1.0 };
    let mut out: Vec<El> = Vec::new();
    if invalid {
        out.push(tag_pill("无效", 33.6, true));
    }
    for (i, t) in tags.iter().take(show).enumerate() {
        out.push(tag_pill(t, natural[i] * scale, false));
    }
    if let Some(l) = more_label {
        out.push(tag_pill(&l, more_w, false));
    }
    out
}

fn hsl_to_hex(h: f32, s: f32, l: f32) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = ((h % 360.0) + 360.0) % 360.0 / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", to(r1), to(g1), to(b1))
}

fn hue_of(text: &str) -> f32 {
    let mut h: u32 = 0;
    for u in text.encode_utf16() {
        h = (h.wrapping_mul(31).wrapping_add(u as u32)) % 360;
    }
    h as f32
}

/// 对齐主线 ToggleSwitch（40×22，16×16 圆钮；雾璃打开态为 90° 主色渐变 + 半透明白边与内高光）
pub(crate) fn toggle_switch(on: bool, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let t = crate::theme::cur();
    let inset_base = rune::Shadow {
        x: 0.0,
        y: 1.0,
        blur: 2.0,
        spread: 0.0,
        color: Color::BLACK.alpha(0.18),
        inset: true,
    };
    let mut track = el()
        .size(40.0, 22.0)
        .radius(999.0)
        .border(1.0, t.switch_border)
        .box_shadow(inset_base)
        .cursor(rune::Cursor::Pointer)
        .label(if on { "已启用，点击禁用" } else { "已禁用，点击启用" })
        .on_press(press);
    if on {
        if t.wuli {
            // [data-skin="wuli"] #app .toggle.on：渐变收在 padding-box，边框改为半透明白细线
            let (g1, g2) = crate::theme::accent_grad(&t);
            track = track
                .border(1.0, Color::WHITE.alpha(0.22))
                .linear_gradient(std::f32::consts::FRAC_PI_2, [(0.0, g1), (1.0, g2)])
                .box_shadow(rune::Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 0.0,
                    spread: 0.0,
                    color: Color::WHITE.alpha(0.26),
                    inset: true,
                });
        } else {
            // 留白皮肤：`--switch-on` 是纵向绿色渐变，`.toggle.on` 借 `--ok` 做边框
            let (g1, g2) = if t.dark {
                (crate::theme::c("#3ea862"), crate::theme::c("#2f8a4f"))
            } else {
                (crate::theme::c("#40b26a"), crate::theme::c("#2f9e57"))
            };
            track = track.border(1.0, t.ok).gradient(g1, g2);
        }
    } else {
        track = track.fill(t.switch_track);
    }
    let knob_shadow = if t.wuli {
        0.24
    } else if t.dark {
        0.50
    } else {
        0.28
    };
    track.child(
        el()
            .pin(Some(if on { 20.0 } else { 2.0 }), Some(2.0), None, None)
            .size(16.0, 16.0)
            .radius(999.0)
            .fill(t.switch_knob)
            .box_shadow(rune::Shadow {
                x: 0.0,
                y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: crate::theme::tok::shadow().alpha(knob_shadow),
                inset: false,
            }),
    )
}

/// 34×34 列表封面（有图用缩略图，没图按原版用标题色相渐变 + 首字母）
fn mod_cover(m: &crate::data::ModItem, s: &App, px: f32) -> El {
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), px));
    let hue = hue_of(&m.title);
    let top = hex(&hsl_to_hex(hue, 0.38, 0.84)).unwrap();
    let mid = hex(&hsl_to_hex(hue + 30.0, 0.30, 0.94)).unwrap();
    let mut cover = el()
        .w(34.0)
        .h(34.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .gradient(top, mid);
    if let Some(im) = img {
        cover = cover.pixels_fit(im.pixels(), crate::theme::cover_fit(s.set_fit[2]));
    } else {
        cover = cover.center().child(
            text(initial_of(&m.title))
                .font(TextStyle::new(13.0, 700.0))
                .color(crate::theme::tok::text().alpha(0.32)),
        );
    }
    cover
}

/// 原版 `.pick-box` 复选框（14×14）
fn pick_box(checked: bool, partial: bool) -> El {
    if checked {
        el()
            .size(14.0, 14.0)
            .radius(3.0)
            .fill(accent())
            .border(1.0, accent())
            .center()
            .child(icon(&CHECK, 10.0).color(Color::WHITE))
    } else if partial {
        el()
            .size(14.0, 14.0)
            .radius(3.0)
            .fill(accent().alpha(0.14))
            .border(1.0, accent())
            .center()
            .child(icon(&MINUS, 10.0).color(accent_text_c()))
    } else {
        el()
            .size(14.0, 14.0)
            .radius(3.0)
            .fill(crate::theme::tok::panel())
            .border(1.0, crate::theme::tok::border_strong())
    }
}

/// 表格里的一格复选框（22 宽的选择列）
fn pick_cell(
    checked: bool,
    partial: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    row()
        .w(COL_PICK)
        .h(24.0)
        .center_y()
        .justify_center()
        .cursor(rune::Cursor::Pointer)
        .on_press(press)
        .child(pick_box(checked, partial))
}

/// 行内操作按钮（重命名 / 详情 / 删除，默认隐藏，悬停行才显形）
fn row_icon_btn(
    ic: &'static Icon,
    title: &str,
    danger: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let fg = if danger {
        crate::theme::tok::accent_text()
    } else {
        faint_c()
    };
    let hover = if danger {
        crate::theme::tok::danger().alpha(0.09)
    } else {
        crate::theme::tok::accent().alpha(0.08)
    };
    row()
        .size(28.0, 28.0)
        .center()
        .radius(6.0)
        .cursor(rune::Cursor::Pointer)
        .label(title.to_owned())
        .hover_fill(hover)
        .on_press(press)
        .child(icon(ic, 15.0).color(fg))
}

/// 合集行操作按钮（常显：展开 / 重命名 / 解散）
fn group_icon_btn(
    ic: &'static Icon,
    title: &str,
    danger: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let fg = if danger {
        crate::theme::tok::accent_text()
    } else {
        faint_c()
    };
    let hover = if danger {
        crate::theme::tok::danger().alpha(0.09)
    } else {
        crate::theme::tok::text().alpha(0.06)
    };
    row()
        .size(26.0, 26.0)
        .center()
        .radius(6.0)
        .cursor(rune::Cursor::Pointer)
        .label(title.to_owned())
        .hover_fill(hover)
        .on_press(press)
        .child(icon(ic, 14.0).color(fg))
}

fn head(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let lib = s.settings.active_library();
    let lib_name = lib
        .map(|l| l.name.clone())
        .unwrap_or_else(|| "MOD 库".to_owned());
    let is_game = lib.map(|l| l.kind == "game").unwrap_or(false);
    let total_size: u64 = s.mods.iter().map(|m| m.size).sum();
    let total = s.mods.iter().filter(|m| !m.archived).count();
    let mut sub = format!("共 {} 个 Mod · 占用 {}", total, fmt_size(total_size));
    if let Some(ms) = s.scan_elapsed_ms {
        sub.push_str(&format!(" · 扫描耗时 {ms} ms"));
    }
    if let Some(at) = s.settings.last_scan_at {
        sub.push_str(&format!(" · 上次扫描 {}", crate::data::format_relative(Some(at))));
    }
    row()
        .key("lib-head")
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .mb(16.0)
        .child(
            col()
                .gap(3.0)
                .min_w(0.0)
                .child(
                    row()
                        .center_y()
                        .gap(9.0)
                        .child(
                            text(lib_name)
                                .font(TextStyle::new(22.0, 700.0).tracking(-0.2))
                                .color(c.text_base),
                        )
                        .children(if lib.is_some() {
                            Some(
                                row()
                                    .px(7.0)
                                    .py(2.0)
                                    .radius(5.0)
                                    .fill(if is_game {
                                        crate::theme::tok::accent_soft()
                                    } else {
                                        accent().alpha(0.06)
                                    })
                                    .border(1.0, c.border_base)
                                    .child(
                                        text(if is_game { "游戏库" } else { "自建库" })
                                            .font(TextStyle::new(10.0, 600.0).tracking(0.6))
                                            .color(if is_game {
                                                accent_text_c()
                                            } else {
                                                c.text_muted
                                            }),
                                    ),
                            )
                        } else {
                            None
                        }),
                )
                .child(
                    text(sub)
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint)
                        .truncate(),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(button(
                    k,
                    "启动游戏",
                    Some(&PLAY),
                    BtnKind::Ghost,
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
                    "打开库目录",
                    Some(&FOLDER),
                    BtnKind::Ghost,
                    false,
                    |s: &mut App, tx: &mut Tx| {
                        if let Some(lib) = s.settings.active_library() {
                            let _ = tx.open_path(lib.path.clone());
                        }
                    },
                ))
                .child(button(
                    k,
                    "打开 Addons",
                    Some(&LAYERS),
                    BtnKind::Ghost,
                    false,
                    |s: &mut App, tx: &mut Tx| {
                        if let Some(dir) = s.settings.game_dir() {
                            let _ = tx.open_path(
                                std::path::Path::new(&dir).join("left4dead2").join("addons"),
                            );
                        }
                    },
                ))
                .child(button(
                    k,
                    if s.scanning { "扫描中…" } else { "重新扫描" },
                    Some(&REFRESH),
                    BtnKind::Primary,
                    false,
                    |s: &mut App, _tx: &mut Tx| s.start_scan(),
                )),
        )
}

fn tool_button(
    k: &Kit,
    label: &str,
    ic: &'static Icon,
    on: bool,
    disabled: bool,
    danger_on: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    // 主线雾璃皮肤 `[data-skin=wuli] .view > .toolbar .btn` 把背景/描边统一锁在
    // --glass-btn / --glass-line，普通 `.on` 不改底色；「删除选中」`.del-many.on`
    // 只把文字改 --danger-text（留白皮肤还会叠 --danger-soft / --danger-line）。
    use crate::theme::tok;
    let wuli = tok::wuli();
    let (fill, border, fg, icfg, hover_fill, hover_border) = if danger_on && !on {
        (
            tok::glass_btn(),
            tok::glass_line(),
            text2_c(),
            faint_c(),
            tok::glass_btn_hover(),
            if wuli { tok::accent_line() } else { k.c.border_strong },
        )
    } else if danger_on && on {
        let fg = tok::danger_text();
        if wuli {
            (
                tok::glass_btn(),
                tok::glass_line(),
                fg,
                fg,
                tok::glass_btn_hover(),
                tok::accent_line(),
            )
        } else {
            (
                tok::danger_soft(),
                tok::danger_line(),
                fg,
                fg,
                tok::danger_soft(),
                tok::danger_line(),
            )
        }
    } else {
        (
            tok::glass_btn(),
            tok::glass_line(),
            tok::text(),
            faint_c(),
            tok::glass_btn_hover(),
            if wuli { tok::accent_line() } else { k.c.border_strong },
        )
    };
    let mut b = row()
        .h(28.0)
        .px(10.0)
        .gap(5.0)
        .center_y()
        .radius(11.0)
        .fill(fill)
        .border(1.0, border)
        .label(label.to_owned())
        .child(icon(ic, 13.0).color(icfg))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 500.0))
                .color(fg),
        );
    if disabled {
        b = b.opacity(0.45);
    } else {
        b = b
            .hover_fill(hover_fill)
            .hover_border(hover_border)
            .cursor(rune::Cursor::Pointer)
            .on_press(press);
    }
    b
}

/// 工具栏「加载顺序」：主线 `.prio-btn`，未选时灰字，开启时主色软底 + 主色描边
fn prio_tool_button(
    _k: &Kit,
    on: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    use crate::theme::tok;
    let (fill, border, fg, icfg, hover_fill) = if on {
        (
            tok::accent_soft(),
            tok::accent_line(),
            tok::accent_text(),
            tok::accent_text(),
            tok::accent_soft(),
        )
    } else {
        (
            tok::glass_btn(),
            tok::glass_line(),
            text2_c(),
            faint_c(),
            tok::glass_btn_hover(),
        )
    };
    row()
        .h(28.0)
        .px(10.0)
        .gap(5.0)
        .center_y()
        .radius(11.0)
        .fill(fill)
        .border(1.0, border)
        .hover_fill(hover_fill)
        .cursor(rune::Cursor::Pointer)
        .label("加载顺序".to_owned())
        .child(icon(&SWAP, 13.0).color(icfg))
        .child(
            text("加载顺序".to_owned())
                .font(TextStyle::new(12.5, 500.0))
                .color(fg),
        )
        .on_press(press)
}

/// 工具栏「标签」按钮：点开筛选弹层；选中标签时高亮并显示数量徽章
fn tag_button(k: &Kit, s: &App) -> El {
    let n = s.tag_sel.len();
    let mut b = tool_button(
        k,
        "标签",
        &FILTER,
        n > 0 || s.tag_open,
        false,
        false,
        |s: &mut App, _tx: &mut Tx| {
            s.tag_open = !s.tag_open;
            if s.tag_open {
                s.tag_kw = TextEdit::new("");
            }
        },
    )
    .on_layout_tx(|s: &mut App, r: [f32; 4], _tx: &mut Tx| {
        s.tag_rect = r;
    });
    if n > 0 {
        b = b.child(
            row()
                .h(16.0)
                .min_w(16.0)
                .px(4.0)
                .center()
                .radius(999.0)
                .fill(crate::theme::tok::accent())
                .child(
                    text(format!("{n}"))
                        .font(TextStyle::new(10.0, 600.0))
                        .color(Color::WHITE),
                ),
        );
    }
    b
}

/// 对齐主线 `.segmented`：各项按文字宽度自适应（rune-kit 的 SegmentedControl 只能等宽，
/// 会把第一行挤到「检查更新」就换行，主线能一直排到「质检」）
fn filter_seg(s: &App) -> El {
    let seg_width = |label: &str| -> f32 {
        let (name, count) = label.rsplit_once(' ').unwrap_or((label, ""));
        let name_w: f32 = name
            .chars()
            .map(|ch| if ch.is_ascii() { 6.8 } else { 12.0 })
            .sum();
        let count_w: f32 = count
            .chars()
            .map(|ch| if ch.is_ascii() { 5.8 } else { 10.5 })
            .sum();
        name_w + if count.is_empty() { 0.0 } else { 5.0 + count_w } + 18.0
    };
    let mut out = row()
        .key("filter")
        .h(31.6)
        .px(3.0)
        .gap(2.0)
        .center_y()
        .radius(11.0)
        .fill(crate::theme::tok::fill())
        .border(1.0, crate::theme::tok::glass_line());
    for (i, label) in s.filter_labels.iter().enumerate() {
        let active = s.filter == i;
        let (name, count) = label.rsplit_once(' ').unwrap_or((label.as_str(), ""));
        let mut b = row()
            .w(seg_width(label))
            .h(24.0)
            .px(9.0)
            .gap(5.0)
            .center_y()
            .radius(8.0)
            .label(label.clone())
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.filter = i;
                s.recompute();
            });
        if active {
            b = b
                .fill(crate::theme::tok::seg_active_bg())
                .box_shadow(rune::Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 3.0,
                    spread: 0.0,
                    color: crate::theme::tok::shadow().alpha(0.08),
                    inset: false,
                });
        } else {
            b = b.hover_fill(crate::theme::tok::text().alpha(0.05));
        }
        b = b.child(
            text(name.to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(if active {
                    crate::theme::tok::text()
                } else {
                    crate::theme::tok::text2()
                }),
        );
        if !count.is_empty() {
            b = b.child(
                text(count.to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(if active {
                        crate::theme::tok::accent_text()
                    } else {
                        crate::theme::tok::text3()
                    }),
            );
        }
        out = out.child(b);
    }
    out
}

fn toolbar(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let selected = s.picked.len();
    let enabled_count = s.mods.iter().filter(|m| !m.archived && m.enabled).count();
    let disabled_count = s.mods.iter().filter(|m| !m.archived && !m.enabled).count();
    // 大图 / 小卡片都算卡片模式：卡片模式下不提供勾选，批量操作只作用于单卡或整库
    let is_card_mode = s.view != 1;
    let sel = if is_card_mode { 0 } else { selected };
    let view_btn = |idx: usize, ic: &'static Icon, label: &str| -> El {
        let active = s.view == idx;
        let mut b = row()
            .size(28.0, 24.0)
            .radius(8.0)
            .center()
            .label(label.to_owned())
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.view = idx;
                s.set_view_mode = crate::mode_for_view(idx);
                if idx != 1 {
                    s.order_editing = false;
                    s.picked.clear();
                }
            })
            .child(icon(ic, 15.0).color(if active {
                accent_text_c()
            } else {
                faint_c()
            }));
        if active {
            b = b
                .fill(crate::theme::tok::seg_active_bg())
                .border(1.0, crate::theme::tok::border())
                .box_shadow(rune::Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 3.0,
                    spread: 0.0,
                    color: crate::theme::tok::shadow().alpha(0.08),
                    inset: false,
                });
        } else {
            b = b.hover_fill(crate::theme::tok::text().alpha(0.06));
        }
        b
    };
    let sort_labels = ["默认排序", "按名称", "按体积", "按安装时间", "按优先级"];
    let sort_cur = *sort_labels.get(s.sort).unwrap_or(&"默认排序");
    row()
        .key("lib-toolbar")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .px(12.0)
        .pt(10.0)
        .pb(11.0)
        .child({
            let mut search = TextInput::new(&s.query)
                .placeholder("搜索名称 / 作者 / 标签…")
                .leading_icon(&SEARCH)
                .width(Some(257.0));
            if !s.query.text.is_empty() {
                search = search.clear_button();
            }
            search
                .on_edit(|s: &mut App| &mut s.query)
                .on_change(|s: &mut App, _| s.recompute())
                .on_action(|s: &mut App, _| {
                    s.query = TextEdit::new("");
                    s.recompute();
                })
                .build(k)
                .key("search")
        })
        .child(filter_seg(s))
        .child(tag_button(k, s))
        .child(
            row()
                .key("sort")
                .h(34.0)
                .w(118.0)
                .px(12.0)
                .gap(6.0)
                .center_y()
                .justify_between()
                .radius(11.0)
                .fill(crate::theme::tok::panel())
                .border(1.0, c.border_base)
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label("排序方式")
                .on_layout_tx(|s: &mut App, r: [f32; 4], _tx: &mut Tx| {
                    s.sort_rect = r;
                })
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    let items: Vec<crate::MenuItem> = sort_labels
                        .iter()
                        .enumerate()
                        .map(|(i, l)| crate::MenuItem {
                            label: (*l).to_owned(),
                            icon: None,
                            hint: if s.sort == i { "✓".to_owned() } else { String::new() },
                            danger: false,
                            disabled: false,
                            divider: false,
                            sub: Vec::new(),
                            act: crate::MenuAct::SortPick(i),
                        })
                        .collect();
                    let r = s.sort_rect;
                    let (x, y) = if r[2] > 1.0 {
                        (r[0], r[1] + r[3] + 4.0)
                    } else {
                        (420.0, 150.0)
                    };
                    s.menu = Some(crate::MenuState {
                        x,
                        y,
                        items,
                        sub: None,
                    });
                })
                .child(
                    text(sort_cur.to_owned())
                        .font(TextStyle::new(14.0, 400.0))
                        .color(text2_c()),
                )
                .child(icon(&CHEVRON_DOWN, 14.0).color(text2_c())),
        )
        .child(prio_tool_button(
            k,
            s.order_editing,
            |s: &mut App, _tx: &mut Tx| {
                if s.order_editing {
                    s.order_editing = false;
                } else {
                    s.order_editing = true;
                    s.sort = 4;
                    s.view = 1;
                    s.set_view_mode = 0;
                    s.recompute();
                    s.toast_info("上下箭头调整加载顺序，靠上的先加载");
                }
            },
        ))
        .child(tool_button(k, "检查更新", &UPDATE, sel > 0, false, false, |s: &mut App, _tx: &mut Tx| {
            s.start_update_check();
        }))
        .child(tool_button(k, "校验", &CHECK, sel > 0, false, false, |s: &mut App, _tx: &mut Tx| {
            s.start_audit(crate::audit::JobKind::Verify);
        }))
        .child(tool_button(k, "质检", &SHIELD, sel > 0, false, false, |s: &mut App, _tx: &mut Tx| {
            s.start_audit(crate::audit::JobKind::Qc);
        }))
        .child(tool_button(
            k,
            "新建合集",
            &PACKAGE,
            false,
            false,
            false,
            |s: &mut App, _tx: &mut Tx| {
                s.open_new_group_prompt();
            },
        ))
        .child(tool_button(k, "清单", &LISTS, false, false, false, |s: &mut App, _tx: &mut Tx| {
            s.open_lists_dialog();
        }))
        .child(tool_button(k, "冲突检测", &CONFLICT, sel > 0, false, false, |s: &mut App, _tx: &mut Tx| {
            s.start_audit(crate::audit::JobKind::Conflict);
        }))
        .child(tool_button(
            k,
            "删除选中",
            &TRASH,
            sel > 0,
            is_card_mode || sel == 0,
            true,
            |s: &mut App, _tx: &mut Tx| {
                if s.view != 1 || s.picked.is_empty() {
                    return;
                }
                let idxs = s.picked_indices();
                let files: Vec<String> = idxs.iter().map(|&i| s.mods[i].key.clone()).collect();
                s.open_delete_confirm(files, false);
            },
        ))
        .child(tool_button(
            k,
            if sel > 0 { "启用选中" } else { "全部启用" },
            &CHECK,
            sel > 0,
            sel == 0 && disabled_count == 0,
            false,
            |s: &mut App, _tx: &mut Tx| {
                if s.view != 1 || s.picked.is_empty() {
                    s.set_all_enabled(true);
                } else {
                    s.set_picked_enabled(true);
                }
            },
        ))
        .child(tool_button(
            k,
            if sel > 0 { "禁用选中" } else { "全部禁用" },
            &X,
            sel > 0,
            sel == 0 && enabled_count == 0,
            false,
            |s: &mut App, _tx: &mut Tx| {
                if s.view != 1 || s.picked.is_empty() {
                    s.set_all_enabled(false);
                } else {
                    s.set_picked_enabled(false);
                }
            },
        ))
        .child(row().w(0.0).grow(1.0))
        .child(
            row()
                .h(31.6)
                .px(3.0)
                .gap(2.0)
                .center_y()
                .radius(11.0)
                .fill(crate::theme::tok::fill())
                .border(1.0, crate::theme::tok::glass_line())
                .child(view_btn(1, &LIST, "表格"))
                .child(view_btn(0, &GRID, "大图"))
                .child(view_btn(2, &GALLERY, "缩略图")),
        )
}

/// 加载顺序编辑时的提示条（对应原版 `.sub-bar`）
fn sub_bar(k: &Kit) -> El {
    let c = &k.c;
    row()
        .key("sub-bar")
        .w_full()
        .px(9.0)
        .py(6.0)
        .gap(6.0)
        .center_y()
        .radius(8.0)
        .fill(crate::theme::tok::text().alpha(0.028))
        .border(1.0, c.border_base)
        .mb(10.0)
        .child(icon(&ARROW_UP, 12.0).color(crate::theme::tok::warn_text()))
        .child(
            text("调整加载顺序：靠上的先加载，已装进游戏的那批按这个顺序写进游戏 addonlist.txt")
                .font(TextStyle::new(11.0, 400.0))
                .color(crate::theme::tok::warn_text()),
        )
        .child(row().w(0.0).grow(1.0))
        .child(button(
            k,
            "保存顺序",
            Some(&CHECK),
            BtnKind::Normal,
            true,
            |s: &mut App, _tx: &mut Tx| {
                s.sync_game_addons();
                s.toast("已保存加载顺序");
            },
        ))
}

fn card(s: &App, idx: usize, compact: bool) -> El {
    let k = &s.kit;
    let c = &k.c;
    let m = &s.mods[idx];
    let selected = s.selected == Some(idx);
    // 卡片模式禁止勾选：只有列表模式才认 picked
    let picked = s.view == 1 && s.is_picked(idx);
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 300.0));
    let mut cover = el()
        .w_full()
        .h(if compact { THUMB_COVER_H } else { COVER_H })
        .fill(c.layer_02);
    if let Some(im) = img {
        cover = cover.pixels_fit(im.pixels(), crate::theme::cover_fit(s.set_fit[1]));
    } else {
        cover = cover.center().child(
            text(initial_of(&m.title))
                .font(TextStyle::new(30.0, 650.0))
                .color(c.text_faint),
        );
    }
    let author = if m.author.is_empty() {
        format!("工坊 #{}", m.workshop_id)
    } else {
        m.author.clone()
    };
    let body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(12.0)
        .pt(10.0)
        .pb(10.0)
        .gap(4.0)
        .child(
            text(m.title.clone())
                .font(k.ty.ui_medium)
                .color(c.text_base)
                .truncate(),
        )
        .children(m.archive.as_deref().map(archive_tag))
        .child(text(author).font(k.ty.caption()).color(c.text_muted).truncate())
        .children(if compact {
            None
        } else {
            Some(
                row()
                    .h(20.0)
                    .gap(5.0)
                    .children(m.content_tags.iter().take(3).map(|t| chip(t, k))),
            )
        })
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text(fmt_size(m.size)).font(k.ty.mono).color(c.text_faint))
                .child(if let Some(ext) = m.archive.as_deref() {
                    mini_tag(
                        "仅存档",
                        crate::theme::tok::danger_text(),
                        crate::theme::tok::danger_soft(),
                        crate::theme::tok::danger_line(),
                    )
                    .label(crate::archive::warning_of(ext))
                } else {
                    toggle_switch(m.enabled, move |s: &mut App, _tx: &mut Tx| {
                        s.toggle(idx)
                    })
                }),
        );
    let mut card_el = col()
        .key(format!("card-{}", m.key))
        .w_full()
        .h_full()
        .fill(c.layer_01)
        .radius(12.0)
        .border(1.0, if selected || picked { c.bg_accent } else { c.border_base });
    if picked {
        card_el = card_el.box_shadow(rune::Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 2.0,
            color: crate::theme::tok::accent().alpha(0.22),
            inset: false,
        });
    }
    card_el
        .clip_rounded(12.0)
        .hover_border(c.border_strong)
        .cursor(rune::Cursor::Pointer)
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut Tx| {
            s.open_row_menu(idx, p.x, p.y);
        })
        .on_press(move |s: &mut App, tx: &mut Tx| {
            let md = tx.mods();
            if s.view == 1 && (md.ctrl || md.cmd || md.shift) {
                s.pick_toggle(idx);
            } else {
                s.selected = Some(idx);
            }
        })
        .child(cover)
        .child(body)
        .children(if picked {
            Some(
                el()
                    .key("pick-mark")
                    .pin(Some(7.0), Some(7.0), None, None)
                    .size(18.0, 18.0)
                    .radius(5.0)
                    .fill(crate::theme::tok::accent())
                    .center()
                    .child(icon(&CHECK, 11.0).color(Color::WHITE)),
            )
        } else {
            None
        })
}

fn list_row(s: &App, idx: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let m = &s.mods[idx];
    let picked = s.is_picked(idx);
    let selected = s.selected == Some(idx);
    let hovered = s.hover_row.as_deref() == Some(m.key.as_str());
    let hk1 = m.key.clone();
    let hk2 = m.key.clone();
    let key_lower = m.key.replace('\\', "/").to_ascii_lowercase();
    let in_group = m.group_id.is_some()
        || s.groups.iter().any(|g| {
            g.members
                .iter()
                .any(|mk| mk.replace('\\', "/").to_ascii_lowercase() == key_lower)
        });

    let cover = mod_cover(m, s, 68.0);

    let faint = faint_c();
    let dot = |has_prev: bool| -> Option<El> {
        if has_prev {
            Some(
                text("·".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(crate::theme::tok::text3().alpha(0.55)),
            )
        } else {
            None
        }
    };
    let mut badges: Vec<El> = Vec::new();
    if m.custom_title.is_some() {
        badges.push(mini_tag("自定义", accent_text_c(), accent().alpha(0.08), accent().alpha(0.3)));
    }
    if m.versions > 1 {
        badges.push(mini_tag(
            "多版本",
            text2_c(),
            crate::theme::tok::text().alpha(0.028),
            crate::theme::tok::border_strong(),
        ));
    }
    if in_group {
        badges.push(mini_tag("合集", accent(), accent().alpha(0.08), accent().alpha(0.3)));
    }
    if let Some(ext) = m.archive.as_deref() {
        badges.push(archive_tag(ext));
    }
    if !m.valid && m.archive.is_none() {
        badges.push(mini_tag(
            "无法解析",
            accent_text_c(),
            crate::theme::tok::danger().alpha(0.09),
            crate::theme::tok::danger().alpha(0.28),
        ));
    }
    if m.is_workshop {
        badges.push(mini_tag(
            "创意工坊",
            crate::theme::tok::info_text(),
            crate::theme::tok::info().alpha(0.10),
            crate::theme::tok::info().alpha(0.28),
        ));
    } else {
        badges.push(mini_tag(
            "本地导入",
            text2_c(),
            crate::theme::tok::text().alpha(0.028),
            crate::theme::tok::border_strong(),
        ));
    }

    let mut sub: Vec<El> = Vec::new();
    if !m.author.is_empty() {
        sub.push(icon(&AUTHOR, 10.0).color(faint));
        sub.push(
            text(m.author.clone())
                .font(TextStyle::new(10.5, 400.0))
                .color(faint)
                .truncate(),
        );
    }
    if let Some(ts) = m.published_at {
        if let Some(d) = dot(!sub.is_empty()) {
            sub.push(d);
        }
        sub.push(icon(&CLOCK, 10.0).color(faint));
        sub.push(
            text(crate::data::format_date(ts))
                .font(TextStyle::new(10.5, 400.0))
                .color(faint),
        );
    }
    if m.custom_title.is_some() && !m.orig_title.is_empty() {
        if let Some(d) = dot(!sub.is_empty()) {
            sub.push(d);
        }
        sub.push(
            text(format!("原名 {}", m.orig_title))
                .font(TextStyle::new(10.5, 400.0))
                .color(faint)
                .truncate(),
        );
    }

    let tags = tag_cells(&m.content_tags, m.qc_invalid);

    let mut row_el = row()
        .key(format!("row-{}", m.key))
        .w_full()
        .h(LIST_ROW_H)
        .px(TABLE_PAD)
        .gap(COL_GAP)
        .center_y()
        .fill(if picked {
            crate::theme::tok::accent_soft()
        } else {
            crate::theme::tok::panel()
        })
        .hover_fill(if picked {
            crate::theme::tok::accent_soft()
        } else {
            crate::theme::tok::panel2()
        })
        .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft())
        .cursor(rune::Cursor::Pointer)
        .on_hover_change(move |s: &mut App, inside: bool, _tx: &mut Tx| {
            if inside {
                s.hover_row = Some(hk1.clone());
            } else if s.hover_row.as_deref() == Some(hk1.as_str()) {
                s.hover_row = None;
            }
        })
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut Tx| {
            s.open_row_menu(idx, p.x, p.y);
        })
        .on_press(move |s: &mut App, tx: &mut Tx| {
            let md = tx.mods();
            if md.ctrl || md.cmd || md.shift {
                s.pick_toggle(idx);
            } else if !s.order_editing {
                s.selected = Some(idx);
            }
        });
    if !m.valid && m.archive.is_none() {
        row_el = row_el.box_shadow(rune::Shadow {
            x: 3.0,
            y: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: crate::theme::tok::danger(),
            inset: true,
        });
    }
    let _ = &hk2;
    let name_cell = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(9.0)
        .center_y()
        .child(cover)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(m.title.clone())
                        .font(TextStyle::new(12.5, 600.0))
                        .color(c.text_base)
                        .truncate(),
                )
                .child(row().gap(4.0).center_y().min_w(0.0).children(sub)),
        )
        .child(row().gap(4.0).center_y().children(badges));

    row_el
        .child(pick_cell(picked, false, move |s: &mut App, _tx: &mut Tx| {
            s.pick_toggle(idx)
        }))
        .child(name_cell)
        .child(
            text(fmt_size(m.size))
                .w(COL_SIZE)
                .font(TextStyle::new(11.5, 400.0))
                .color(text2_c()),
        )
        .child(row().w(COL_TAGS).gap(4.0).center_y().children(tags))
        .child(
            row()
                .w(COL_STATE)
                .gap(7.0)
                .center_y()
                .child(
                    text(
                        if m.archive.is_some() {
                            "仅存档"
                        } else if m.enabled {
                            "已启用"
                        } else {
                            "已禁用"
                        }
                        .to_owned(),
                    )
                    .font(TextStyle::new(10.5, 400.0))
                    .color(if m.enabled {
                        crate::theme::tok::ok_text()
                    } else {
                        faint_c()
                    }),
                )
                .child(if let Some(ext) = m.archive.as_deref() {
                    mini_tag(
                        "不可推送",
                        crate::theme::tok::danger_text(),
                        crate::theme::tok::danger_soft(),
                        crate::theme::tok::danger_line(),
                    )
                    .label(crate::archive::warning_of(ext))
                } else {
                    toggle_switch(m.enabled, move |s: &mut App, _tx: &mut Tx| {
                        s.toggle(idx)
                    })
                }),
        )
        .child(if s.order_editing {
            row()
                .w(COL_RANK_EDIT)
                .gap(3.0)
                .center_y()
                .child(
                    text(format!("{}", idx + 1))
                        .w(20.0)
                        .font(TextStyle::new(11.5, 600.0))
                        .color(text2_c()),
                )
                .child(rank_btn(&ARROW_UP, idx == 0, move |s: &mut App, _tx: &mut Tx| {
                    s.move_mod(idx, -1)
                }))
                .child(rank_btn(
                    &ARROW_DOWN,
                    idx + 1 >= s.mods.len(),
                    move |s: &mut App, _tx: &mut Tx| s.move_mod(idx, 1),
                ))
        } else {
            row().w(COL_RANK).child(
                text(format!("#{}", idx + 1))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(faint_c()),
            )
        })
        .child(
            row()
                .w(COL_ACT)
                .gap(4.0)
                .center_y()
                .justify_end()
                .opacity(if hovered || selected { 1.0 } else { 0.0 })
                .child(row_icon_btn(&PENCIL, "重命名", false, move |s: &mut App, _tx: &mut Tx| {
                    s.open_rename_mod(idx)
                }))
                .child(row_icon_btn(&INFO, "查看详情", false, move |s: &mut App, _tx: &mut Tx| {
                    s.selected = Some(idx);
                }))
                .child(row_icon_btn(&TRASH, "删除", true, move |s: &mut App, _tx: &mut Tx| {
                    let files = vec![s.mods[idx].key.clone()];
                    s.open_delete_confirm(files, false);
                })),
        )
}

fn rank_btn(
    ic: &'static Icon,
    disabled: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let mut b = row()
        .size(20.0, 20.0)
        .center()
        .radius(5.0)
        .fill(crate::theme::tok::panel2())
        .border(1.0, crate::theme::tok::border())
        .child(icon(ic, 12.0).color(crate::theme::tok::text2()));
    if disabled {
        b = b.opacity(0.35);
    } else {
        b = b
            .cursor(rune::Cursor::Pointer)
            .hover_border(crate::theme::tok::accent().alpha(0.4))
            .on_press(press);
    }
    b
}

fn group_member_indices(s: &App, gi: usize) -> Vec<usize> {
    let Some(g) = s.groups.get(gi) else {
        return Vec::new();
    };
    g.members
        .iter()
        .filter_map(|mk| {
            let k = mk.replace('\\', "/").to_ascii_lowercase();
            s.mods
                .iter()
                .position(|m| m.key.replace('\\', "/").to_ascii_lowercase() == k)
        })
        .collect()
}

fn group_cover(s: &App, members: &[usize]) -> Option<rune::Image> {
    for &mi in members {
        let m = &s.mods[mi];
        if m.cover.is_some() {
            if let Ok(mut st) = s.store.lock() {
                if let Some(im) = st.thumb(&m.key, m.cover.as_deref(), 300.0) {
                    return Some(im);
                }
            }
        }
    }
    None
}

fn group_card(s: &App, gi: usize, compact: bool) -> El {
    let k = &s.kit;
    let c = &k.c;
    let g = &s.groups[gi];
    let members = group_member_indices(s, gi);
    let all_on = !members.is_empty() && members.iter().all(|&i| s.mods[i].enabled);
    let expanded = s.expanded_groups.contains(&g.id);
    let img = group_cover(s, &members);
    let mut cover = el()
        .w_full()
        .h(if compact { THUMB_COVER_H } else { COVER_H })
        .fill(c.layer_02);
    if let Some(im) = img {
        cover = cover.pixels_fit(im.pixels(), crate::theme::cover_fit(s.set_fit[1]));
    } else {
        cover = cover.center().child(icon(&PACKAGE, 38.0).color(c.text_faint));
    }
    let gid = g.id.clone();
    col()
        .key(format!("group-{}", g.id))
        .w_full()
        .h_full()
        .fill(c.layer_01)
        .radius(12.0)
        .border(1.0, crate::theme::tok::accent().alpha(0.35))
        .clip_rounded(12.0)
        .hover_border(crate::theme::tok::accent().alpha(0.6))
        .cursor(rune::Cursor::Pointer)
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut Tx| {
            s.open_group_menu(gi, p.x, p.y);
        })
        .on_press(move |s: &mut App, _tx: &mut Tx| s.toggle_group_expand(&gid))
        .child(cover)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(12.0)
                .pt(10.0)
                .pb(10.0)
                .gap(4.0)
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(icon(&PACKAGE, 14.0).color(crate::theme::tok::accent_text()))
                        .child(
                            text(g.name.clone())
                                .font(k.ty.ui_medium)
                                .color(c.text_base)
                                .truncate(),
                        ),
                )
                .children(if compact {
                    None
                } else {
                    Some(
                        text(format!("合集 · {} 个 MOD", members.len()))
                            .font(k.ty.caption())
                            .color(c.text_muted),
                    )
                })
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .child(
                            row()
                                .gap(5.0)
                                .center_y()
                                .child(
                                    icon(
                                        if expanded { &ARROW_DOWN } else { &CHEVRON_RIGHT },
                                        13.0,
                                    )
                                    .color(c.text_faint),
                                )
                                .child(
                                    text(
                                        if expanded { "收起成员" } else { "展开成员" }.to_owned(),
                                    )
                                    .font(k.ty.caption())
                                    .color(c.text_faint),
                                ),
                        )
                        .child(
                            toggle_switch(all_on, move |s: &mut App, _tx: &mut Tx| {
                                s.set_group_enabled(gi, !all_on)
                            }),
                        ),
                ),
        )
}

fn group_row(s: &App, gi: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let g = &s.groups[gi];
    let members = group_member_indices(s, gi);
    let n = members.len();
    let enabled_count = members.iter().filter(|&&i| s.mods[i].enabled).count();
    let all_on = n > 0 && enabled_count == n;
    let expanded = s.expanded_groups.contains(&g.id);
    let total_bytes: u64 = members.iter().map(|&i| s.mods[i].size).sum();
    let ranks: Vec<usize> = members.iter().map(|&i| i + 1).collect();
    let rank_text = match (ranks.iter().min(), ranks.iter().max()) {
        (Some(a), Some(b)) if b > a => format!("#{}–{}", a, b),
        (Some(a), _) => format!("#{}", a),
        _ => "合集".to_owned(),
    };
    let first = ranks.iter().min().copied().unwrap_or(1);
    let last = ranks.iter().max().copied().unwrap_or(1);
    let gid1 = g.id.clone();
    let gid2 = g.id.clone();
    let gid3 = g.id.clone();
    let gid4 = g.id.clone();
    let member_keys: Vec<String> = members.iter().map(|&i| s.mods[i].key.clone()).collect();
    let all_picked = n > 0 && member_keys.iter().all(|mk| s.picked.contains(mk));
    let some_picked = member_keys.iter().any(|mk| s.picked.contains(mk));

    let mut union: Vec<String> = Vec::new();
    for &mi in &members {
        for t in &s.mods[mi].content_tags {
            if !union.contains(t) {
                union.push(t.clone());
            }
        }
    }
    let tags = tag_cells(&union, false);

    let (state_text, state_color) = if n == 0 {
        ("空合集", faint_c())
    } else if enabled_count == 0 {
        ("已禁用", faint_c())
    } else if all_on {
        ("已启用", crate::theme::tok::ok_text())
    } else {
        ("部分启用", crate::theme::tok::warn_text())
    };

    let faint = faint_c();
    let dot = |has_prev: bool| -> Option<El> {
        if has_prev {
            Some(
                text("·".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(crate::theme::tok::text3().alpha(0.55)),
            )
        } else {
            None
        }
    };
    let mut sub: Vec<El> = vec![text(format!("{n} 个文件"))
        .font(TextStyle::new(10.5, 400.0))
        .color(faint)];
    if total_bytes > 0 {
        if let Some(d) = dot(true) {
            sub.push(d);
        }
        sub.push(
            text(fmt_size(total_bytes))
                .font(TextStyle::new(10.5, 400.0))
                .color(faint),
        );
    }
    if g.source == "workshop" {
        if let Some(d) = dot(true) {
            sub.push(d);
        }
        sub.push(
            text("工坊合集".to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(faint),
        );
    }

    let row_el = row()
        .key(format!("group-row-{}", g.id))
        .w_full()
        .h(LIST_ROW_H)
        .px(TABLE_PAD)
        .gap(COL_GAP)
        .center_y()
        .fill(crate::theme::tok::panel2())
        .hover_fill(crate::theme::tok::panel3())
        .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft())
        .cursor(rune::Cursor::Pointer)
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut Tx| {
            s.open_group_menu(gi, p.x, p.y);
        })
        .on_press(move |s: &mut App, _tx: &mut Tx| s.toggle_group_expand(&gid1));
    row_el
        .child(pick_cell(all_picked, some_picked && !all_picked, move |s: &mut App, _tx: &mut Tx| {
            s.toggle_group_picked(gi)
        }))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(9.0)
                .center_y()
                .child(
                    el()
                        .w(34.0)
                        .h(34.0)
                        .radius(6.0)
                        .fill(accent().alpha(0.08))
                        .border(1.0, accent().alpha(0.3))
                        .center()
                        .child(icon(&PACKAGE, 16.0).color(accent())),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(g.name.clone())
                                .font(TextStyle::new(12.5, 600.0))
                                .color(c.text_base)
                                .truncate(),
                        )
                        .child(row().gap(4.0).center_y().min_w(0.0).children(sub)),
                )
                .child(mini_tag("合集", accent(), accent().alpha(0.08), accent().alpha(0.3))),
        )
        .child(
            text(fmt_size(total_bytes))
                .w(COL_SIZE)
                .font(TextStyle::new(11.5, 400.0))
                .color(text2_c()),
        )
        .child(row().w(COL_TAGS).gap(4.0).center_y().children(tags))
        .child(
            row()
                .w(COL_STATE)
                .gap(7.0)
                .center_y()
                .child(
                    text(state_text.to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(state_color),
                )
                .child(toggle_switch(all_on, move |s: &mut App, _tx: &mut Tx| {
                    s.set_group_enabled(gi, !all_on)
                })),
        )
        .child(if s.order_editing {
            row()
                .w(COL_RANK_EDIT)
                .gap(3.0)
                .center_y()
                .child(
                    text(rank_text.clone())
                        .min_w(20.0)
                        .font(TextStyle::new(11.5, 600.0))
                        .color(text2_c()),
                )
                .child(rank_btn(&ARROW_UP, first <= 1, move |s: &mut App, _tx: &mut Tx| {
                    s.move_group(gi, -1)
                }))
                .child(rank_btn(
                    &ARROW_DOWN,
                    last >= s.mods.len(),
                    move |s: &mut App, _tx: &mut Tx| s.move_group(gi, 1),
                ))
        } else {
            row().w(COL_RANK).child(
                text(rank_text.clone())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(faint_c()),
            )
        })
        .child(
            row()
                .w(COL_ACT)
                .gap(4.0)
                .center_y()
                .justify_end()
                .child(group_icon_btn(
                    if expanded { &ARROW_DOWN } else { &CHEVRON_RIGHT },
                    if expanded { "收起成员" } else { "展开成员" },
                    false,
                    move |s: &mut App, _tx: &mut Tx| s.toggle_group_expand(&gid2),
                ))
                .child(group_icon_btn(&PENCIL, "重命名合集", false, move |s: &mut App, _tx: &mut Tx| {
                    s.open_rename_group_prompt(&gid3)
                }))
                .child(group_icon_btn(&TRASH, "解散合集", true, move |s: &mut App, _tx: &mut Tx| {
                    s.open_disband_confirm(&gid4)
                })),
        )
}

fn list_head(s: &App, k: &Kit) -> El {
    let _ = k;
    let mut keys: Vec<&str> = Vec::new();
    for b in &s.shown {
        if let crate::Block::Mod(i) = b {
            keys.push(s.mods[*i].key.as_str());
        }
    }
    let all_picked =
        !keys.is_empty() && keys.iter().all(|k2| s.picked.iter().any(|p| p == k2));
    let some_picked = keys.iter().any(|k2| s.picked.iter().any(|p| p == k2));
    let hdr = |label: &str| -> El {
        text(label.to_owned())
            .font(TextStyle::new(10.5, 500.0).tracking(0.6))
            .color(text2_c())
    };
    let rank_w = if s.order_editing { COL_RANK_EDIT } else { COL_RANK };
    row()
        .w_full()
        .h(32.0)
        .px(TABLE_PAD)
        .gap(COL_GAP)
        .center_y()
        .fill(crate::theme::tok::panel2())
        .border_sides([0.0, 0.0, 1.0, 0.0], border_c())
        .child(pick_cell(all_picked, some_picked && !all_picked, |s: &mut App, _tx: &mut Tx| {
            s.toggle_all_picked()
        }))
        .child(el().grow(1.0).min_w(0.0).child(hdr("MOD 名称")))
        .child(el().w(COL_SIZE).child(hdr("体积")))
        .child(el().w(COL_TAGS).child(hdr("标签")))
        .child(el().w(COL_STATE).child(hdr("状态")))
        .child(el().w(rank_w).child(hdr("加载顺序")))
        .child(el().w(COL_ACT))
}

fn content(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let scroll = col()
        .key("scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        // 卡片网格顶部 8px 给首行投影、底部 25px 给末行投影（对齐主线 .list-body.scrolls）
        .pt(if s.view != 1 { 8.0 } else { 0.0 })
        .pb(if s.view != 1 { 25.0 } else { 8.0 });
    if s.shown.is_empty() {
        return scroll.child(
            col()
                .w_full()
                .h(320.0)
                .center()
                .gap(8.0)
                .child(
                    text("没有匹配的 MOD")
                        .font(k.ty.ui_medium)
                        .color(c.text_muted),
                )
                .child(
                    text("试试换个关键词或筛选条件")
                        .font(k.ty.caption())
                        .color(c.text_faint),
                ),
        );
    }
    if s.view != 1 {
        let compact = s.view == 2;
        let (cw, chh) = if compact {
            (THUMB_W, THUMB_H)
        } else {
            (CELL_W, CELL_H)
        };
        scroll.child(
            col()
                .key(if compact { "grid-thumb" } else { "grid" })
                .w_full()
                .gap(if compact { 10.0 } else { 14.0 })
                .virtual_grid(
                    s.shown.len(),
                    (cw, chh),
                    |s: &App, i| match s.shown[i] {
                        crate::Block::Mod(mi) => Cow::Borrowed(s.mods[mi].key.as_str()),
                        crate::Block::Group(gi) => Cow::Owned(format!("grp-{}", s.groups[gi].id)),
                    },
                    move |s: &App, i| match s.shown[i] {
                        crate::Block::Mod(mi) => card(s, mi, compact),
                        crate::Block::Group(gi) => group_card(s, gi, compact),
                    },
                ),
        )
    } else {
        col()
            .key("table")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(crate::theme::tok::glass_strong())
            .child(list_head(s, k))
            .child(
                col()
                    .key("scroll")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        col()
                            .key("rows")
                            .w_full()
                            .growth(GrowthSpec::default())
                            .virtual_rows(
                                s.shown.len(),
                                LIST_PITCH,
                                |s: &App, i| match s.shown[i] {
                                    crate::Block::Mod(mi) => {
                                        Cow::Borrowed(s.mods[mi].key.as_str())
                                    }
                                    crate::Block::Group(gi) => {
                                        Cow::Owned(format!("grp-{}", s.groups[gi].id))
                                    }
                                },
                                |s: &App, i| match s.shown[i] {
                                    crate::Block::Mod(mi) => list_row(s, mi),
                                    crate::Block::Group(gi) => group_row(s, gi),
                                },
                            ),
                    ),
            )
    }
}

/// 一个自建库都没有时的大空态（对齐原版 LibraryView `!activeLibrary` 分支）
fn no_library_empty(_s: &App, k: &Kit) -> El {
    let c = &k.c;
    col()
        .key("lib-empty")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .child(
            col()
                .w(560.0)
                .items_center()
                .gap(10.0)
                .px(34.0)
                .py(34.0)
                .radius(14.0)
                .fill(c.layer_01)
                .border(1.0, c.border_base)
                .child(
                    row()
                        .size(64.0, 64.0)
                        .center()
                        .radius(18.0)
                        .fill(crate::theme::tok::panel2())
                        .border(1.0, c.border_base)
                        .child(icon(&LAYERS, 30.0).color(c.text_faint)),
                )
                .child(
                    text("还没有 MOD 库".to_owned())
                        .font(TextStyle::new(18.0, 650.0))
                        .color(c.text_base),
                )
                .child(
                    text("新建一个库，指定任意目录来存放 MOD。游戏自带的 left4dead2/addons 不算 MOD 库 —— 那里只放游戏自己的内容，从库里「安装到游戏」时才往里建链接。".to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_muted)
                        .wrap()
                        .align(rune::Align::Center),
                )
                .child(
                    row().mt(6.0).child(button(
                        k,
                        "新建库",
                        Some(&PLUS),
                        BtnKind::Primary,
                        true,
                        |s: &mut App, _tx: &mut Tx| s.open_new_library_dialog(),
                    )),
                )
                .child(
                    text("游戏目录可以稍后再指定，不影响先建库".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                ),
        )
}

pub fn library_view(s: &App, k: &Kit) -> El {
    // 雾璃皮肤四边留白统一 25px（以右侧为准），留白皮肤维持原有间距
    let wuli = crate::theme::tok::wuli();
    if s.settings.mod_libraries().is_empty() {
        return col()
            .key("library-view")
            .w_full()
            .h_full()
            .grow(1.0)
            .min_h(0.0)
            .pl(if wuli { 25.0 } else { 24.0 })
            .pr(if wuli { 25.0 } else { 12.0 })
            .pt(if wuli { 25.0 } else { 22.0 })
            .pb(if wuli { 25.0 } else { 18.0 })
            .child(head(s, k))
            .child(no_library_empty(s, k));
    }
    col()
        .key("library-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .pl(if wuli { 25.0 } else { 24.0 })
        .pr(if wuli { 25.0 } else { 12.0 })
        .pt(if wuli { 25.0 } else { 22.0 })
        .pb(if wuli { 25.0 } else { 18.0 })
        .child(head(s, k))
        // 主线雾璃皮肤把 .toolbar 与 .list-area 拼成一张玻璃卡：
        // 上圆角归工具栏、下圆角归列表区，中间不留缝、不叠第二道边框。
        .child(
            col()
                .key("lib-card")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .radius(18.0)
                .clip_rounded(18.0)
                .fill(crate::theme::tok::panel())
                .border(1.0, border_c())
                .box_shadow(rune::Shadow {
                    x: 0.0,
                    y: 18.0,
                    blur: 44.0,
                    spread: 0.0,
                    color: crate::theme::tok::accent_deep().alpha(0.15),
                    inset: false,
                })
                .child(toolbar(s, k))
                .children(if s.order_editing {
                    Some(sub_bar(k))
                } else {
                    None
                })
                .child(content(s, k)),
        )
}

// ============================================================================
// 标签筛选弹层（对应原版 `TagFilterPopover.vue`）
// ============================================================================

struct TagPopupRow {
    raw: String,
    label: String,
    zh: String,
    count: usize,
    bare: bool,
}

struct TagPopupGroup {
    key: &'static str,
    label: &'static str,
    rows: Vec<TagPopupRow>,
    /// 命中该分类任一标签的 MOD 数（去重）
    hits: usize,
}

/// 按当前标签来源（工坊 / 内容）汇总标签、计数并归类
fn tag_groups(s: &App) -> Vec<TagPopupGroup> {
    let content = s.tag_source_content();
    let q = s.tag_kw.text.trim().to_lowercase();
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for m in s.mods.iter().filter(|m| !m.archived) {
        let list = if content { &m.content_tags } else { &m.tags };
        for t in list {
            *counts.entry(t.clone()).or_insert(0) += 1;
        }
    }
    let mut buckets: std::collections::HashMap<&'static str, Vec<TagPopupRow>> =
        std::collections::HashMap::new();
    for (raw, count) in counts {
        let zh = if content {
            raw.clone()
        } else {
            crate::tags::workshop_tag_label(&raw)
        };
        let key = crate::tags::category_key_of(&zh);
        let (bare, label) = match crate::tags::bare_subject(&zh) {
            Some(x) => (true, x.to_owned()),
            None => (false, zh.clone()),
        };
        buckets.entry(key).or_default().push(TagPopupRow {
            raw,
            label,
            zh,
            count,
            bare,
        });
    }
    let mut out: Vec<TagPopupGroup> = Vec::new();
    for (key, cat_label, _) in crate::tags::TAG_CATEGORIES {
        let Some(mut rows) = buckets.remove(key) else {
            continue;
        };
        rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
        let hit_group = !q.is_empty() && cat_label.to_lowercase().contains(&q);
        let matched: Vec<TagPopupRow> = if q.is_empty() || hit_group {
            rows
        } else {
            rows.into_iter()
                .filter(|r| {
                    r.raw.to_lowercase().contains(&q)
                        || r.label.to_lowercase().contains(&q)
                        || r.zh.to_lowercase().contains(&q)
                })
                .collect()
        };
        if matched.is_empty() {
            continue;
        }
        // 分类合计：命中任一标签的 MOD 数
        let raws: Vec<&str> = matched.iter().map(|r| r.raw.as_str()).collect();
        let mut hits = 0usize;
        for m in s.mods.iter().filter(|m| !m.archived) {
            let list = if content { &m.content_tags } else { &m.tags };
            if list.iter().any(|t| raws.iter().any(|r| *r == t.as_str())) {
                hits += 1;
            }
        }
        out.push(TagPopupGroup {
            key,
            label: cat_label,
            rows: matched,
            hits,
        });
    }
    out
}

fn tag_checkbox(checked: bool, mixed: bool) -> El {
    if checked {
        row()
            .size(14.0, 14.0)
            .center()
            .radius(4.0)
            .fill(crate::theme::tok::accent())
            .border(1.0, crate::theme::tok::accent())
            .child(icon(&CHECK, 11.0).color(Color::WHITE))
    } else if mixed {
        row()
            .size(14.0, 14.0)
            .center()
            .radius(4.0)
            .fill(crate::theme::tok::accent_soft())
            .border(1.0, crate::theme::tok::accent_line())
            .child(icon(&MINUS, 11.0).color(accent_text_c()))
    } else {
        el()
            .size(14.0, 14.0)
            .radius(4.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, crate::theme::tok::border_strong())
    }
}

/// 标签筛选弹层（挂在根节点上，坐标用工具栏「标签」按钮的矩形）
pub fn tag_popover(s: &App, k: &Kit) -> Option<El> {
    if !s.tag_open {
        return None;
    }
    const W: f32 = 296.0;
    let r = s.tag_rect;
    let mut x = if r[2] > 1.0 { r[0] } else { 360.0 };
    let mut y = if r[3] > 1.0 { r[1] + r[3] + 8.0 } else { 150.0 };
    if x + W > s.win_w - 8.0 {
        x = (s.win_w - W - 8.0).max(8.0);
    }
    y = y.min((s.win_h - 360.0).max(8.0));
    let searching = !s.tag_kw.text.trim().is_empty();
    let groups = tag_groups(s);
    let selected_count = s.tag_sel.len();

    let mut panel = col()
        .key("tag-popover")
        .w(W)
        .max_h(340.0)
        .radius(11.0)
        .clip_rounded(11.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, crate::theme::tok::border_strong())
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 12.0,
            blur: 34.0,
            spread: 0.0,
            color: crate::theme::tok::shadow().alpha(0.22),
            inset: false,
        })
        .pin(Some(x), Some(y), None, None)
        .modal::<App>(true, |s: &mut App| s.tag_open = false);

    // 顶部搜索框
    panel = panel.child(
        row()
            .w_full()
            .px(9.0)
            .py(9.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::border())
            .child(
                TextInput::new(&s.tag_kw)
                    .placeholder("搜索标签…")
                    .leading_icon(&SEARCH)
                    .width(Some(278.0))
                    .clear_button()
                    .on_edit(|s: &mut App| &mut s.tag_kw)
                    .build(k)
                    .key("tag-search"),
            ),
    );

    // 中间分组列表（可滚动）
    let mut body = col().w_full().gap(0.0).px(5.0).py(5.0);
    if groups.is_empty() {
        body = body.child(
            row()
                .w_full()
                .h(70.0)
                .center()
                .child(
                    text(if searching && !s.mods.is_empty() {
                        "没有匹配的标签".to_owned()
                    } else {
                        "这个库里还没有标签".to_owned()
                    })
                    .font(TextStyle::new(11.5, 400.0))
                    .color(faint_c()),
                ),
        );
    }
    for g in &groups {
        let collapsed = if searching {
            false
        } else if s.tag_collapsed.contains(g.key) {
            true
        } else if s.tag_expanded.contains(g.key) {
            false
        } else {
            g.rows.len() > 6
        };
        let raws: Vec<String> = g.rows.iter().map(|r| r.raw.clone()).collect();
        let picked_in_group = g
            .rows
            .iter()
            .filter(|r| s.tag_sel.iter().any(|t| t == &r.raw))
            .count();
        let all_on = picked_in_group > 0 && picked_in_group == g.rows.len();
        let mixed = picked_in_group > 0 && picked_in_group < g.rows.len();
        let gkey = g.key;
        let group_raws = raws.clone();

        // 分类头：箭头（收起/展开）+ 勾选框（整组）+ 名称 + 已选/合计 + 命中数
        let caret = row()
            .size(16.0, 16.0)
            .center()
            .radius(4.0)
            .cursor(rune::Cursor::Pointer)
            .hover_fill(crate::theme::tok::hover())
            .label(if collapsed { "展开分类" } else { "收起分类" })
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                if s.tag_collapsed.contains(gkey) {
                    s.tag_collapsed.remove(gkey);
                    s.tag_expanded.insert(gkey.to_owned());
                } else if s.tag_expanded.contains(gkey) {
                    s.tag_expanded.remove(gkey);
                    s.tag_collapsed.remove(gkey);
                    s.tag_collapsed.insert(gkey.to_owned());
                } else {
                    s.tag_collapsed.insert(gkey.to_owned());
                }
            })
            .child(
                icon(
                    if collapsed {
                        &CHEVRON_RIGHT
                    } else {
                        &ARROW_DOWN
                    },
                    12.0,
                )
                .color(faint_c()),
            );

        let gbox = row()
            .size(16.0, 16.0)
            .center()
            .cursor(rune::Cursor::Pointer)
            .radius(4.0)
            .hover_fill(crate::theme::tok::hover())
            .label(if all_on { "取消这一类" } else { "全选这一类" })
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.toggle_tag_group(&group_raws, !all_on);
            })
            .child(tag_checkbox(all_on, mixed));

        let mut head = row()
            .w_full()
            .h(26.0)
            .pl(2.0)
            .pr(6.0)
            .gap(5.0)
            .center_y()
            .radius(6.0)
            .hover_fill(crate::theme::tok::hover())
            .child(caret)
            .child(gbox)
            .child(
                text(g.label.to_owned())
                    .font(TextStyle::new(12.0, 600.0))
                    .color(crate::theme::tok::text())
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            );
        if picked_in_group > 0 {
            head = head.child(
                text(format!("{}/{}", picked_in_group, g.rows.len()))
                    .font(TextStyle::new(10.0, 500.0))
                    .color(accent_text_c()),
            );
        }
        head = head.child(
            text(format!("{}", g.hits))
                .font(TextStyle::new(10.5, 400.0))
                .color(faint_c())
                .w(26.0),
        );
        body = body.child(head);

        if !collapsed {
            let mut sub = col()
                .w_full()
                .gap(0.0)
                .pl(18.0)
                .ml(10.0)
                .border_sides([0.0, 0.0, 0.0, 1.0], crate::theme::tok::border());
            for row_ in &g.rows {
                let picked = s.tag_sel.iter().any(|t| t == &row_.raw);
                let raw = row_.raw.clone();
                let mut rr = row()
                    .w_full()
                    .h(26.0)
                    .px(7.0)
                    .gap(7.0)
                    .center_y()
                    .radius(6.0)
                    .cursor(rune::Cursor::Pointer)
                    .label(row_.label.clone())
                    .on_press(move |s: &mut App, _tx: &mut Tx| s.toggle_tag(&raw))
                    .child(tag_checkbox(picked, false))
                    .child(
                        text(row_.label.clone())
                            .font(TextStyle::new(12.0, 400.0))
                            .color(if picked {
                                accent_text_c()
                            } else {
                                text2_c()
                            })
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    );
                if !row_.bare && row_.label != row_.raw {
                    rr = rr.child(
                        text(row_.raw.clone())
                            .font(TextStyle::new(10.0, 400.0))
                            .color(faint_c()),
                    );
                }
                rr = rr.child(
                    text(format!("{}", row_.count))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(faint_c()),
                );
                if picked {
                    rr = rr.fill(crate::theme::tok::accent_soft());
                } else {
                    rr = rr.hover_fill(crate::theme::tok::hover());
                }
                sub = sub.child(rr);
            }
            body = body.child(sub);
        }
    }
    let visible_raws: Vec<String> = groups
        .iter()
        .flat_map(|g| g.rows.iter().map(|r| r.raw.clone()))
        .collect();
    panel = panel.child(
        col()
            .w_full()
            .min_h(0.0)
            .grow(1.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(body),
    );

    // 底部：已选提示 + 全选结果 / 清空
    let mut foot = row()
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(8.0)
        .center_y()
        .fill(crate::theme::tok::panel2())
        .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::border())
        .child(
            text(if selected_count > 0 {
                format!("已选 {selected_count} 个 · 命中任一即可")
            } else {
                "未筛选".to_owned()
            })
            .font(TextStyle::new(10.5, 400.0))
            .color(faint_c())
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        )
        .child(
            row()
                .cursor(rune::Cursor::Pointer)
                .label("全选结果")
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    for r in &visible_raws {
                        if !s.tag_sel.iter().any(|t| t == r) {
                            s.tag_sel.push(r.clone());
                        }
                    }
                    s.recompute();
                })
                .child(
                    text("全选结果".to_owned())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(accent_text_c()),
                ),
        );
    let mut clear = row()
        .label("清空")
        .child(
            text("清空".to_owned())
                .font(TextStyle::new(11.5, 500.0))
                .color(if selected_count > 0 {
                    accent_text_c()
                } else {
                    faint_c()
                }),
        );
    if selected_count > 0 {
        clear = clear
            .cursor(rune::Cursor::Pointer)
            .on_press(|s: &mut App, _tx: &mut Tx| s.clear_tags());
    } else {
        clear = clear.opacity(0.6);
    }
    foot = foot.child(clear);
    panel = panel.child(foot);
    Some(panel)
}
