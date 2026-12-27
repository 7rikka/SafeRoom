//! 工坊页（对应原版 `src/views/WorkshopView.vue`）：浏览工坊 / 解析链接 两个页签。

use rune::{
    Color, El, Icon, Key, KeyEvent, Link, ScrollSpec, Shadow, Span, SurfaceFit, TextEdit, TextStyle,
    Tx, col, el, hex, icon, rich, row, text,
};
use rune_kit::{Kit, TextInput};

use crate::bbcode::{self, BlockKind, InlineSpan};
use crate::data::{SettingsFile, format_relative};
use crate::dlq;
use crate::favorites;
use crate::icons::{
    ALERT, ARROW_DOWN, ARROW_UP, CHECK, CHEVRON_LEFT, CHEVRON_RIGHT, COPY, DOWNLOAD, EXTERNAL,
    GALLERY, GRID, IMAGE, INFO, LAYERS, LINK, MENU, PACKAGE, PLUS, REFRESH, SEARCH, STAR, TRASH,
    WORKSHOP, X,
};
use crate::net::{WorkshopItem};
use crate::theme::{BtnKind, button, fmt_size, neutral_chip};
use crate::App;

fn head(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let tab = s.ws_tab;
    let tab_btn = |idx: usize, ic: &'static Icon, label: &str| -> El {
        let active = tab == idx;
        let mut b = row()
            .h(30.0)
            .px(14.0)
            .gap(6.0)
            .center_y()
            .radius(6.0)
            .fill(if active { crate::theme::tok::panel() } else { rune::Color::TRANSPARENT })
            .cursor(rune::Cursor::Pointer)
            .label(label.to_owned())
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.ws_tab = idx;
                s.ws_hist_open = false;
                if idx == 0 && !s.ws_browse_loaded && !s.ws_browse_busy {
                    s.ws_browse(1);
                }
            })
            .child(
                icon(ic, 14.0).color(if active {
                    crate::theme::tok::accent_text()
                } else {
                    crate::theme::tok::text2()
                }),
            )
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(13.0, if active { 500.0 } else { 400.0 }))
                    .color(if active {
                        crate::theme::tok::accent_text()
                    } else {
                        crate::theme::tok::text2()
                    }),
            );
        if active {
            b = b.box_shadow(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: crate::theme::tok::shadow().alpha(0.08),
                inset: false,
            });
        }
        b
    };
    let sub = if tab == 0 {
        "搜索、筛选并下载工坊 MOD，点卡片查看详情"
    } else {
        "粘贴 Steam 创意工坊链接，解析后加入下载队列"
    };
    row()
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
                        .gap(12.0)
                        .child(
                            text("工坊")
                                .font(TextStyle::new(21.0, 650.0).tracking(0.4))
                                .color(c.text_base),
                        )
                        .child(
                            row()
                                .h(38.0)
                                .px(3.0)
                                .gap(0.0)
                                .center_y()
                                .radius(8.0)
                                .fill(crate::theme::tok::panel2())
                                .border(1.0, c.border_base)
                                .child(tab_btn(0, &GRID, "浏览工坊"))
                                .child(tab_btn(1, &LINK, "解析链接")),
                        ),
                )
                .child(
                    text(sub)
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    row()
                        .h(34.0)
                        .px(12.0)
                        .gap(7.0)
                        .center_y()
                        .radius(8.0)
                        .fill(crate::theme::tok::panel2())
                        .border(1.0, c.border_base)
                        .hover_fill(crate::theme::tok::panel3())
                        .cursor(rune::Cursor::Pointer)
                        .label("打开收藏列表")
                        .on_press(|s: &mut App, _tx: &mut Tx| {
                            s.fav_open = true;
                            s.fav_ensure_previews();
                        })
                        .child(icon(&STAR, 15.0).color(hex("#b8791a").unwrap()))
                        .child(
                            text("收藏列表")
                                .font(TextStyle::new(13.0, 500.0))
                                .color(c.text_base),
                        )
                        .children(if s.favorites_count > 0 {
                            Some(
                                row()
                                    .h(16.0)
                                    .min_w(16.0)
                                    .px(4.0)
                                    .radius(999.0)
                                    .fill(hex("#ffc453").unwrap().alpha(0.18))
                                    .center()
                                    .child(
                                        text(s.favorites_count.to_string())
                                            .font(TextStyle::new(10.5, 600.0))
                                            .color(hex("#b8791a").unwrap()),
                                    ),
                            )
                        } else {
                            None
                        }),
                ),
        )
}

fn hist_btn(
    ic: &'static Icon,
    label: &str,
    enabled: bool,
    k: &Kit,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let c = &k.c;
    let b = row()
        .size(24.0, 24.0)
        .radius(6.0)
        .center()
        .opacity(if enabled { 1.0 } else { 0.45 })
        .label(label.to_owned());
    if enabled {
        b.hover_fill(crate::theme::tok::text().alpha(0.05))
            .cursor(rune::Cursor::Pointer)
            .on_press(press)
            .child(icon(ic, 16.0).color(c.text_muted))
    } else {
        b.child(icon(ic, 16.0).color(c.text_muted))
    }
}

fn browse_pager(s: &App, k: &Kit, total_pages: u32) -> El {
    let c = &k.c;
    row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .flex_wrap()
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(
                    text(format!(
                        "共 {} 条 · 第 {} / {} 页",
                        s.ws_browse_total,
                        s.ws_browse_page.min(total_pages),
                        total_pages
                    ))
                    .font(TextStyle::new(11.0, 500.0))
                    .color(c.text_muted),
                )
                .child(if s.ws_browse_busy {
                    text("刷新中…".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint)
                } else {
                    row()
                }),
        )
        .child(
            row()
                .center_y()
                .gap(6.0)
                .child(button(
                    k,
                    "上一页",
                    None,
                    BtnKind::Ghost,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        let p = s.ws_browse_page.saturating_sub(1).max(1);
                        s.ws_browse(p);
                    },
                ))
                .child(button(
                    k,
                    "下一页",
                    None,
                    BtnKind::Ghost,
                    true,
                    move |s: &mut App, _tx: &mut Tx| {
                        let p = (s.ws_browse_page + 1).min(total_pages);
                        s.ws_browse(p);
                    },
                )),
        )
}

fn hue_of(text: &str) -> u32 {
    let mut h: u32 = 0;
    for u in text.encode_utf16() {
        h = (h.wrapping_mul(31).wrapping_add(u as u32)) % 360;
    }
    h
}

fn hsl_hex(h: u32, s: f32, l: f32) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h as f32 / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h % 360 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    format!(
        "#{:02x}{:02x}{:02x}",
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8
    )
}

const WS_TAG_GROUPS: [(&str, &[(&str, &str)]); 6] = [
    (
        "幸存者",
        &[
            ("Survivors", "幸存者"),
            ("Bill", "比尔"),
            ("Francis", "弗朗西斯"),
            ("Louis", "路易斯"),
            ("Zoey", "佐伊"),
            ("Coach", "教练"),
            ("Ellis", "埃利斯"),
            ("Nick", "尼克"),
            ("Rochelle", "罗谢尔"),
        ],
    ),
    (
        "感染者",
        &[
            ("Common Infected", "普通感染者"),
            ("Special Infected", "特殊感染者"),
            ("Boomer", "呕吐者"),
            ("Charger", "冲撞者"),
            ("Hunter", "猎人"),
            ("Jockey", "骑师"),
            ("Smoker", "烟鬼"),
            ("Spitter", "吐酸者"),
            ("Tank", "坦克"),
            ("Witch", "女巫"),
        ],
    ),
    (
        "游戏内容",
        &[
            ("Campaigns", "战役"),
            ("Weapons", "武器"),
            ("Items", "物品"),
            ("Sounds", "音效"),
            ("Scripts", "脚本"),
            ("UI", "界面"),
            ("Miscellaneous", "杂项"),
            ("Models", "模型"),
            ("Textures", "贴图"),
        ],
    ),
    (
        "游戏模式",
        &[
            ("Single Player", "单人"),
            ("Co-op", "合作"),
            ("Versus", "对抗"),
            ("Scavenge", "清道夫"),
            ("Survival", "生存"),
            ("Realism", "写实模式"),
            ("Realism Versus", "写实对抗"),
            ("Mutations", "突变模式"),
        ],
    ),
    (
        "武器",
        &[
            ("Grenade Launcher", "榴弹发射器"),
            ("M60", "M60 机枪"),
            ("Melee", "近战武器"),
            ("Pistol", "手枪"),
            ("Rifle", "步枪"),
            ("Shotgun", "霰弹枪"),
            ("SMG", "冲锋枪"),
            ("Sniper", "狙击枪"),
            ("Throwable", "投掷物"),
        ],
    ),
    (
        "物品",
        &[
            ("Adrenaline", "肾上腺素"),
            ("Defibrillator", "除颤器"),
            ("Medkit", "医疗包"),
            ("Pills", "止痛药"),
            ("Other", "其它"),
        ],
    ),
];

fn tag_zh(raw: &str) -> &'static str {
    for (_, tags) in WS_TAG_GROUPS.iter() {
        for (en, zh) in tags.iter() {
            if *en == raw {
                return zh;
            }
        }
    }
    "其它"
}

fn short_num(v: u64) -> String {
    if v >= 100_000_000 {
        format!("{:.1} 亿", v as f64 / 100_000_000.0)
    } else if v >= 10_000 {
        format!("{:.1} 万", v as f64 / 10_000.0)
    } else {
        v.to_string()
    }
}

fn ws_dd(
    k: &Kit,
    key: &str,
    label: &str,
    options: &[(&str, &str)],
    cur: usize,
    pick: fn(usize) -> crate::MenuAct,
) -> El {
    let c = &k.c;
    let labels: Vec<String> = options.iter().map(|(l, _)| (*l).to_owned()).collect();
    let cur_label = labels.get(cur).cloned().unwrap_or_default();
    row()
        .key(key.to_owned())
        .h(32.0)
        .w(if options.len() > 3 { 106.0 } else { 82.0 })
        .px(8.0)
        .center_y()
        .justify_between()
        .radius(8.0)
        .fill(crate::theme::tok::panel2())
        .border(1.0, c.border_base)
        .hover_border(c.border_strong)
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_layout_tx(|s: &mut App, r: [f32; 4], _tx: &mut Tx| s.ws_dd_rect = r)
        .on_press(move |s: &mut App, _tx: &mut Tx| {
            let items: Vec<crate::MenuItem> = labels
                .iter()
                .enumerate()
                .map(|(i, l)| crate::MenuItem {
                    label: l.clone(),
                    icon: None,
                    hint: if cur == i { "✓".to_owned() } else { String::new() },
                    danger: false,
                    disabled: false,
                    divider: false,
                    sub: Vec::new(),
                    act: pick(i),
                })
                .collect();
            let r = s.ws_dd_rect;
            let (x, y) = if r[2] > 1.0 {
                (r[0], r[1] + r[3] + 4.0)
            } else {
                (500.0, 180.0)
            };
            s.menu = Some(crate::MenuState {
                x,
                y,
                items,
                sub: None,
            });
        })
        .child(
            text(cur_label)
                .font(TextStyle::new(13.0, 400.0))
                .color(c.text_base),
        )
        .child(icon(&ARROW_DOWN, 12.0).color(c.text_muted))
}

