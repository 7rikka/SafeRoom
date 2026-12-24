//! 首页（对应原版 `src/views/HomeView.vue`）：游戏状态、版本卡、Steam 状态卡、MOD 库与快捷操作。

use rune::{El, Icon, ScrollSpec, TextStyle, Tx, col, icon, row, text};
use rune_kit::Kit;

use crate::data::format_relative;
use crate::icons::{
    CHECK, CROSSHAIR, DOWNLOAD, EXTERNAL, FOLDER, GRID, LAYERS, PENCIL, PLUS, REFRESH, SLIDERS,
    STEAMID, UPDATE, WORKSHOP,
};
use crate::theme::{button, fmt_size, icon_button, BtnKind};
use crate::App;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

fn dot(on: bool) -> El {
    if on {
        row()
            .size(8.0, 8.0)
            .radius(999.0)
            .fill(crate::theme::tok::ok())
            .border(3.0, crate::theme::tok::ok().alpha(0.14))
    } else {
        row()
            .size(8.0, 8.0)
            .radius(999.0)
            .fill(crate::theme::tok::danger())
            .border(3.0, crate::theme::tok::danger().alpha(0.10))
    }
}

fn page_head(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let scanning = s.scanning;
    let can_create = s.settings.mod_libraries().is_empty();
    row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .mb(16.0)
        .child(
            col()
                .gap(3.0)
                .child(
                    text("首页")
                        .font(TextStyle::new(21.0, 650.0).tracking(0.4))
                        .color(c.text_base),
                )
                .child(
                    text("游戏状态、MOD 库与最近一次扫描")
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(button(
                    k,
                    if scanning { "扫描中…" } else { "重新扫描" },
                    Some(&REFRESH),
                    BtnKind::Ghost,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.start_scan(),
                ))
                .children(if can_create {
                    Some(button(
                        k,
                        "新建库",
                        Some(&PLUS),
                        BtnKind::Primary,
                        true,
                        |s: &mut App, _tx: &mut Tx| s.open_new_library_dialog(),
                    ))
                } else {
                    None
                }),
        )
}

fn stat_tile(label: &str, value: El, extra: Option<El>, k: &Kit) -> El {
    let c = &k.c;
    let mut t = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .px(13.0)
        .py(11.0)
        .radius(10.0)
        .fill(crate::theme::tok::text().alpha(0.028))
        .border(1.0, c.border_base)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint),
        )
        .child(value);
    if let Some(e) = extra {
        t = t.child(e);
    }
    t
}

fn big_value(v: String, k: &Kit) -> El {
    text(v)
        .font(TextStyle::new(19.0, 700.0).tracking(0.3))
        .color(k.c.text_base)
}

