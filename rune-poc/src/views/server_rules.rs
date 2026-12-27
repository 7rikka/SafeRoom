//! 服务器屏蔽规则弹窗与全局服务器详情抽屉
//! （对应主线 `ServerBlockDialog.vue` / `ServerDetailDrawer.vue`）。

use rune::{Color, El, ScrollSpec, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::icons::{BAN, CHECK, PLAY, PLUS, SHIELD, STAR, TRASH, X};
use crate::servers::{self, ServerBlock, ServerInfo};
use crate::theme::{BtnKind, button, tok};
use crate::App;

const KIND_LABEL: [(&str, &str, &str); 3] = [
    ("addr", "地址", "1.2.3.4 挡这个 IP 的所有端口；写全 1.2.3.4:27015 只挡这一台"),
    ("name", "服务器名", "名称里包含这段文字就挡（不分大小写）"),
    ("map", "地图", "地图名包含这段文字就挡，例如 c8m"),
];

fn kind_placeholder(kind: &str) -> &'static str {
    match kind {
        "name" => "例如：满级 / 刷分",
        "map" => "例如：c8m",
        _ => "1.2.3.4 或 1.2.3.4:27015",
    }
}

fn pill(label: &str, fg: Color, bg: Color, bd: Color) -> El {
    row()
        .h(19.0)
        .px(6.0)
        .center_y()
        .radius(4.0)
        .fill(bg)
        .border(1.0, bd)
        .child(text(label.to_owned()).font(TextStyle::new(9.5, 600.0)).color(fg))
}

