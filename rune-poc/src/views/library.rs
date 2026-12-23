//! MOD 库页面：工具栏、网格/列表、详情面板。

use std::borrow::Cow;

use rune::{
    Color, El, GrowthSpec, ScrollSpec, SurfaceFit, TextEdit, TextStyle, col, el, hex, row, text,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, SegmentedControl, Switch, TextInput};

use crate::icons::SEARCH;
use crate::theme::{chip, fmt_size, initial_of, neutral_chip};
use crate::{App, CELL_H, CELL_W, COVER_H, LIST_PITCH, LIST_ROW_H};

fn header(s: &App, k: &Kit) -> El {
    let c = &k.c;
    col()
        .key("header")
        .w_full()
        .fill(c.layer_01)
        .px(20.0)
        .pt(14.0)
        .pb(12.0)
        .gap(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(16.0)
                .child(
                    row()
                        .center_y()
                        .gap(10.0)
                        .child(
                            row()
                                .size(28.0, 28.0)
                                .radius(8.0)
                                .fill(c.bg_accent)
                                .center()
                                .child(
                                    text("S")
                                        .font(TextStyle::new(15.0, 700.0))
                                        .color(Color::WHITE),
                                ),
                        )
                        .child(
                            text("SafeRoom")
                                .font(TextStyle::new(19.0, 650.0))
                                .color(c.text_base),
                        )
                        .child(
                            text(format!("{} 个 MOD", s.mods.len()))
                                .font(k.ty.caption())
                                .color(c.text_faint),
                        ),
                )
                .child(
                    row()
                        .center_y()
                        .gap(10.0)
                        .child(
                            TextInput::new(&s.query)
                                .placeholder("搜索标题、作者、标签…")
                                .leading_icon(&SEARCH)
                                .width(Some(360.0))
                                .large()
                                .clear_button()
                                .on_edit(|s: &mut App| &mut s.query)
                                .on_change(|s: &mut App, _| s.recompute())
                                .on_action(|s: &mut App, _| {
                                    s.query = TextEdit::new("");
                                    s.recompute();
                                })
                                .build(k)
                                .key("search"),
                        )
                        .child(
                            SegmentedControl::new(&["网格", "列表"], Some(s.view))
                                .on_pick(|s: &mut App, i, _| s.view = i)
                                .width(Some(140.0))
                                .build(k)
                                .key("view-mode"),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(12.0)
                .child(
                    row()
                        .center_y()
                        .gap(10.0)
                        .child(
                            SegmentedControl::new(&s.filter_labels, Some(s.filter))
                                .on_pick(|s: &mut App, i, _| {
                                    s.filter = i;
                                    s.recompute();
                                })
                                .fit()
                                .build(k)
                                .key("filter"),
                        )
                        .child(
                            SegmentedControl::new(&["默认", "名称", "体积", "启用优先"], Some(s.sort))
                                .on_pick(|s: &mut App, i, _| {
                                    s.sort = i;
                                    s.recompute();
                                })
                                .fit()
                                .build(k)
                                .key("sort"),
                        ),
                )
                .child(
                    text(format!("显示 {} / {}", s.shown.len(), s.mods.len()))
                        .font(k.ty.caption())
                        .color(c.text_faint),
                ),
        )
}

fn card(s: &App, idx: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let m = &s.mods[idx];
    let selected = s.selected == Some(idx);
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 300.0));
    let mut cover = el().w_full().h(COVER_H).fill(c.layer_02);
    if let Some(im) = img {
        cover = cover.pixels_fit(im.pixels(), SurfaceFit::Fill);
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
        .child(text(author).font(k.ty.caption()).color(c.text_muted).truncate())
        .child(
            row()
                .h(20.0)
                .gap(5.0)
                .children(m.content_tags.iter().take(3).map(|t| chip(t, k))),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text(fmt_size(m.size)).font(k.ty.mono).color(c.text_faint))
                .child(
                    Switch::new(m.enabled)
                        .label(m.title.clone())
                        .hide_label()
                        .on_toggle(move |s: &mut App| s.toggle(idx))
                        .build(k),
                ),
        );
    col()
        .key(format!("card-{}", m.key))
        .w_full()
        .h_full()
        .fill(c.layer_01)
        .radius(12.0)
        .border(1.0, if selected { c.bg_accent } else { c.border_base })
        .clip_rounded(12.0)
        .hover_border(c.border_strong)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| s.selected = Some(idx))
        .child(cover)
        .child(body)
}

