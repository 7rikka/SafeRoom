//! 工坊页（对应原版 `src/views/WorkshopView.vue`）：浏览工坊 / 解析链接 两个页签。

use rune::{
    El, Icon, ScrollSpec, Shadow, SurfaceFit, TextEdit, TextStyle, Tx, col, el, hex, icon, row, text,
};
use rune_kit::{Kit, TextInput};

use crate::data::format_relative;
use crate::favorites;
use crate::icons::{
    ALERT, CHEVRON_LEFT, CHEVRON_RIGHT, GRID, LINK, MENU, REFRESH, SEARCH, STAR, TRASH, WORKSHOP, X,
};
use crate::net::{DlProgress, DlStatus, WorkshopItem};
use crate::theme::{BtnKind, button, chip, fmt_size, neutral_chip};
use crate::App;
use std::sync::Mutex;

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
            .fill(if active { hex("#ffffff").unwrap() } else { rune::Color::TRANSPARENT })
            .cursor(rune::Cursor::Pointer)
            .label(label.to_owned())
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.ws_tab = idx;
                if idx == 0 && !s.ws_browse_loaded && !s.ws_browse_busy {
                    s.ws_browse(1);
                }
            })
            .child(
                icon(ic, 14.0).color(if active {
                    hex("#ac261c").unwrap()
                } else {
                    hex("#4f5765").unwrap()
                }),
            )
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(13.0, if active { 500.0 } else { 400.0 }))
                    .color(if active {
                        hex("#ac261c").unwrap()
                    } else {
                        hex("#4f5765").unwrap()
                    }),
            );
        if active {
            b = b.box_shadow(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: hex("#141821").unwrap().alpha(0.08),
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
                                .fill(hex("#f7f8fa").unwrap())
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
                        .fill(hex("#f7f8fa").unwrap())
                        .border(1.0, c.border_base)
                        .hover_fill(hex("#ebedf2").unwrap())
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

fn hist_btn(ic: &'static Icon, label: &str, enabled: bool, k: &Kit) -> El {
    let c = &k.c;
    row()
        .size(24.0, 24.0)
        .radius(6.0)
        .center()
        .opacity(if enabled { 1.0 } else { 0.45 })
        .hover_fill(hex("#16191f").unwrap().alpha(0.05))
        .label(label.to_owned())
        .child(icon(ic, 16.0).color(c.text_muted))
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

fn browse_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    const SORTS: [(&str, &str); 5] = [
        ("recent_updated", "最近更新"),
        ("trend", "热门"),
        ("newest", "最新发布"),
        ("top_rated", "最多好评"),
        ("most_subscribed", "订阅最多"),
    ];
    const TAGS: [(&str, &str); 24] = [
        ("Campaigns", "战役"),
        ("Versus", "对抗"),
        ("Survival", "生存"),
        ("Scavenge", "清道夫"),
        ("Realism", "写实"),
        ("Co-op", "合作"),
        ("Maps", "地图"),
        ("Scripts", "脚本"),
        ("Survivors", "角色"),
        ("Sounds", "音效"),
        ("Models", "模型"),
        ("Textures", "贴图"),
        ("Weapons", "武器"),
        ("Melee", "近战"),
        ("UI", "界面"),
        ("HUD", "HUD"),
        ("Animations", "动作"),
        ("Sprays", "喷漆"),
        ("Items", "物品"),
        ("Special Infected", "特感"),
        ("Tank", "坦克"),
        ("Witch", "女巫"),
        ("Hunter", "猎人"),
        ("Charger", "冲撞者"),
    ];

    // ---- 搜索 + 排序 ----
    let mut sort_chips = row().gap(5.0).center_y().flex_wrap();
    for (i, (_, label)) in SORTS.iter().enumerate() {
        let active = s.ws_browse_sort == i;
        sort_chips = sort_chips.child(
            row()
                .h(26.0)
                .px(9.0)
                .center_y()
                .radius(7.0)
                .fill(if active {
                    hex("#c62f24").unwrap().alpha(0.08)
                } else {
                    hex("#f7f8fa").unwrap()
                })
                .border(
                    1.0,
                    if active {
                        hex("#c62f24").unwrap().alpha(0.3)
                    } else {
                        c.border_base
                    },
                )
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if s.ws_browse_sort != i {
                        s.ws_browse_sort = i;
                        s.ws_browse(1);
                    }
                })
                .child(
                    text((*label).to_owned())
                        .font(TextStyle::new(11.0, if active { 600.0 } else { 500.0 }))
                        .color(if active {
                            hex("#ac261c").unwrap()
                        } else {
                            c.text_muted
                        }),
                ),
        );
    }
    let mut type_chips = row().gap(5.0).center_y();
    for (i, label) in [(0u8, "物品"), (1u8, "合集")] {
        let active = s.ws_browse_type == i;
        type_chips = type_chips.child(
            row()
                .h(26.0)
                .px(9.0)
                .center_y()
                .radius(7.0)
                .fill(if active {
                    hex("#c62f24").unwrap().alpha(0.08)
                } else {
                    hex("#f7f8fa").unwrap()
                })
                .border(
                    1.0,
                    if active {
                        hex("#c62f24").unwrap().alpha(0.3)
                    } else {
                        c.border_base
                    },
                )
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if s.ws_browse_type != i {
                        s.ws_browse_type = i;
                        s.ws_browse(1);
                    }
                })
                .child(
                    text(label.to_owned())
                        .font(TextStyle::new(11.0, if active { 600.0 } else { 500.0 }))
                        .color(if active {
                            hex("#ac261c").unwrap()
                        } else {
                            c.text_muted
                        }),
                ),
        );
    }

    let search_row = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .child(
            TextInput::new(&s.ws_browse_kw)
                .placeholder("搜索工坊标题 / 描述，回车确认")
                .leading_icon(&SEARCH)
                .width(Some(320.0))
                .clear_button()
                .on_edit(|s: &mut App| &mut s.ws_browse_kw)
                .on_submit(|s: &mut App, _tx: &mut Tx| {
                    s.ws_browse_applied = s.ws_browse_kw.text.trim().to_owned();
                    s.ws_browse(1);
                })
                .build(k)
                .key("ws-browse-kw"),
        )
        .child(button(
            k,
            if s.ws_browse_busy { "搜索中…" } else { "搜索" },
            Some(&SEARCH),
            BtnKind::Primary,
            true,
            |s: &mut App, _tx: &mut Tx| {
                s.ws_browse_applied = s.ws_browse_kw.text.trim().to_owned();
                s.ws_browse(1);
            },
        ))
        .child(
            text("排序".to_owned())
                .font(TextStyle::new(10.5, 500.0))
                .color(c.text_faint),
        )
        .child(sort_chips)
        .child(type_chips);

    // ---- 标签筛选 ----
    let mut tag_chips = row().gap(5.0).center_y().flex_wrap();
    for (raw, label) in TAGS {
        let active = s.ws_browse_tags.iter().any(|t| t == raw);
        tag_chips = tag_chips.child(
            row()
                .h(24.0)
                .px(8.0)
                .center_y()
                .radius(999.0)
                .fill(if active {
                    hex("#c62f24").unwrap().alpha(0.08)
                } else {
                    rune::Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if active {
                        hex("#c62f24").unwrap().alpha(0.35)
                    } else {
                        c.border_base
                    },
                )
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if let Some(pos) = s.ws_browse_tags.iter().position(|t| t == raw) {
                        s.ws_browse_tags.remove(pos);
                    } else if s.ws_browse_tags.len() < 8 {
                        s.ws_browse_tags.push(raw.to_owned());
                    }
                    if s.ws_browse_loaded {
                        s.ws_browse(1);
                    }
                })
                .child(
                    text(format!("{label} {raw}"))
                        .font(TextStyle::new(10.0, if active { 600.0 } else { 400.0 }))
                        .color(if active {
                            hex("#ac261c").unwrap()
                        } else {
                            c.text_faint
                        }),
                ),
        );
    }
    let mut tag_bar = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .child(
            text("标签".to_owned())
                .font(TextStyle::new(10.5, 500.0))
                .color(c.text_faint),
        )
        .child(tag_chips);
    if s.ws_browse_tags.len() >= 2 {
        let active = s.ws_browse_match_all;
        tag_bar = tag_bar.child(
            row()
                .h(24.0)
                .px(8.0)
                .center_y()
                .radius(999.0)
                .fill(if active {
                    hex("#c62f24").unwrap().alpha(0.08)
                } else {
                    hex("#f7f8fa").unwrap()
                })
                .border(
                    1.0,
                    if active {
                        hex("#c62f24").unwrap().alpha(0.35)
                    } else {
                        c.border_base
                    },
                )
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    s.ws_browse_match_all = !s.ws_browse_match_all;
                    if s.ws_browse_loaded {
                        s.ws_browse(1);
                    }
                })
                .child(
                    text(if active {
                        "匹配全部所选标签 ✓".to_owned()
                    } else {
                        "匹配任意所选标签".to_owned()
                    })
                    .font(TextStyle::new(10.0, 500.0))
                    .color(if active {
                        hex("#ac261c").unwrap()
                    } else {
                        c.text_muted
                    }),
                ),
        );
    }
    if !s.ws_browse_tags.is_empty() {
        tag_bar = tag_bar.child(button(
            k,
            "清空标签",
            None,
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| {
                s.ws_browse_tags.clear();
                if s.ws_browse_loaded {
                    s.ws_browse(1);
                }
            },
        ));
    }

    // ---- 结果 ----
    let total_pages = ((s.ws_browse_total + 99) / 100).max(1) as u32;
    let mut body = col().w_full().gap(12.0);
    if let Some(err) = &s.ws_browse_error {
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(hex("#c4392c").unwrap().alpha(0.07))
                .border(1.0, hex("#c4392c").unwrap().alpha(0.28))
                .child(icon(&ALERT, 15.0).color(hex("#ac261c").unwrap()))
                .child(
                    text(err.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(hex("#ac261c").unwrap())
                        .wrap(),
                ),
        );
    }

    if s.ws_browse_busy && s.ws_browse_items.is_empty() {
        body = body.child(
            col()
                .w_full()
                .h(160.0)
                .center()
                .gap(6.0)
                .child(
                    text("正在请求工坊列表…".to_owned())
                        .font(TextStyle::new(12.5, 500.0))
                        .color(c.text_faint),
                ),
        );
    } else if s.ws_browse_items.is_empty() && s.ws_browse_error.is_none() {
        body = body.child(
            col()
                .w_full()
                .h(160.0)
                .center()
                .gap(6.0)
                .child(icon(&WORKSHOP, 26.0).color(c.text_faint))
                .child(
                    text(if s.ws_browse_loaded {
                        "没有匹配的工坊条目".to_owned()
                    } else {
                        "正在加载工坊列表…".to_owned()
                    })
                    .font(TextStyle::new(12.5, 500.0))
                    .color(c.text_muted),
                ),
        );
    } else if !s.ws_browse_items.is_empty() {
        // 统计 + 翻页
        body = body.child(browse_pager(s, k, total_pages));

        let mut grid = row().w_full().gap(12.0).flex_wrap();
        for it in &s.ws_browse_items {
            let img = s
                .store
                .lock()
                .ok()
                .and_then(|mut st| st.thumb_bytes(&format!("wsb-{}", it.id), None, 360.0));
            let mut cover = el()
                .w_full()
                .h_full()
                .radius(8.0)
                .clip_rounded(8.0)
                .fill(c.layer_02)
                .border(1.0, c.border_base);
            if let Some(im) = img {
                cover = cover.pixels_fit(im.pixels(), SurfaceFit::Fill);
            } else {
                cover = cover.center().child(icon(&WORKSHOP, 26.0).color(c.text_faint));
            }

            // 封面右上角的收藏星标（不跳解析页）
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
                .radius(999.0)
                .fill(if is_fav {
                    hex("#fff4d6").unwrap()
                } else {
                    hex("#ffffff").unwrap().alpha(0.88)
                })
                .border(1.0, hex("#16191f").unwrap().alpha(0.1))
                .cursor(rune::Cursor::Pointer)
                .label(if is_fav { "取消收藏" } else { "收藏" }.to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| s.fav_toggle(fav_snap.clone()))
                .child(icon(&STAR, 14.0).color(if is_fav {
                    hex("#b8791a").unwrap()
                } else {
                    c.text_muted
                }));
            let cover = el()
                .w(286.0)
                .h(150.0)
                .child(cover)
                .child(star.pin(None, Some(8.0), Some(8.0), None));

            let mut meta = row().w_full().gap(8.0).center_y().flex_wrap();
            meta = meta.child(
                text(fmt_size(it.file_size))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint),
            );
            if it.subscriptions > 0 {
                meta = meta.child(
                    text(format!("订阅 {}", it.subscriptions))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                );
            }
            if it.time_updated > 0 {
                meta = meta.child(
                    text(format!(
                        "更新于 {}",
                        format_relative(Some(it.time_updated * 1000))
                    ))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint),
                );
            }

            let mut tags_row = row().w_full().gap(4.0).center_y().flex_wrap();
            for t in it.tags.iter().take(3) {
                tags_row = tags_row.child(neutral_chip(t, k));
            }

            let id_resolve = it.id.clone();
            let id_dl = it.id.clone();
            let id_url = it.id.clone();
            let is_col = it.is_collection;
            let desc = plain_desc(&it.short_description);

            let mut card = col()
                .w(286.0)
                .gap(8.0)
                .px(10.0)
                .py(10.0)
                .radius(10.0)
                .fill(c.layer_01)
                .border(1.0, c.border_base)
                .hover_border(c.border_strong)
                .child(cover)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(
                            row().w(0.0).grow(1.0).min_w(0.0).child(
                                text(it.title.clone())
                                    .font(TextStyle::new(12.5, 600.0))
                                    .color(c.text_base)
                                    .truncate(),
                            ),
                        )
                        .child(if it.is_collection {
                            neutral_chip("合集", k)
                        } else {
                            row()
                        }),
                )
                .child(meta);
            if !it.tags.is_empty() {
                card = card.child(tags_row);
            }
            if !desc.is_empty() {
                card = card.child(
                    text(desc)
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                        .truncate(),
                );
            }
            card = card.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(6.0)
                    .child(button(
                        k,
                        "解析",
                        Some(&SEARCH),
                        BtnKind::Ghost,
                        true,
                        move |s: &mut App, tx: &mut Tx| s.ws_open_item(&id_resolve, false, tx),
                    ))
                    .child(button(
                        k,
                        if is_col { "下载合集" } else { "下载" },
                        Some(&crate::icons::DOWNLOAD),
                        BtnKind::Primary,
                        true,
                        move |s: &mut App, tx: &mut Tx| s.ws_open_item(&id_dl, true, tx),
                    ))
                    .child(
                        row()
                            .size(28.0, 28.0)
                            .center()
                            .radius(7.0)
                            .hover_fill(hex("#16191f").unwrap().alpha(0.05))
                            .cursor(rune::Cursor::Pointer)
                            .label("在浏览器打开工坊页面".to_owned())
                            .on_press(move |_s: &mut App, tx: &mut Tx| {
                                let url = format!(
                                    "https://steamcommunity.com/sharedfiles/filedetails/?id={id_url}"
                                );
                                let _ = tx.open_url(&url);
                            })
                            .child(icon(&LINK, 14.0).color(c.text_faint)),
                    ),
            );
            grid = grid.child(card);
        }
        body = body.child(grid);
        body = body.child(browse_pager(s, k, total_pages));
    }

    col()
        .key("ws-browse")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .gap(10.0)
        .pb(8.0)
        .child(
            col()
                .w_full()
                .gap(10.0)
                .px(14.0)
                .py(12.0)
                .radius(12.0)
                .fill(c.layer_01)
                .border(1.0, c.border_base)
                .child(search_row)
                .child(tag_bar),
        )
        .child(body)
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
                .child(hist_btn(&MENU, "解析记录", false, k))
                .child(hist_btn(&CHEVRON_LEFT, "上一个解析结果", false, k))
                .child(hist_btn(&CHEVRON_RIGHT, "下一个解析结果", false, k)),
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
                .fill(hex("#c4392c").unwrap().alpha(0.07))
                .border(1.0, hex("#c4392c").unwrap().alpha(0.28))
                .child(icon(&ALERT, 15.0).color(hex("#ac261c").unwrap()))
                .child(
                    text(err.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(hex("#ac261c").unwrap())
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
    if s.ws_item.is_none() && !s.ws_busy && s.ws_error.is_none() && s.dl.is_none() {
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
                        .fill(hex("#f2f4f7").unwrap())
                        .border(1.0, hex("#e8eaef").unwrap())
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
    }
    if let Some(dl) = &s.dl {
        if let Ok(st) = dl.lock() {
            body = body.child(download_card(&st, k));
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
        cover = cover.pixels_fit(im.pixels(), SurfaceFit::Fill);
    } else {
        cover = cover.center().child(icon(&WORKSHOP, 30.0).color(c.text_faint));
    }

    let mut meta_parts: Vec<String> = Vec::new();
    if !item.creator.is_empty() {
        meta_parts.push(format!("作者 {}", item.creator));
    }
    if item.file_size > 0 {
        meta_parts.push(fmt_size(item.file_size));
    }
    if item.time_updated > 0 {
        meta_parts.push(format!("更新于 {}", format_relative(Some(item.time_updated * 1000))));
    }
    if item.is_collection {
        meta_parts.push(format!("合集 · {} 项", item.children.len()));
    }
    let desc = plain_desc(&item.description);

    let mut info = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(
            text(item.title.clone())
                .font(TextStyle::new(17.0, 650.0))
                .color(c.text_base)
                .wrap(),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(
                    text(format!("工坊 #{}", item.id))
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint),
                )
                .children(meta_parts.iter().map(|p| {
                    text(p.clone())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint)
                })),
        );
    if !item.tags.is_empty() {
        info = info.child(
            row()
                .gap(6.0)
                .flex_wrap()
                .children(item.tags.iter().take(8).map(|t| neutral_chip(t, k))),
        );
    }
    if !desc.is_empty() {
        info = info.child(
            text(desc)
                .font(TextStyle::new(12.0, 400.0))
                .color(c.text_muted)
                .wrap(),
        );
    }
    if item.is_collection && !item.children.is_empty() {
        info = info.child(
            col()
                .w_full()
                .gap(4.0)
                .children(item.children.iter().take(12).map(|ch| {
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(8.0)
                        .child(
                            text(ch.title.clone())
                                .font(TextStyle::new(12.0, 500.0))
                                .color(c.text_base)
                                .truncate(),
                        )
                        .child(
                            text(fmt_size(ch.size))
                                .font(TextStyle::new(11.0, 400.0))
                                .color(c.text_faint),
                        )
                })),
        );
    }

    let downloadable = !item.file_url.is_empty();
    let item_for_dl = item.clone();
    let is_fav = s.favorites.iter().any(|f| f.id == item.id);
    let fav_snap = favorites::FavoriteItem {
        id: item.id.clone(),
        title: item.title.clone(),
        preview_url: (!item.preview_url.is_empty()).then(|| item.preview_url.clone()),
        tags: item.tags.clone(),
        subscriptions: 0,
        file_size: item.file_size,
        time_updated: item.time_updated,
        is_collection: item.is_collection,
        added_at: 0,
    };
    let actions = col()
        .gap(8.0)
        .child(if downloadable {
            button(
                k,
                "下载到当前库",
                Some(&crate::icons::DOWNLOAD),
                BtnKind::Primary,
                true,
                move |s: &mut App, _tx: &mut Tx| s.start_download(item_for_dl.clone()),
            )
        } else {
            button(
                k,
                if item.is_collection { "合集暂不支持一键下载" } else { "没有可下载文件" },
                None,
                BtnKind::Normal,
                true,
                |_s: &mut App, _tx: &mut Tx| {},
            )
        })
        .child(button(
            k,
            "打开工坊页面",
            Some(&LINK),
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

fn download_card(st: &DlProgress, k: &Kit) -> El {
    let c = &k.c;
    let pct = if st.total > 0 {
        (st.done as f64 / st.total as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let (status_text, tone) = match st.status {
        DlStatus::Running => (
            format!(
                "下载中 {} · {}/s",
                if st.total > 0 {
                    format!("{:.0}%", pct * 100.0)
                } else {
                    fmt_size(st.done)
                },
                fmt_size(st.speed as u64)
            ),
            c.text_muted,
        ),
        DlStatus::Done => (
            format!("已完成 · {}", fmt_size(st.done)),
            hex("#1d7a41").unwrap(),
        ),
        DlStatus::Failed => (
            format!("下载失败：{}", st.error.clone().unwrap_or_default()),
            hex("#ac261c").unwrap(),
        ),
        DlStatus::Canceled => ("已取消".to_owned(), c.text_faint),
    };
    let bar = row()
        .w_full()
        .h(5.0)
        .radius(999.0)
        .fill(hex("#16191f").unwrap().alpha(0.06))
        .child(
            row()
                .h(5.0)
                .radius(999.0)
                .fill(if st.status == DlStatus::Failed {
                    hex("#c4392c").unwrap()
                } else if st.status == DlStatus::Done {
                    hex("#2f9e57").unwrap()
                } else {
                    c.bg_accent
                })
                .w(0.0)
                .grow(pct.max(0.0001)),
        );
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
                    text(st.title.clone())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(c.text_base)
                        .truncate(),
                )
                .child(
                    text(status_text)
                        .font(TextStyle::new(11.5, 500.0))
                        .color(tone),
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
    col()
        .key("workshop-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .gradient(hex("#fcfdfe").unwrap(), hex("#f5f7fa").unwrap())
        .px(26.0)
        .pt(22.0)
        .pb(26.0)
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
                .hover_fill(hex("#16191f").unwrap().alpha(0.06))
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
            color: hex("#161d2b").unwrap().alpha(0.24),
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
                .fill(hex("#f7f8fa").unwrap())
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
                        .hover_fill(hex("#16191f").unwrap().alpha(0.05))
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
                        .hover_fill(hex("#c4392c").unwrap().alpha(0.1))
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
                    .hover_fill(hex("#16191f").unwrap().alpha(0.04))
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
        .fill(hex("#0b0e14").unwrap().alpha(0.42))
        .center()
        .child(panel)
}
