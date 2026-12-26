//! 首页（对应原版 `src/views/HomeView.vue`）：游戏状态、版本卡、Steam 状态卡、MOD 库与快捷操作。
//!
//! 版式按主线实测 DOM 指标逐项对齐：文字行高用 `.lh(...)` 显式给（Rune 默认 1.25×字号，
//! 主线浏览器 normal ≈ 1.32×），带 1px 边框的卡片内边距补 0.5（主线边框参与布局，
//! Rune 边框不占位），这样内容起点与总高都和主线一致。

use std::path::Path;

use rune::{
    El, GridTrack, Icon, ScrollSpec, Shadow, SurfaceFit, TextStyle, Tx, col, el, hex, icon, row,
    text,
};
use rune_kit::Kit;

use crate::data::{self, format_relative};
use crate::icons::{
    CHECK, CROSSHAIR, DOWNLOAD, EXTERNAL, FOLDER, GRID, LAYERS, PENCIL, PLUS, REFRESH, SLIDERS,
    STEAMID, UPDATE, WORKSHOP,
};
use crate::theme::{accent_grad, button, button_ic, cur as tokcur, fmt_size, icon_button, BtnKind};
use crate::App;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

fn dot(on: bool) -> El {
    let t = tokcur();
    let (fill, halo) = if on {
        (t.ok, t.ok_soft)
    } else {
        (t.danger, t.danger_soft)
    };
    // 主线 .dot：8×8 实心圆 + box-shadow 0 0 0 3px 语义淡色（向外扩 3px 光晕）
    el()
        .size(8.0, 8.0)
        .radius(4.0)
        .fill(fill)
        .box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 3.0,
            color: halo,
            inset: false,
        })
}

fn page_head(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let scanning = s.scanning;
    let can_create = s.settings.mod_libraries().is_empty();
    let mut scan_btn = button(
        k,
        "重新扫描",
        Some(&REFRESH),
        BtnKind::Ghost,
        true,
        |s: &mut App, _tx: &mut Tx| s.start_scan(),
    );
    if scanning {
        // 主线 :disabled .btn { opacity: .45 }
        scan_btn = scan_btn.opacity(0.45);
    }
    row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .mb(16.0)
        .child(
            col()
                .gap(0.0)
                .child(
                    text("首页")
                        .font(TextStyle::new(21.0, 650.0).tracking(0.4).lh(28.06))
                        .color(c.text_base),
                )
                .child(
                    text("游戏状态、MOD 库与最近一次扫描")
                        .font(TextStyle::new(12.0, 400.0).lh(15.82))
                        .color(c.text_faint)
                        .mt(3.0),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .child(scan_btn)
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
    let t = tokcur();
    let mut tile = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .px(13.0)
        .pt(11.0)
        .pb(11.5)
        .radius(if t.wuli { 14.0 } else { 10.0 })
        .fill(t.fill_soft)
        .border(1.0, c.border_base)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, 400.0).lh(14.29))
                .color(c.text_faint)
                .mt(4.08),
        )
        .child(value.mt(5.01));
    if let Some(e) = extra {
        tile = tile.child(e);
    }
    tile
}

fn big_value(v: String, k: &Kit) -> El {
    text(v)
        .font(TextStyle::new(19.0, 700.0).tracking(0.3).lh(25.0).features("'tnum' 1"))
        .color(k.c.text_base)
}

