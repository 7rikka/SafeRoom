//! 首启访问模式选择（对应原版 `RequestModeDialog.vue`）。
//!
//! 全新安装第一次启动时的必答题：先选匿名模式还是自带 Steam Web API Key。
//! 不能点遮罩 / Esc 关掉；选完点「进入应用」才放行，之后若还没有 MOD 库再弹建库引导。

use rune::{El, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::icons::{ALERT, CHECK, EYE, EYE_OFF, KEY};
use crate::theme::{BtnKind, button};
use crate::App;

fn scrim(panel: El) -> El {
    el()
        .fill(crate::theme::tok::overlay())
        .backdrop_blur(4.0) // 主线 RequestModeDialog .overlay: blur(4px)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(panel)
}

fn dialog_panel(k: &Kit) -> El {
    col()
        .radius(14.0)
        .clip_rounded(14.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_strong)
        .box_shadow(Shadow {
            x: 0.0,
            y: 20.0,
            blur: 56.0,
            spread: 0.0,
            color: crate::theme::tok::shadow().alpha(0.24),
            inset: false,
        })
}

fn tag_chip(_k: &Kit, label: &str, warn: bool) -> El {
    let (fg, bg, bd) = if warn {
        (
            crate::theme::tok::warn_text(),
            crate::theme::tok::warn().alpha(0.10),
            crate::theme::tok::warn().alpha(0.30),
        )
    } else {
        (
            crate::theme::tok::ok_text(),
            crate::theme::tok::ok().alpha(0.10),
            crate::theme::tok::ok().alpha(0.30),
        )
    };
    row()
        .px(7.0)
        .py(1.0)
        .radius(999.0)
        .fill(bg)
        .border(1.0, bd)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.0, 500.0))
                .color(fg),
        )
}

fn choice_card(
    k: &Kit,
    selected: bool,
    idx: usize,
    ic: &'static rune::Icon,
    title: &str,
    desc: &str,
    tag: (&str, bool),
) -> El {
    let c = &k.c;
    col()
        .w(0.0)
        .grow(1.0)
        .gap(6.0)
        .px(14.0)
        .py(12.0)
        .radius(11.0)
        .border(1.0, if selected {
            crate::theme::tok::accent_line()
        } else {
            c.border_base
        })
        .fill(if selected {
            crate::theme::tok::accent_soft()
        } else {
            crate::theme::tok::panel2()
        })
        .hover_border(if selected {
            crate::theme::tok::accent_line()
        } else {
            c.border_strong
        })
        .cursor(rune::Cursor::Pointer)
        .label(format!("{title}：{desc}"))
        .on_press(move |s: &mut App, _tx: &mut Tx| s.rm_choose(idx))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    icon(ic, 18.0).color(if selected {
                        crate::theme::tok::accent_text()
                    } else {
                        c.text_muted
                    }),
                )
                .children(if selected {
                    Some(icon(&CHECK, 15.0).color(crate::theme::tok::accent_text()))
                } else {
                    None
                }),
        )
        .child(
            text(title.to_owned())
                .font(TextStyle::new(13.0, 650.0))
                .color(c.text_base),
        )
        .child(
            text(desc.to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_muted)
                .wrap(),
        )
        .child(row().w_full().mt(2.0).child(tag_chip(k, tag.0, tag.1)))
}

fn error_box(_k: &Kit, msg: &str) -> El {
    row()
        .w_full()
        .items_start()
        .gap(8.0)
        .px(11.0)
        .py(8.0)
        .radius(8.0)
        .fill(crate::theme::tok::danger().alpha(0.07))
        .border(1.0, crate::theme::tok::danger().alpha(0.28))
        .child(icon(&ALERT, 14.0).color(crate::theme::tok::accent_text()))
        .child(
            text(msg.to_owned())
                .font(TextStyle::new(11.5, 500.0))
                .color(crate::theme::tok::accent_text())
                .wrap(),
        )
}