fn hero_card(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let game_dir = s.settings.game_dir();
    let ready = game_dir.is_some();
    let total = s.mods.iter().filter(|m| !m.archived).count();
    let enabled = s.mods.iter().filter(|m| m.enabled && !m.archived).count();
    let total_size: u64 = s.mods.iter().map(|m| m.size).sum();
    let pct = if total == 0 {
        0.0
    } else {
        enabled as f32 / total as f32
    };

    let left = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(0.0)
        .child(
            text("游戏状态")
                .font(TextStyle::new(10.0, 500.0).tracking(1.6))
                .color(c.text_faint),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .mt(7.0)
                .mb(5.0)
                .child(dot(ready))
                .child(
                    text(if ready {
                        "Left 4 Dead 2"
                    } else {
                        "未找到游戏安装"
                    })
                    .font(TextStyle::new(17.0, 650.0))
                    .color(c.text_base),
                ),
        )
        .child(
            text(
                game_dir
                    .clone()
                    .unwrap_or_else(|| "还没有定位到游戏目录，可以自动探测或手动指定".to_owned()),
            )
            .font(TextStyle::new(11.5, 400.0))
            .color(c.text_faint)
            .truncate(),
        )
        .child(
            row()
                .mt(12.0)
                .gap(7.0)
                .flex_wrap()
                .child(button(
                    k,
                    "自动探测",
                    Some(&CROSSHAIR),
                    BtnKind::Normal,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.detect_game_dir(),
                ))
                .child(button(
                    k,
                    "手动指定",
                    Some(&SLIDERS),
                    BtnKind::Ghost,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.nav = 5,
                ))
                .child(button(
                    k,
                    "打开目录",
                    Some(&FOLDER),
                    BtnKind::Ghost,
                    true,
                    move |s: &mut App, tx: &mut Tx| {
                        if let Some(dir) = s.settings.game_dir() {
                            let _ = tx.open_path(dir);
                        }
                    },
                )),
        );

    // 已启用统计的进度条：两个 grow 子项按比例分宽
    let bar = row()
        .w_full()
        .h(3.0)
        .mt(4.0)
        .radius(999.0)
        .fill(crate::theme::tok::text().alpha(0.045))
        .child(
            row()
                .h(3.0)
                .radius(999.0)
                .fill(c.bg_accent)
                .w(0.0)
                .grow(pct.max(0.0001)),
        )
        .child(
            row()
                .h(3.0)
                .w(0.0)
                .grow((1.0f32 - pct).max(0.0001)),
        );

    let stats = col()
        .w(440.0)
        .gap(10.0)
        .child(
            row()
                .gap(10.0)
                .child(stat_tile(
                    "MOD 库",
                    big_value(s.settings.mod_libraries().len().to_string(), k),
                    None,
                    k,
                ))
                .child(stat_tile("当前库 MOD", big_value(total.to_string(), k), None, k)),
        )
        .child(
            row()
                .gap(10.0)
                .child(stat_tile(
                    "已启用",
                    row()
                        .center_y()
                        .gap(1.0)
                        .child(big_value(enabled.to_string(), k))
                        .child(
                            text(format!("/{total}"))
                                .font(TextStyle::new(11.5, 500.0))
                                .color(c.text_faint),
                        ),
                    Some(bar),
                    k,
                ))
                .child(stat_tile(
                    "占用空间",
                    big_value(fmt_size(total_size), k),
                    None,
                    k,
                )),
        );

    row()
        .w_full()
        .mb(18.0)
        .gap(18.0)
        .px(18.0)
        .py(18.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(left)
        .child(stats)
}

fn version_block(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let channel = match s.settings.update_channel.as_deref() {
        Some("beta") => "测试版",
        _ => "稳定版",
    };
    let card = row()
        .w_full()
        .gap(12.0)
        .px(14.0)
        .py(13.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .center_y()
        .child(
            row()
                .size(34.0, 34.0)
                .radius(9.0)
                .center()
                .fill(c.layer_02)
                .border(1.0, c.border_base)
                .child(icon(&UPDATE, 17.0).color(c.text_muted)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .center_y()
                        .gap(7.0)
                        .flex_wrap()
                        .child(
                            text(format!("v{APP_VERSION}"))
                                .font(TextStyle::new(15.0, 700.0).tracking(0.3))
                                .color(c.text_base),
                        )
                        .child(
                            row()
                                .px(6.0)
                                .py(1.0)
                                .radius(5.0)
                                .fill(crate::theme::tok::text().alpha(0.045))
                                .border(1.0, c.border_base)
                                .child(
                                    text(channel)
                                        .font(TextStyle::new(10.0, 400.0).tracking(0.3))
                                        .color(c.text_faint),
                                ),
                        ),
                )
                .child(
                    text(match s.settings.update_last_check {
                        Some(at) => format!("上次检查：{}", crate::data::format_relative(Some(at))),
                        None => "上次检查：从未".to_owned(),
                    })
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                        .truncate(),
                ),
        )
        .child(
            row()
                .gap(7.0)
                .center_y()
                .child(button(
                    k,
                    if s.app_update_busy { "检查中…" } else { "检查更新" },
                    Some(&REFRESH),
                    BtnKind::Normal,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.start_app_update_check(),
                )),
        );
    col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .items_start()
                .gap(10.0)
                .child(
                    text("版本")
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_base),
                ),
        )
        .child(card)
}

