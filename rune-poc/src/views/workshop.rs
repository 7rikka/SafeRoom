//! 工坊页（对应原版 `src/views/WorkshopView.vue`）：浏览工坊 / 解析链接 两个页签。

use rune::{El, Icon, ScrollSpec, SurfaceFit, TextEdit, TextStyle, Tx, col, el, hex, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::data::format_relative;
use crate::icons::{
    ALERT, CHEVRON_LEFT, CHEVRON_RIGHT, GRID, LINK, MENU, REFRESH, SEARCH, STAR, WORKSHOP,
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
        row()
            .h(28.0)
            .px(11.0)
            .gap(6.0)
            .center_y()
            .radius(7.0)
            .fill(if active { hex("#ffffff").unwrap() } else { rune::Color::TRANSPARENT })
            .border(
                1.0,
                if active {
                    c.border_base
                } else {
                    rune::Color::TRANSPARENT
                },
            )
            .cursor(rune::Cursor::Pointer)
            .label(label.to_owned())
            .on_press(move |s: &mut App, _tx: &mut Tx| s.ws_tab = idx)
            .child(icon(ic, 14.0).color(if active { c.text_base } else { c.text_muted }))
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(12.5, if active { 600.0 } else { 500.0 }))
                    .color(if active { c.text_base } else { c.text_muted }),
            )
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
                                .h(34.0)
                                .px(3.0)
                                .gap(2.0)
                                .center_y()
                                .radius(10.0)
                                .fill(hex("#16191f").unwrap().alpha(0.045))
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
                        .child(icon(&STAR, 15.0).color(c.text_muted))
                        .child(
                            text("收藏列表")
                                .font(TextStyle::new(13.0, 500.0))
                                .color(c.text_base),
                        )
                        .child(
                            row()
                                .px(6.0)
                                .py(1.0)
                                .radius(6.0)
                                .fill(hex("#16191f").unwrap().alpha(0.045))
                                .child(
                                    text(s.favorites_count.to_string())
                                        .font(TextStyle::new(10.5, 500.0))
                                        .color(c.text_faint),
                                ),
                        ),
                ),
        )
}

fn hist_btn(ic: &'static Icon, label: &str, enabled: bool, k: &Kit) -> El {
    let c = &k.c;
    row()
        .size(30.0, 30.0)
        .radius(8.0)
        .center()
        .opacity(if enabled { 1.0 } else { 0.4 })
        .hover_fill(hex("#16191f").unwrap().alpha(0.05))
        .label(label.to_owned())
        .child(icon(ic, 16.0).color(c.text_muted))
}

fn browse_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    col()
        .key("ws-browse")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .center()
                .gap(8.0)
                .child(icon(&WORKSHOP, 34.0).color(c.text_faint))
                .child(
                    text("浏览工坊")
                        .font(TextStyle::new(15.0, 600.0))
                        .color(c.text_muted),
                )
                .child(
                    text("需要 Steam Web API 搜索与筛选，后续接入；当前可先在「解析链接」里粘贴工坊链接")
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        )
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
        .child(button(
            k,
            if s.ws_busy { "解析中…" } else { "解析" },
            Some(if s.ws_busy { &REFRESH } else { &SEARCH }),
            BtnKind::Primary,
            true,
            |s: &mut App, tx: &mut Tx| s.resolve_workshop(tx),
        ));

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
        .fill(c.page)
        .px(26.0)
        .pt(22.0)
        .pb(26.0)
        .child(head(s, k))
        .child(pane)
}