fn browse_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    const SORTS: [(&str, &str); 5] = [
        ("最近更新", "recent_updated"),
        ("热门", "trend"),
        ("最新发布", "newest"),
        ("最多好评", "top_rated"),
        ("订阅最多", "most_subscribed"),
    ];
    let zh_tags = s.settings.tag_lang.as_deref().unwrap_or("zh") != "en";

    // ---- 左栏：标签筛选 ----
    let mut rail_scroll = col()
        .key("ws-tag-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .py(6.0);
    for (gi, (glabel, tags)) in WS_TAG_GROUPS.iter().enumerate() {
        let mut g = col().w_full().gap(0.0);
        if gi > 0 {
            g = g
                .mt(10.0)
                .pt(9.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_strong);
        }
        g = g.child(
            row().w_full().px(4.0).pb(4.0).child(
                text((*glabel).to_owned())
                    .font(TextStyle::new(12.0, 600.0).tracking(0.5))
                    .color(c.text_base),
            ),
        );
        for (raw, zh) in tags.iter() {
            let req = s.ws_browse_tags.iter().any(|t| t == raw);
            let exc = s.ws_browse_excl.iter().any(|t| t == raw);
            let label = if zh_tags { *zh } else { *raw };
            let raw_plus = (*raw).to_owned();
            let raw_minus = (*raw).to_owned();
            let plus = row()
                .size(17.0, 17.0)
                .center()
                .radius(4.0)
                .border(
                    1.0,
                    if req { crate::theme::tok::accent().alpha(0.3) } else { c.border_base },
                )
                .fill(if req {
                    crate::theme::tok::accent().alpha(0.08)
                } else {
                    crate::theme::tok::panel2()
                })
                .cursor(rune::Cursor::Pointer)
                .label(format!("要求 {label}"))
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    let raw = raw_plus.clone();
                    if let Some(pos) = s.ws_browse_tags.iter().position(|t| *t == raw) {
                        s.ws_browse_tags.remove(pos);
                    } else if s.ws_browse_tags.len() < 8 {
                        s.ws_browse_excl.retain(|t| *t != raw);
                        s.ws_browse_tags.push(raw);
                    }
                    if s.ws_browse_loaded && !s.ws_browse_busy {
                        s.ws_browse(1);
                    }
                })
                .child(
                    text("+".to_owned())
                        .font(TextStyle::new(12.0, if req { 700.0 } else { 400.0 }))
                        .color(if req {
                            crate::theme::tok::accent_text()
                        } else {
                            c.text_faint
                        }),
                );
            let minus = row()
                .size(17.0, 17.0)
                .center()
                .radius(4.0)
                .border(
                    1.0,
                    if exc { crate::theme::tok::danger().alpha(0.28) } else { c.border_base },
                )
                .fill(if exc {
                    crate::theme::tok::danger().alpha(0.09)
                } else {
                    crate::theme::tok::panel2()
                })
                .cursor(rune::Cursor::Pointer)
                .label(format!("排除 {label}"))
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    let raw = raw_minus.clone();
                    if let Some(pos) = s.ws_browse_excl.iter().position(|t| *t == raw) {
                        s.ws_browse_excl.remove(pos);
                    } else if s.ws_browse_excl.len() < 8 {
                        s.ws_browse_tags.retain(|t| *t != raw);
                        s.ws_browse_excl.push(raw);
                    }
                    if s.ws_browse_loaded && !s.ws_browse_busy {
                        s.ws_browse(1);
                    }
                })
                .child(
                    text("−".to_owned())
                        .font(TextStyle::new(12.0, if exc { 700.0 } else { 400.0 }))
                        .color(if exc {
                            crate::theme::tok::accent_text()
                        } else {
                            c.text_faint
                        }),
                );
            let mut item = row()
                .w_full()
                .center_y()
                .gap(3.0)
                .px(2.0)
                .py(1.0)
                .radius(6.0)
                .fill(if req {
                    crate::theme::tok::accent().alpha(0.08)
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover_fill(if req {
                    crate::theme::tok::accent().alpha(0.08)
                } else {
                    crate::theme::tok::panel2()
                })
                .child(plus)
                .child(minus)
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).px(4.0).child(
                        text(label.to_owned())
                            .font(TextStyle::new(12.5, if req { 600.0 } else { 400.0 }))
                            .color(if req {
                                crate::theme::tok::accent_text()
                            } else if exc {
                                c.text_faint
                            } else {
                                c.text_muted
                            })
                            .truncate(),
                    ),
                );
            item = item.cursor(rune::Cursor::Pointer).on_press({
                let raw = (*raw).to_owned();
                move |s: &mut App, _tx: &mut Tx| {
                    if let Some(pos) = s.ws_browse_tags.iter().position(|t| *t == raw) {
                        s.ws_browse_tags.remove(pos);
                    } else if s.ws_browse_tags.len() < 8 {
                        s.ws_browse_excl.retain(|t| *t != raw);
                        s.ws_browse_tags.push(raw.clone());
                    }
                    if s.ws_browse_loaded && !s.ws_browse_busy {
                        s.ws_browse(1);
                    }
                }
            });
            g = g.child(item);
        }
        rail_scroll = rail_scroll.child(g);
    }

    let mut rail = col()
        .key("ws-tag-rail")
        .w(184.0)
        .h_full()
        .min_h(0.0)
        .px(8.0)
        .pt(10.0)
        .pb(8.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(
            col()
                .w_full()
                .px(4.0)
                .pb(8.0)
                .gap(2.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
                .child(
                    text("标签筛选".to_owned())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(c.text_base),
                )
                .child(
                    text("＋ 要求 · − 排除，各最多 8 个".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        )
        .child(rail_scroll);
    if !s.ws_browse_tags.is_empty() || !s.ws_browse_excl.is_empty() {
        let mut foot = col()
            .w_full()
            .gap(6.0)
            .px(4.0)
            .pt(8.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base);
        let mut foot_row = row().gap(6.0).flex_wrap();
        if !s.ws_browse_tags.is_empty() {
            foot_row = foot_row.child(
                row()
                    .px(7.0)
                    .py(2.0)
                    .radius(999.0)
                    .border(1.0, c.border_base)
                    .cursor(rune::Cursor::Pointer)
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.ws_browse_tags.clear();
                        if s.ws_browse_loaded && !s.ws_browse_busy {
                            s.ws_browse(1);
                        }
                    })
                    .child(
                        text("清除筛选".to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint),
                    ),
            );
        }
        if !s.ws_browse_excl.is_empty() {
            foot_row = foot_row.child(
                row()
                    .px(7.0)
                    .py(2.0)
                    .radius(999.0)
                    .border(1.0, c.border_base)
                    .cursor(rune::Cursor::Pointer)
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.ws_browse_excl.clear();
                        if s.ws_browse_loaded && !s.ws_browse_busy {
                            s.ws_browse(1);
                        }
                    })
                    .child(
                        text("清除排除".to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint),
                    ),
            );
        }
        foot = foot.child(foot_row);
        if s.ws_browse_tags.len() > 1 {
            let on = s.ws_browse_match_all;
            foot = foot.child(
                row()
                    .center_y()
                    .gap(5.0)
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.ws_browse_match_all = !s.ws_browse_match_all;
                        if s.ws_browse_loaded && !s.ws_browse_busy {
                            s.ws_browse(1);
                        }
                    })
                    .child(
                        row()
                            .size(14.0, 14.0)
                            .radius(3.0)
                            .center()
                            .border(
                                1.0,
                                if on {
                                    crate::theme::tok::accent()
                                } else {
                                    crate::theme::tok::border_strong()
                                },
                            )
                            .fill(if on {
                                crate::theme::tok::accent()
                            } else {
                                rune::Color::WHITE
                            })
                            .children(if on {
                                Some(icon(&CHECK, 10.0).color(rune::Color::WHITE))
                            } else {
                                None
                            }),
                    )
                    .child(
                        text("全部命中".to_owned())
                            .font(TextStyle::new(12.0, 400.0))
                            .color(c.text_muted),
                    ),
            );
        }
        rail = rail.child(foot);
    }

    // ---- 右栏：筛选条 ----
    let sort_idx = s.ws_browse_sort.min(SORTS.len() - 1);
    let sort_labels: Vec<(&str, &str)> = SORTS.iter().map(|(l, _)| (*l, "")).collect();
    let type_idx = s.ws_browse_type as usize;
    let type_labels: [(&str, &str); 2] = [("物品", ""), ("合集", "")];
    let recent_disabled = !s.ws_browse_applied.is_empty();
    let recent_on = s.ws_browse_recent;

    let filters = row()
        .w_full()
        .center_y()
        .gap(10.0)
        .flex_wrap()
        .px(14.0)
        .py(12.0)
        .radius(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base)
        .child(
            TextInput::new(&s.ws_browse_kw)
                .placeholder("搜索工坊标题或简介，回车确认")
                .leading_icon(&SEARCH)
                .width(Some(520.0))
                .clear_button()
                .on_edit(|s: &mut App| &mut s.ws_browse_kw)
                .on_submit(|s: &mut App, _tx: &mut Tx| {
                    s.ws_browse_applied = s.ws_browse_kw.text.trim().to_owned();
                    if !s.ws_browse_busy {
                        s.ws_browse(1);
                    }
                })
                .build(k)
                .key("ws-browse-kw"),
        )
        .child(button(
            k,
            if s.ws_browse_busy { "搜索中…" } else { "搜索" },
            None,
            BtnKind::Primary,
            false,
            |s: &mut App, _tx: &mut Tx| {
                s.ws_browse_applied = s.ws_browse_kw.text.trim().to_owned();
                if !s.ws_browse_busy {
                    s.ws_browse(1);
                }
            },
        ))
        .child(
            row()
                .center_y()
                .gap(6.0)
                .child(
                    text("排序".to_owned())
                        .font(TextStyle::new(12.5, 400.0))
                        .color(c.text_muted),
                )
                .child(ws_dd(k, "ws-sort", "排序方式", &sort_labels, sort_idx, |i| {
                    crate::MenuAct::WsSortPick(i)
                })),
        )
        .child(
            row()
                .center_y()
                .gap(6.0)
                .child(
                    text("类型".to_owned())
                        .font(TextStyle::new(12.5, 400.0))
                        .color(c.text_muted),
                )
                .child(ws_dd(k, "ws-type", "类型", &type_labels, type_idx, |i| {
                    crate::MenuAct::WsTypePick(i)
                })),
        )
        .child({
            let mut cb = row()
                .center_y()
                .gap(5.0)
                .child(
                    row()
                        .size(14.0, 14.0)
                        .radius(3.0)
                        .center()
                        .border(
                            1.0,
                            if recent_on {
                                crate::theme::tok::accent()
                            } else {
                                crate::theme::tok::border_strong()
                            },
                        )
                        .fill(if recent_on {
                            crate::theme::tok::accent()
                        } else {
                            rune::Color::WHITE
                        })
                        .children(if recent_on {
                            Some(icon(&CHECK, 10.0).color(rune::Color::WHITE))
                        } else {
                            None
                        }),
                )
                .child(
                    text("近期活跃".to_owned())
                        .font(TextStyle::new(12.5, 400.0))
                        .color(c.text_muted),
                );
            if recent_disabled {
                cb.opacity(0.45)
            } else {
                cb.cursor(rune::Cursor::Pointer)
                    .label("只看近 7 天有投票的物品，自动按热门排序")
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.ws_browse_recent = !s.ws_browse_recent;
                        if s.ws_browse_recent {
                            s.ws_browse_sort = 1;
                        }
                        if s.ws_browse_loaded && !s.ws_browse_busy {
                            s.ws_browse(1);
                        }
                    })
            }
        })
        .child(button(
            k,
            "刷新",
            Some(&REFRESH),
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| {
                if !s.ws_browse_busy {
                    s.ws_browse(s.ws_browse_page);
                }
            },
        ));

    // ---- 结果 ----
    let total_pages = ((s.ws_browse_total + 99) / 100).max(1) as u32;
    let page = s.ws_browse_page.max(1);
    let summary_text = if s.ws_browse_busy && s.ws_browse_items.is_empty() {
        "正在加载…".to_owned()
    } else {
        format!(
            "共 {} 个{} · 第 {} / {} 页",
            s.ws_browse_total,
            if s.ws_browse_type == 1 { "合集" } else { "物品" },
            page,
            total_pages
        )
    };
    let summary = row().w_full().px(2.0).child(
        text(summary_text)
            .font(TextStyle::new(12.5, 400.0))
            .color(c.text_faint),
    );

    let mut results = col()
        .key("ws-browse-results")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .px(3.0)
        .py(13.0);

    if s.ws_browse_busy && s.ws_browse_items.is_empty() {
        let mut grid = row().w_full().gap(12.0).flex_wrap();
        for _ in 0..8 {
            grid = grid.child(
                col()
                    .w(257.0)
                    .h(265.0)
                    .radius(12.0)
                    .fill(crate::theme::tok::panel())
                    .border(1.0, c.border_base)
                    .child(el().w_full().h(145.0).fill(crate::theme::tok::panel3()))
                    .child(
                        col().w_full().gap(7.0).px(11.0).pt(10.0).child(
                            el().w(190.0).h(12.0).radius(4.0).fill(crate::theme::tok::panel3()),
                        ),
                    ),
            );
        }
        results = results.child(grid);
    } else if s.ws_browse_items.is_empty() {
        results = results.child(
            row()
                .w_full()
                .items_start()
                .gap(12.0)
                .px(18.0)
                .py(18.0)
                .child(icon(&SEARCH, 18.0).color(c.text_faint))
                .child(
                    text(if s.ws_browse_loaded {
                        "没有匹配的内容。换个关键词，或者清掉标签试试。".to_owned()
                    } else {
                        "正在加载工坊列表…".to_owned()
                    })
                    .font(TextStyle::new(13.0, 400.0))
                    .color(c.text_muted)
                    .wrap(),
                ),
        );
    } else {
        let mut grid = row().w_full().gap(12.0).flex_wrap();
        for it in &s.ws_browse_items {
            let img = s
                .store
                .lock()
                .ok()
                .and_then(|mut st| st.thumb_bytes(&format!("wsb-{}", it.id), None, 360.0));
            let hue = hue_of(&it.title);
            let initial: String = it.title.chars().take(1).collect();
            let cover_bg = if let Some(im) = img {
                el().w(257.0)
                    .h(145.0)
                    .pixels_fit(im.pixels(), crate::theme::cover_fit(s.set_fit[0]))
            } else {
                row()
                    .w(257.0)
                    .h(145.0)
                    .center()
                    .gradient(
                        hex(&hsl_hex(hue, 0.68, 0.52)).unwrap(),
                        hex(&hsl_hex((hue + 26) % 360, 0.58, 0.36)).unwrap(),
                    )
                    .child(
                        text(initial)
                            .font(TextStyle::new(30.0, 700.0))
                            .color(rune::Color::WHITE),
                    )
            };
            let is_fav = s.favorites.iter().any(|f| f.id == it.id);
            let fav_snap = favorites::FavoriteItem {
                id: it.id.clone(),
                title: it.title.clone(),
                preview_url: it.preview_url.clone().filter(|u| !u.trim().is_empty()),
                tags: it.tags.clone(),
                subscriptions: it.subscriptions,
                file_size: it.file_size,
                time_updated: it.time_updated,
                is_collection: it.is_collection,
                added_at: 0,
            };
            let star = row()
                .size(26.0, 26.0)
                .center()
                .radius(8.0)
                .fill(hex("#000000").unwrap().alpha(0.55))
                .cursor(rune::Cursor::Pointer)
                .label(if is_fav { "取消收藏" } else { "收藏" }.to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| s.fav_toggle(fav_snap.clone()))
                .child(icon(&STAR, 15.0).color(if is_fav {
                    hex("#ffc453").unwrap()
                } else {
                    rune::Color::WHITE
                }));
            let mut cover = el().w(257.0).h(145.0).child(cover_bg).child(
                star.pin(None, Some(8.0), Some(8.0), None),
            );
            if it.is_collection {
                cover = cover.child(
                    row()
                        .pin(Some(8.0), Some(8.0), None, None)
                        .px(7.0)
                        .py(1.0)
                        .radius(999.0)
                        .fill(hex("#000000").unwrap().alpha(0.62))
                        .child(
                            text("合集".to_owned())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(rune::Color::WHITE),
                        ),
                );
            }

            let mut meta_text = format!("{}", short_num(it.subscriptions));
            if it.file_size > 0 {
                meta_text.push_str(&format!(" · {}", fmt_size(it.file_size)));
            }
            if it.time_updated > 0 {
                meta_text.push_str(&format!(
                    " · {}",
                    format_relative(Some(it.time_updated * 1000))
                ));
            }
            let mut tags_row = row().w_full().gap(4.0).flex_wrap();
            for t in it.tags.iter().take(3) {
                let label = if zh_tags { tag_zh(t) } else { t.as_str() };
                tags_row = tags_row.child(neutral_chip(label, k));
            }

            let id_resolve = it.id.clone();
            let id_dl = it.id.clone();
            let is_col = it.is_collection;
            let owned = s
                .mods
                .iter()
                .any(|m| m.workshop_id == it.id);
            let action = if is_col {
                button(
                    k,
                    "查看合集",
                    Some(&LAYERS),
                    BtnKind::Normal,
                    true,
                    move |s: &mut App, tx: &mut Tx| s.ws_open_item(&id_resolve, false, tx),
                )
            } else {
                button(
                    k,
                    if owned { "重新下载" } else { "下载" },
                    Some(&DOWNLOAD),
                    BtnKind::Primary,
                    true,
                    move |s: &mut App, tx: &mut Tx| s.ws_open_item(&id_dl, true, tx),
                )
            };
            let mut body = col()
                .w_full()
                .px(11.0)
                .pt(10.0)
                .pb(11.0)
                .gap(7.0)
                .child(
                    text(it.title.clone())
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_base)
                        .truncate(),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(5.0)
                        .child(icon(&DOWNLOAD, 12.0).color(c.text_faint))
                        .child(
                            text(meta_text)
                                .font(TextStyle::new(11.5, 400.0))
                                .color(c.text_faint)
                                .truncate(),
                        ),
                );
            if !it.tags.is_empty() {
                body = body.child(tags_row);
            }
            body = body.child(row().w_full().gap(6.0).child(action));

            let card = col()
                .w(257.0)
                .radius(12.0)
                .clip_rounded(12.0)
                .fill(crate::theme::tok::panel())
                .border(1.0, c.border_base)
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label(format!("查看 #{} 的详情", it.id))
                .on_press({
                    let id = it.id.clone();
                    move |s: &mut App, tx: &mut Tx| s.ws_open_item(&id, false, tx)
                })
                .child(cover)
                .child(body);
            grid = grid.child(card);
        }
        results = results.child(grid);
    }

    let mut list_card = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, c.border_base);
    if let Some(err) = &s.ws_browse_error {
        list_card = list_card.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .fill(crate::theme::tok::danger().alpha(0.09))
                .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::danger().alpha(0.28))
                .child(icon(&ALERT, 16.0).color(crate::theme::tok::accent_text()))
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(err.clone())
                            .font(TextStyle::new(12.5, 400.0))
                            .color(crate::theme::tok::accent_text())
                            .wrap(),
                    ),
                )
                .child(button(
                    k,
                    "重试",
                    None,
                    BtnKind::Normal,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        if !s.ws_browse_busy {
                            s.ws_browse(s.ws_browse_page);
                        }
                    },
                )),
        );
    }
    list_card = list_card.child(results);
    if total_pages > 1 {
        let prev_on = page > 1 && !s.ws_browse_busy;
        let next_on = page < total_pages && !s.ws_browse_busy;
        let p = page;
        let tp = total_pages;
        list_card = list_card.child(
            row()
                .w_full()
                .center_y()
                .justify_center()
                .gap(12.0)
                .px(12.0)
                .py(10.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                .child(button(
                    k,
                    "上一页",
                    Some(&CHEVRON_LEFT),
                    BtnKind::Normal,
                    true,
                    move |s: &mut App, _tx: &mut Tx| {
                        if p > 1 && !s.ws_browse_busy {
                            s.ws_browse(p - 1);
                        }
                    },
                ))
                .child(
                    text(format!("{p} / {tp}"))
                        .font(TextStyle::new(12.5, 400.0))
                        .color(c.text_faint),
                )
                .child(button(
                    k,
                    "下一页",
                    Some(&CHEVRON_RIGHT),
                    BtnKind::Normal,
                    true,
                    move |s: &mut App, _tx: &mut Tx| {
                        if p < tp && !s.ws_browse_busy {
                            s.ws_browse(p + 1);
                        }
                    },
                )),
        );
    }

    let main_col = col()
        .w(0.0)
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .gap(12.0)
        .child(filters)
        .child(summary)
        .child(list_card);

    row()
        .key("ws-browse")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(rail)
        .child(main_col)
}