fn steam_card(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let st = &s.steam;
    let mut actions = row().gap(6.0).center_y();
    if st.installed && st.running && st.logged_in {
        actions = actions.child(
            row()
                .h(24.0)
                .px(8.0)
                .gap(5.0)
                .center_y()
                .radius(6.0)
                .hover_fill(crate::theme::tok::text().alpha(0.05))
                .cursor(rune::Cursor::Pointer)
                .label("管理已订阅的 L4D2 MOD")
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    if s.settings.steam_api_key.as_deref().map(|k| !k.trim().is_empty()).unwrap_or(false) {
                        s.toast_info("订阅管理需要连接 Steam Web API，当前版本暂未接入");
                    } else {
                        s.toast_info("订阅列表、订阅与取消订阅只能通过 Steam Web API 操作：请在「设置 → 访问模式」填入 Steam Web API Key");
                    }
                })
                .child(icon(&WORKSHOP, 12.0).color(c.text_faint))
                .child(
                    text("订阅管理")
                        .font(TextStyle::new(11.0, 500.0))
                        .color(c.text_muted),
                ),
        );
    }
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(
            row()
                .center_y()
                .gap(6.0)
                .child(icon(&STEAMID, 15.0).color(c.text_faint))
                .child(
                    text("STEAM")
                        .font(TextStyle::new(10.0, 600.0).tracking(1.6))
                        .color(c.text_faint),
                ),
        )
        .child(
            actions.child(
                row()
                    .size(24.0, 24.0)
                    .radius(6.0)
                    .center()
                    .hover_fill(crate::theme::tok::text().alpha(0.05))
                    .cursor(rune::Cursor::Pointer)
                    .label("刷新 Steam 状态")
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.steam = crate::data::steam_status();
                        s.toast_info("已刷新 Steam 状态");
                    })
                    .child(icon(&REFRESH, 13.0).color(c.text_faint)),
            ),
        );

    let mut body = col().w_full().gap(10.0);
    if !st.installed || !st.running {
        body = body
            .child(
                row()
                    .center_y()
                    .gap(8.0)
                    .child(
                        row()
                            .size(7.0, 7.0)
                            .radius(999.0)
                            .fill(c.text_faint),
                    )
                    .child(
                        text(if st.installed {
                            "Steam 未运行"
                        } else {
                            "未检测到 Steam"
                        })
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_base),
                    ),
            )
            .child(
                text("启动并登录 Steam 后，这里会列出正在玩 L4D2 的好友。")
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_faint)
                    .wrap(),
            );
    } else if !st.logged_in {
        body = body
            .child(
                row()
                    .center_y()
                    .gap(8.0)
                    .child(
                        row()
                            .size(7.0, 7.0)
                            .radius(999.0)
                            .fill(c.text_faint),
                    )
                    .child(
                        text("Steam 未登录")
                            .font(TextStyle::new(13.5, 600.0))
                            .color(c.text_base),
                    ),
            )
            .child(
                text("Steam 正在运行，但还没有登录账号。")
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_faint)
                    .wrap(),
            );
    } else {
        let persona = st
            .persona
            .clone()
            .unwrap_or_else(|| "Steam 用户".to_owned());
        let initial = persona
            .chars()
            .find(|c| !c.is_whitespace())
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_else(|| "?".to_owned());
        body = body
            .child(
                row()
                    .gap(10.0)
                    .center_y()
                    .child(
                        row()
                            .size(64.0, 64.0)
                            .radius(14.0)
                            .center()
                            .fill(crate::theme::tok::text().alpha(0.045))
                            .border(1.0, c.border_base)
                            .child(
                                text(initial)
                                    .font(TextStyle::new(24.0, 600.0))
                                    .color(c.text_muted),
                            ),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(persona)
                                    .font(TextStyle::new(13.5, 650.0))
                                    .color(c.text_base)
                                    .truncate(),
                            )
                            .child(
                                row()
                                    .center_y()
                                    .gap(6.0)
                                    .child(
                                        row()
                                            .size(6.0, 6.0)
                                            .radius(999.0)
                                            .fill(crate::theme::tok::ok()),
                                    )
                                    .child(
                                        text("已登录 Steam")
                                            .font(TextStyle::new(11.0, 400.0))
                                            .color(c.text_faint),
                                    ),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .pt(9.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                    .child(
                        text("正在玩 L4D2 的好友")
                            .font(TextStyle::new(11.5, 600.0))
                            .color(c.text_muted),
                    )
                    .child(
                        row()
                            .px(6.0)
                            .py(1.0)
                            .radius(6.0)
                            .fill(crate::theme::tok::text().alpha(0.045))
                            .child(
                                text("0")
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(c.text_faint),
                            ),
                    ),
            )
            .child(
                text("暂无好友在玩 L4D2。")
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_faint)
                    .wrap(),
            );
    }

    col()
        .w(280.0)
        .gap(10.0)
        .px(15.0)
        .pt(14.0)
        .pb(13.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head)
        .child(body)
        .child(row().w_full().grow(1.0))
        .child(
            text(if st.installed && st.running && st.logged_in {
                "更新于刚刚".to_owned()
            } else {
                String::new()
            })
            .font(TextStyle::new(10.5, 400.0))
            .color(c.text_faint),
        )
}