fn hero_card(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let t = tokcur();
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

    // 游戏路径按磁盘真实大小写显示（主线 real_case_path）
    let shown_dir = game_dir
        .as_deref()
        .map(|d| data::real_case_path(Path::new(d)));

    let left = col()
        .w_full()
        .min_w(0.0)
        .gap(0.0)
        // 主线里 .eyebrow 是 inline span，被父级 14px 行盒包着（行盒 18.88 高，字身下沉 4.59）
        .child(
            row().h(18.88).items_start().child(
                text("游戏状态")
                    .font(TextStyle::new(10.0, 500.0).tracking(1.6).lh(13.27))
                    .color(c.text_faint)
                    .mt(4.59),
            ),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .h(22.45)
                .mt(7.0)
                .mb(5.0)
                .child(dot(ready))
                .child(
                    text(if ready {
                        "Left 4 Dead 2"
                    } else {
                        "未找到游戏安装"
                    })
                    .font(TextStyle::new(17.0, 650.0).lh(22.45))
                    .color(c.text_base),
                ),
        )
        .child(
            text(
                shown_dir
                    .clone()
                    .unwrap_or_else(|| "还没有定位到游戏目录，可以自动探测或手动指定".to_owned()),
            )
            .font(TextStyle::new(11.5, 400.0).tracking(-0.2).lh(13.27).mono())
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

    // 已启用统计的进度条（主线 .bar：高 3、上距 8、轨道 var(--fill)、填充横向主色渐变）
    let (grad_from, grad_to) = accent_grad(&t);
    let mut bar = row()
        .w_full()
        .h(3.0)
        .mt(8.0)
        .radius(999.0)
        .fill(t.fill);
    if pct > 0.0 {
        let fill = row()
            .h(3.0)
            .radius(999.0)
            .w(0.0)
            .grow(pct)
            .fill(grad_from)
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [(0.0, grad_from), (1.0, grad_to)],
            );
        bar = bar.child(fill);
        if pct < 1.0 {
            bar = bar.child(row().h(3.0).w(0.0).grow(1.0 - pct));
        }
    }
    let bar_el = bar;

    let stats = col().w_full().min_w(0.0).gap(10.0).child(
        row()
            .w_full()
            .gap(10.0)
            .child(stat_tile(
                "MOD 库",
                big_value(s.settings.mod_libraries().len().to_string(), k),
                None,
                k,
            ))
            .child(stat_tile(
                "当前库 MOD",
                big_value(total.to_string(), k),
                None,
                k,
            )),
    );
    let pct_text = format!("/{total}");
    let stats = stats.child(
        row()
            .w_full()
            .gap(10.0)
            .child(stat_tile(
                "已启用",
                row()
                    .items_baseline()
                    .gap(0.0)
                    .child(big_value(enabled.to_string(), k))
                    .child(
                        text(pct_text)
                            .font(TextStyle::new(11.5, 500.0).lh(14.8))
                            .color(c.text_faint),
                    ),
                Some(bar_el),
                k,
            ))
            .child(stat_tile(
                "占用空间",
                big_value(fmt_size(total_size), k),
                None,
                k,
            )),
    );

    // 主线 .hero：两列 minmax(260,1fr) minmax(340,1.15fr)，@media (max-width:720px) 并回单列
    let mut hero = col()
        .w_full()
        .gap(18.0)
        .px(18.5)
        .py(18.5)
        .radius(if t.wuli { 18.0 } else { 12.0 })
        .fill(c.layer_01)
        .border(1.0, c.border_base);
    if s.win_w > 720.0 {
        hero = hero.grid_columns(&[
            GridTrack::new(260.0, 1.0),
            GridTrack::new(340.0, 1.15),
        ]);
    }
    hero.child(left).child(stats)
}