/// 解析记录弹层（挂在根节点上，坐标用「解析记录」按钮的矩形）：最新在最上面，点一条直接切过去
pub fn ws_hist_popover(s: &App, k: &Kit) -> Option<El> {
    if !s.ws_hist_open {
        return None;
    }
    const W: f32 = 288.0;
    let c = &k.c;
    let r = s.ws_hist_rect;
    let mut x = if r[2] > 1.0 { r[0] } else { 300.0 };
    if x + W > s.win_w - 8.0 {
        x = (s.win_w - W - 8.0).max(8.0);
    }
    let y = if r[3] > 1.0 { r[1] + r[3] + 6.0 } else { 150.0 };
    let y = y.min((s.win_h - 260.0).max(8.0));

    let mut panel = col()
        .key("ws-hist-menu")
        .w(W)
        .max_h(360.0)
        .radius(11.0)
        .clip_rounded(11.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, crate::theme::tok::border_strong())
        .box_shadow(Shadow {
            x: 0.0,
            y: 12.0,
            blur: 34.0,
            spread: 0.0,
            color: crate::theme::tok::shadow().alpha(0.22),
            inset: false,
        })
        .pin(Some(x), Some(y), None, None)
        .modal::<App>(true, |s: &mut App| s.ws_hist_open = false);

    panel = panel.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .px(12.0)
            .py(9.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::border())
            .child(
                text("本次会话的解析记录".to_owned())
                    .font(TextStyle::new(11.0, 600.0).tracking(0.6))
                    .color(c.text_faint),
            )
            .child(
                text(format!("{} 条", s.ws_hist.len()))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint),
            ),
    );

    let mut list = col()
        .w_full()
        .gap(0.0)
        .px(5.0)
        .py(5.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if s.ws_hist.is_empty() {
        list = list.child(
            row()
                .w_full()
                .px(8.0)
                .py(14.0)
                .center()
                .child(
                    text("这次还没解析过任何条目".to_owned())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint),
                ),
        );
    } else {
        for i in (0..s.ws_hist.len()).rev() {
            let e = &s.ws_hist[i];
            let current = i as i64 == s.ws_hist_idx;
            let title = e.title.clone();
            let time = format_relative(Some(e.at));
            let mut item_row = row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(8.0)
                .py(7.0)
                .radius(7.0)
                .label(format!("{title}（{time}）"))
                .cursor(rune::Cursor::Pointer)
                .hover_fill(crate::theme::tok::text().alpha(0.05))
                .on_press(move |s: &mut App, _tx: &mut Tx| s.ws_show_hist(i))
                .child(
                    text(time)
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                )
                .child(
                    text(title)
                        .font(TextStyle::new(12.0, if current { 600.0 } else { 500.0 }))
                        .color(if current {
                            crate::theme::tok::accent_text()
                        } else {
                            c.text_base
                        })
                        .truncate(),
                );
            if current {
                item_row = item_row.fill(crate::theme::tok::accent_soft());
            }
            list = list.child(item_row);
        }
    }
    Some(panel.child(list))
}