/// 屏蔽规则编辑弹窗（编辑 `srv_block_draft`，点保存才落盘）
pub fn block_dialog(s: &App, k: &Kit) -> Option<El> {
    if !s.srv_block_open {
        return None;
    }
    let mut body = col().w_full().grow(1.0).min_h(0.0).px(20.0).py(14.0).gap(10.0);
    body = body.child(
        text("命中的服务器不会出现在「全部」列表里：规则挡掉的归「已屏蔽」，手动拉黑的归「黑名单」。收藏夹里已经有的照样能进。规则不分大小写，按「包含」算，空值会被忽略。".to_owned())
            .font(TextStyle::new(11.0, 400.0))
            .color(tok::text2())
            .wrap(),
    );
    if s.srv_block_draft.is_empty() {
        body = body.child(
            col()
                .w_full()
                .py(30.0)
                .center()
                .gap(6.0)
                .child(icon(&SHIELD, 24.0).color(tok::text3()))
                .child(text("还没有屏蔽规则".to_owned()).font(TextStyle::new(12.5, 550.0)).color(tok::text2()))
                .child(
                    text("这里只按名字或地图挡一类；拉黑单台不占规则，在服务器详情里点「拉黑」即可".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(tok::text3())
                        .wrap(),
                ),
        );
    }
    for (i, rule) in s.srv_block_draft.iter().enumerate() {
        let kind = rule.kind().to_owned();
        let kind_label = KIND_LABEL.iter().find(|(key, _, _)| *key == kind).map(|(_, l, _)| *l).unwrap_or("地址");
        let mut r = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .px(8.0)
            .py(6.0)
            .radius(7.0)
            .fill(tok::fill())
            .border(1.0, tok::border())
            .opacity(if rule.enabled { 1.0 } else { 0.55 });
        r = r.child(
            row()
                .w(78.0)
                .h(28.0)
                .center()
                .radius(6.0)
                .fill(tok::panel())
                .border(1.0, tok::border_strong())
                .cursor(rune::Cursor::Pointer)
                .label("切换屏蔽类型".to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if let Some(r) = s.srv_block_draft.get_mut(i) {
                        let next = match r.kind().to_owned().as_str() {
                            "addr" => "name",
                            "name" => "map",
                            _ => "addr",
                        };
                        r.kind = next.to_owned();
                    }
                })
                .child(text(kind_label.to_owned()).font(TextStyle::new(11.0, 600.0)).color(tok::text())),
        );
        r = r.child(
            row().w(0.0).grow(1.0).min_w(0.0).child(
                TextInput::new(&s.srv_block_values[i])
                    .placeholder(kind_placeholder(&kind))
                    .width(None)
                    .text_style(TextStyle::new(11.5, 400.0).mono())
                    .on_edit(move |s: &mut App| &mut s.srv_block_values[i])
                    .build(k)
                    .key(format!("srv-block-val-{i}")),
            ),
        );
        r = r.child(
            row()
                .h(26.0)
                .px(9.0)
                .center_y()
                .radius(6.0)
                .cursor(rune::Cursor::Pointer)
                .label("启用或停用这条规则".to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if let Some(r) = s.srv_block_draft.get_mut(i) {
                        r.enabled = !r.enabled;
                    }
                })
                .child(if rule.enabled {
                    pill("启用", tok::ok_text(), tok::ok_soft(), tok::ok_line())
                } else {
                    pill("停用", tok::text3(), tok::fill(), tok::border())
                }),
        );
        r = r.child(
            row()
                .size(26.0, 26.0)
                .center()
                .radius(6.0)
                .hover_fill(tok::danger().alpha(0.12))
                .cursor(rune::Cursor::Pointer)
                .label("删除这条规则".to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if i < s.srv_block_draft.len() {
                        s.srv_block_draft.remove(i);
                        if i < s.srv_block_values.len() {
                            s.srv_block_values.remove(i);
                        }
                    }
                })
                .child(icon(&TRASH, 13.0).color(tok::danger_text())),
        );
        body = body.child(r);
    }
    body = body.child(
        col()
            .w_full()
            .gap(3.0)
            .mt(6.0)
            .child(
                text("规则说明".to_owned())
                    .font(TextStyle::new(11.0, 600.0))
                    .color(tok::text3()),
            )
            .child(
                text("地址：1.2.3.4 挡这个 IP 的所有端口；写全 1.2.3.4:27015 只挡这一台。\n服务器名/地图：名称或地图里包含这段文字就挡（不分大小写）。".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3())
                    .wrap(),
            ),
    );

    let n_on = s.srv_block_draft.iter().filter(|r| r.enabled).count();
    let panel = col()
        .key("srv-block-dialog")
        .w(660.0)
        .h(490.0)
        .radius(14.0)
        .clip_rounded(14.0)
        .fill(tok::panel())
        .border(1.0, k.c.border_strong)
        .box_shadow(Shadow {
            x: 0.0,
            y: 24.0,
            blur: 64.0,
            spread: 0.0,
            color: tok::shadow().alpha(0.3),
            inset: false,
        })
        .modal::<App>(true, |s: &mut App| s.srv_block_open = false)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.srv_block_open = false)
        .child(
            row()
                .w_full()
                .px(20.0)
                .py(14.0)
                .center_y()
                .justify_between()
                .border_sides([0.0, 0.0, 1.0, 0.0], tok::border())
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&SHIELD, 16.0).color(tok::accent_text()))
                        .child(text("屏蔽列表".to_owned()).font(TextStyle::new(14.0, 650.0)).color(tok::text()))
                        .child(text(format!("{n_on} 条生效")).font(TextStyle::new(11.0, 400.0)).color(tok::text3())),
                )
                .child(
                    row()
                        .size(28.0, 28.0)
                        .center()
                        .radius(7.0)
                        .hover_fill(tok::hover_strong())
                        .cursor(rune::Cursor::Pointer)
                        .label("关闭".to_owned())
                        .on_press(|s: &mut App, _tx: &mut Tx| s.srv_block_open = false)
                        .child(icon(&X, 15.0).color(tok::text2())),
                ),
        )
        .child(body)
        .child(
            row()
                .w_full()
                .px(20.0)
                .py(12.0)
                .justify_between()
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], tok::border())
                .child(button(
                    k,
                    "添加规则",
                    Some(&PLUS),
                    BtnKind::Ghost,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        s.srv_block_draft.push(ServerBlock {
                            id: format!("blk-{}", crate::data::now_millis()),
                            kind: "addr".into(),
                            value: String::new(),
                            enabled: true,
                        });
                        s.srv_block_values.push(rune::TextEdit::new(""));
                    },
                ))
                .child(
                    row()
                        .gap(8.0)
                        .child(button(k, "取消", None, BtnKind::Normal, true, |s: &mut App, _tx: &mut Tx| {
                            s.srv_block_open = false;
                        }))
                        .child(button(k, "保存", None, BtnKind::Primary, true, |s: &mut App, _tx: &mut Tx| {
                            s.save_srv_block_dialog();
                        })),
                ),
        );
    Some(
        el()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.45))
            .center()
            .child(panel),
    )
}

