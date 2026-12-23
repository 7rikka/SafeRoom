//! MOD 库页面：工具栏、网格/列表、详情面板。

use std::borrow::Cow;

use rune::{
    Color, El, GrowthSpec, ScrollSpec, SurfaceFit, TextEdit, TextStyle, col, el, hex, row, text,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, SegmentedControl, Switch, TextInput};
use rune::{Icon, Tx, icon};

use crate::icons::{
    ARROW_DOWN, ARROW_UP, CHECK, CHEVRON_RIGHT, CONFLICT, FOLDER, GRID, LAYERS, LISTS, LIST,
    PACKAGE, PENCIL, PLAY, REFRESH, SEARCH, SHIELD, SWAP, TRASH, UPDATE, X,
};
use crate::theme::{BtnKind, button, chip, fmt_size, icon_button, initial_of, neutral_chip};
use crate::{App, CELL_H, CELL_W, COVER_H, LIST_PITCH, LIST_ROW_H};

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
                                .font(TextStyle::new(21.0, 650.0).tracking(0.4))
                                .color(c.text_base),
                        )
                        .child(
                            row()
                                .px(7.0)
                                .py(2.0)
                                .radius(5.0)
                                .fill(hex("#16191f").unwrap().alpha(0.045))
                                .border(1.0, c.border_base)
                                .child(
                                    text(if is_game { "游戏库" } else { "自建库" })
                                        .font(TextStyle::new(10.0, 600.0).tracking(0.6))
                                        .color(c.text_muted),
                                ),
                        ),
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
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    row()
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(8.0)
        .fill(if on {
            hex("#c62f24").unwrap().alpha(0.08)
        } else {
            hex("#f7f8fa").unwrap()
        })
        .border(
            1.0,
            if on {
                hex("#c62f24").unwrap().alpha(0.3)
            } else {
                c.border_base
            },
        )
        .hover_fill(hex("#ebedf2").unwrap())
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(icon(ic, 13.0).color(if on { c.text_accent } else { c.text_muted }))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.5, 500.0))
                .color(c.text_base),
        )
}

fn toolbar(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let selected = s.picked.len();
    let view_btn = |idx: usize, ic: &'static Icon, label: &str| -> El {
        let active = s.view == idx;
        row()
            .size(28.0, 28.0)
            .radius(7.0)
            .center()
            .fill(if active { Color::WHITE } else { Color::TRANSPARENT })
            .border(
                1.0,
                if active {
                    hex("#c62f24").unwrap().alpha(0.3)
                } else {
                    Color::TRANSPARENT
                },
            )
            .cursor(rune::Cursor::Pointer)
            .label(label.to_owned())
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.view = idx;
                if idx != 1 {
                    s.order_editing = false;
                }
            })
            .child(icon(ic, 15.0).color(if active { c.text_accent } else { c.text_muted }))
    };
    row()
        .key("lib-toolbar")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .mb(12.0)
        .child(
            TextInput::new(&s.query)
                .placeholder("搜索标题、作者、标签、工坊 ID…")
                .leading_icon(&SEARCH)
                .width(Some(320.0))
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
            SegmentedControl::new(&["默认排序", "按名称", "按体积", "按优先级"], Some(s.sort))
                .on_pick(|s: &mut App, i, _| {
                    s.sort = i;
                    if i != 3 {
                        s.order_editing = false;
                    }
                    s.recompute();
                })
                .fit()
                .build(k)
                .key("sort"),
        )
        .child(tool_button(k, "加载顺序", &SWAP, s.order_editing, |s: &mut App, _tx: &mut Tx| {
            if s.order_editing {
                s.order_editing = false;
            } else {
                s.order_editing = true;
                s.sort = 4;
                s.view = 1;
                s.recompute();
                s.toast_info("上下箭头调整加载顺序，靠上的先加载");
            }
        }))
        .child(tool_button(k, "检查更新", &UPDATE, selected > 0, |_s, _tx| {}))
        .child(tool_button(k, "校验", &CHECK, selected > 0, |_s, _tx| {}))
        .child(tool_button(k, "质检", &SHIELD, selected > 0, |_s, _tx| {}))
        .child(tool_button(k, "新建合集", &PACKAGE, false, |s: &mut App, _tx: &mut Tx| {
            s.open_new_group_prompt();
        }))
        .child(tool_button(k, "清单", &LISTS, false, |_s, _tx| {}))
        .child(tool_button(k, "冲突检测", &CONFLICT, selected > 0, |_s, _tx| {}))
        .child(tool_button(k, "删除选中", &TRASH, selected > 0, |s: &mut App, _tx: &mut Tx| {
            if s.picked.is_empty() {
                return;
            }
            let idxs = s.picked_indices();
            let files: Vec<String> = idxs.iter().map(|&i| s.mods[i].key.clone()).collect();
            s.open_delete_confirm(files, false);
        }))
        .child(tool_button(
            k,
            if selected > 0 { "启用选中" } else { "全部启用" },
            &CHECK,
            selected > 0,
            |s: &mut App, _tx: &mut Tx| {
                if s.picked.is_empty() {
                    s.set_all_enabled(true);
                } else {
                    s.set_picked_enabled(true);
                }
            },
        ))
        .child(tool_button(
            k,
            if selected > 0 { "禁用选中" } else { "全部禁用" },
            &X,
            selected > 0,
            |s: &mut App, _tx: &mut Tx| {
                if s.picked.is_empty() {
                    s.set_all_enabled(false);
                } else {
                    s.set_picked_enabled(false);
                }
            },
        ))
        .child(
            row()
                .w(0.0)
                .grow(1.0),
        )
        .child(
            row()
                .h(34.0)
                .px(3.0)
                .gap(2.0)
                .center_y()
                .radius(9.0)
                .fill(hex("#16191f").unwrap().alpha(0.045))
                .border(1.0, c.border_base)
                .child(view_btn(0, &GRID, "网格"))
                .child(view_btn(1, &LIST, "列表")),
        )
}