fn resolve_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let input_card = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .px(12.0)
        .py(10.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            row()
                .gap(2.0)
                .center_y()
                .px(4.0)
                .border_sides([0.0, 0.0, 0.0, 1.0], c.border_base)
                .child(
                    hist_btn(&MENU, "本次会话的解析记录", true, k, |s: &mut App, _tx: &mut Tx| {
                        s.ws_toggle_hist()
                    })
                    .on_layout_tx(|s: &mut App, r: [f32; 4], _tx: &mut Tx| {
                        s.ws_hist_rect = r;
                    }),
                )
                .child(hist_btn(
                    &CHEVRON_LEFT,
                    "上一个解析结果（走缓存，不重新解析）",
                    s.ws_hist_can_back(),
                    k,
                    |s: &mut App, _tx: &mut Tx| s.ws_back(),
                ))
                .child(hist_btn(
                    &CHEVRON_RIGHT,
                    "下一个解析结果（走缓存，不重新解析）",
                    s.ws_hist_can_forward(),
                    k,
                    |s: &mut App, _tx: &mut Tx| s.ws_forward(),
                )),
        )
        .child(
            TextInput::new(&s.ws_input)
                .placeholder("粘贴工坊链接，或直接输入物品 id")
                .leading_icon(&SEARCH)
                .width(Some(560.0))
                .large()
                .clear_button()
                .on_edit(|s: &mut App| &mut s.ws_input)
                .on_submit(|s: &mut App, tx: &mut Tx| s.resolve_workshop(tx))
                .build(k)
                .key("ws-input"),
        )
        .child({
            let can = !s.ws_busy && !s.ws_input.text.trim().is_empty();
            let label = if s.ws_busy { "解析中…" } else { "解析" };
            let ic = if s.ws_busy { &REFRESH } else { &SEARCH };
            let b = button(k, label, Some(ic), BtnKind::Primary, true, |s: &mut App, tx: &mut Tx| {
                if !s.ws_busy && !s.ws_input.text.trim().is_empty() {
                    s.resolve_workshop(tx)
                }
            });
            if can {
                b
            } else {
                b.opacity(0.45)
            }
        });

    let mut body = col().w_full().gap(12.0).child(input_card);
    if let Some(err) = &s.ws_error {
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
    if s.ws_busy {
        body = body.child(
            row()
                .w_full()
                .h(140.0)
                .center()
                .gap(8.0)
                .child(
                    text("正在请求工坊接口…")
                        .font(TextStyle::new(12.5, 500.0))
                        .color(c.text_faint),
                ),
        );
    }
    if s.ws_item.is_none() && !s.ws_busy && s.ws_error.is_none() && s.dlq.active_count() == 0 {
        body = body.child(
            col()
                .w_full()
                .pt(155.0)
                .gap(8.0)
                .center()
                .child(
                    row()
                        .size(56.0, 56.0)
                        .radius(16.0)
                        .fill(crate::theme::tok::panel2())
                        .border(1.0, crate::theme::tok::border_weak())
                        .center()
                        .child(icon(&WORKSHOP, 26.0).color(c.text_faint)),
                )
                .child(
                    text("粘贴一个工坊链接开始")
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_muted),
                )
                .child(
                    text("支持 sharedfiles / workshop / steam:// 以及纯物品 id")
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint),
                ),
        );
    }
    if let Some(item) = &s.ws_item {
        body = body.child(item_card(s, item, k));
        if let Some(g) = ws_gallery(s, k) {
            body = body.child(g);
        }
        // 这件物品在下载队列里的状态（进行中 / 失败时才画；下完 vpk 后收起来，上面「已在库中」已说明）
        if let Some(t) = s.dlq.latest_for(&item.id) {
            if t.status.active() || t.status == dlq::Status::Failed {
                body = body.child(download_card(&t, k));
            }
        }
    }
    col()
        .key("ws-resolve")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .pb(8.0)
        .child(body)
}

/// 库根目录下这件物品的 vpk 相对路径（含子目录），没有就 `None`。
/// 只认 `.vpk`：删掉 MOD 后 `<id>/` 文件夹还在，按「目录里有东西」判断会误报「已在库中」。
fn local_vpk(root: &std::path::Path, id: &str) -> Option<String> {
    let is_vpk = |name: &str| name.to_ascii_lowercase().ends_with(".vpk");
    if let Ok(entries) = std::fs::read_dir(root.join(id)) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_vpk(&name) && entry.path().is_file() {
                return Some(format!("{id}/{name}"));
            }
        }
    }
    let flat = format!("{id}.vpk");
    for (dir, prefix) in [(root.to_path_buf(), ""), (root.join("workshop"), "workshop/")] {
        if dir.join(&flat).is_file() {
            return Some(format!("{prefix}{flat}"));
        }
    }
    None
}

/// 这件物品是否已经在本机（游戏缓存或当前库里有 .vpk）——合集默认勾选与子项状态共用
pub fn has_local(settings: &SettingsFile, id: &str) -> bool {
    if let Some(gd) = settings.game_dir() {
        // `<Steam>/steamapps/common/Left 4 Dead 2` → `<Steam>/steamapps/workshop/content/550/<id>`
        if let Some(steamapps) = std::path::Path::new(&gd).parent().and_then(|p| p.parent()) {
            let dir = steamapps.join("workshop").join("content").join("550").join(id);
            if dir.is_dir() {
                return true;
            }
        }
    }
    settings
        .active_library()
        .and_then(|lib| local_vpk(std::path::Path::new(&lib.path), id))
        .is_some()
}

/// 已在库中时的说明（同主线 `local_state`）：游戏缓存优先，其次当前库。
fn local_state(s: &App, id: &str) -> Option<String> {
    if let Some(gd) = s.settings.game_dir() {
        // `<Steam>/steamapps/common/Left 4 Dead 2` → `<Steam>/steamapps/workshop/content/550/<id>`
        if let Some(steamapps) = std::path::Path::new(&gd).parent().and_then(|p| p.parent()) {
            let dir = steamapps.join("workshop").join("content").join("550").join(id);
            if dir.is_dir() {
                return Some(format!("游戏缓存里已有：{}", dir.display()));
            }
        }
    }
    let lib = s.settings.active_library()?;
    let name = local_vpk(std::path::Path::new(&lib.path), id)?;
    Some(format!("库「{}」里已有 {name}", lib.name))
}

/// BBCode `[color=…]` → 颜色（只认白名单里的 hex 与常见 CSS 颜色名）
fn color_from_css(raw: &str) -> Option<Color> {
    let v = raw.trim().to_ascii_lowercase();
    if v.starts_with('#') {
        let h = &v[1..];
        if h.len() == 4 {
            // #rgba → #rrggbbaa（rune::hex 只认 3 / 6 / 8 位）
            let mut out = String::from("#");
            for ch in h.chars() {
                out.push(ch);
                out.push(ch);
            }
            return hex(&out);
        }
        return hex(&v);
    }
    let rgb: (u8, u8, u8) = match v.as_str() {
        "red" => (255, 0, 0),
        "darkred" => (139, 0, 0),
        "crimson" => (220, 20, 60),
        "tomato" => (255, 99, 71),
        "orange" => (255, 165, 0),
        "darkorange" => (255, 140, 0),
        "gold" => (255, 215, 0),
        "yellow" => (255, 255, 0),
        "green" => (0, 128, 0),
        "lime" => (0, 255, 0),
        "limegreen" => (50, 205, 50),
        "forestgreen" => (34, 139, 34),
        "teal" => (0, 128, 128),
        "cyan" | "aqua" => (0, 255, 255),
        "skyblue" => (135, 206, 235),
        "deepskyblue" => (0, 191, 255),
        "blue" => (0, 0, 255),
        "royalblue" => (65, 105, 225),
        "dodgerblue" => (30, 144, 255),
        "navy" => (0, 0, 128),
        "purple" => (128, 0, 128),
        "violet" => (238, 130, 238),
        "magenta" | "fuchsia" => (255, 0, 255),
        "orchid" => (218, 112, 214),
        "pink" => (255, 192, 203),
        "hotpink" => (255, 105, 180),
        "salmon" => (250, 128, 114),
        "coral" => (255, 127, 80),
        "brown" => (165, 42, 42),
        "chocolate" => (210, 105, 30),
        "white" => (255, 255, 255),
        "whitesmoke" => (245, 245, 245),
        "black" => (0, 0, 0),
        "gray" | "grey" => (128, 128, 128),
        "silver" => (192, 192, 192),
        "lightgray" | "lightgrey" => (211, 211, 211),
        "darkgray" | "darkgrey" => (169, 169, 169),
        "indigo" => (75, 0, 130),
        "turquoise" => (64, 224, 208),
        "olive" => (128, 128, 0),
        "maroon" => (128, 0, 0),
        "lightblue" => (173, 216, 230),
        "lightgreen" => (144, 238, 144),
        "lightyellow" => (255, 255, 224),
        "lightpink" => (255, 182, 193),
        "khaki" => (240, 230, 140),
        "wheat" => (245, 222, 179),
        _ => return None,
    };
    Some(Color::srgb_u8(rgb.0, rgb.1, rgb.2))
}