fn top_row(s: &App, k: &Kit) -> El {
    row()
        .w_full()
        .mb(20.0)
        .gap(18.0)
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(18.0)
                .child(hero_card(s, k))
                .child(version_block(s, k)),
        )
        .child(steam_card(s, k))
}

fn libs_block(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let active_id = s.settings.active_library_id.clone().unwrap_or_default();
    let active_name = s
        .settings
        .active_library()
        .map(|l| l.name.clone())
        .unwrap_or_else(|| "无".to_owned());
    let scan_label = match s.scan_elapsed_ms {
        Some(ms) => format!("{} · {ms} ms", format_relative(s.settings.last_scan_at)),
        None => format_relative(s.settings.last_scan_at),
    };
    let libs = s.settings.mod_libraries();
    let mut cards: Vec<El> = Vec::new();
    for lib in libs {
        let active = lib.id == active_id;
        let id = lib.id.clone();
        let rid = lib.id.clone();
        let path = lib.path.clone();
        let name = lib.name.clone();
        let border = if active {
            crate::theme::tok::accent().alpha(0.3)
        } else {
            c.border_base
        };
        let actions = if active {
            row()
                .gap(5.0)
                .center_y()
                .child(icon(&CHECK, 13.0).color(crate::theme::tok::ok_text()))
                .child(
                    text("已启用状态写在此库")
                        .font(TextStyle::new(11.0, 400.0))
                        .color(crate::theme::tok::ok_text()),
                )
        } else {
            button(
                k,
                "切换到此库",
                None,
                BtnKind::Normal,
                true,
                move |s: &mut App, _tx: &mut Tx| s.activate_library(&id),
            )
        };
        cards.push(
            col()
                .w(320.0)
                .gap(9.0)
                .px(14.0)
                .py(13.0)
                .radius(12.0)
                .fill(c.layer_01)
                .border(1.0, border)
                .hover_border(c.border_strong)
                .child(
                    row()
                        .gap(9.0)
                        .center_y()
                        .child(
                            row()
                                .size(30.0, 30.0)
                                .radius(8.0)
                                .center()
                                .fill(crate::theme::tok::text().alpha(0.045))
                                .border(1.0, c.border_base)
                                .child(icon(&LAYERS, 16.0).color(c.text_muted)),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(0.0)
                                .child(
                                    text(name)
                                        .font(TextStyle::new(13.0, 600.0))
                                        .color(c.text_base)
                                        .truncate(),
                                )
                                .child(
                                    text("自建库")
                                        .font(TextStyle::new(10.5, 400.0))
                                        .color(c.text_faint),
                                ),
                        )
                        .children(if active {
                            Some(
                                row()
                                    .px(7.0)
                                    .py(2.0)
                                    .radius(5.0)
                                    .fill(crate::theme::tok::accent().alpha(0.08))
                                    .border(1.0, crate::theme::tok::accent().alpha(0.3))
                                    .child(
                                        text("使用中")
                                            .font(TextStyle::new(10.0, 400.0).tracking(0.4))
                                            .color(crate::theme::tok::accent_text()),
                                    ),
                            )
                        } else {
                            None
                        }),
                )
                .child(
                    text(path.clone())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                        .truncate(),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(actions)
                        .child(
                            row()
                                .w(0.0)
                                .grow(1.0),
                        )
                        .child(icon_button(k, &PENCIL, "重命名库", move |s, _tx| {
                            s.open_rename_dialog(&rid);
                        }))
                        .child(icon_button(k, &EXTERNAL, "打开目录", move |_s, tx| {
                            let _ = tx.open_path(path.clone());
                        })),
                ),
        );
    }

    if s.settings.mod_libraries().is_empty() {
        cards.push(
            row()
                .w(320.0)
                .gap(11.0)
                .center_y()
                .px(14.0)
                .py(16.0)
                .radius(12.0)
                .fill(c.layer_01)
                .border(1.0, c.border_base)
                .hover_border(crate::theme::tok::accent().alpha(0.3))
                .cursor(rune::Cursor::Pointer)
                .label("新建 MOD 库".to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| s.open_new_library_dialog())
                .child(
                    row()
                        .size(32.0, 32.0)
                        .radius(9.0)
                        .center()
                        .fill(crate::theme::tok::text().alpha(0.045))
                        .child(icon(&PLUS, 17.0).color(c.text_muted)),
                )
                .child(
                    col()
                        .gap(2.0)
                        .min_w(0.0)
                        .child(
                            text("新建 MOD 库".to_owned())
                                .font(TextStyle::new(13.0, 600.0))
                                .color(c.text_base),
                        )
                        .child(
                            text("指定任意目录，把 mod 分门别类存放".to_owned())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(c.text_faint),
                        ),
                ),
        );
    }

    col()
        .w_full()
        .mb(20.0)
        .gap(10.0)
        .child(
            row()
                .gap(10.0)
                .items_start()
                .child(
                    text("MOD 库")
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_base),
                )
                .child(
                    text(format!("当前：{active_name} · {scan_label}"))
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_faint),
                ),
        )
        .child(row().gap(12.0).flex_wrap().children(cards))
}

