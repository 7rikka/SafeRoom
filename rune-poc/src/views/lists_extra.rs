//! 清单的分享码 / 二维码 / 从 Steam 合集导入 / 应用推送进度弹窗，
//! 对应主线 `ModListsDialog.vue` 的分享与合集导入、`ApplyListDialog.vue`。

use std::sync::atomic::Ordering;

use rune::{Color, El, ScrollSpec, Shadow, SurfaceFit, TextEdit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextArea, TextInput};

use crate::icons::{CHECK, LISTS, X};
use crate::share_qr;
use crate::theme::{BtnKind, button, fmt_size, tok};
use crate::App;

fn scrim(panel: El, dark: f32) -> El {
    el()
        .key("lists-extra-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::BLACK.alpha(dark))
        .backdrop_blur(3.0)
        .center()
        .child(panel)
}

fn panel(k: &Kit, w: f32, h: f32) -> El {
    col()
        .w(w)
        .h(h)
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
}

fn head(title: &str, sub: &str, on_close: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    row()
        .w_full()
        .px(20.0)
        .py(14.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], tok::border())
        .child(
            col()
                .gap(2.0)
                .min_w(0.0)
                .grow(1.0)
                .child(text(title.to_owned()).font(TextStyle::new(14.0, 650.0)).color(tok::text()))
                .child(text(sub.to_owned()).font(TextStyle::new(11.0, 400.0)).color(tok::text3()).truncate()),
        )
        .child(
            row()
                .size(28.0, 28.0)
                .center()
                .radius(7.0)
                .hover_fill(tok::hover_strong())
                .cursor(rune::Cursor::Pointer)
                .label("关闭".to_owned())
                .on_press(on_close)
                .child(icon(&X, 15.0).color(tok::text2())),
        )
}