/// 一行内联片段 → `rune::rich`：颜色 / 加粗 / 斜体 / 下划线 / 删除线 / 可点链接。
/// 工坊链接在应用内直接解析，其余外链交给系统浏览器。
fn rich_from_spans(spans: &[InlineSpan], size: f32, weight: f32, color: Color, k: &Kit) -> El {
    let kc = &k.c;
    let link_c = crate::theme::tok::accent_text();
    let mut content = String::new();
    let mut rs: Vec<Span> = Vec::new();
    let mut links: Vec<Link> = Vec::new();
    let mut strikes: Vec<(usize, usize, Option<Color>)> = Vec::new();
    for sp in spans {
        let start = content.len();
        content.push_str(&sp.text);
        let end = content.len();
        if start == end {
            continue;
        }
        let is_link = sp.url.is_some();
        let mut s = Span::new(start, end);
        let mut touched = false;
        let author_c = sp.color.as_deref().and_then(color_from_css);
        if sp.bold {
            s = s.weight(700.0);
            if author_c.is_none() && !is_link {
                s = s.color(kc.text_base);
            }
            touched = true;
        }
        if sp.italic {
            s = s.italic();
            touched = true;
        }
        if is_link {
            let lc = author_c.unwrap_or(link_c);
            s = s.color(lc).underline(lc.alpha(0.55));
            touched = true;
        } else if sp.underline {
            s = s.underline(author_c.unwrap_or(color));
            touched = true;
        }
        if let Some(c) = author_c {
            s = s.color(c);
            touched = true;
        }
        if touched {
            rs.push(s);
        }
        if sp.strike {
            strikes.push((start, end, None));
        }
        if let Some(url) = &sp.url {
            links.push(Link::new(start..end, url.clone()).href(url.clone()));
        }
    }
    let mut t = rich(content, rs)
        .font(TextStyle::new(size, weight).lh(size * 1.55))
        .color(color)
        .wrap();
    for l in links {
        t = t.link(l);
    }
    t = t.on_link(|s: &mut App, url: &str, tx: &mut Tx| {
        if url.contains("steamcommunity.com") && crate::net::parse_id(url).is_some() {
            s.ws_input = TextEdit::new(url);
            s.resolve_workshop(tx);
        } else {
            let _ = tx.open_url(url);
        }
    });
    for (a, b, c) in strikes {
        t = t.strike(a, b, c);
    }
    t
}

/// 纯文本简介（网页中文简介 / 接口兜底）：保留空行，裸地址切成可点链接
fn plain_rich_desc(text: &str, k: &Kit) -> El {
    let c = &k.c;
    let mut body = col()
        .w_full()
        .max_h(240.0)
        .gap(2.0)
        .pr(4.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let mut lines = 0usize;
    let mut blanks = 0usize;
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    for raw in normalized.split('\n') {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            blanks += 1;
            if blanks <= 1 && lines > 0 {
                body = body.child(row().w_full().h(5.0));
            }
            continue;
        }
        blanks = 0;
        lines += 1;
        let spans = bbcode::linkify_spans(line);
        body = body.child(rich_from_spans(&spans, 12.5, 400.0, c.text_muted, k));
    }
    body
}

/// BBCode 原文 → 富文本块（标题 / 加粗 / 颜色 / 列表 / 引用 / 分隔线 / 图片占位）
fn bbcode_desc(raw: &str, k: &Kit) -> El {
    let c = &k.c;
    let accent = crate::theme::tok::accent_text();
    let mut body = col()
        .w_full()
        .max_h(240.0)
        .gap(2.0)
        .pr(4.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for b in bbcode::parse(raw) {
        let el = match b.kind {
            BlockKind::H1 => rich_from_spans(&b.spans, 15.5, 700.0, c.text_base, k).mt(6.0),
            BlockKind::H2 => rich_from_spans(&b.spans, 14.0, 700.0, c.text_base, k).mt(5.0),
            BlockKind::H3 => rich_from_spans(&b.spans, 13.0, 650.0, c.text_base, k).mt(4.0),
            BlockKind::Li => {
                let mut r = row().w_full().items_start().gap(5.0);
                if b.level > 0 {
                    r = r.pl((b.level as f32 * 13.0).min(39.0));
                }
                r.child(
                    text("·".to_owned())
                        .font(TextStyle::new(12.5, 700.0))
                        .color(c.text_faint),
                )
                .child(
                    rich_from_spans(&b.spans, 12.5, 400.0, c.text_muted, k)
                        .grow(1.0)
                        .min_w(0.0),
                )
            }
            BlockKind::Quote => row()
                .w_full()
                .pl(10.0)
                .border_sides([0.0, 0.0, 0.0, 3.0], c.border_strong)
                .child(
                    rich_from_spans(&b.spans, 12.5, 400.0, c.text_muted, k)
                        .grow(1.0)
                        .min_w(0.0),
                ),
            BlockKind::Hr => row().w_full().my(6.0).h(1.0).fill(c.border_base),
            BlockKind::Img => {
                let url = b.url.clone().unwrap_or_default();
                let u2 = url.clone();
                row()
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("在浏览器打开简介里的图片：{url}"))
                    .on_press(move |_s: &mut App, tx: &mut Tx| {
                        let _ = tx.open_url(&u2);
                    })
                    .gap(5.0)
                    .center_y()
                    .child(icon(&LINK, 12.0).color(accent))
                    .child(
                        text("简介里的图片（点击在浏览器打开）".to_owned())
                            .font(TextStyle::new(12.0, 500.0))
                            .color(accent),
                    )
            }
            BlockKind::P => {
                if b.spans.is_empty() {
                    row().w_full().h(6.0)
                } else {
                    rich_from_spans(&b.spans, 12.5, 400.0, c.text_muted, k)
                }
            }
        };
        body = body.child(el);
    }
    body
}

/// 简介区：优先 BBCode 原文；作者在网页另写了中文简介时让位给中文（同主线判据）
fn ws_desc_block(item: &WorkshopItem, k: &Kit) -> El {
    let cn = item
        .cn_description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let bb = item.description.trim();
    let cn_wins = cn
        .map(|c| bbcode::cjk_ratio(c) > 0.4 && bbcode::cjk_ratio(bb) < 0.2)
        .unwrap_or(false);
    if !bb.is_empty() && !cn_wins {
        return bbcode_desc(bb, k);
    }
    if let Some(cn) = cn {
        return plain_rich_desc(cn, k);
    }
    if !bb.is_empty() {
        return plain_rich_desc(&plain_desc(bb), k);
    }
    plain_rich_desc("作者没有填写简介。", k)
}

