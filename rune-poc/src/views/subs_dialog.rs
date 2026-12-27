//! 「已订阅的 L4D2 MOD」对话框（对应主线 `SteamSubscriptionsDialog.vue`）。
//!
//! 首页 Steam 卡片的「订阅管理」入口打开：拉取当前 Steam 账号在 L4D2 下的订阅，
//! 支持搜索、按工坊 ID 订阅、取消订阅与在浏览器打开发布页。

use rune::{El, ScrollSpec, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::icons::{ALERT, EXTERNAL, REFRESH, WORKSHOP, X};
use crate::steamsubs::SubscribedItem;
use crate::theme::{BtnKind, button, fmt_size, tok};
use crate::App;

pub struct SubsDialog {
    pub items: Vec<SubscribedItem>,
    pub kw: rune::TextEdit,
    pub sub_id: rune::TextEdit,
    pub loading: bool,
    pub error: Option<String>,
    pub busy_id: Option<String>,
    pub subscribing: bool,
}

fn scrim(panel: El) -> El {
    el()
        .fill(tok::overlay())
        .backdrop_blur(2.0) // 主线 SteamSubscriptionsDialog .overlay: blur(2px)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(panel)
}

fn short_num(n: u64) -> String {
    if n >= 10_000 {
        format!("{:.1}w", n as f64 / 10_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn fmt_unix(sec: u64) -> String {
    if sec == 0 {
        return String::new();
    }
    let now = crate::data::now_millis() / 1000;
    let d = now.saturating_sub(sec);
    if d < 3600 {
        format!("{} 分钟前", (d / 60).max(1))
    } else if d < 86_400 {
        format!("{} 小时前", d / 3600)
    } else if d < 2_592_000 {
        format!("{} 天前", d / 86_400)
    } else {
        format!("{} 个月前", d / 2_592_000)
    }
}

fn row_item(k: &Kit, it: &SubscribedItem, busy: bool) -> El {
    let c = &k.c;
    let initial: String = it.title.chars().take(1).collect::<String>();
    let mut title_row = row()
        .gap(6.0)
        .center_y()
        .child(
            text(it.title.clone())
                .font(TextStyle::new(12.5, 600.0))
                .color(c.text_base)
                .truncate(),
        );
    if it.banned {
        title_row = title_row.child(
            el()
                .px(5.0)
                .py(1.0)
                .radius(4.0)
                .fill(tok::danger_soft())
                .child(
                    text("已封禁".to_owned())
                        .font(TextStyle::new(9.5, 600.0))
                        .color(tok::danger_text()),
                ),
        );
    }
    let mut meta = col()
        .gap(2.0)
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .child(title_row);
    let mut line = format!("#{}", it.id);
    if it.subscriptions > 0 {
        line.push_str(&format!(" · {} 订阅", short_num(it.subscriptions)));
    }
    if it.favorited > 0 {
        line.push_str(&format!(" · {} 收藏", short_num(it.favorited)));
    }
    if it.file_size > 0 {
        line.push_str(&format!(" · {}", fmt_size(it.file_size)));
    }
    meta = meta.child(
        text(line)
            .font(TextStyle::new(10.5, 400.0))
            .color(c.text_faint)
            .truncate(),
    );
    if it.time_updated > 0 {
        meta = meta.child(
            text(format!("{}更新", fmt_unix(it.time_updated)))
                .font(TextStyle::new(10.0, 400.0))
                .color(c.text_faint),
        );
    }
    let url_open = format!(
        "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
        it.id
    );
    let id_unsub = it.id.clone();
    row()
        .w_full()
        .px(16.0)
        .py(9.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], tok::line_soft())
        .child(
            el()
                .size(42.0, 42.0)
                .radius(7.0)
                .fill(tok::accent_soft())
                .center()
                .child(
                    text(initial)
                        .font(TextStyle::new(16.0, 650.0))
                        .color(tok::accent_text()),
                ),
        )
        .child(meta)
        .child(
            row()
                .size(26.0, 26.0)
                .center()
                .radius(6.0)
                .hover_fill(c.hover)
                .cursor(rune::Cursor::Pointer)
                .label("在浏览器打开发布页".to_owned())
                .on_press(move |_s: &mut App, tx: &mut Tx| {
                    let _ = tx.open_url(&url_open);
                })
                .child(icon(&EXTERNAL, 13.0).color(c.text_muted)),
        )
        .child(
            button(
                k,
                if busy { "处理中…" } else { "取消订阅" },
                None,
                BtnKind::Ghost,
                !busy,
                move |s: &mut App, _tx: &mut Tx| s.confirm_unsubscribe(&id_unsub),
            ),
        )
}

pub fn subs_dialog(s: &App, k: &Kit) -> Option<El> {
    let d = s.dlg_subs.as_ref()?;
    let c = &k.c;
    let kw: String = d.kw.text.to_owned();
    let filtered: Vec<&SubscribedItem> = d
        .items
        .iter()
        .filter(|it| {
            kw.is_empty()
                || it.title.to_lowercase().contains(&kw.to_lowercase())
                || it.id.contains(&kw)
        })
        .collect();

    let mut body = col().w_full().gap(0.0);
    if let Some(e) = &d.error {
        body = body.child(
            row()
                .w_full()
                .px(16.0)
                .py(7.0)
                .gap(6.0)
                .center_y()
                .fill(tok::danger_soft())
                .child(icon(&ALERT, 12.0).color(tok::danger_text()))
                .child(
                    text(e.clone())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(tok::danger_text())
                        .truncate(),
                ),
        );
    }
    if d.loading && d.items.is_empty() {
        body = body.child(
            col()
                .w_full()
                .py(56.0)
                .gap(8.0)
                .center()
                .child(icon(&REFRESH, 18.0).color(c.text_faint))
                .child(
                    text("正在读取订阅列表…".to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    } else if d.items.is_empty() {
        body = body.child(
            col()
                .w_full()
                .py(50.0)
                .gap(6.0)
                .center()
                .child(icon(&WORKSHOP, 20.0).color(c.text_faint))
                .child(
                    text("还没有订阅任何 L4D2 MOD".to_owned())
                        .font(TextStyle::new(13.0, 600.0))
                        .color(c.text_base),
                )
                .child(
                    text("在上方粘贴创意工坊物品 ID 或链接即可订阅，订阅后会出现在这里。".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    } else if filtered.is_empty() {
        body = body.child(
            col()
                .w_full()
                .py(50.0)
                .center()
                .child(
                    text(format!("没有匹配「{kw}」的订阅"))
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    } else {
        for it in filtered {
            body = body.child(row_item(k, it, d.busy_id.as_deref() == Some(&it.id)));
        }
    }

    let panel = col()
        .key("subs-dialog")
        .w(680.0)
        .max_h(680.0)
        .radius(16.0)
        .clip_rounded(16.0)
        .fill(tok::panel())
        .border(1.0, tok::border_strong())
        .box_shadow(Shadow {
            x: 0.0,
            y: 24.0,
            blur: 64.0,
            spread: 0.0,
            color: tok::shadow().alpha(0.3),
            inset: false,
        })
        .modal::<App>(true, |s: &mut App| s.dlg_subs = None)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.dlg_subs = None)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(10.0)
                .px(18.0)
                .py(13.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
                .child(
                    row()
                        .center_y()
                        .gap(8.0)
                        .child(icon(&WORKSHOP, 15.0).color(tok::accent_text()))
                        .child(
                            text("已订阅的 L4D2 MOD".to_owned())
                                .font(TextStyle::new(14.0, 650.0))
                                .color(c.text_base),
                        )
                        .child(
                            text(format!("{} 项", d.items.len()))
                                .font(TextStyle::new(11.0, 400.0))
                                .color(c.text_faint),
                        ),
                )
                .child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(
                            row()
                                .size(28.0, 28.0)
                                .center()
                                .radius(7.0)
                                .hover_fill(c.hover)
                                .cursor(rune::Cursor::Pointer)
                                .label("刷新订阅列表".to_owned())
                                .on_press(|s: &mut App, _tx: &mut Tx| s.start_subs_load())
                                .child(icon(&REFRESH, 14.0).color(c.text_muted)),
                        )
                        .child(
                            row()
                                .size(28.0, 28.0)
                                .center()
                                .radius(7.0)
                                .hover_fill(c.hover)
                                .cursor(rune::Cursor::Pointer)
                                .label("关闭".to_owned())
                                .on_press(|s: &mut App, _tx: &mut Tx| s.dlg_subs = None)
                                .child(icon(&X, 15.0).color(c.text_faint)),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .px(16.0)
                .py(12.0)
                .child(
                    TextInput::new(&d.kw)
                        .placeholder("搜索标题或工坊 ID")
                        .width(Some(280.0))
                        .clear_button()
                        .on_edit(|s: &mut App| &mut s.dlg_subs.as_mut().unwrap().kw)
                        .build(k)
                        .key("subs-kw"),
                )
                .child(row().w(0.0).grow(1.0))
                .child(
                    TextInput::new(&d.sub_id)
                        .placeholder("订阅：工坊 ID 或链接")
                        .width(Some(190.0))
                        .on_edit(|s: &mut App| &mut s.dlg_subs.as_mut().unwrap().sub_id)
                        .on_submit(|s: &mut App, _tx: &mut Tx| {
                            let raw = s.dlg_subs.as_ref().map(|d| d.sub_id.text.to_owned()).unwrap_or_default();
                            s.subs_subscribe(&raw);
                        })
                        .build(k)
                        .key("subs-id"),
                )
                .child(
                    button(
                        k,
                        if d.subscribing { "订阅中…" } else { "订阅" },
                        None,
                        BtnKind::Primary,
                        !d.subscribing,
                        |s: &mut App, _tx: &mut Tx| {
                            let raw = s.dlg_subs.as_ref().map(|d| d.sub_id.text.to_owned()).unwrap_or_default();
                            s.subs_subscribe(&raw);
                        },
                    ),
                ),
        )
        .child(
            el()
                .w_full()
                .min_h(0.0)
                .max_h(470.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(body),
        )
        .child(
            row()
                .w_full()
                .px(16.0)
                .py(10.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                .child(
                    text("取消订阅会立即作用到当前 Steam 账号，游戏下次启动时生效。".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                ),
        );
    Some(scrim(panel))
}
