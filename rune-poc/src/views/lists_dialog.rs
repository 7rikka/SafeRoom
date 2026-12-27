//! 「MOD 清单」对话框（对应原版 `ModListsDialog.vue` 的轻量版）：
//! 新建 / 重命名 / 删除清单，往清单里加入选中的 MOD、移出条目、应用清单。

use std::collections::HashSet;

use rune::{El, ScrollSpec, Shadow, TextEdit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::icons::{CHECK, LISTS, PLUS, TRASH, X};
use crate::theme::{BtnKind, button};
use crate::App;

fn scrim(panel: El) -> El {
    el()
        .fill(crate::theme::tok::overlay())
        .backdrop_blur(2.0) // 主线 ModListsDialog .overlay: blur(2px)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(panel)
}

fn close_btn(k: &Kit) -> El {
    row()
        .size(28.0, 28.0)
        .center()
        .radius(7.0)
        .hover_fill(crate::theme::tok::hover())
        .cursor(rune::Cursor::Pointer)
        .label("关闭".to_owned())
        .on_press(|s: &mut App, _tx: &mut Tx| s.lists_dialog = None)
        .child(icon(&X, 15.0).color(k.c.text_faint))
}

fn link(label: &str, danger: bool, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let color = if danger {
        crate::theme::tok::accent_text()
    } else {
        crate::theme::tok::accent_text()
    };
    row()
        .px(4.0)
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 500.0))
                .color(if danger {
                    crate::theme::tok::accent_text()
                } else {
                    color
                }),
        )
}