/// 分享清单：二维码 + 分享码 + 复制 / 保存 PNG / 导出 txt
pub fn share_dialog(s: &App, k: &Kit) -> Option<El> {
    let _ = s.list_share_id.as_ref()?;
    let code = s.list_share_code.clone();
    let qr = s
        .list_share_qr
        .as_deref()
        .and_then(|png| s.store.lock().ok().and_then(|mut st| st.thumb_bytes("list-share-qr", Some(png), 240.0)));
    let mut body = col().w_full().grow(1.0).min_h(0.0).px(20.0).py(16.0).gap(12.0);
    body = body.child(
        row()
            .w_full()
            .gap(18.0)
            .center_y()
            .child(
                col()
                    .w(240.0)
                    .h(240.0)
                    .center()
                    .radius(10.0)
                    .fill(Color::WHITE)
                    .border(1.0, tok::border())
                    .child(if let Some(im) = qr {
                        el().size(220.0, 220.0).pixels_fit(im.pixels(), SurfaceFit::Fit)
                    } else {
                        text("分享码太长，一屏二维码放不下\n直接复制发对方即可".to_owned())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(Color::BLACK.alpha(0.7))
                            .wrap()
                    }),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(8.0)
                    .child(
                        text("用手机扫一扫，或把这串分享码发给朋友：".to_owned())
                            .font(TextStyle::new(12.0, 500.0))
                            .color(tok::text2()),
                    )
                    .child(
                        col()
                            .w_full()
                            .h(160.0)
                            .px(10.0)
                            .py(8.0)
                            .radius(8.0)
                            .fill(tok::input_bg())
                            .border(1.0, tok::border())
                            .scroll(ScrollSpec { stick_bottom: false })
                            .child(
                                text(code.clone())
                                    .font(TextStyle::new(10.5, 400.0).mono())
                                    .color(tok::text())
                                    .wrap(),
                            ),
                    )
                    .child(
                        text("分享码只记工坊 id、名称和合集归组，不含文件本体；本地导入的 MOD 不会出现在分享内容里。".to_owned())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(tok::text3())
                            .wrap(),
                    ),
            ),
    );
    let has_qr = s.list_share_qr.is_some();
    let code_copy = code.clone();
    let code_txt = code.clone();
    let dlg = panel(k, 760.0, 430.0)
        .modal::<App>(true, |s: &mut App| s.list_share_id = None)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.list_share_id = None)
        .child(head("分享清单", "二维码或分享码发给朋友，对方粘进「导入分享码」即可", |s: &mut App, _tx: &mut Tx| {
            s.list_share_id = None;
        }))
        .child(body)
        .child(
            row()
                .w_full()
                .px(20.0)
                .py(12.0)
                .justify_between()
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], tok::border())
                .child(
                    text(if has_qr { "二维码白底带静区，可直接保存发给朋友扫码" } else { "清单较大，建议导出 txt 发给朋友" }.to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(tok::text3()),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(button(
                            k,
                            "复制分享码",
                            None,
                            BtnKind::Primary,
                            true,
                            move |s: &mut App, tx: &mut Tx| {
                                tx.copy(code_copy.clone());
                                s.toast("分享码已复制，发给朋友即可");
                            },
                        ))
                        .child(if has_qr {
                            button(
                                k,
                                "保存二维码 PNG",
                                None,
                                BtnKind::Normal,
                                true,
                                |_s: &mut App, tx: &mut Tx| {
                                    let opts = rune::FileDialogOptions {
                                        title: "保存二维码".to_owned(),
                                        file_name: Some("SafeRoom-分享码.png".to_owned()),
                                        ..Default::default()
                                    };
                                    tx.save_file(opts, |s: &mut App, result, _tx| {
                                        if let Ok(Some(path)) = result {
                                            if let Some(png) = s.list_share_qr.as_deref() {
                                                match std::fs::write(&path, png) {
                                                    Ok(()) => s.toast("二维码已保存"),
                                                    Err(e) => s.toast_err(format!("保存失败：{e}")),
                                                }
                                            }
                                        }
                                    });
                                },
                            )
                        } else {
                            el()
                        })
                        .child(button(
                            k,
                            "导出 txt",
                            None,
                            BtnKind::Normal,
                            true,
                            move |_s: &mut App, tx: &mut Tx| {
                                let opts = rune::FileDialogOptions {
                                    title: "导出分享码".to_owned(),
                                    file_name: Some("SafeRoom-分享码.txt".to_owned()),
                                    ..Default::default()
                                };
                                let payload = format!("{}\n", code_txt);
                                tx.save_file(opts, move |s: &mut App, result, _tx| {
                                    if let Ok(Some(path)) = result {
                                        match std::fs::write(&path, &payload) {
                                            Ok(()) => s.toast("分享码已导出，对方粘进「导入分享码」即可"),
                                            Err(e) => s.toast_err(format!("导出失败：{e}")),
                                        }
                                    }
                                });
                            },
                        )),
                ),
        );
    Some(scrim(dlg, 0.5))
}