fn card(s: &App, idx: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let m = &s.mods[idx];
    let selected = s.selected == Some(idx);
    let picked = s.is_picked(idx);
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
            color: hex("#c62f24").unwrap().alpha(0.22),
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
            if md.ctrl || md.cmd || md.shift {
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
                    .fill(hex("#c62f24").unwrap())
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
    let selected = s.selected == Some(idx);
    let picked = s.is_picked(idx);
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
    let mut row_el = row()
        .key(format!("row-{}", m.key))
        .w_full()
        .h(LIST_ROW_H)
        .fill(c.layer_01)
        .radius(10.0)
        .border(1.0, if selected || picked { c.bg_accent } else { c.border_base });
    if picked {
        row_el = row_el.box_shadow(rune::Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 2.0,
            color: hex("#c62f24").unwrap().alpha(0.22),
            inset: false,
        });
    }
    row_el
        .hover_border(c.border_strong)
        .px(10.0)
        .gap(12.0)
        .center_y()
        .cursor(rune::Cursor::Pointer)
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
        })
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
        .child(if s.order_editing {
            row()
                .gap(3.0)
                .center_y()
                .child(
                    text(format!("{}", idx + 1))
                        .font(TextStyle::new(11.5, 600.0))
                        .color(c.text_muted)
                        .w(20.0),
                )
                .child(rank_btn(&ARROW_UP, idx == 0, move |s: &mut App, _tx: &mut Tx| {
                    s.move_mod(idx, -1)
                }))
                .child(rank_btn(
                    &ARROW_DOWN,
                    idx + 1 >= s.mods.len(),
                    move |s: &mut App, _tx: &mut Tx| s.move_mod(idx, 1),
                ))
        } else if s.sort == 4 {
            row().child(
                text(format!("#{}", idx + 1))
                    .font(k.ty.caption())
                    .color(c.text_faint),
            )
        } else {
            row()
        })
        .child(text(fmt_size(m.size)).font(k.ty.mono).color(c.text_faint))
        .child(
            Switch::new(m.enabled)
                .label(m.title.clone())
                .hide_label()
                .on_toggle(move |s: &mut App| s.toggle(idx))
                .build(k),
        )
        .children(if picked {
            Some(
                el()
                    .key("pick-mark")
                    .pin(Some(6.0), Some(6.0), None, None)
                    .size(18.0, 18.0)
                    .radius(5.0)
                    .fill(hex("#c62f24").unwrap())
                    .center()
                    .child(icon(&CHECK, 11.0).color(Color::WHITE)),
            )
        } else {
            None
        })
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
        .fill(hex("#f7f8fa").unwrap())
        .border(1.0, hex("#e3e6ec").unwrap())
        .child(icon(ic, 12.0).color(hex("#5b6472").unwrap()));
    if disabled {
        b = b.opacity(0.35);
    } else {
        b = b
            .cursor(rune::Cursor::Pointer)
            .hover_border(hex("#c62f24").unwrap().alpha(0.4))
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

fn group_card(s: &App, gi: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let g = &s.groups[gi];
    let members = group_member_indices(s, gi);
    let all_on = !members.is_empty() && members.iter().all(|&i| s.mods[i].enabled);
    let expanded = s.expanded_groups.contains(&g.id);
    let img = group_cover(s, &members);
    let mut cover = el().w_full().h(COVER_H).fill(c.layer_02);
    if let Some(im) = img {
        cover = cover.pixels_fit(im.pixels(), SurfaceFit::Fill);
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
        .border(1.0, hex("#c62f24").unwrap().alpha(0.35))
        .clip_rounded(12.0)
        .hover_border(hex("#c62f24").unwrap().alpha(0.6))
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
                        .child(icon(&PACKAGE, 14.0).color(hex("#ac261c").unwrap()))
                        .child(
                            text(g.name.clone())
                                .font(k.ty.ui_medium)
                                .color(c.text_base)
                                .truncate(),
                        ),
                )
                .child(
                    text(format!("合集 · {} 个 MOD", members.len()))
                        .font(k.ty.caption())
                        .color(c.text_muted),
                )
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
                            Switch::new(all_on)
                                .label(g.name.clone())
                                .hide_label()
                                .on_toggle(move |s: &mut App| s.set_group_enabled(gi, !all_on))
                                .build(k),
                        ),
                ),
        )
}