pub fn lists_dialog(s: &App, k: &Kit) -> Option<El> {
    let d = s.lists_dialog.as_ref()?;
    let lib_keys: HashSet<String> = s
        .mods
        .iter()
        .filter(|m| !m.archived)
        .map(|m| m.key.replace('\\', "/").to_ascii_lowercase())
        .collect();
    let err = d.error.clone();

    let mut panel = col()
        .key("lists-dialog")
        .w(900.0)
        .radius(14.0)
        .clip_rounded(14.0)
        .fill(crate::theme::tok::panel())
        .border(1.0, k.c.border_strong)
        .box_shadow(Shadow {
            x: 0.0,
            y: 20.0,
            blur: 56.0,
            spread: 0.0,
            color: crate::theme::tok::shadow().alpha(0.24),
            inset: false,
        })
        .modal::<App>(true, |s: &mut App| s.lists_dialog = None)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(12.0)
                .px(20.0)
                .py(14.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::border())
                .child(
                    row()
                        .gap(10.0)
                        .center_y()
                        .min_w(0.0)
                        .grow(1.0)
                        .child(
                            row()
                                .size(30.0, 30.0)
                                .center()
                                .radius(9.0)
                                .fill(crate::theme::tok::accent_soft())
                                .child(icon(&LISTS, 16.0).color(crate::theme::tok::accent_text())),
                        )
                        .child(
                            col()
                                .gap(2.0)
                                .min_w(0.0)
                                .grow(1.0)
                                .child(
                                    text("MOD 清单".to_owned())
                                        .font(TextStyle::new(14.5, 650.0))
                                        .color(k.c.text_base),
                                )
                                .child(
                                    text(format!(
                                        "共 {} 个清单 · 每个清单只记录文件名引用，不复制、不移动 VPK 本体",
                                        d.lists.len()
                                    ))
                                    .font(TextStyle::new(11.5, 400.0))
                                    .color(k.c.text_muted),
                                ),
                        ),
                )
                .child(close_btn(k)),
        );

    // ---- 左栏：清单列表 ----
    let mut left = col()
        .w(290.0)
        .h(500.0)
        .min_h(0.0)
        .border_sides([0.0, 0.0, 0.0, 1.0], crate::theme::tok::border());
    left = left.child(
        row()
            .w_full()
            .px(14.0)
            .pt(12.0)
            .pb(6.0)
            .center_y()
            .justify_between()
            .child(
                text("清单".to_owned())
                    .font(TextStyle::new(11.5, 600.0))
                    .color(crate::theme::tok::text3()),
            )
            .child(link("＋ 新建", false, |s: &mut App, _tx: &mut Tx| {
                if let Some(d) = s.lists_dialog.as_mut() {
                    d.creating = Some(TextEdit::new(""));
                    d.error = None;
                }
            })),
    );
    if d.creating.is_some() {
        left = left.child(
            row()
                .w_full()
                .px(12.0)
                .pb(6.0)
                .gap(6.0)
                .center_y()
                .child(
                    TextInput::new(d.creating.as_ref().unwrap())
                        .placeholder("清单名称")
                        .width(Some(140.0))
                        .clear_button()
                        .on_edit(|s: &mut App| s.list_new_input())
                        .build(k)
                        .key("list-new-name"),
                )
                .child(button(
                    k,
                    "创建",
                    None,
                    BtnKind::Primary,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        let name = s
                            .lists_dialog
                            .as_ref()
                            .and_then(|d| d.creating.as_ref())
                            .map(|t| t.text.trim().to_owned())
                            .unwrap_or_default();
                        if name.is_empty() {
                            if let Some(d) = s.lists_dialog.as_mut() {
                                d.error = Some("清单名称不能为空".to_owned());
                            }
                        } else {
                            s.lists_create(&name);
                        }
                    },
                ))
                .child(link("取消", false, |s: &mut App, _tx: &mut Tx| {
                    if let Some(d) = s.lists_dialog.as_mut() {
                        d.creating = None;
                        d.error = None;
                    }
                })),
        );
    }
    if let Some(e) = &err {
        left = left.child(
            text(e.clone())
                .font(TextStyle::new(11.0, 400.0))
                .color(crate::theme::tok::accent_text())
                .wrap()
                .px(14.0)
                .pb(6.0),
        );
    }
    let mut rows_col = col().w_full().gap(2.0).px(8.0).pb(8.0);
    if d.lists.is_empty() {
        rows_col = rows_col.child(
            text("还没有清单。\n先点上方「＋ 新建」；在库页勾选 MOD 后新建会自动把它们加进去。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(crate::theme::tok::text3())
                .wrap()
                .px(6.0)
                .py(10.0),
        );
    }
    for (i, l) in d.lists.iter().enumerate() {
        let sel = i == d.selected;
        let mut it = col()
            .w_full()
            .px(10.0)
            .py(8.0)
            .gap(2.0)
            .radius(8.0)
            .cursor(rune::Cursor::Pointer)
            .label(l.name.clone())
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                if let Some(d) = s.lists_dialog.as_mut() {
                    d.selected = i;
                    d.renaming = None;
                    d.creating = None;
                    d.error = None;
                }
            });
        if sel {
            it = it
                .fill(crate::theme::tok::accent_soft())
                .border(1.0, crate::theme::tok::accent_line());
        } else {
            it = it.hover_fill(crate::theme::tok::hover());
        }
        it = it
            .child(
                text(l.name.clone())
                    .font(TextStyle::new(12.5, if sel { 600.0 } else { 500.0 }))
                    .color(if sel {
                        crate::theme::tok::accent_text()
                    } else {
                        crate::theme::tok::text()
                    })
                    .truncate(),
            )
            .child(
                text(format!("{} 个 MOD", l.mods.len()))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(crate::theme::tok::text3()),
            );
        rows_col = rows_col.child(it);
    }
    left = left.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(rows_col),
    );
    // 底栏：分享码 / 二维码 / 从 Steam 合集导入
    let share_id = d.lists.get(d.selected).map(|l| l.id.clone());
    let mut tools = row().w_full().gap(6.0).px(12.0).py(10.0).center_y();
    if let Some(sid) = share_id {
        tools = tools.child(link("分享", false, move |s: &mut App, _tx: &mut Tx| {
            s.lists_open_share(&sid);
        }));
    }
    tools = tools
        .child(link("导入分享码", false, |s: &mut App, _tx: &mut Tx| {
            s.list_import_open = true;
            s.list_import_error = None;
        }))
        .child(link("从合集导入", false, |s: &mut App, _tx: &mut Tx| {
            s.list_coll_open = true;
        }));
    left = left.child(tools);

    // ---- 右栏：选中的清单 ----
    let mut right = col().grow(1.0).min_w(0.0).h(500.0).min_h(0.0).px(18.0).py(14.0).gap(10.0);
    match d.lists.get(d.selected) {
        None => {
            right = right
                .child(
                    text("选一个清单查看详情，或者先新建一个".to_owned())
                        .font(TextStyle::new(12.0, 400.0))
                        .color(crate::theme::tok::text3()),
                );
        }
        Some(list) => {
            let renaming = d
                .renaming
                .as_ref()
                .filter(|(id, _)| id == &list.id)
                .is_some();
            if renaming {
                right = right.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            TextInput::new(&d.renaming.as_ref().unwrap().1)
                                .placeholder("清单名称")
                                .width(Some(280.0))
                                .clear_button()
                                .on_edit(|s: &mut App| s.list_rename_input())
                                .build(k)
                                .key("list-rename-name"),
                        )
                        .child(button(
                            k,
                            "保存",
                            None,
                            BtnKind::Primary,
                            true,
                            move |s: &mut App, _tx: &mut Tx| {
                                let (id, name) = s
                                    .lists_dialog
                                    .as_ref()
                                    .and_then(|d| d.renaming.as_ref())
                                    .map(|(id, t)| (id.clone(), t.text.trim().to_owned()))
                                    .unwrap_or_default();
                                s.lists_rename(&id, &name);
                            },
                        ))
                        .child(link("取消", false, |s: &mut App, _tx: &mut Tx| {
                            if let Some(d) = s.lists_dialog.as_mut() {
                                d.renaming = None;
                                d.error = None;
                            }
                        })),
                );
            } else {
                let id2 = list.id.clone();
                right = right.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(list.name.clone())
                                .font(TextStyle::new(16.0, 650.0))
                                .color(crate::theme::tok::text())
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(link("重命名", false, move |s: &mut App, _tx: &mut Tx| {
                            let cur = s
                                .lists_dialog
                                .as_ref()
                                .and_then(|d| d.lists.iter().find(|l| l.id == id2))
                                .map(|l| l.name.clone())
                                .unwrap_or_default();
                            if let Some(d) = s.lists_dialog.as_mut() {
                                d.renaming = Some((id2.clone(), TextEdit::new(&cur)));
                                d.error = None;
                            }
                        }))
                        .child({
                            let id3 = list.id.clone();
                            row()
                                .px(4.0)
                                .gap(4.0)
                                .center_y()
                                .cursor(rune::Cursor::Pointer)
                                .label("删除清单")
                                .on_press(move |s: &mut App, _tx: &mut Tx| s.lists_delete(&id3))
                                .child(icon(&TRASH, 12.0).color(crate::theme::tok::accent_text()))
                                .child(
                                    text("删除".to_owned())
                                        .font(TextStyle::new(11.5, 500.0))
                                        .color(crate::theme::tok::accent_text()),
                                )
                        }),
                );
            }

            let mut meta = format!("{} 个条目", list.mods.len());
            if list.created_at > 0 {
                meta.push_str(&format!(" · 创建于 {}", crate::data::format_date(list.created_at)));
            }
            if list.updated_at > 0 && list.updated_at != list.created_at {
                meta.push_str(&format!(" · 更新于 {}", crate::data::format_date(list.updated_at)));
            }
            right = right.child(
                text(meta)
                    .font(TextStyle::new(11.0, 400.0))
                    .color(crate::theme::tok::text3()),
            );
            right = right.child(
                text("应用清单会把清单里的 MOD 设为启用，清单外的全部关闭（对应原版「应用预设」）。".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(crate::theme::tok::text3())
                    .wrap(),
            );

            let a1 = list.id.clone();
            let a2 = list.id.clone();
            right = right.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(button(
                        k,
                        "应用清单",
                        Some(&CHECK),
                        BtnKind::Primary,
                        true,
                        move |s: &mut App, _tx: &mut Tx| s.lists_apply(&a1),
                    ))
                    .child(button(
                        k,
                        &format!("加入选中（{}）", s.picked.len()),
                        Some(&PLUS),
                        BtnKind::Normal,
                        true,
                        move |s: &mut App, _tx: &mut Tx| s.lists_add_picked(&a2),
                    ))
                    .child(
                        text("先在库页勾选 MOD，再点「加入选中」".to_owned())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(crate::theme::tok::text3())
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    ),
            );

            // 条目列表
            let mut items = col().w_full().gap(0.0);
            if list.mods.is_empty() {
                items = items.child(
                    col()
                        .w_full()
                        .h(180.0)
                        .center()
                        .gap(6.0)
                        .child(icon(&LISTS, 24.0).color(crate::theme::tok::text3()))
                        .child(
                            text("这个清单还是空的".to_owned())
                                .font(TextStyle::new(12.5, 550.0))
                                .color(crate::theme::tok::text2()),
                        )
                        .child(
                            text("在库页勾选 MOD，再点上方「加入选中」".to_owned())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(crate::theme::tok::text3()),
                        ),
                );
            }
            for (i, it) in list.mods.iter().enumerate() {
                let norm = it.file.replace('\\', "/").to_ascii_lowercase();
                let missing = !lib_keys.contains(&norm);
                let title = it
                    .title
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| it.file.clone());
                let lid = list.id.clone();
                let file = it.file.clone();
                let mut r = row()
                    .w_full()
                    .px(8.0)
                    .py(7.0)
                    .gap(8.0)
                    .center_y()
                    .radius(7.0)
                    .hover_fill(crate::theme::tok::hover())
                    .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft())
                    .child(
                        text(format!("{}", i + 1))
                            .font(TextStyle::new(10.5, 500.0))
                            .color(crate::theme::tok::text3())
                            .w(22.0),
                    )
                    .child(
                        col()
                            .gap(2.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .child(
                                text(title)
                                    .font(TextStyle::new(12.0, 500.0))
                                    .color(crate::theme::tok::text())
                                    .truncate(),
                            )
                            .child(
                                text(it.file.clone())
                                    .font(TextStyle::new(10.0, 400.0))
                                    .color(crate::theme::tok::text3())
                                    .truncate(),
                            ),
                    );
                if missing {
                    r = r.child(
                        row()
                            .h(18.0)
                            .px(5.0)
                            .center_y()
                            .radius(4.0)
                            .fill(crate::theme::tok::warn().alpha(0.14))
                            .child(
                                text("不在库里".to_owned())
                                    .font(TextStyle::new(9.5, 600.0))
                                    .color(crate::theme::tok::warn_text()),
                            ),
                    );
                }
                r = r.child(link("移出", true, move |s: &mut App, _tx: &mut Tx| {
                    s.lists_remove_item(&lid, &file);
                }));
                items = items.child(r);
            }
            right = right.child(
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(items),
            );
        }
    }

    panel = panel.child(
        row()
            .w_full()
            .h(500.0)
            .min_h(0.0)
            .child(left)
            .child(right),
    );

    panel = panel.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .px(20.0)
            .py(12.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::border())
            .child(
                text("清单存在 <库>/.saferoom/lists.json，和主线共用同一份格式".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(crate::theme::tok::text3())
                    .truncate(),
            )
            .child(button(
                k,
                "关闭",
                None,
                BtnKind::Primary,
                true,
                |s: &mut App, _tx: &mut Tx| {
                    s.lists_dialog = None;
                },
            )),
    );
    Some(scrim(panel))
}