fn list_row(s: &App, idx: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let m = &s.mods[idx];
    let selected = s.selected == Some(idx);
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 96.0));
    let mut thumb = el()
        .w(72.0)
        .h(40.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(c.layer_02);
    if let Some(im) = img {
        thumb = thumb.pixels_fit(im.pixels(), SurfaceFit::Fill);
    } else {
        thumb = thumb.center().child(
            text(initial_of(&m.title))
                .font(TextStyle::new(16.0, 650.0))
                .color(c.text_faint),
        );
    }
    let author = if m.author.is_empty() {
        format!("#{}", m.workshop_id)
    } else {
        m.author.clone()
    };
    row()
        .key(format!("row-{}", m.key))
        .w_full()
        .h(LIST_ROW_H)
        .fill(c.layer_01)
        .radius(10.0)
        .border(1.0, if selected { c.bg_accent } else { c.border_base })
        .hover_border(c.border_strong)
        .px(10.0)
        .gap(12.0)
        .center_y()
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut App| s.selected = Some(idx))
        .child(thumb)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(m.title.clone())
                        .font(k.ty.ui_medium)
                        .color(c.text_base)
                        .truncate(),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(author)
                                .font(k.ty.caption())
                                .color(c.text_muted)
                                .truncate(),
                        )
                        .children(m.content_tags.iter().take(3).map(|t| chip(t, k))),
                ),
        )
        .child(text(fmt_size(m.size)).font(k.ty.mono).color(c.text_faint))
        .child(
            Switch::new(m.enabled)
                .label(m.title.clone())
                .hide_label()
                .on_toggle(move |s: &mut App| s.toggle(idx))
                .build(k),
        )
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
        .px(20.0)
        .py(16.0);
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
    if s.view == 0 {
        scroll.child(
            col()
                .key("grid")
                .w_full()
                .gap(14.0)
                .virtual_grid(
                    s.shown.len(),
                    (CELL_W, CELL_H),
                    |s: &App, i| Cow::Borrowed(s.mods[s.shown[i]].key.as_str()),
                    |s: &App, i| card(s, s.shown[i]),
                ),
        )
    } else {
        scroll.child(
            col()
                .key("rows")
                .w_full()
                .growth(GrowthSpec::default())
                .virtual_rows(
                    s.shown.len(),
                    LIST_PITCH,
                    |s: &App, i| Cow::Borrowed(s.mods[s.shown[i]].key.as_str()),
                    |s: &App, i| list_row(s, s.shown[i]),
                ),
        )
    }
}

fn detail(s: &App, idx: usize, k: &Kit) -> El {
    let c = &k.c;
    let m = &s.mods[idx];
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 700.0));
    let mut cover = el()
        .w_full()
        .h(196.0)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(c.layer_02);
    if let Some(im) = img {
        cover = cover.pixels_fit(im.pixels(), SurfaceFit::Fill);
    }
    let author = if m.author.is_empty() {
        "未知作者".to_owned()
    } else {
        m.author.clone()
    };
    let meta = format!("{} · {}", author, fmt_size(m.size));
    let wid = if m.workshop_id.is_empty() {
        String::new()
    } else {
        format!("工坊 #{}", m.workshop_id)
    };
    let content_tags: Vec<El> = m.content_tags.iter().map(|t| chip(t, k)).collect();
    let official: Vec<El> = m.tags.iter().take(10).map(|t| neutral_chip(t, k)).collect();
    let desc = if m.desc.trim().is_empty() {
        "暂无简介".to_owned()
    } else {
        m.desc.trim().to_owned()
    };
    col()
        .key("detail")
        .w(380.0)
        .h_full()
        .fill(c.layer_01)
        .border_sides([0.0, 0.0, 0.0, 1.0], c.border_base)
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text("MOD 详情")
                        .font(k.ty.ui_medium)
                        .color(c.text_base),
                )
                .child(
                    Button::new("关闭")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut App| s.selected = None)
                        .build(k)
                        .key("detail-close"),
                ),
        )
        .child(
            col()
                .key("detail-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .gap(10.0)
                .pb(8.0)
                .child(cover)
                .child(
                    text(m.title.clone())
                        .font(TextStyle::new(16.0, 650.0))
                        .color(c.text_base)
                        .wrap(),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text(meta).font(k.ty.caption()).color(c.text_muted))
                        .child(text(wid).font(k.ty.caption()).color(c.text_faint)),
                )
                .child(if content_tags.is_empty() {
                    row()
                } else {
                    row().flex_wrap().gap(6.0).children(content_tags)
                })
                .child(text(desc).font(k.ty.small).color(c.text_muted).wrap())
                .child(if official.is_empty() {
                    row()
                } else {
                    row().flex_wrap().gap(6.0).children(official)
                }),
        )
}

pub fn library_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    col()
        .key("library-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(c.page)
        .child(header(s, k))
        .child(
            row()
                .key("body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(content(s, k))
                .children(s.selected.map(|idx| detail(s, idx, k))),
        )
}