fn quick_card(
    k: &Kit,
    ic: &'static Icon,
    title: &str,
    desc: &str,
    nav: usize,
) -> El {
    let c = &k.c;
    row()
        .w(300.0)
        .gap(11.0)
        .center_y()
        .px(13.0)
        .py(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .hover_border(crate::theme::tok::accent().alpha(0.3))
        .cursor(rune::Cursor::Pointer)
        .label(title.to_owned())
        .on_press(move |s: &mut App, _tx: &mut Tx| s.nav = nav)
        .child(
            row()
                .size(32.0, 32.0)
                .radius(9.0)
                .center()
                .fill(crate::theme::tok::text().alpha(0.045))
                .child(icon(ic, 17.0).color(c.text_muted)),
        )
        .child(
            col()
                .gap(2.0)
                .min_w(0.0)
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(12.5, 600.0))
                        .color(c.text_base),
                )
                .child(
                    text(desc.to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        )
}

fn quick_block(k: &Kit) -> El {
    let c = &k.c;
    col()
        .w_full()
        .gap(10.0)
        .child(
            text("快捷操作")
                .font(TextStyle::new(13.5, 600.0))
                .color(c.text_base),
        )
        .child(
            row()
                .gap(10.0)
                .flex_wrap()
                .child(quick_card(
                    k,
                    &WORKSHOP,
                    "从工坊下载",
                    "粘贴工坊链接，直接下到当前库",
                    2,
                ))
                .child(quick_card(
                    k,
                    &GRID,
                    "管理 MOD",
                    "启用、禁用、查看详情",
                    1,
                ))
                .child(quick_card(
                    k,
                    &SLIDERS,
                    "设置",
                    "游戏目录、下载并发、配置位置",
                    5,
                )),
        )
}

pub fn home_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    col()
        .key("home-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .px(26.0)
        .pt(22.0)
        .pb(30.0)
        .child(page_head(s, k))
        .child(top_row(s, k))
        .child(libs_block(s, k))
        .child(quick_block(k))
        .gradient(crate::theme::tok::bg_top(), crate::theme::tok::bg_bottom())
}