fn item_card(s: &App, item: &WorkshopItem, k: &Kit) -> El {
    let c = &k.c;
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb_bytes("ws-preview", item.preview.as_deref(), 520.0));
    let mut cover = el()
        .w(240.0)
        .h(140.0)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(c.layer_02)
        .border(1.0, c.border_base);
    if let Some(im) = img {
        cover = cover.pixels_fit(im.pixels(), crate::theme::cover_fit(s.set_fit[0]));
    } else {
        cover = cover.center().child(icon(&WORKSHOP, 30.0).color(c.text_faint));
    }
    if !item.preview_url.trim().is_empty() {
        cover = cover
            .cursor(rune::Cursor::Pointer)
            .label("点开看封面大图")
            .on_press(|s: &mut App, _tx: &mut Tx| {
                if !s.ws_shot_list().is_empty() {
                    s.ws_light = Some(0);
                }
            });
    }

    let mut meta_parts: Vec<String> = Vec::new();
    if !item.creator.is_empty() {
        meta_parts.push(format!("作者 {}", item.creator));
    }
    if item.file_size > 0 {
        meta_parts.push(fmt_size(item.file_size));
    }
    if item.time_created > 0 {
        meta_parts.push(format!("发表于 {}", format_relative(Some(item.time_created * 1000))));
    }
    if item.time_updated > 0 {
        meta_parts.push(format!("更新于 {}", format_relative(Some(item.time_updated * 1000))));
    }
    if item.is_collection {
        meta_parts.push(format!("合集 · {} 项", item.children.len()));
    }
    if item.subscriptions > 0 {
        meta_parts.push(format!("{} 订阅", short_num(item.subscriptions)));
    }
    let local = local_state(s, &item.id);
    // 标题优先用网页简体中文版（接口给的是作者原文），和主线 displayTitle 一致
    let title_txt = item
        .cn_title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| item.title.clone());

    let id_copy = item.id.clone();
    let id_chip = row()
        .px(7.0)
        .py(2.0)
        .radius(5.0)
        .fill(c.layer_03)
        .border(1.0, c.border_base)
        .hover_fill(c.layer_02)
        .cursor(rune::Cursor::Pointer)
        .label(format!("复制物品编号 {}", item.id))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.copy(id_copy.clone());
            s.toast(format!("已复制编号 {}", id_copy));
        })
        .child(
            row()
                .center_y()
                .gap(4.0)
                .child(icon(&COPY, 11.0).color(c.text_faint))
                .child(
                    text(format!("#{}", item.id))
                        .font(TextStyle::new(11.0, 500.0))
                        .color(c.text_muted),
                ),
        );

    let mut info = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .items_start()
                .gap(8.0)
                .child(
                    text(title_txt)
                        .font(TextStyle::new(17.0, 650.0))
                        .color(c.text_base)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(id_chip),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .children(meta_parts.iter().map(|p| {
                    text(p.clone())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint)
                }))
                .children(item.banned.then(|| {
                    row()
                        .center_y()
                        .gap(4.0)
                        .px(6.0)
                        .py(1.0)
                        .radius(5.0)
                        .fill(crate::theme::tok::danger().alpha(0.1))
                        .child(icon(&ALERT, 11.0).color(crate::theme::tok::danger()))
                        .child(
                            text("已被封禁")
                                .font(TextStyle::new(10.5, 600.0))
                                .color(crate::theme::tok::danger()),
                        )
                })),
        );
    // 统计栏（和工坊页右侧一致）：数字为 0 的项不画
    let stat = |num: u64, label: &str| -> Option<El> {
        (num > 0).then(|| {
            col()
                .gap(1.0)
                .child(
                    text(short_num(num))
                        .font(TextStyle::new(16.0, 650.0))
                        .color(c.text_base),
                )
                .child(
                    text(label.to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                )
        })
    };
    let stats: Vec<El> = [
        (item.views, "不重复访客数"),
        (item.favorited, "当前收藏人数"),
        (item.lifetime_favorited, "不重复收藏总计"),
    ]
    .into_iter()
    .filter_map(|(v, l)| stat(v, l))
    .collect();
    if !stats.is_empty() {
        info = info.child(row().w_full().gap(22.0).flex_wrap().children(stats));
    }
    // 评分（网页）：整颗实心星，和工坊页一致；Steam 不支持半星
    if let Some(r) = item.rating {
        let filled = (r as usize).min(5);
        let stars: Vec<El> = (0..5)
            .map(|i| {
                text("★")
                    .font(TextStyle::new(13.0, 400.0))
                    .color(if i < filled {
                        crate::theme::tok::warn()
                    } else {
                        c.border_strong
                    })
            })
            .collect();
        let count = item
            .rating_count
            .map(|n| format!("{} 个评价", short_num(n)))
            .unwrap_or_else(|| "已评级".to_owned());
        info = info.child(
            row()
                .center_y()
                .gap(8.0)
                .child(row().gap(1.0).children(stars))
                .child(
                    text(count)
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint),
                ),
        );
    }
    // 标签分组（网页）：内容 / 模式这类归类接口没有；抓不到就退回接口扁平标签
    let tag_groups: Vec<(String, String)> = if !item.tag_groups.is_empty() {
        item.tag_groups
            .iter()
            .filter_map(|g| {
                let tags = crate::tags::translate_tag_list(&g.tags);
                (!tags.is_empty()).then(|| {
                    (
                        crate::tags::translate_tag_group(&g.label),
                        tags.join("、"),
                    )
                })
            })
            .collect()
    } else {
        let tags = crate::tags::translate_tag_list(&item.tags);
        (!tags.is_empty())
            .then(|| ("标签".to_owned(), tags.join("、")))
            .into_iter()
            .collect()
    };
    if !tag_groups.is_empty() {
        info = info.child(
            col()
                .gap(4.0)
                .children(tag_groups.into_iter().map(|(label, value)| {
                    row()
                        .w_full()
                        .items_start()
                        .gap(4.0)
                        .child(
                            text(label)
                                .font(TextStyle::new(11.5, 400.0))
                                .color(c.text_faint)
                                .min_w(52.0),
                        )
                        .child(
                            text(value)
                                .font(TextStyle::new(11.5, 400.0))
                                .color(c.text_muted)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        )
                })),
        );
    }
    // 网页没抓到评分与标签分组时的说明（和主线一致）
    if item.rating.is_none()
        && item.tag_groups.is_empty()
        && (item.views > 0
            || item.favorited > 0
            || item.lifetime_favorited > 0
            || item.time_created > 0)
    {
        info = info.child(
            text("评分 / 标签分组 / 中文简介来自工坊网页，部分物品需登录 Steam 才能查看；这里不显示不影响下载与解析")
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint)
                .wrap(),
        );
    }
    info = info.child(ws_desc_block(item, k));
    if item.is_collection {
        let total = item.children.len();
        let picked_n = item
            .children
            .iter()
            .filter(|c| s.ws_pick.iter().any(|x| x == &c.id))
            .count();
        let mut sec = col().w_full().gap(6.0);
        if total == 0 {
            sec = sec.child(
                text("这个合集没有直接包含可下载的物品")
                    .font(TextStyle::new(12.0, 400.0))
                    .color(c.text_faint),
            );
        } else {
            sec = sec
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(8.0)
                        .child(
                            row()
                                .center_y()
                                .gap(6.0)
                                .child(icon(&LAYERS, 13.0).color(c.text_faint))
                                .child(
                                    text(format!("合集内容 · {total} 项"))
                                        .font(TextStyle::new(12.5, 600.0))
                                        .color(c.text_base),
                                )
                                .child(
                                    text(format!("已选 {picked_n}"))
                                        .font(TextStyle::new(11.0, 400.0))
                                        .color(c.text_faint),
                                ),
                        ),
                );
            for ch in item.children.iter() {
                let checked = s.ws_pick.iter().any(|x| x == &ch.id);
                let (st_text, st_hint) = child_state(s, &ch.id);
                let toggle_id = ch.id.clone();
                let open_id = ch.id.clone();
                let mut line = row()
                    .grow(1.0)
                    .min_w(0.0)
                    .center_y()
                    .gap(8.0)
                    .px(6.0)
                    .py(5.0)
                    .radius(8.0)
                    .fill(if checked {
                        crate::theme::tok::accent().alpha(0.06)
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover_fill(crate::theme::tok::text().alpha(0.035))
                    .cursor(rune::Cursor::Pointer)
                    .label(format!(
                        "{}「{}」",
                        if checked { "取消勾选" } else { "勾选" },
                        ch.title
                    ))
                    .on_press(move |s: &mut App, _tx: &mut Tx| s.ws_toggle_pick(&toggle_id))
                    .child(
                        el()
                            .size(16.0, 16.0)
                            .radius(5.0)
                            .fill(if checked {
                                crate::theme::tok::accent()
                            } else {
                                Color::TRANSPARENT
                            })
                            .border(
                                1.0,
                                if checked {
                                    crate::theme::tok::accent()
                                } else {
                                    c.border_strong
                                },
                            )
                            .center()
                            .children(checked.then(|| icon(&CHECK, 11.0).color(Color::WHITE))),
                    )
                    .child(
                        text(ch.title.clone())
                            .font(TextStyle::new(12.0, 500.0))
                            .color(c.text_base)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    );
                if !st_text.is_empty() {
                    line = line.child(child_state_chip(&st_text, &st_hint, k));
                }
                line = line.child(
                    text(fmt_size(ch.size))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                );
                sec = sec.child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(4.0)
                        .child(line)
                        .child(
                            row()
                                .key(format!("ws-child-open-{}", ch.id))
                                .size(24.0, 24.0)
                                .center()
                                .radius(6.0)
                                .hover_fill(crate::theme::tok::text().alpha(0.06))
                                .cursor(rune::Cursor::Pointer)
                                .label(format!("单独解析这一项 #{}", ch.id))
                                .on_press(move |s: &mut App, tx: &mut Tx| {
                                    s.ws_open_item(&open_id, false, tx);
                                })
                                .child(icon(&EXTERNAL, 12.0).color(c.text_faint)),
                        ),
                );
            }
        }
        info = info.child(sec);
    }

    // 必需物品（前置依赖）：只认工坊网页 RequiredItems 容器里的项
    if !item.required_items.is_empty() {
        let mut sec = col()
            .w_full()
            .gap(7.0)
            .px(10.0)
            .py(9.0)
            .radius(8.0)
            .fill(crate::theme::tok::warn().alpha(0.06))
            .border(1.0, crate::theme::tok::warn().alpha(0.25));
        sec = sec.child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    text(format!(
                        "必需物品 · 先装上这 {} 件",
                        item.required_items.len()
                    ))
                    .font(TextStyle::new(12.0, 600.0))
                    .color(crate::theme::tok::warn_text()),
                )
                .child(
                    row()
                        .center_y()
                        .gap(6.0)
                        .cursor(rune::Cursor::Pointer)
                        .on_press(|s: &mut App, _tx: &mut Tx| {
                            s.ws_with_deps = !s.ws_with_deps;
                        })
                        .child(
                            text(if s.ws_with_deps { "☑" } else { "☐" })
                                .font(TextStyle::new(12.0, 600.0))
                                .color(crate::theme::tok::accent_text()),
                        )
                        .child(
                            text("连同依赖一起下载")
                                .font(TextStyle::new(11.0, 400.0))
                                .color(c.text_muted),
                        ),
                ),
        );
        let mut list = row().gap(6.0).flex_wrap();
        for r in &item.required_items {
            let rid = r.id.clone();
            list = list.child(
                row()
                    .center_y()
                    .gap(5.0)
                    .px(8.0)
                    .py(4.0)
                    .radius(6.0)
                    .fill(crate::theme::tok::panel2())
                    .border(1.0, c.border_base)
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("在工坊里打开「{}」", r.title))
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.resolve_workshop_id(&rid);
                    })
                    .child(
                        text(format!("{} · #{}", r.title, r.id))
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_muted),
                    ),
            );
        }
        info = info.child(sec.child(list));
    }

    // 已链接的合集：children[].filetype = 2，指向另一个合集，不计入上面的物品数
    if !item.linked_collections.is_empty() {
        let mut sec = col()
            .w_full()
            .gap(7.0)
            .px(10.0)
            .py(9.0)
            .radius(8.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base);
        sec = sec.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    text("已链接的合集")
                        .font(TextStyle::new(12.0, 600.0))
                        .color(c.text_base),
                )
                .child(
                    text(format!(
                        "{} 个 · 指向另一个合集，不计入上面的 {} 个物品",
                        item.linked_collections.len(),
                        item.children.len()
                    ))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
                ),
        );
        let mut grid = row().gap(6.0).flex_wrap();
        for lc in &item.linked_collections {
            let lid = lc.id.clone();
            grid = grid.child(
                row()
                    .center_y()
                    .gap(5.0)
                    .px(9.0)
                    .py(5.0)
                    .radius(6.0)
                    .fill(crate::theme::tok::accent_soft())
                    .border(1.0, crate::theme::tok::accent_line())
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("解析合集「{}」", lc.title))
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        s.resolve_workshop_id(&lid);
                    })
                    .child(
                        text(format!("{} · #{}", lc.title, lc.id))
                            .font(TextStyle::new(11.0, 500.0))
                            .color(crate::theme::tok::accent_text()),
                    ),
            );
        }
        info = info.child(sec.child(grid));
    }

    if let Some(note) = &local {
        info = info.child(
            row()
                .center_y()
                .gap(6.0)
                .child(icon(&INFO, 13.0).color(crate::theme::tok::info_text()))
                .child(
                    text(note.clone())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(crate::theme::tok::info_text())
                        .wrap(),
                ),
        );
    }

    let is_fav = s.favorites.iter().any(|f| f.id == item.id);
    let fav_snap = favorites::FavoriteItem {
        id: item.id.clone(),
        title: item.title.clone(),
        preview_url: (!item.preview_url.is_empty()).then(|| item.preview_url.clone()),
        tags: item.tags.clone(),
        subscriptions: item.subscriptions,
        file_size: item.file_size,
        time_updated: item.time_updated,
        is_collection: item.is_collection,
        added_at: 0,
    };
    let mut actions = col().gap(8.0);
    if item.is_collection {
        if s.settings.active_library().is_none() {
            actions = actions.child(button(
                k,
                "先建 MOD 库",
                Some(&PLUS),
                BtnKind::Primary,
                true,
                |s: &mut App, _tx: &mut Tx| s.open_new_library_dialog(),
            ));
        } else {
            let n = s.ws_pick.len();
            let can = n > 0;
            let b = button(
                k,
                &format!("下载选中 {n} 个"),
                Some(&DOWNLOAD),
                BtnKind::Primary,
                true,
                move |s: &mut App, _tx: &mut Tx| {
                    if can {
                        s.enqueue_collection_selected();
                    }
                },
            );
            actions = actions.child(if can {
                b
            } else {
                b.opacity(0.45).label("先勾选要下载的子项")
            });
            actions = actions.child(
                button(
                    k,
                    "作为合集下载",
                    Some(&PACKAGE),
                    BtnKind::Normal,
                    true,
                    move |s: &mut App, _tx: &mut Tx| {
                        if can {
                            s.enqueue_as_group();
                        }
                    },
                )
                .label(if can { "作为合集下载" } else { "作为合集下载（先勾选）" })
                .opacity(if can { 1.0 } else { 0.45 }),
            );
        }
        let all_picked = !item.children.is_empty()
            && item
                .children
                .iter()
                .all(|c| s.ws_pick.iter().any(|x| x == &c.id));
        actions = actions.child(button(
            k,
            if all_picked { "取消全选" } else { "全选" },
            Some(&CHECK),
            BtnKind::Normal,
            true,
            move |s: &mut App, _tx: &mut Tx| s.ws_toggle_pick_all(),
        ));
    } else if !item.file_url.is_empty() {
        let cur = s.dlq.latest_for(&item.id).filter(|t| t.status.active());
        let item_for_dl = item.clone();
        if let Some(t) = cur {
            let label = match t.status {
                dlq::Status::Queued => "排队中…".to_owned(),
                dlq::Status::Resolving => "解析直链…".to_owned(),
                dlq::Status::Copying => "写入库目录…".to_owned(),
                _ => "下载中…".to_owned(),
            };
            actions = actions.child(
                button(
                    k,
                    &label,
                    Some(&DOWNLOAD),
                    BtnKind::Primary,
                    true,
                    |_s: &mut App, _tx: &mut Tx| {},
                )
                .opacity(0.6),
            );
        } else {
            actions = actions.child(button(
                k,
                "下载到当前库",
                Some(&crate::icons::DOWNLOAD),
                BtnKind::Primary,
                true,
                move |s: &mut App, _tx: &mut Tx| s.start_download(item_for_dl.clone()),
            ));
        }
    } else {
        actions = actions.child(
            button(
                k,
                "没有可下载文件",
                None,
                BtnKind::Normal,
                true,
                |_s: &mut App, _tx: &mut Tx| {},
            )
            .opacity(0.45),
        );
    }
    actions = actions
        .child(button(
            k,
            "打开工坊页面",
            Some(&EXTERNAL),
            BtnKind::Normal,
            true,
            move |s: &mut App, tx: &mut Tx| {
                if let Some(item) = &s.ws_item {
                    let url = format!(
                        "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
                        item.id
                    );
                    let _ = tx.open_url(&url);
                }
            },
        ))
        .child(button(
            k,
            if is_fav { "已收藏" } else { "收藏" },
            Some(&STAR),
            BtnKind::Normal,
            true,
            move |s: &mut App, _tx: &mut Tx| s.fav_toggle(fav_snap.clone()),
        ));
    if !item.is_collection {
        actions = actions.child({
            let url = item.file_url.clone();
            let can = !url.is_empty();
            let b = button(
                k,
                "复制 VPK 直链",
                Some(&COPY),
                BtnKind::Normal,
                true,
                move |s: &mut App, tx: &mut Tx| {
                    if url.is_empty() {
                        return;
                    }
                    tx.copy(url.clone());
                    s.toast("已复制 VPK 直链");
                },
            );
            if can {
                b
            } else {
                b.opacity(0.45)
                    .label("接口没给这个物品的直链（可能要订阅后才拿得到）")
            }
        });
    }
    actions = actions.child({
        let cover = item.preview_url.clone();
        let fallback = if item.is_collection {
            format!(
                "https://steamcommunity.com/workshop/filedetails/?id={}",
                item.id
            )
        } else {
            format!(
                "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
                item.id
            )
        };
        button(
            k,
            "复制封面直链",
            Some(&COPY),
            BtnKind::Normal,
            true,
            move |s: &mut App, tx: &mut Tx| {
                if cover.is_empty() {
                    tx.copy(fallback.clone());
                    s.toast_info("没抓到封面直链，已复制工坊页链接");
                } else {
                    tx.copy(cover.clone());
                    s.toast("已复制封面直链");
                }
            },
        )
    });
    row()
        .key("ws-item")
        .w_full()
        .gap(16.0)
        .px(16.0)
        .py(16.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(cover)
        .child(info)
        .child(actions)
}