fn group_row(s: &App, gi: usize) -> El {
    let k = &s.kit;
    let c = &k.c;
    let g = &s.groups[gi];
    let members = group_member_indices(s, gi);
    let all_on = !members.is_empty() && members.iter().all(|&i| s.mods[i].enabled);
    let expanded = s.expanded_groups.contains(&g.id);
    let img = group_cover(s, &members);
    let mut thumb = el()
        .w(72.0)
        .h(40.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(c.layer_02);
    if let Some(im) = img {
        thumb = thumb.pixels_fit(im.pixels(), SurfaceFit::Fill);
    } else {
        thumb = thumb.center().child(icon(&PACKAGE, 18.0).color(c.text_faint));
    }
    let gid = g.id.clone();
    row()
        .key(format!("group-row-{}", g.id))
        .w_full()
        .h(LIST_ROW_H)
        .fill(c.layer_01)
        .radius(10.0)
        .border(1.0, hex("#c62f24").unwrap().alpha(0.35))
        .hover_border(hex("#c62f24").unwrap().alpha(0.6))
        .px(10.0)
        .gap(12.0)
        .center_y()
        .cursor(rune::Cursor::Pointer)
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut Tx| {
            s.open_group_menu(gi, p.x, p.y);
        })
        .on_press(move |s: &mut App, _tx: &mut Tx| s.toggle_group_expand(&gid))
        .child(thumb)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(icon(&PACKAGE, 13.0).color(hex("#ac261c").unwrap()))
                        .child(
                            text(g.name.clone())
                                .font(k.ty.ui_medium)
                                .color(c.text_base)
                                .truncate(),
                        ),
                )
                .child(
                    text(format!("合集 · {} 个 MOD", members.len()))
                        .font(k.ty.caption())
                        .color(c.text_muted),
                ),
        )
        .child(
            icon(if expanded { &ARROW_DOWN } else { &CHEVRON_RIGHT }, 14.0).color(c.text_faint),
        )
        .child(
            Switch::new(all_on)
                .label(g.name.clone())
                .hide_label()
                .on_toggle(move |s: &mut App| s.set_group_enabled(gi, !all_on))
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
        .pb(8.0);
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
                    |s: &App, i| match s.shown[i] {
                        crate::Block::Mod(mi) => Cow::Borrowed(s.mods[mi].key.as_str()),
                        crate::Block::Group(gi) => Cow::Owned(format!("grp-{}", s.groups[gi].id)),
                    },
                    |s: &App, i| match s.shown[i] {
                        crate::Block::Mod(mi) => card(s, mi),
                        crate::Block::Group(gi) => group_card(s, gi),
                    },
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
                    |s: &App, i| match s.shown[i] {
                        crate::Block::Mod(mi) => Cow::Borrowed(s.mods[mi].key.as_str()),
                        crate::Block::Group(gi) => Cow::Owned(format!("grp-{}", s.groups[gi].id)),
                    },
                    |s: &App, i| match s.shown[i] {
                        crate::Block::Mod(mi) => list_row(s, mi),
                        crate::Block::Group(gi) => group_row(s, gi),
                    },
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
                    row()
                        .center_y()
                        .gap(4.0)
                        .child(
                            text("MOD 详情")
                                .font(k.ty.ui_medium)
                                .color(c.text_base),
                        )
                        .child(icon_button(k, &PENCIL, "重命名", move |s: &mut App, _tx| {
                            s.open_rename_mod(idx)
                        })),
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
        .gradient(hex("#fcfdfe").unwrap(), hex("#f5f7fa").unwrap())
        .px(26.0)
        .pt(22.0)
        .pb(26.0)
        .child(head(s, k))
        .child(toolbar(s, k))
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