/// 首启访问模式对话框；`s.dlg_request_mode` 为 `None` 时不渲染。
pub fn request_mode_dialog(s: &App, k: &Kit) -> Option<El> {
    let d = s.dlg_request_mode.as_ref()?;
    let c = &k.c;
    let api = d.mode == 1;
    let key_valid = s.rm_key_valid();
    let can_submit = s.rm_can_submit();

    let header = col()
        .w_full()
        .gap(5.0)
        .px(22.0)
        .pt(20.0)
        .pb(14.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            text("首次使用".to_owned())
                .font(TextStyle::new(10.0, 600.0).tracking(1.6))
                .color(c.text_faint),
        )
        .child(
            text("选择读取工坊信息的方式".to_owned())
                .font(TextStyle::new(18.0, 650.0))
                .color(c.text_base),
        )
        .child(
            text("这一步决定工坊浏览、详情和服务器列表走哪条链路。以后随时能在「设置 → 访问模式」里改。".to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(c.text_muted)
                .wrap(),
        );

    let choices = row()
        .w_full()
        .gap(10.0)
        .child(choice_card(
            k,
            !api,
            0,
            &EYE_OFF,
            "匿名模式",
            "不用申请 Key。工坊与服务器列表走内置中转，详情走匿名接口。",
            ("推荐", false),
        ))
        .child(choice_card(
            k,
            api,
            1,
            &KEY,
            "API 模式",
            "填自己的 32 位 Steam Web API Key，工坊浏览、详情和服务器列表都带它。",
            ("需要能直连 Steam", true),
        ));

    let mut body = col().w_full().gap(14.0).px(22.0).py(18.0).child(choices);

    if api {
        let mut key_edit = d.key_input.clone();
        key_edit.set_secure(!d.show_key);
        let mut ti = TextInput::new(&key_edit)
            .placeholder("32 位十六进制")
            .width(Some(360.0))
            .on_edit(|s: &mut App| s.rm_input())
            .on_submit(|s: &mut App, _tx: &mut Tx| s.submit_request_mode());
        if !d.show_key {
            ti = ti.secure();
        }
        let mut key_row = row().w_full().gap(8.0).center_y().child(ti.build(k)).child(
            row()
                .size(28.0, 28.0)
                .radius(7.0)
                .center()
                .hover_fill(crate::theme::tok::text().alpha(0.06))
                .cursor(rune::Cursor::Pointer)
                .label(if d.show_key { "隐藏密钥" } else { "显示密钥" })
                .on_press(|s: &mut App, _tx: &mut Tx| s.rm_toggle_show_key())
                .child(
                    icon(if d.show_key { &EYE_OFF } else { &EYE }, 13.0).color(c.text_faint),
                ),
        );
        key_row = key_row.child(button(
            k,
            if d.verifying { "验证中…" } else { "验证密钥" },
            None,
            BtnKind::Normal,
            key_valid && !d.verifying,
            |s: &mut App, _tx: &mut Tx| s.start_rm_verify(),
        ));

        let mut panel = col()
            .w_full()
            .gap(8.0)
            .px(14.0)
            .py(12.0)
            .radius(10.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .child(
                text("Steam Web API Key".to_owned())
                    .font(TextStyle::new(11.0, 500.0).tracking(0.3))
                    .color(c.text_muted),
            )
            .child(key_row);
        if let Some(p) = &d.probe {
            let ok = p.ok;
            let fg = if ok {
                crate::theme::tok::ok_text()
            } else {
                crate::theme::tok::danger_text()
            };
            panel = panel.child(
                row()
                    .w_full()
                    .items_start()
                    .gap(7.0)
                    .child(icon(if ok { &CHECK } else { &ALERT }, 13.0).color(fg))
                    .child(
                        row().w(0.0).grow(1.0).min_w(0.0).child(
                            text(if p.latency_ms > 0 {
                                format!("{} · {} ms", p.message, p.latency_ms)
                            } else {
                                p.message.clone()
                            })
                            .font(TextStyle::new(11.5, 500.0))
                            .color(fg)
                            .wrap(),
                        ),
                    ),
            );
        }
        panel = panel.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(8.0)
                .center_y()
                .child(
                    text("失效或限流会直接报错，不会自动退回匿名接口；本机连不上 Steam 时需先到「设置 → 网络设置」配代理。".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint)
                        .wrap()
                        .w(330.0),
                )
                .child(button(
                    k,
                    "去 Steam 申请密钥",
                    None,
                    BtnKind::Ghost,
                    true,
                    |_s: &mut App, tx: &mut Tx| {
                        let _ = tx.open_url("https://steamcommunity.com/dev/apikey");
                    },
                )),
        );
        body = body.child(panel);
    }

    if let Some(err) = &d.error {
        body = body.child(error_box(k, err));
    }

    let footer = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .px(22.0)
        .py(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
        .child(
            text("两种模式都只是在本机使用，不会上传你的配置。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint),
        )
        .child(button(
            k,
            "进入应用",
            Some(&CHECK),
            BtnKind::Primary,
            can_submit,
            |s: &mut App, _tx: &mut Tx| s.submit_request_mode(),
        ));

    Some(scrim(
        dialog_panel(k)
            .key("request-mode-dialog")
            .w(620.0)
            // 首启必答题：遮罩点击与 Esc 都吞掉（空回调 = 不关闭）
            .modal::<App>(true, |_s: &mut App| {})
            .child(header)
            .child(body)
            .child(footer),
    ))
}