/// 截图带：封面排第一，后接网页抓到的轮播截图；缩略图从 `ws_shot_imgs` 按需取，点开进灯箱
fn ws_gallery(s: &App, k: &Kit) -> Option<El> {
    let shots = s.ws_shot_list();
    if shots.is_empty() {
        return None;
    }
    let c = &k.c;
    let n = shots.len();
    let collapsed = s.ws_shots_collapsed;
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .center_y()
                .gap(6.0)
                .child(icon(&GALLERY, 13.0).color(c.text_faint))
                .child(
                    text(format!("截图 {n} 张"))
                        .font(TextStyle::new(12.5, 600.0))
                        .color(c.text_base),
                )
                .children((!collapsed).then(|| {
                    text("点开看大图，← → 切换")
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                })),
        )
        .child(
            row()
                .h(24.0)
                .px(8.0)
                .gap(4.0)
                .center_y()
                .radius(6.0)
                .hover_fill(crate::theme::tok::text().alpha(0.05))
                .cursor(rune::Cursor::Pointer)
                .label(if collapsed { "展开截图" } else { "收起截图" })
                .on_press(|s: &mut App, _tx: &mut Tx| s.ws_shots_collapsed = !s.ws_shots_collapsed)
                .child(
                    icon(if collapsed { &ARROW_DOWN } else { &ARROW_UP }, 12.0)
                        .color(c.text_muted),
                )
                .child(
                    text((if collapsed { "展开" } else { "收起" }).to_owned())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.text_muted),
                ),
        );
    let mut card = col()
        .key("ws-gallery")
        .w_full()
        .gap(10.0)
        .px(16.0)
        .py(14.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head);
    if !collapsed {
        let mut strip = row().w_full().gap(8.0).flex_wrap();
        for (i, (url, is_cover)) in shots.iter().enumerate() {
            let key = format!("t:{url}");
            let bytes = s.ws_shot_imgs.get(&key).and_then(|v| v.as_ref());
            let failed = matches!(s.ws_shot_imgs.get(&key), Some(None));
            let im = bytes.and_then(|b| {
                s.store
                    .lock()
                    .ok()
                    .and_then(|mut st| st.thumb_bytes(&format!("wst-{url}"), Some(b), 240.0))
            });
            let label = if *is_cover {
                "封面".to_owned()
            } else {
                format!("第 {} 张", i + 1)
            };
            let mut tile = el()
                .w(112.0)
                .h(64.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(c.layer_02)
                .border(1.0, c.border_base)
                .cursor(rune::Cursor::Pointer)
                .label(format!("{label} · 点开看大图"))
                .on_press(move |s: &mut App, _tx: &mut Tx| s.ws_light = Some(i));
            tile = if let Some(im) = im {
                tile.pixels_fit(im.pixels(), SurfaceFit::Fill)
            } else {
                tile.center().child(
                    icon(&IMAGE, 16.0)
                        .color(if failed { c.text_faint } else { c.text_faint.alpha(0.45) }),
                )
            };
            strip = strip.child(tile);
        }
        card = card.child(strip);
    }
    Some(card)
}

/// 截图 / 封面大图灯箱：压在页面之上，点空白处、Esc 关闭，← → 或按钮切换
pub fn ws_lightbox(s: &App, k: &Kit) -> Option<El> {
    let want = s.ws_light?;
    let shots = s.ws_shot_list();
    if shots.is_empty() {
        return None;
    }
    let n = shots.len();
    let idx = want.min(n - 1);
    let (url, is_cover) = &shots[idx];
    let bytes = s.ws_shot_imgs.get(&format!("b:{url}"));
    let big = match bytes {
        Some(Some(b)) => s
            .store
            .lock()
            .ok()
            .and_then(|mut st| st.thumb_bytes(&format!("wsb-{url}"), Some(b), 1600.0)),
        _ => None,
    };
    let stage_w = (s.win_w * 0.86).max(320.0);
    let stage_h = (s.win_h * 0.68).max(220.0);
    let stage = match big {
        Some(im) => el()
            .w(stage_w)
            .h(stage_h)
            .pixels_fit(im.pixels(), SurfaceFit::Fit),
        None => {
            let failed = matches!(bytes, Some(None));
            el().size(stage_w, stage_h).center().child(
                text(if failed { "这张图没取回来" } else { "正在加载大图…" }.to_owned())
                    .font(TextStyle::new(12.5, 500.0))
                    .color(Color::WHITE.alpha(0.75)),
            )
        }
    };
    let white = |a: f32| Color::WHITE.alpha(a);
    let close_btn = row()
        .h(30.0)
        .px(10.0)
        .gap(5.0)
        .center_y()
        .radius(7.0)
        .fill(white(0.12))
        .hover_fill(white(0.24))
        .cursor(rune::Cursor::Pointer)
        .label("关闭大图")
        .on_press(|s: &mut App, _tx: &mut Tx| s.ws_light = None)
        .child(icon(&X, 13.0).color(white(0.92)))
        .child(text("关闭".to_owned()).font(TextStyle::new(12.0, 550.0)).color(white(0.92)));
    let nav_btn = |ic: &'static Icon, label: &'static str, enabled: bool, d: i32| -> El {
        let fg = white(if enabled { 0.92 } else { 0.32 });
        let base = row()
            .h(32.0)
            .px(12.0)
            .gap(6.0)
            .center_y()
            .radius(8.0)
            .fill(white(0.12))
            .label(label.to_owned())
            .child(icon(ic, 14.0).color(fg))
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(12.0, 550.0))
                    .color(fg),
            );
        if enabled {
            base.hover_fill(white(0.24))
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| s.ws_light_step(d))
        } else {
            base.opacity(0.7)
        }
    };
    let _ = k;
    let inner = col()
        .center()
        .gap(10.0)
        .modal::<App>(true, |s: &mut App| s.ws_light = None)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.ws_light = None)
        .key_layer(|s: &mut App, e: &KeyEvent, _tx: &mut Tx| -> bool {
            match e.key {
                Key::Left => {
                    s.ws_light_step(-1);
                    true
                }
                Key::Right => {
                    s.ws_light_step(1);
                    true
                }
                _ => false,
            }
        })
        .child(
            row()
                .w(stage_w)
                .center_y()
                .justify_between()
                .gap(10.0)
                .child(
                    text(format!(
                        "第 {} / {} 张 · {}",
                        idx + 1,
                        n,
                        if *is_cover { "封面" } else { "截图" }
                    ))
                    .font(TextStyle::new(12.0, 550.0))
                    .color(white(0.92)),
                )
                .child(close_btn),
        )
        .child(stage)
        .child(
            row()
                .center_y()
                .gap(10.0)
                .child(nav_btn(&CHEVRON_LEFT, "上一张", idx > 0, -1))
                .child(nav_btn(&CHEVRON_RIGHT, "下一张", idx + 1 < n, 1)),
        )
        .child(
            text("点击空白处或按 Esc 关闭 · ← → 切换".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(white(0.62)),
        );
    Some(
        el()
            .key("ws-lightbox")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.9))
            .center()
            .child(inner),
    )
}

/// 合集子项在队列 / 本机的状态：短标签 + 悬停说明（对齐主线 `itemState`）
fn child_state(s: &App, id: &str) -> (String, String) {
    if let Some(t) = s.dlq.latest_for(id) {
        match t.status {
            dlq::Status::Done => {
                let in_lib = s
                    .settings
                    .active_library()
                    .and_then(|l| local_vpk(std::path::Path::new(&l.path), id))
                    .is_some();
                if in_lib {
                    return ("已在库中".to_owned(), format!("已写入「{}」", t.library_name));
                }
                return (String::new(), String::new());
            }
            st if st.active() => {
                return ("队列中".to_owned(), "在「下载」页里排队 / 下载".to_owned())
            }
            dlq::Status::Failed => {
                return (
                    "上次失败".to_owned(),
                    t.error.unwrap_or_else(|| "下载失败".to_owned()),
                )
            }
            _ => {}
        }
    }
    match local_state(s, id) {
        Some(note) => {
            let cached = note.starts_with("游戏缓存");
            (
                (if cached { "游戏缓存已有" } else { "已在库中" }).to_owned(),
                note,
            )
        }
        None => (String::new(), String::new()),
    }
}

fn child_state_chip(label: &str, hint: &str, k: &Kit) -> El {
    let c = &k.c;
    let color = match label {
        "已在库中" => crate::theme::tok::ok_text(),
        "队列中" | "上次失败" => crate::theme::tok::accent_text(),
        _ => c.text_faint,
    };
    el().label(hint.to_owned()).child(
        text(label.to_owned())
            .font(TextStyle::new(10.5, 500.0))
            .color(color),
    )
}