/// 全局服务器详情抽屉（右侧推入，含玩家列表与 A2S_RULES 服务器 cvars）
pub fn server_detail_drawer(s: &App, k: &Kit) -> Option<El> {
    let addr = s.srv_detail_addr.as_deref()?;
    let info: Option<ServerInfo> = s
        .srv_list
        .iter()
        .find(|x| x.addr == addr)
        .cloned()
        .or_else(|| s.srv_one.clone().filter(|i| i.addr == addr));
    let loading = s.srv_detail_loading;
    let players = s.srv_detail_players.as_ref();
    let rules = s.srv_detail_rules.as_ref();
    let is_fav = s.srv_favs.iter().any(|a| a == addr);
    let is_black = s.settings.server_blacklist.iter().any(|a| a == addr);

    let mut body = col().w_full().grow(1.0).min_h(0.0).gap(14.0).px(18.0).py(14.0);
    if let Some(i) = &info {
        body = body.child(
            col()
                .w_full()
                .gap(8.0)
                .px(12.0)
                .py(10.0)
                .radius(8.0)
                .fill(tok::fill())
                .border(1.0, tok::border())
                .child(
                    text(i.name.clone())
                        .font(TextStyle::new(13.5, 650.0))
                        .color(tok::text())
                        .wrap(),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .flex_wrap()
                        .child(text(i.addr.clone()).font(TextStyle::new(11.5, 400.0).mono()).color(tok::accent_text()))
                        .child(text(format!("地图 {}", if i.map.is_empty() { "—" } else { &i.map })).font(TextStyle::new(11.0, 400.0)).color(tok::text2()))
                        .child(text(format!("{}/{} 人", i.players, i.max_players)).font(TextStyle::new(11.0, 400.0)).color(tok::text2()))
                        .child(text(if i.ping_ms > 0 { format!("{}ms", i.ping_ms) } else { "—".into() }).font(TextStyle::new(11.0, 400.0)).color(tok::text2())),
                )
                .child(
                    row()
                        .w_full()
                        .gap(5.0)
                        .flex_wrap()
                        .child(if i.vac { pill("VAC 安全", tok::ok_text(), tok::ok_soft(), tok::ok_line()) } else { el() })
                        .child(if i.password { pill("有密码", tok::warn_text(), tok::warn_soft(), tok::warn_line()) } else { el() })
                        .child(if i.bots > 0 { pill(&format!("{} 个 bot", i.bots), tok::text2(), tok::fill(), tok::border()) } else { el() })
                        .child(if !i.version.is_empty() { pill(&format!("v{}", i.version), tok::text3(), tok::fill(), tok::border()) } else { el() })
                        .child(if !i.game.is_empty() { pill(&i.game, tok::text3(), tok::fill(), tok::border()) } else { el() }),
                ),
        );
    } else {
        body = body.child(
            text(format!("{addr}\n正在读取服务器信息…"))
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text3())
                .wrap(),
        );
    }

    // 玩家列表
    body = body.child(
        text("玩家").font(TextStyle::new(12.0, 600.0)).color(tok::text3()),
    );
    let mut pl = col().w_full().gap(3.0);
    if loading {
        pl = pl.child(text("正在查询玩家列表…".to_owned()).font(TextStyle::new(11.0, 400.0)).color(tok::text3()));
    } else {
        match players {
            Some(Ok(list)) if !list.is_empty() => {
                for p in list {
                    pl = pl.child(
                        row()
                            .w_full()
                            .px(8.0)
                            .py(5.0)
                            .radius(5.0)
                            .fill(tok::panel())
                            .border(1.0, tok::border())
                            .gap(8.0)
                            .child(text(format!("{}", p.index)).font(TextStyle::new(10.0, 400.0).mono()).color(tok::text3()).w(20.0))
                            .child(text(p.name.clone()).font(TextStyle::new(11.5, 500.0)).color(tok::text()).grow(1.0).min_w(0.0).truncate())
                            .child(text(format!("{} 分", p.score)).font(TextStyle::new(10.5, 400.0).mono()).color(tok::text2()))
                            .child(text(format!("{:.0}s", p.time)).font(TextStyle::new(10.0, 400.0).mono()).color(tok::text3())),
                    );
                }
            }
            Some(Ok(_)) => {
                pl = pl.child(text("当前没有玩家。".to_owned()).font(TextStyle::new(11.0, 400.0)).color(tok::text3()));
            }
            Some(Err(e)) => {
                pl = pl.child(text(format!("玩家列表查询失败：{e}")).font(TextStyle::new(11.0, 400.0)).color(tok::warn_text()).wrap());
            }
            None => {}
        }
    }
    body = body.child(pl);

    // 服务器规则（cvars）
    body = body.child(
        row()
            .w_full()
            .gap(6.0)
            .child(text("服务器规则").font(TextStyle::new(12.0, 600.0)).color(tok::text3()))
            .child(
                text(match rules {
                    Some(Ok(list)) => format!("{}", list.len()),
                    _ => String::new(),
                })
                .font(TextStyle::new(11.0, 400.0).mono())
                .color(tok::text3()),
            ),
    );
    let mut rl = col().w_full().gap(3.0);
    if loading {
        rl = rl.child(text("正在查询服务器规则…".to_owned()).font(TextStyle::new(11.0, 400.0)).color(tok::text3()));
    } else {
        match rules {
            Some(Ok(list)) if !list.is_empty() => {
                for (name, value) in list {
                    rl = rl.child(
                        row()
                            .w_full()
                            .px(8.0)
                            .py(4.0)
                            .radius(5.0)
                            .fill(tok::panel())
                            .border(1.0, tok::border())
                            .gap(8.0)
                            .child(text(name.clone()).font(TextStyle::new(10.5, 500.0).mono()).color(tok::text2()).w(150.0).truncate())
                            .child(text(value.clone()).font(TextStyle::new(10.5, 400.0).mono()).color(tok::text()).grow(1.0).min_w(0.0).truncate()),
                    );
                }
            }
            Some(Ok(_)) => {
                rl = rl.child(text("这台服务器没有返回规则。".to_owned()).font(TextStyle::new(11.0, 400.0)).color(tok::text3()));
            }
            Some(Err(e)) => {
                rl = rl.child(text(format!("规则查询失败：{e}")).font(TextStyle::new(11.0, 400.0)).color(tok::warn_text()).wrap());
            }
            None => {}
        }
    }
    body = body.child(rl);

    let addr_conn = addr.to_owned();
    let addr_fav = addr.to_owned();
    let addr_black = addr.to_owned();
    let panel = col()
        .key("srv-detail-drawer")
        .w(460.0)
        .max_w((s.win_w as f32 - 80.0).max(320.0))
        .h_full()
        .fill(tok::panel())
        .border_sides([1.0, 0.0, 0.0, 0.0], tok::border_strong())
        .box_shadow(Shadow {
            x: -16.0,
            y: 0.0,
            blur: 40.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.2),
            inset: false,
        })
        .modal::<App>(true, |s: &mut App| s.srv_detail_addr = None)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.srv_detail_addr = None)
        .child(
            row()
                .w_full()
                .h(50.0)
                .px(18.0)
                .center_y()
                .justify_between()
                .border_sides([0.0, 0.0, 1.0, 0.0], tok::border())
                .child(text("服务器详情".to_owned()).font(TextStyle::new(14.0, 650.0)).color(tok::text()))
                .child(
                    row()
                        .size(28.0, 28.0)
                        .center()
                        .radius(7.0)
                        .hover_fill(tok::hover_strong())
                        .cursor(rune::Cursor::Pointer)
                        .label("关闭详情".to_owned())
                        .on_press(|s: &mut App, _tx: &mut Tx| s.srv_detail_addr = None)
                        .child(icon(&X, 15.0).color(tok::text2())),
                ),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(body),
        )
        .child(
            row()
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(8.0)
                .justify_between()
                .border_sides([1.0, 0.0, 0.0, 0.0], tok::border())
                .child(button(k, "进服", Some(&PLAY), BtnKind::Primary, true, move |s: &mut App, tx: &mut Tx| {
                    crate::views::toolbox::srv_connect_with(addr_conn.clone())(s, tx);
                }))
                .child(
                    row()
                        .gap(6.0)
                        .child(button(
                            k,
                            if is_fav { "取消收藏" } else { "收藏" },
                            Some(&STAR),
                            BtnKind::Normal,
                            true,
                            move |s: &mut App, _tx: &mut Tx| {
                                if let Some(pos) = s.srv_favs.iter().position(|a| a == &addr_fav) {
                                    s.srv_favs.remove(pos);
                                } else {
                                    s.srv_favs.push(addr_fav.clone());
                                }
                            },
                        ))
                        .child(button(
                            k,
                            if is_black { "移出黑名单" } else { "拉黑" },
                            Some(&BAN),
                            BtnKind::Normal,
                            true,
                            move |s: &mut App, _tx: &mut Tx| {
                                if let Some(pos) = s.settings.server_blacklist.iter().position(|a| a == &addr_black) {
                                    s.settings.server_blacklist.remove(pos);
                                    s.persist("serverBlacklist", serde_json::json!(s.settings.server_blacklist));
                                    s.toast("已从黑名单移出");
                                } else {
                                    s.settings.server_blacklist.push(addr_black.clone());
                                    s.persist("serverBlacklist", serde_json::json!(s.settings.server_blacklist));
                                    s.toast("已拉黑这台服务器");
                                }
                            },
                        )),
                ),
        );
    Some(
        row()
            .key("srv-detail-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .justify_end()
            .child(
                el()
                    .w(0.0)
                    .grow(1.0)
                    .h_full()
                    .fill(crate::theme::tok::overlay())
                    .backdrop_blur(2.0) // 主线 ServerBlockDialog .overlay: blur(2px)
                    .on_press(|s: &mut App, _tx: &mut Tx| s.srv_detail_addr = None),
            )
            .child(panel),
    )
}

#[allow(dead_code)]
fn _check(_: servers::ServerBlock, _: bool) {
    let _ = CHECK;
}