/// 导入分享码
pub fn import_dialog(s: &App, k: &Kit) -> Option<El> {
    if !s.list_import_open {
        return None;
    }
    let err = s.list_import_error.clone();
    let mut body = col().w_full().grow(1.0).min_h(0.0).px(20.0).py(16.0).gap(10.0);
    body = body.child(
        text("粘贴朋友发来的分享码（SR1: 开头），或从二维码图片识别：".to_owned())
            .font(TextStyle::new(12.0, 500.0))
            .color(tok::text2()),
    );
    body = body.child(
        TextArea::new(&s.list_import_text)
            .placeholder("在此粘贴 SR1: 分享码")
            .rows(8)
            .width(None)
            .on_edit(|s: &mut App| s.list_import_input())
            .build(k)
            .key("list-import-code"),
    );
    if let Some(e) = err {
        body = body.child(
            text(e).font(TextStyle::new(11.5, 400.0)).color(tok::accent_text()).wrap(),
        );
    }
    let dlg = panel(k, 620.0, 400.0)
        .modal::<App>(true, |s: &mut App| s.list_import_open = false)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.list_import_open = false)
        .child(head("导入分享码", "只创建清单引用，不会自动下载 MOD", |s: &mut App, _tx: &mut Tx| {
            s.list_import_open = false;
        }))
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
                    "从二维码图片导入",
                    None,
                    BtnKind::Normal,
                    true,
                    |_s: &mut App, tx: &mut Tx| {
                        let opts = rune::FileDialogOptions {
                            title: "选择分享码二维码".to_owned(),
                            filters: vec![(
                                "图片".to_owned(),
                                vec!["png".to_owned(), "jpg".to_owned(), "jpeg".to_owned(), "webp".to_owned()],
                            )],
                            ..Default::default()
                        };
                        tx.open_file(opts, |s: &mut App, result, _tx| {
                            if let Ok(Some(path)) = result {
                                match std::fs::read(&path)
                                    .map_err(|e| e.to_string())
                                    .and_then(|b| share_qr::decode_image(&b))
                                {
                                    Ok(code) => {
                                        s.list_import_text = TextEdit::new(&code);
                                        s.list_import_error = None;
                                    }
                                    Err(e) => s.list_import_error = Some(e),
                                }
                            }
                        });
                    },
                ))
                .child(
                    row()
                        .gap(8.0)
                        .child(button(k, "取消", None, BtnKind::Normal, true, |s: &mut App, _tx: &mut Tx| {
                            s.list_import_open = false;
                        }))
                        .child(button(k, "导入清单", None, BtnKind::Primary, true, |s: &mut App, _tx: &mut Tx| {
                            s.lists_import_share();
                        })),
                ),
        );
    Some(scrim(dlg, 0.5))
}

/// 从 Steam 工坊合集导入清单
pub fn collection_dialog(s: &App, k: &Kit) -> Option<El> {
    if !s.list_coll_open {
        return None;
    }
    let loading = s.list_coll_loading;
    let mut body = col().w_full().grow(1.0).min_h(0.0).px(20.0).py(16.0).gap(10.0);
    body = body.child(
        text("粘贴合集 id 或创意工坊合集链接，导入为一份清单（只记引用，不下载 MOD 本体）：".to_owned())
            .font(TextStyle::new(12.0, 500.0))
            .color(tok::text2())
            .wrap(),
    );
    body = body.child(
        TextInput::new(&s.list_coll_input)
            .placeholder("例如 123456789 或 https://steamcommunity.com/sharedfiles/filedetails/?id=...")
            .on_edit(|s: &mut App| s.list_coll_input_mut())
            .build(k)
            .key("list-coll-url"),
    );
    if loading {
        body = body.child(
            text("正在读取合集内容…".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text3()),
        );
    }
    let dlg = panel(k, 580.0, 250.0)
        .modal::<App>(true, |s: &mut App| s.list_coll_open = false)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.list_coll_open = false)
        .child(head("从 Steam 合集导入", "读取合集里的物品列表，建立一份可编辑的清单", |s: &mut App, _tx: &mut Tx| {
            s.list_coll_open = false;
        }))
        .child(body)
        .child(
            row()
                .w_full()
                .px(20.0)
                .py(12.0)
                .justify_end()
                .gap(8.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], tok::border())
                .child(button(k, "取消", None, BtnKind::Normal, true, |s: &mut App, _tx: &mut Tx| {
                    s.list_coll_open = false;
                }))
                .child(button(
                    k,
                    if loading { "读取中…" } else { "导入为清单" },
                    None,
                    BtnKind::Primary,
                    !loading,
                    |s: &mut App, _tx: &mut Tx| s.lists_import_collection(),
                )),
        );
    Some(scrim(dlg, 0.5))
}

