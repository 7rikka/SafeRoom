//! 全局浮层：Toast 提示、重命名库输入框、新建 MOD 库对话框（对应原版
//! `ToastHost.vue` / `CreateLibraryDialog.vue` 以及首页的库改名）。

use rune::{Color, El, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::icons::{ALERT, CHECK, FOLDER, INFO, PLUS, X};
use crate::theme::{BtnKind, button};
use crate::App;

/// 当前应该盖在页面最上层的模态框（同一时刻只会有一个）
pub fn overlay(s: &App, k: &Kit) -> Option<El> {
    if s.dlg_rename.is_some() {
        return Some(rename_dialog(s, k));
    }
    if s.dlg_new_lib.is_some() {
        return Some(new_library_dialog(s, k));
    }
    None
}

fn scrim(panel: El) -> El {
    el()
        .fill(crate::theme::tok::overlay())
        .backdrop_blur(3.0) // 主线通用弹窗 .overlay: blur(3px)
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

fn icon_close(k: &Kit) -> El {
    let c = &k.c;
    row()
        .size(28.0, 28.0)
        .center()
        .radius(7.0)
        .hover_fill(crate::theme::tok::text().alpha(0.06))
        .cursor(rune::Cursor::Pointer)
        .label("关闭".to_owned())
        .on_press(|s: &mut App, _tx: &mut Tx| {
            s.dlg_rename = None;
            s.dlg_new_lib = None;
        })
        .child(icon(&X, 15.0).color(c.text_faint))
}

/// 重命名库：单个输入框的小对话框
fn rename_dialog(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let panel = dialog_panel(k)
        .key("rename-dialog")
        .w(430.0)
        .modal::<App>(true, |s: &mut App| s.dlg_rename = None)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(12.0)
                .px(18.0)
                .py(14.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
                .child(
                    text("重命名 MOD 库".to_owned())
                        .font(TextStyle::new(14.5, 650.0))
                        .color(c.text_base),
                )
                .child(icon_close(k)),
        )
        .child(
            col()
                .w_full()
                .gap(8.0)
                .px(18.0)
                .py(16.0)
                .child(
                    text("库名称".to_owned())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.text_muted),
                )
                .child(
                    TextInput::new(&s.dlg_rename.as_ref().unwrap().1)
                        .placeholder("输入新的库名称")
                        .width(Some(394.0))
                        .clear_button()
                        .on_edit(|s: &mut App| &mut s.dlg_rename.as_mut().unwrap().1)
                        .on_submit(|s: &mut App, _tx: &mut Tx| s.submit_rename_dialog())
                        .build(k)
                        .key("rename-input"),
                )
                .child(
                    text("只改显示名，不碰目录与启用状态".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .justify_end()
                .gap(8.0)
                .px(18.0)
                .py(12.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                .child(button(
                    k,
                    "取消",
                    None,
                    BtnKind::Ghost,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.dlg_rename = None,
                ))
                .child(button(
                    k,
                    "保存",
                    Some(&CHECK),
                    BtnKind::Primary,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.submit_rename_dialog(),
                )),
        );
    scrim(panel)
}

/// 新建 MOD 库（对应 `CreateLibraryDialog.vue`）
fn new_library_dialog(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let (name_in, path_in, err) = s.dlg_new_lib.as_ref().unwrap();
    let suggested = {
        let raw = path_in.text.trim().trim_end_matches(['\\', '/']);
        raw.rsplit(['\\', '/']).next().unwrap_or("").to_owned()
    };
    let name_ph = if suggested.is_empty() {
        "例如 我的 MOD 仓库".to_owned()
    } else {
        suggested
    };
    let mut body = col()
        .w_full()
        .gap(14.0)
        .px(18.0)
        .py(16.0)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text("目录路径".to_owned())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.text_muted),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .child(
                            TextInput::new(path_in)
                                .placeholder("例如 E:\\L4D2-MODS")
                                .leading_icon(&FOLDER)
                                .width(Some(372.0))
                                .clear_button()
                                .on_edit(|s: &mut App| &mut s.dlg_new_lib.as_mut().unwrap().1)
                                .on_submit(|s: &mut App, _tx: &mut Tx| s.submit_new_library_dialog())
                                .build(k)
                                .key("newlib-path"),
                        ),
                )
                .child(
                    text("目录不存在会自动创建；已有的目录也可以直接指向".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text("库名称".to_owned())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(c.text_muted),
                )
                .child(
                    TextInput::new(name_in)
                        .placeholder(&name_ph)
                        .width(Some(448.0))
                        .clear_button()
                        .on_edit(|s: &mut App| &mut s.dlg_new_lib.as_mut().unwrap().0)
                        .on_submit(|s: &mut App, _tx: &mut Tx| s.submit_new_library_dialog())
                        .build(k)
                        .key("newlib-name"),
                )
                .child(
                    text("留空就用目录名".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    if let Some(e) = err {
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(11.0)
                .py(8.0)
                .radius(8.0)
                .fill(crate::theme::tok::danger().alpha(0.07))
                .border(1.0, crate::theme::tok::danger().alpha(0.28))
                .child(icon(&ALERT, 14.0).color(crate::theme::tok::accent_text()))
                .child(
                    text(e.clone())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(crate::theme::tok::accent_text())
                        .wrap(),
                ),
        );
    }
    body = body.child(
        row()
            .w_full()
            .items_start()
            .gap(8.0)
            .px(11.0)
            .py(9.0)
            .radius(8.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, c.border_base)
            .child(icon(&INFO, 14.0).color(c.text_faint))
            .child(
                text(
                    "游戏自带的 addons 不能当 MOD 库用——那里只放游戏自己的内容。这个库里存 MOD 原件；列表里的开关直接对应游戏 addons 的真实状态。"
                        .to_owned(),
                )
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_muted)
                .w(420.0)
                .wrap(),
            ),
    );
    let can_submit = !path_in.text.trim().is_empty();
    let panel = dialog_panel(k)
        .key("newlib-dialog")
        .w(500.0)
        .modal::<App>(true, |s: &mut App| s.dlg_new_lib = None)
        .child(
            row()
                .w_full()
                .items_start()
                .justify_between()
                .gap(12.0)
                .px(18.0)
                .pt(16.0)
                .pb(12.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
                .child(
                    col()
                        .gap(4.0)
                        .child(
                            text("新建 MOD 库".to_owned())
                                .font(TextStyle::new(10.0, 500.0).tracking(1.4))
                                .color(c.text_faint),
                        )
                        .child(
                            text("指定一个目录来存放 MOD".to_owned())
                                .font(TextStyle::new(16.0, 650.0))
                                .color(c.text_base),
                        ),
                )
                .child(icon_close(k)),
        )
        .child(body)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_end()
                .gap(8.0)
                .px(18.0)
                .py(12.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                .child(button(
                    k,
                    "取消",
                    None,
                    BtnKind::Ghost,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.dlg_new_lib = None,
                ))
                .child(button(
                    k,
                    if can_submit { "创建库" } else { "请先填目录" },
                    Some(&PLUS),
                    BtnKind::Primary,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.submit_new_library_dialog(),
                )),
        );
    scrim(panel)
}

/// 通用确认弹窗（对应 `ConfirmDialog.vue` / `useConfirm.ask`）
pub fn confirm_dialog(s: &App, k: &Kit) -> Option<El> {
    let c = &k.c;
    let cb = s.confirm.as_ref()?;
    let mut panel = dialog_panel(k)
        .key("confirm-dialog")
        .w(420.0)
        .px(20.0)
        .pt(18.0)
        .pb(16.0)
        .modal::<App>(true, |s: &mut App| s.confirm_cancel())
        .child(
            text(cb.title.clone())
                .font(TextStyle::new(14.5, 600.0))
                .color(c.text_base)
                .wrap(),
        );
    if !cb.message.is_empty() {
        panel = panel.child(
            text(cb.message.clone())
                .font(TextStyle::new(12.5, 400.0))
                .color(c.text_muted)
                .wrap()
                .mt(8.0),
        );
    }
    if !cb.detail.is_empty() {
        panel = panel.child(
            text(cb.detail.clone())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint)
                .wrap()
                .mt(8.0),
        );
    }
    let cancel = button(
        k,
        &cb.cancel_text,
        None,
        BtnKind::Normal,
        true,
        |s: &mut App, _tx: &mut Tx| s.confirm_cancel(),
    );
    let confirm = if cb.danger {
        row()
            .h(28.0)
            .px(12.0)
            .radius(8.0)
            .fill(crate::theme::tok::danger())
            .border(1.0, crate::theme::tok::accent_deep())
            .hover_fill(crate::theme::tok::accent_text())
            .cursor(rune::Cursor::Pointer)
            .label(cb.confirm_text.clone())
            .on_press(|s: &mut App, tx: &mut Tx| s.confirm_ok(tx))
            .child(
                text(cb.confirm_text.clone())
                    .font(TextStyle::new(12.0, 550.0))
                    .color(Color::WHITE),
            )
    } else {
        button(
            k,
            &cb.confirm_text,
            None,
            BtnKind::Primary,
            true,
            |s: &mut App, tx: &mut Tx| s.confirm_ok(tx),
        )
    };
    panel = panel.child(
        row()
            .w_full()
            .center_y()
            .justify_end()
            .gap(8.0)
            .mt(16.0)
            .child(cancel)
            .child(confirm),
    );
    Some(scrim(panel))
}

/// 文本输入弹窗（对应 `PromptDialog.vue` / `usePrompt.promptText`）
pub fn prompt_dialog(s: &App, k: &Kit) -> Option<El> {
    let c = &k.c;
    let p = s.prompt.as_ref()?;
    let can = p.allow_empty || !p.input.text.trim().is_empty();
    let mut panel = dialog_panel(k)
        .key("prompt-dialog")
        .w(400.0)
        .px(20.0)
        .pt(18.0)
        .pb(16.0)
        .modal::<App>(true, |s: &mut App| s.prompt_cancel())
        .child(
            text(p.title.clone())
                .font(TextStyle::new(14.5, 600.0))
                .color(c.text_base)
                .wrap(),
        );
    if !p.message.is_empty() {
        panel = panel.child(
            text(p.message.clone())
                .font(TextStyle::new(12.5, 400.0))
                .color(c.text_muted)
                .wrap()
                .mt(8.0),
        );
    }
    if !p.label.is_empty() {
        panel = panel.child(
            text(p.label.clone())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint)
                .mt(10.0)
                .mb(5.0),
        );
    }
    panel = panel.child(
        TextInput::new(&p.input)
            .placeholder(&p.placeholder)
            .width(Some(360.0))
            .clear_button()
            .on_edit(|s: &mut App| &mut s.prompt.as_mut().unwrap().input)
            .on_submit(|s: &mut App, _tx: &mut Tx| s.prompt_submit())
            .build(k)
            .key("prompt-input"),
    );
    let foot = if !can { "名称不能为空" } else { "" };
    panel = panel.child(
        row()
            .w_full()
            .justify_end()
            .h(14.0)
            .mt(5.0)
            .child(
                text(foot.to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint),
            ),
    );
    panel = panel.child(
        row()
            .w_full()
            .justify_end()
            .center_y()
            .gap(8.0)
            .mt(10.0)
            .child(button(
                k,
                "取消",
                None,
                BtnKind::Normal,
                true,
                |s: &mut App, _tx: &mut Tx| s.prompt_cancel(),
            ))
            .child(button(
                k,
                &p.confirm_text,
                None,
                BtnKind::Primary,
                true,
                |s: &mut App, _tx: &mut Tx| s.prompt_submit(),
            )),
    );
    Some(scrim(panel))
}

/// 右下角提示条（对应 `ToastHost.vue`）
pub fn toast_host(s: &App, k: &Kit) -> Option<El> {
    let _ = k;
    let t = s.toast.as_ref()?;
    let toast_bg = crate::theme::cur().toast_bg;
    let (ic, fg, bg, bd) = match t.kind {
        1 => (
            &CHECK,
            crate::theme::tok::ok_text(),
            toast_bg,
            crate::theme::tok::ok().alpha(0.45),
        ),
        2 => (
            &ALERT,
            crate::theme::tok::accent_text(),
            toast_bg,
            crate::theme::tok::danger().alpha(0.45),
        ),
        _ => (
            &INFO,
            crate::theme::tok::info_text(),
            toast_bg,
            crate::theme::tok::info().alpha(0.4),
        ),
    };
    Some(
        el()
            .key("toast-host")
            .pin(None, None, Some(18.0), Some(18.0))
            .child(
                row()
                    .gap(9.0)
                    .center_y()
                    .px(14.0)
                    .py(10.0)
                    .radius(10.0)
                    .fill(bg)
                    .border(1.0, bd)
                    .box_shadow(Shadow {
                        x: 0.0,
                        y: 8.0,
                        blur: 24.0,
                        spread: 0.0,
                        color: crate::theme::tok::shadow().alpha(0.14),
                        inset: false,
                    })
                    .child(icon(ic, 15.0).color(fg))
                    .child(
                        text(t.msg.clone())
                            .font(TextStyle::new(12.5, 500.0))
                            .color(fg)
                            .wrap(),
                    ),
            ),
    )
}