fn version_block(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let t = tokcur();
    let channel = match s.settings.update_channel.as_deref() {
        Some("beta") => "测试版",
        _ => "稳定版",
    };
    // 说明行（顺序对齐主线 updateNote：报错 > 有新版本 > 已是最新 > 上次检查时间）
    let (note, note_warn, has_newer, new_label) = match &s.app_update_result {
        Some(Err(e)) => (format!("上次检查没成功：{e}"), true, false, String::new()),
        Some(Ok(uc)) if uc.newer => {
            let label = if uc.channel == "beta" && !uc.latest.ends_with("-beta") {
                format!("{}-beta", uc.latest)
            } else {
                uc.latest.clone()
            };
            let size = uc.size.unwrap_or(0);
            let text = if size > 0 {
                format!("发现新版本 {label}（{}）", fmt_size(size))
            } else {
                format!("发现新版本 {label}")
            };
            (text, false, true, label)
        }
        Some(Ok(uc)) => (
            format!("已是最新版本（{}）", uc.current),
            false,
            false,
            String::new(),
        ),
        None => (
            format!(
                "上次检查：{}",
                format_relative(s.settings.update_last_check)
            ),
            false,
            false,
            String::new(),
        ),
    };

    let icon_box_fill = if has_newer { t.accent_soft } else { t.fill };
    let icon_box_line = if has_newer { t.accent_line } else { t.border };
    let icon_fg = if has_newer { c.text_accent } else { c.text_muted };
    let mut line = row()
        .center_y()
        .gap(7.0)
        .flex_wrap()
        .child(
            text(format!("v{APP_VERSION}"))
                .font(TextStyle::new(15.0, 700.0).tracking(0.3).lh(19.9).features("'tnum' 1"))
                .color(c.text_base),
        )
        .child(
            row()
                .px(6.5)
                .py(1.5)
                .radius(5.0)
                .fill(t.fill)
                .border(1.0, c.border_base)
                .child(
                    text(channel)
                        .font(TextStyle::new(10.0, 400.0).tracking(0.3).lh(13.27))
                        .color(c.text_faint),
                ),
        );
    if has_newer {
        line = line
            .child(
                text("→")
                    .font(TextStyle::new(12.0, 400.0).lh(15.82))
                    .color(c.text_faint),
            )
            .child(
                text(new_label)
                    .font(TextStyle::new(13.0, 650.0).lh(17.16).features("'tnum' 1"))
                    .color(c.text_accent),
            );
    }

    let mut card = row()
        .w_full()
        .gap(12.0)
        .px(14.5)
        .py(13.5)
        .radius(if t.wuli { 18.0 } else { 12.0 })
        .fill(c.layer_01)
        .border(1.0, if has_newer { t.accent_line } else { c.border_base })
        .center_y();
    if has_newer {
        // 主线 .ver-card.fresh：整卡描一圈强调色（边框本身 + 1px inset 主色线）
        card = card.box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 1.0,
            color: t.accent_line,
            inset: true,
        });
    }
    let card = card
        .child(
            row()
                .size(34.0, 34.0)
                .radius(9.0)
                .center()
                .fill(icon_box_fill)
                .border(1.0, icon_box_line)
                .child(icon(if has_newer { &DOWNLOAD } else { &UPDATE }, 17.0).color(icon_fg)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(0.0)
                .child(line)
                .child(
                    text(note)
                        .font(TextStyle::new(11.0, 400.0).lh(14.8))
                        .color(if note_warn {
                            t.danger_text
                        } else {
                            c.text_faint
                        })
                        .truncate()
                        .mt(3.0),
                ),
        )
        .child(
            row()
                .gap(7.0)
                .center_y()
                .child(button_ic(
                    k,
                    if s.app_update_busy {
                        "检查中…"
                    } else {
                        "检查更新"
                    },
                    Some(&REFRESH),
                    13.0,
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
                .items_baseline()
                .gap(10.0)
                .child(
                    text("版本")
                        .font(TextStyle::new(13.5, 600.0).lh(18.37))
                        .color(c.text_base),
                ),
        )
        .child(card)
}

fn steam_card(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let t = tokcur();
    let st = &s.steam;
    let logged = st.running && st.logged_in;
    let api_ready = s
        .settings
        .steam_api_key
        .as_deref()
        .map(|k| !k.trim().is_empty())
        .unwrap_or(false);

    let mut actions = row().gap(2.0).center_y();
    if logged {
        let manage_fg = if api_ready { c.text_muted } else { c.text_faint };
        actions = actions.child(
            row()
                .h(24.0)
                .px(7.0)
                .gap(4.0)
                .center_y()
                .radius(6.0)
                .hover_fill(t.hover)
                .cursor(rune::Cursor::Pointer)
                .label("管理已订阅的 L4D2 MOD")
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    let key_ok = s
                        .settings
                        .steam_api_key
                        .as_deref()
                        .map(|k| !k.trim().is_empty())
                        .unwrap_or(false);
                    if key_ok {
                        s.toast_info("订阅管理需要连接 Steam Web API，当前版本暂未接入");
                    } else {
                        s.toast_info("订阅列表、订阅与取消订阅只能通过 Steam Web API 操作：请在「设置 → 访问模式」填入 Steam Web API Key");
                    }
                })
                .child(icon(&WORKSHOP, 12.0).color(manage_fg))
                .child(
                    text("订阅管理")
                        .font(TextStyle::new(10.5, 600.0).lh(13.78).features("'tnum' 1"))
                        .color(manage_fg),
                ),
        );
    }
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .center_y()
                .gap(6.0)
                .child(icon(&STEAMID, 15.0).color(c.text_faint))
                .child(
                    text("STEAM")
                        .font(TextStyle::new(10.0, 600.0).tracking(1.6).lh(13.27))
                        .color(c.text_faint),
                ),
        )
        .child(
            actions.child(
                row()
                    .size(24.0, 24.0)
                    .radius(6.0)
                    .center()
                    .hover_fill(t.hover)
                    .cursor(rune::Cursor::Pointer)
                    .label("刷新 Steam 状态")
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        s.steam = data::steam_status();
                        s.toast_info("已刷新 Steam 状态");
                    })
                    .child(icon(&REFRESH, 13.0).color(c.text_faint)),
            ),
        );

    let state_row = |label: &'static str| -> El {
        row()
            .center_y()
            .gap(8.0)
            .child(el().size(7.0, 7.0).radius(3.5).fill(c.text_faint))
            .child(
                text(label)
                    .font(TextStyle::new(13.5, 600.0).lh(18.37))
                    .color(c.text_base),
            )
    };

    let mut body = col().w_full().gap(10.0);
    if !logged {
        let (label, note) = if st.running {
            (
                "Steam 未登录",
                "Steam 正在运行，但还没有登录账号。",
            )
        } else {
            (
                "Steam 未运行",
                "启动并登录 Steam 后，这里会列出正在玩 L4D2 的好友。",
            )
        };
        body = body.child(state_row(label)).child(
            text(note)
                .font(TextStyle::new(11.5, 400.0).lh(17.25))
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
        let avatar_el: El = match st.avatar.as_deref() {
            Some(bytes) => {
                let img = s
                    .store
                    .lock()
                    .ok()
                    .and_then(|mut store| store.thumb_bytes("steam-avatar", Some(bytes), 64.0));
                match img {
                    Some(im) => el()
                        .size(64.0, 64.0)
                        .clip_rounded(14.0)
                        .fill(t.fill)
                        .border(1.0, c.border_base)
                        .pixels_fit(im.pixels(), SurfaceFit::Fill),
                    None => placeholder_avatar(&initial, k),
                }
            }
            None => placeholder_avatar(&initial, k),
        };
        body = body
            .child(
                row()
                    .gap(10.0)
                    .center_y()
                    .min_w(0.0)
                    .child(avatar_el)
                    .child(
                        col()
                            .gap(2.0)
                            .min_w(0.0)
                            .child(
                                text(persona)
                                    .font(TextStyle::new(13.5, 650.0).lh(18.37))
                                    .color(c.text_base)
                                    .truncate(),
                            )
                            .child(
                                row()
                                    .center_y()
                                    .gap(6.0)
                                    .child(el().size(6.0, 6.0).radius(3.0).fill(t.ok))
                                    .child(
                                        text("已登录 Steam")
                                            .font(TextStyle::new(11.0, 400.0).lh(14.8))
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
                    .gap(8.0)
                    .pt(9.5)
                    .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                    .child(
                        text("正在玩 L4D2 的好友")
                            .font(TextStyle::new(11.5, 600.0).lh(15.77))
                            .color(c.text_muted),
                    )
                    .child(
                        row()
                            .px(6.0)
                            .py(1.0)
                            .radius(6.0)
                            .fill(t.fill)
                            .child(
                                text("0")
                                    .font(TextStyle::new(10.5, 600.0).lh(13.77).features("'tnum' 1"))
                                    .color(c.text_faint),
                            ),
                    ),
            )
            .child(
                text("暂无好友在玩 L4D2。")
                    .font(TextStyle::new(11.5, 400.0).lh(17.25))
                    .color(c.text_faint)
                    .wrap(),
            );
    }

    col()
        .min_w(0.0)
        .gap(10.0)
        .px(15.5)
        .pt(14.5)
        .pb(13.5)
        .radius(if t.wuli { 18.0 } else { 12.0 })
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head)
        .child(body)
        .child(row().w_full().grow(1.0))
        .child(
            text(if logged {
                "更新于刚刚".to_owned()
            } else {
                String::new()
            })
            .font(TextStyle::new(10.5, 400.0).lh(13.77))
            .color(c.text_faint)
            .pt(2.0),
        )
}

fn placeholder_avatar(initial: &str, k: &Kit) -> El {
    let c = &k.c;
    let t = tokcur();
    row()
        .size(64.0, 64.0)
        .radius(14.0)
        .center()
        .fill(t.fill)
        .border(1.0, c.border_base)
        .child(
            text(initial.to_owned())
                .font(TextStyle::new(24.0, 600.0))
                .color(c.text_muted),
        )
}

fn top_row(s: &App, k: &Kit) -> El {
    // 主线 .top-row：grid minmax(0,3fr) minmax(250px,1fr)，gap 18；
    // @media (max-width:1100px) 并回单列，Steam 卡跟到版本下面、库列表上面
    let mut out = col().w_full().mb(20.0).gap(18.0);
    if s.win_w > 1100.0 {
        out = out.grid_columns(&[
            GridTrack::new(0.0, 3.0),
            GridTrack::new(250.0, 1.0),
        ]);
    }
    out.child(
        col()
            .min_w(0.0)
            .w_full()
            .gap(18.0)
            .child(hero_card(s, k))
            .child(version_block(s, k)),
    )
    .child(steam_card(s, k))
}

fn libs_block(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let t = tokcur();
    let active_id = s.settings.active_library_id.clone().unwrap_or_default();
    let active_name = s
        .settings
        .active_library()
        .map(|l| l.name.clone())
        .unwrap_or_else(|| "无".to_owned());
    let scan_label = if s.scanning {
        "扫描中…".to_owned()
    } else if s.settings.last_scan_at.is_none() {
        "还没有扫描过".to_owned()
    } else {
        match s.scan_elapsed_ms {
            Some(ms) => format!("{} · {ms} ms", format_relative(s.settings.last_scan_at)),
            None => format_relative(s.settings.last_scan_at),
        }
    };
    let libs = s.settings.mod_libraries();
    let mut cards: Vec<El> = Vec::new();
    for lib in libs {
        let active = lib.id == active_id;
        let id = lib.id.clone();
        let rid = lib.id.clone();
        let path = lib.path.clone();
        let name = lib.name.clone();

        let mut card = col()
            .min_w(0.0)
            .gap(9.0)
            .px(14.5)
            .py(13.5)
            .radius(if t.wuli { 16.0 } else { 12.0 })
            .fill(c.layer_01)
            .border(1.0, if active { t.accent_line } else { c.border_base });
        if active {
            // 主线 .lib-card.active：border 主色线 + shadow-sm + 1px inset 主色线
            card = card
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 3.0,
                    spread: 0.0,
                    color: t.shadow.alpha(0.10),
                    inset: false,
                })
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 0.0,
                    spread: 1.0,
                    color: t.accent_line,
                    inset: true,
                });
        } else {
            card = card.hover_border(c.border_strong);
        }

        let actions = if active {
            row()
                .gap(5.0)
                .center_y()
                .child(icon(&CHECK, 13.0).color(t.ok_text))
                .child(
                    text("已启用状态写在此库")
                        .font(TextStyle::new(11.0, 400.0).lh(14.8))
                        .color(t.ok_text),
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

        card = card
            .child(
                row()
                    .w_full()
                    .gap(9.0)
                    .center_y()
                    .min_w(0.0)
                    .child(
                        row()
                            .size(30.0, 30.0)
                            .radius(8.0)
                            .center()
                            .fill(t.fill)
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
                                    .font(TextStyle::new(13.0, 600.0).lh(16.9))
                                    .color(c.text_base)
                                    .truncate(),
                            )
                            .child(
                                text("自建库")
                                    .font(TextStyle::new(10.5, 400.0).lh(13.65))
                                    .color(c.text_faint),
                            ),
                    )
                    .children(if active {
                        Some(
                            row()
                                .px(7.5)
                                .py(2.5)
                                .radius(5.0)
                                .fill(t.accent_soft)
                                .border(1.0, t.accent_line)
                                .child(
                                    text("使用中")
                                        .font(TextStyle::new(10.0, 400.0).tracking(0.4).lh(13.27))
                                        .color(t.accent_text),
                                ),
                        )
                    } else {
                        None
                    }),
            )
            .child(
                text(path.clone())
                    .font(TextStyle::new(11.0, 400.0).tracking(-0.2).lh(12.76).mono())
                    .color(c.text_faint)
                    .truncate(),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .pt(4.0)
                    .child(actions)
                    .child(icon_button(k, &PENCIL, "重命名库", move |s, _tx| {
                        s.open_rename_dialog(&rid);
                    }))
                    .child(icon_button(k, &EXTERNAL, "打开目录", move |_s, tx| {
                        let _ = tx.open_path(path.clone());
                    })),
            );
        cards.push(card);
    }

    if s.settings.mod_libraries().is_empty() {
        cards.push(
            col()
                .min_w(0.0)
                .min_h(118.0)
                .gap(6.0)
                .px(14.5)
                .py(13.5)
                .radius(if t.wuli { 16.0 } else { 12.0 })
                .items_start()
                .justify_center()
                .fill(rune::Color::TRANSPARENT)
                .border(1.0, c.border_strong)
                .hover_border(t.accent_line)
                .hover_fill(t.accent_soft)
                .cursor(rune::Cursor::Pointer)
                .label("新建 MOD 库".to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| s.open_new_library_dialog())
                .child(
                    row()
                        .size(32.0, 32.0)
                        .radius(9.0)
                        .center()
                        .fill(t.accent_soft)
                        .border(1.0, t.accent_line)
                        .child(icon(&PLUS, 18.0).color(t.accent_text)),
                )
                .child(
                    text("新建 MOD 库".to_owned())
                        .font(TextStyle::new(13.0, 600.0).lh(16.9))
                        .color(c.text_muted),
                )
                .child(
                    text("指定任意目录，把 mod 分门别类存放".to_owned())
                        .font(TextStyle::new(11.0, 400.0).lh(14.8))
                        .color(c.text_faint),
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
                .items_baseline()
                .child(
                    text("MOD 库")
                        .font(TextStyle::new(13.5, 600.0).lh(18.37))
                        .color(c.text_base),
                )
                .child(
                    text(format!("当前：{active_name} · {scan_label}"))
                        .font(TextStyle::new(14.0, 400.0).lh(18.88))
                        .color(c.text_faint),
                ),
        )
        .child(
            el()
                .w_full()
                .auto_fill_columns(268.0)
                .gap(12.0)
                .children(cards),
        )
}

fn quick_card(
    k: &Kit,
    ic: &'static Icon,
    title: &str,
    desc: &str,
    nav: usize,
) -> El {
    let c = &k.c;
    let t = tokcur();
    row()
        .min_w(0.0)
        .gap(11.0)
        .center_y()
        .px(13.5)
        .py(12.5)
        .radius(if t.wuli { 16.0 } else { 12.0 })
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .hover_border(t.accent_line)
        .cursor(rune::Cursor::Pointer)
        .label(title.to_owned())
        .on_press(move |s: &mut App, _tx: &mut Tx| s.nav = nav)
        .child(
            row()
                .size(32.0, 32.0)
                .radius(9.0)
                .center()
                .fill(t.fill)
                .child(icon(ic, 17.0).color(c.text_muted)),
        )
        .child(
            col()
                .gap(2.0)
                .min_w(0.0)
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(12.5, 600.0).lh(16.33))
                        .color(c.text_base),
                )
                .child(
                    text(desc.to_owned())
                        .font(TextStyle::new(11.0, 400.0).lh(14.8))
                        .color(c.text_faint),
                ),
        )
}

fn quick_block(k: &Kit) -> El {
    let c = &k.c;
    col()
        .w_full()
        .mb(20.0)
        .gap(10.0)
        .child(
            row()
                .items_baseline()
                .child(
                    text("快捷操作")
                        .font(TextStyle::new(13.5, 600.0).lh(18.37))
                        .color(c.text_base),
                ),
        )
        .child(
            el()
                .w_full()
                .auto_fill_columns(230.0)
                .gap(10.0)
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
    // 留白皮肤：.view padding 22 26 30 + scrollbar-gutter: stable（右侧常驻 10px 槽）。
    // 雾璃皮肤：[data-skin=wuli] 下 .main 左右各留 12、.view padding-left 24 / right 0，
    // 于是卡片左缘落在 36、右缘落在窗口宽 -12，内容宽正好和主线 1272 一致。
    let wuli = tokcur().wuli;
    col()
        .key("home-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .pl(if wuli { 36.0 } else { 26.0 })
        .pt(22.0)
        .pr(if wuli { 12.0 } else { 36.0 })
        .pb(if wuli { 12.0 } else { 30.0 })
        .child(page_head(s, k))
        .child(top_row(s, k))
        .child(libs_block(s, k))
        .child(quick_block(k))
}