/// 应用清单推送进度（右下角卡片，对齐主线 ApplyListDialog）
pub fn apply_dialog(s: &App, k: &Kit) -> Option<El> {
    if !s.apply_dialog_open {
        return None;
    }
    let p = s.apply_progress.lock().ok()?.clone();
    let finished = matches!(p.phase, "done" | "error" | "blocked");
    let phase_text = match p.phase {
        "start" => "准备中",
        "push" => "正在推送 MOD 到游戏",
        "apply" => "正在写入添加列表",
        "done" => "已完成",
        "blocked" => "已停止",
        "error" => "出错了",
        _ => "",
    };
    let pct = if p.total == 0 {
        if finished { 100 } else { 0 }
    } else {
        ((p.done as u32 * 100) / p.total as u32).min(100)
    };
    let elapsed = crate::data::now_millis().saturating_sub(
        p.finished_at.saturating_sub(0),
    );
    let _ = elapsed;
    let mut summary = format!("启用 {} 个 · 关闭 {} 个", p.enabled, p.disabled);
    if p.pushed > 0 {
        summary.push_str(&format!(" · 推送 {} 个", p.pushed));
    }
    if p.reused > 0 {
        summary.push_str(&format!(" · 复用已有 {} 个", p.reused));
    }
    if p.missing > 0 {
        summary.push_str(&format!(" · 跳过缺失 {} 个", p.missing));
    }
    let (fg, fill) = match p.phase {
        "done" => (tok::ok_text(), tok::ok()),
        "error" | "blocked" => (tok::danger_text(), tok::danger()),
        _ => (tok::accent_text(), tok::accent()),
    };
    let mut body = col()
        .key("apply-list-dialog")
        .w(420.0)
        .pin(None, None, Some(22.0), Some(22.0))
        .px(16.0)
        .py(14.0)
        .gap(8.0)
        .radius(12.0)
        .fill(tok::panel())
        .border(1.0, tok::border_strong())
        .box_shadow(Shadow {
            x: 0.0,
            y: 18.0,
            blur: 48.0,
            spread: 0.0,
            color: tok::shadow().alpha(0.3),
            inset: false,
        })
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    row()
                        .size(20.0, 20.0)
                        .center()
                        .radius(6.0)
                        .fill(tok::accent_soft())
                        .child(if finished {
                            icon(&CHECK, 12.0).color(fg)
                        } else {
                            icon(&LISTS, 12.0).color(fg)
                        }),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(phase_text.to_owned()).font(TextStyle::new(13.0, 650.0)).color(tok::text()))
                        .child(text(p.list_name.clone()).font(TextStyle::new(11.0, 400.0)).color(tok::text3()).truncate()),
                )
                .child(
                    row()
                        .size(22.0, 22.0)
                        .center()
                        .radius(6.0)
                        .hover_fill(tok::hover())
                        .cursor(rune::Cursor::Pointer)
                        .label("收起应用进度".to_owned())
                        .on_press(|s: &mut App, _tx: &mut Tx| s.apply_dialog_open = false)
                        .child(icon(&X, 12.0).color(tok::text3())),
                ),
        )
        .child(
            el()
                .w_full()
                .h(5.0)
                .radius(999.0)
                .fill(tok::panel3())
                .child(
                    el()
                        .w(((pct as f32) / 100.0 * 388.0).max(1.0))
                        .h(5.0)
                        .radius(999.0)
                        .fill(fill),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(if p.phase == "push" {
                        format!("{} / {} · {}", p.done.min(p.total), p.total, p.current)
                    } else if p.phase == "error" {
                        p.message.clone()
                    } else {
                        summary.clone()
                    })
                    .font(TextStyle::new(11.0, 400.0))
                    .color(tok::text3())
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
                )
                .child(
                    text(format!("{pct}%"))
                        .font(TextStyle::new(10.5, 400.0).mono())
                        .color(tok::text2()),
                ),
        );
    if p.bytes_total > 0 && p.phase == "push" {
        body = body.child(
            text(format!("已复制 {} / {}", fmt_size(p.bytes_done), fmt_size(p.bytes_total)))
                .font(TextStyle::new(10.0, 400.0))
                .color(tok::text3()),
        );
    }
    if finished {
        body = body.child(
            row()
                .w_full()
                .justify_end()
                .child(button(k, "关闭", None, BtnKind::Primary, true, |s: &mut App, _tx: &mut Tx| {
                    s.apply_dialog_open = false;
                })),
        );
    } else {
        body = body.child(
            row()
                .w_full()
                .justify_end()
                .child(button(k, "停止", None, BtnKind::Normal, true, |s: &mut App, _tx: &mut Tx| {
                    s.apply_cancel.store(true, Ordering::Relaxed);
                })),
        );
    }
    Some(body)
}