fn download_card(t: &dlq::Task, k: &Kit) -> El {
    let c = &k.c;
    let pct = if t.bytes_total > 0 {
        (t.bytes_done as f64 / t.bytes_total as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let (status_text, tone) = match t.status {
        dlq::Status::Queued => (format!("排队中 · 前面还有 {} 个任务", t.queued_pos.saturating_sub(1)), c.text_muted),
        dlq::Status::Resolving => ("解析直链…".to_owned(), c.text_muted),
        dlq::Status::Downloading => (
            format!(
                "下载中 {} · {}/s",
                if t.bytes_total > 0 {
                    format!("{:.0}%", pct * 100.0)
                } else {
                    fmt_size(t.bytes_done)
                },
                fmt_size(t.speed as u64)
            ),
            c.text_muted,
        ),
        dlq::Status::Copying => ("写入库目录…".to_owned(), c.text_muted),
        dlq::Status::Paused => ("已暂停".to_owned(), c.text_muted),
        dlq::Status::Done => (format!("已完成 · {}", fmt_size(t.bytes_done)), crate::theme::tok::ok_text()),
        dlq::Status::Failed => (
            format!("下载失败：{}", t.error.clone().unwrap_or_default()),
            crate::theme::tok::accent_text(),
        ),
        dlq::Status::Canceled => ("已取消".to_owned(), c.text_faint),
    };
    let bar = row()
        .w_full()
        .h(5.0)
        .radius(999.0)
        .fill(crate::theme::tok::text().alpha(0.06))
        .child(
            row()
                .h(5.0)
                .radius(999.0)
                .fill(if t.status == dlq::Status::Failed {
                    crate::theme::tok::danger()
                } else if t.status == dlq::Status::Done {
                    crate::theme::tok::ok()
                } else {
                    c.bg_accent
                })
                .w(0.0)
                .grow(pct.max(0.0001)),
        );
    let key = t.key.clone();
    let failed = t.status == dlq::Status::Failed;
    let active = t.status.active();
    col()
        .key("ws-download")
        .w_full()
        .gap(8.0)
        .px(14.0)
        .py(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    text(t.title.clone())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(c.text_base)
                        .truncate(),
                )
                .child(
                    row()
                        .center_y()
                        .gap(8.0)
                        .child(
                            text(status_text)
                                .font(TextStyle::new(11.5, 500.0))
                                .color(tone),
                        )
                        .child(if failed {
                            button(k, "重试", Some(&REFRESH), BtnKind::Normal, true, move |s: &mut App, _tx: &mut Tx| {
                                s.retry_download(&key)
                            })
                        } else if active {
                            button(k, "取消", Some(&X), BtnKind::Normal, true, move |s: &mut App, _tx: &mut Tx| {
                                s.cancel_download(&key)
                            })
                        } else {
                            el()
                        }),
                ),
        )
        .child(bar)
}

fn plain_desc(raw: &str) -> String {
    // 去掉常见 BBCode 标签，保留文字
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '[' {
            let mut tag = String::new();
            let mut closed = false;
            for c2 in chars.by_ref() {
                if c2 == ']' {
                    closed = true;
                    break;
                }
                tag.push(c2);
            }
            if !closed {
                out.push('[');
                out.push_str(&tag);
            }
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim();
    if trimmed.chars().count() > 600 {
        let s: String = trimmed.chars().take(600).collect();
        format!("{s}…")
    } else {
        trimmed.to_owned()
    }
}

pub fn workshop_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let pane = if s.ws_tab == 0 {
        browse_pane(s, k)
    } else {
        resolve_pane(s, k)
    };
    let wuli = crate::theme::tok::wuli();
    col()
        .key("workshop-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .gradient(crate::theme::tok::bg_top(), crate::theme::tok::bg_bottom())
        .px(if wuli { 25.0 } else { 26.0 })
        .pt(if wuli { 25.0 } else { 22.0 })
        .pb(if wuli { 25.0 } else { 26.0 })
        .child(head(s, k))
        .child(pane)
}

/// 工坊收藏弹窗（对应原版 `FavoritesDialog.vue`）：浮在整个窗口最上层，点遮罩或按 Esc 关闭。
pub fn favorites_dialog(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let total = s.favorites.len();
    let q = s.fav_kw.text.trim().to_lowercase();
    let list: Vec<&favorites::FavoriteItem> = s
        .favorites
        .iter()
        .filter(|it| q.is_empty() || it.title.to_lowercase().contains(&q) || it.id.contains(&q))
        .collect();

    let header = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(12.0)
        .px(16.0)
        .py(13.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(
                    row()
                        .size(24.0, 24.0)
                        .center()
                        .radius(7.0)
                        .fill(hex("#ffc453").unwrap().alpha(0.16))
                        .child(icon(&STAR, 15.0).color(hex("#b8791a").unwrap())),
                )
                .child(
                    text("收藏".to_owned())
                        .font(TextStyle::new(14.0, 700.0))
                        .color(c.text_base),
                )
                .child(
                    text(format!("{total} 项"))
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_muted),
                ),
        )
        .child(
            row()
                .size(28.0, 28.0)
                .center()
                .radius(7.0)
                .hover_fill(crate::theme::tok::text().alpha(0.06))
                .cursor(rune::Cursor::Pointer)
                .label("关闭".to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| s.fav_open = false)
                .child(icon(&X, 15.0).color(c.text_muted)),
        );

    // 面板高度跟着内容走：条数少时不至于空一大块，多了封顶在 580
    let search_h = if total > 0 { 50.0 } else { 0.0 };
    let rows_h = if total == 0 || list.is_empty() {
        200.0
    } else {
        list.len() as f32 * 74.0 + 12.0
    };
    let panel_h = (51.0 + search_h + rows_h).clamp(200.0, 580.0);
    let mut panel = col()
        .key("fav-dialog")
        .w(620.0)
        .h(panel_h)
        .radius(16.0)
        .clip_rounded(16.0)
        .fill(c.layer_01)
        .border(1.0, c.border_strong)
        .box_shadow(Shadow {
            x: 0.0,
            y: 20.0,
            blur: 56.0,
            spread: 0.0,
            color: crate::theme::tok::shadow().alpha(0.24),
            inset: false,
        })
        .modal::<App>(true, |s: &mut App| s.fav_open = false)
        .child(header);

    if total > 0 {
        panel = panel.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(14.0)
                .py(10.0)
                .fill(crate::theme::tok::panel2())
                .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
                .child(
                    TextInput::new(&s.fav_kw)
                        .placeholder("在收藏里找（标题或工坊 ID）")
                        .leading_icon(&SEARCH)
                        .width(Some(560.0))
                        .clear_button()
                        .on_edit(|s: &mut App| &mut s.fav_kw)
                        .build(k)
                        .key("fav-kw"),
                ),
        );
    }

    if total == 0 {
        panel = panel.child(
            col()
                .w_full()
                .grow(1.0)
                .center()
                .gap(7.0)
                .px(24.0)
                .child(icon(&STAR, 20.0).color(c.text_faint))
                .child(
                    text("还没有收藏".to_owned())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(c.text_muted),
                )
                .child(
                    text("在「浏览工坊」的卡片右上角点星标，或者解析页点「收藏」，都会存到这里。".to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint)
                        .wrap(),
                ),
        );
    } else if list.is_empty() {
        panel = panel.child(
            col()
                .w_full()
                .grow(1.0)
                .center()
                .gap(7.0)
                .px(24.0)
                .child(
                    text(format!("没有匹配「{}」的收藏", s.fav_kw.text.trim()))
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    } else {
        let mut rows = col().w_full().gap(0.0).px(6.0).py(6.0);
        for f in &list {
            let img = s
                .store
                .lock()
                .ok()
                .and_then(|mut st| st.thumb_bytes(&format!("fav-{}", f.id), None, 240.0));
            let mut thumb = el()
                .w(104.0)
                .h(58.0)
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(c.layer_02);
            if let Some(im) = img {
                thumb = thumb.pixels_fit(im.pixels(), SurfaceFit::Fill);
            } else {
                let ch = f
                    .title
                    .chars()
                    .next()
                    .map(|x| x.to_string())
                    .unwrap_or_else(|| "?".to_owned());
                thumb = thumb
                    .center()
                    .child(text(ch).font(TextStyle::new(17.0, 600.0)).color(c.text_faint));
            }
            let id1 = f.id.clone();
            let thumb = thumb
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    s.fav_open = false;
                    s.ws_open_item(&id1, false, tx);
                });

            let mut line1 = format!("#{}", f.id);
            if f.subscriptions > 0 {
                line1.push_str(&format!(" · {} 订阅", f.subscriptions));
            }
            if f.file_size > 0 {
                line1.push_str(&format!(" · {}", fmt_size(f.file_size)));
            }
            let mut line2 = format!("{}收藏", format_relative(Some(f.added_at)));
            if f.time_updated > 0 {
                line2.push_str(&format!(
                    " · {}更新",
                    format_relative(Some(favorites::updated_ms(f)))
                ));
            }
            let title_text = if f.title.is_empty() {
                format!("#{}", f.id)
            } else {
                f.title.clone()
            };
            let id2 = f.id.clone();
            let meta = col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    s.fav_open = false;
                    s.ws_open_item(&id2, false, tx);
                })
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(
                            row().w(0.0).grow(1.0).min_w(0.0).child(
                                text(title_text)
                                    .font(TextStyle::new(12.5, 600.0))
                                    .color(c.text_base)
                                    .truncate(),
                            ),
                        )
                        .child(if f.is_collection {
                            neutral_chip("合集", k)
                        } else {
                            row()
                        }),
                )
                .child(
                    text(line1)
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                        .truncate(),
                )
                .child(
                    text(line2)
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                        .truncate(),
                );

            let id_pick = f.id.clone();
            let id_del = f.id.clone();
            let acts = row()
                .gap(4.0)
                .opacity(0.55)
                .child(
                    row()
                        .size(26.0, 26.0)
                        .center()
                        .radius(7.0)
                        .hover_fill(crate::theme::tok::text().alpha(0.05))
                        .cursor(rune::Cursor::Pointer)
                        .label("在工坊页解析这一条".to_owned())
                        .on_press(move |s: &mut App, tx: &mut Tx| {
                            s.fav_open = false;
                            s.ws_open_item(&id_pick, false, tx);
                        })
                        .child(icon(&SEARCH, 14.0).color(c.text_muted)),
                )
                .child(
                    row()
                        .size(26.0, 26.0)
                        .center()
                        .radius(7.0)
                        .hover_fill(crate::theme::tok::danger().alpha(0.1))
                        .cursor(rune::Cursor::Pointer)
                        .label("取消收藏".to_owned())
                        .on_press(move |s: &mut App, _tx: &mut Tx| s.fav_remove(&id_del))
                        .child(icon(&TRASH, 14.0).color(c.text_muted)),
                );

            rows = rows.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(12.0)
                    .px(8.0)
                    .py(8.0)
                    .radius(10.0)
                    .hover_fill(crate::theme::tok::text().alpha(0.04))
                    .child(thumb)
                    .child(meta)
                    .child(acts),
            );
        }
        panel = panel.child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows),
        );
    }

    el()
        .key("fav-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(crate::theme::tok::overlay())
        .backdrop_blur(3.0)
        .center()
        .child(panel)
}
