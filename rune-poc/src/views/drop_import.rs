//! 拖拽导入浮层（对应主线 `DropImport.vue`）：拖入遮罩 + 候选确认弹窗。

use rune::{Color, El, ScrollSpec, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use crate::icons::{ALERT, CHECK, IMPORT, PACKAGE, X};
use crate::theme::{BtnKind, button, fmt_size, tok};
use crate::App;

fn checkbox(checked: bool) -> El {
    let box_el = if checked {
        row()
            .size(14.0, 14.0)
            .center()
            .radius(4.0)
            .fill(tok::accent())
            .border(1.0, tok::accent())
            .child(icon(&CHECK, 10.0).color(Color::WHITE))
    } else {
        row()
            .size(14.0, 14.0)
            .center()
            .radius(4.0)
            .fill(Color::TRANSPARENT)
            .border(1.0, tok::border_strong())
    };
    box_el
}

/// 拖入遮罩：盖住整个窗口，明确告诉用户「松手就导入」。
pub fn drop_overlay(s: &App, k: &Kit) -> Option<El> {
    if !s.drop_dragging {
        return None;
    }
    let c = &k.c;
    let lib_name = s
        .settings
        .active_library()
        .map(|l| l.name.clone())
        .unwrap_or_default();
    Some(
        col()
            .key("drop-overlay")
            .fill(tok::overlay())
            .backdrop_blur(3.0) // 主线 DropImport .import-overlay: blur(3px)
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .child(
                col()
                    .w(460.0)
                    .py(44.0)
                    .gap(12.0)
                    .center()
                    .radius(16.0)
                    .fill(tok::panel())
                    .border(2.0, tok::accent())
                    .child(icon(&IMPORT, 40.0).color(tok::accent_text()))
                    .child(
                        text("拖入 VPK 文件完成导入".to_owned())
                            .font(TextStyle::new(17.0, 650.0))
                            .color(c.text_base),
                    )
                    .child(
                        text("支持单个/多个 .vpk、文件夹，以及 .zip / .7z / .rar 压缩包（自动找里面的 VPK）".to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_muted),
                    )
                    .child(
                        text(format!("→ {lib_name}"))
                            .font(TextStyle::new(11.5, 600.0))
                            .color(tok::accent_text()),
                    ),
            ),
    )
}

/// 松开后的确认弹窗：勾选 + 复制/移动 + 来源/重名提示。
pub fn drop_confirm_dialog(s: &App, k: &Kit) -> Option<El> {
    let cands = s.drop_candidates.as_ref()?;
    let c = &k.c;
    let picked = cands.iter().filter(|x| x.picked).count();
    let archives = cands
        .iter()
        .filter(|x| x.picked && x.source.is_some())
        .count();
    let all = cands.iter().all(|x| x.picked);
    let effective_move = s.drop_mode == 1 && archives == 0;

    let mut list = col().w_full().gap(2.0).px(14.0).pb(10.0);
    list = list.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .py(6.0)
            .on_press(|s: &mut App, _tx: &mut Tx| s.drop_toggle_all())
            .cursor(rune::Cursor::Pointer)
            .child(checkbox(all))
            .child(
                text("全选".to_owned())
                    .font(TextStyle::new(11.5, 600.0))
                    .color(c.text_base),
            )
            .child(
                text(format!("{picked} / {}", cands.len()))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint),
            ),
    );
    for (i, it) in cands.iter().enumerate() {
        let mut r = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .py(5.0)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App, _tx: &mut Tx| s.drop_toggle(i))
            .child(checkbox(it.picked))
            .child(icon(&PACKAGE, 13.0).color(c.text_muted))
            .child(
                text(it.name.clone())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_base)
                    .truncate(),
            );
        if let Some(src) = &it.source {
            r = r.child(
                el()
                    .px(5.0)
                    .py(1.0)
                    .radius(4.0)
                    .fill(tok::accent_soft())
                    .child(
                        text(src.clone())
                            .font(TextStyle::new(9.5, 500.0))
                            .color(tok::accent_text()),
                    ),
            );
        }
        if it.workid.is_some() {
            r = r.child(
                el()
                    .px(5.0)
                    .py(1.0)
                    .radius(4.0)
                    .fill(tok::ok_soft())
                    .child(
                        text("认出工坊物品".to_owned())
                            .font(TextStyle::new(9.5, 500.0))
                            .color(tok::ok_text()),
                    ),
            );
        }
        if it.exists {
            r = r.child(
                text("重名".to_owned())
                    .font(TextStyle::new(10.0, 500.0))
                    .color(tok::warn_text()),
            );
        }
        r = r.child(row().w(0.0).grow(1.0)).child(
            text(fmt_size(it.size))
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint),
        );
        list = list.child(r);
    }
    for e in &s.drop_errors {
        list = list.child(
            row()
                .gap(6.0)
                .px(8.0)
                .py(5.0)
                .child(icon(&ALERT, 12.0).color(tok::warn_text()))
                .child(
                    text(e.clone())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(tok::warn_text()),
                ),
        );
    }

    let panel = col()
        .key("drop-confirm")
        .w(620.0)
        .max_h(620.0)
        .radius(14.0)
        .clip_rounded(14.0)
        .fill(tok::panel())
        .border(1.0, tok::border_strong())
        .box_shadow(Shadow {
            x: 0.0,
            y: 22.0,
            blur: 60.0,
            spread: 0.0,
            color: tok::shadow().alpha(0.3),
            inset: false,
        })
        .modal::<App>(!s.drop_busy, |s: &mut App| {
            if !s.drop_busy {
                s.drop_candidates = None;
                s.drop_errors.clear();
            }
        })
        .on_escape(|s: &mut App, _tx: &mut Tx| {
            if !s.drop_busy {
                s.drop_candidates = None;
            }
        })
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .px(18.0)
                .py(13.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            text(format!("导入 {} 个 VPK", cands.len()))
                                .font(TextStyle::new(14.0, 650.0))
                                .color(c.text_base),
                        )
                        .child(
                            text("文件名是工坊 id 的会按工坊物品认一遍，其余放进库根目录".to_owned())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint),
                        ),
                )
                .child(
                    row()
                        .size(28.0, 28.0)
                        .center()
                        .radius(7.0)
                        .hover_fill(c.hover)
                        .cursor(rune::Cursor::Pointer)
                        .label("关闭".to_owned())
                        .on_press(|s: &mut App, _tx: &mut Tx| {
                            if !s.drop_busy {
                                s.drop_candidates = None;
                            }
                        })
                        .child(icon(&X, 15.0).color(c.text_faint)),
                ),
        )
        .child(
            el()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(list),
        )
        .child(
            col()
                .w_full()
                .gap(8.0)
                .px(16.0)
                .py(12.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(10.0)
                        .child(
                            text("导入方式".to_owned())
                                .font(TextStyle::new(11.5, 600.0))
                                .color(c.text_muted),
                        )
                        .child(
                            row()
                                .gap(4.0)
                                .child(
                                    button(
                                        k,
                                        "复制",
                                        None,
                                        if s.drop_mode == 0 {
                                            BtnKind::Primary
                                        } else {
                                            BtnKind::Ghost
                                        },
                                        !s.drop_busy,
                                        |s: &mut App, _tx: &mut Tx| s.drop_mode = 0,
                                    ),
                                )
                                .child(
                                    button(
                                        k,
                                        "移动",
                                        None,
                                        if effective_move {
                                            BtnKind::Primary
                                        } else {
                                            BtnKind::Ghost
                                        },
                                        !s.drop_busy && archives == 0,
                                        |s: &mut App, _tx: &mut Tx| s.drop_mode = 1,
                                    ),
                                ),
                        )
                        .child(row().w(0.0).grow(1.0))
                        .child(
                            button(
                                k,
                                "取消",
                                None,
                                BtnKind::Ghost,
                                !s.drop_busy,
                                |s: &mut App, _tx: &mut Tx| {
                                    s.drop_candidates = None;
                                    s.drop_errors.clear();
                                },
                            ),
                        )
                        .child(
                            button(
                                k,
                                if s.drop_busy { "导入中…" } else { "导入" },
                                None,
                                BtnKind::Primary,
                                !s.drop_busy && picked > 0,
                                |s: &mut App, _tx: &mut Tx| s.drop_commit(),
                            ),
                        ),
                )
                .child(
                    text(if archives > 0 {
                        format!("含 {archives} 个压缩包条目：整批按复制入库，原压缩包不会改动")
                    } else if effective_move {
                        "源文件移到库里（原位置不再保留）".to_owned()
                    } else {
                        "源文件保留在原处，库里放一份副本".to_owned()
                    })
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint),
                ),
        );
    // 主线 DropImport.vue `.import-overlay`：浅色 rgba(20,24,32,.34) / 深色 rgba(2,4,8,.62)
    let fill = if crate::theme::tok::dark() {
        crate::theme::c("#020408").alpha(0.62)
    } else {
        crate::theme::c("#141820").alpha(0.34)
    };
    Some(
        el()
            .fill(fill)
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .child(panel),
    )
}
