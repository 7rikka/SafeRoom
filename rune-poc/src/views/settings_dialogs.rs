//! 设置页的三个对话框：配置备份（导出 / 导入）、迁移 MOD 库、目录选择（游戏目录「浏览」）。

use std::path::PathBuf;

use rune::{El, ScrollSpec, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::icons::{ALERT, CHECK, FOLDER, IMPORT, INFO, PACKAGE, X};
use crate::theme::{BtnKind, button};
use crate::App;

fn scrim(panel: El) -> El {
    el()
        .fill(crate::theme::tok::scrim().alpha(0.42))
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

fn human(n: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if n as f64 >= GB {
        format!("{:.2} GB", n as f64 / GB)
    } else if n as f64 >= MB {
        format!("{:.1} MB", n as f64 / MB)
    } else if n as f64 >= KB {
        format!("{:.1} KB", n as f64 / KB)
    } else {
        format!("{n} B")
    }
}

fn close_btn(k: &Kit, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let c = &k.c;
    row()
        .size(28.0, 28.0)
        .center()
        .radius(7.0)
        .hover_fill(crate::theme::tok::text().alpha(0.06))
        .cursor(rune::Cursor::Pointer)
        .label("关闭".to_owned())
        .on_press(press)
        .child(icon(&X, 15.0).color(c.text_faint))
}

fn header(k: &Kit, title: &str, sub: &str, close: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let c = &k.c;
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
                .gap(3.0)
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(15.0, 650.0))
                        .color(c.text_base),
                )
                .child(
                    text(sub.to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        )
        .child(close_btn(k, close))
}

fn error_box(k: &Kit, msg: &str) -> El {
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

/// 配置备份：上半部分列出可导出的六份文件，下半部分列出备份目录里已有的备份。
pub fn bundle_dialog(s: &App, k: &Kit) -> Option<El> {
    let d = s.dlg_bundle.as_ref()?;
    let c = &k.c;
    let files = crate::bundle::list();
    let exports = crate::bundle::exports();
    let backup_dir = crate::bundle::backup_dir();

    let mut file_rows = col().w_full().gap(0.0).radius(9.0).border(1.0, c.border_base).fill(crate::theme::tok::panel());
    for (i, f) in files.iter().enumerate() {
        let mut r = row()
            .w_full()
            .items_start()
            .gap(10.0)
            .px(12.0)
            .py(8.0)
            .child(
                col()
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text(f.title.to_owned())
                            .font(TextStyle::new(12.0, 550.0))
                            .color(c.text_base),
                    )
                    .child(
                        text(f.note.to_owned())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint)
                            .wrap(),
                    ),
            )
            .child(
                text(if f.exists {
                    human(f.size)
                } else {
                    "无".to_owned()
                })
                .font(TextStyle::new(11.0, 500.0))
                .color(if f.exists { c.text_muted } else { c.text_faint }),
            );
        if i + 1 < files.len() {
            r = r.border_sides([0.0, 0.0, 1.0, 0.0], c.border_base);
        }
        file_rows = file_rows.child(r);
    }

    let mut body = col()
        .w_full()
        .gap(12.0)
        .px(18.0)
        .py(14.0)
        .child(
            text("把配置目录里的六份 JSON 打成一个备份文件；换机器时导入它就能还原设置、下载记录、收藏等。MOD 文件与库目录不在其中。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_muted)
                .wrap(),
        )
        .child(file_rows);
    if let Some(e) = &d.error {
        body = body.child(error_box(k, e));
    }
    body = body.child(
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(button(
                k,
                "导出当前配置",
                Some(&PACKAGE),
                BtnKind::Primary,
                true,
                |s: &mut App, _tx: &mut Tx| s.bundle_export_now(),
            ))
            .child(
                text(format!("备份目录：{}", backup_dir.to_string_lossy()))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint),
            ),
    );

    // 已有备份
    let dir_for_open = backup_dir.clone();
    body = body.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .child(
                text("已有备份".to_owned())
                    .font(TextStyle::new(11.0, 500.0).tracking(0.3))
                    .color(c.text_faint),
            )
            .child(
                row()
                    .h(24.0)
                    .px(8.0)
                    .center_y()
                    .gap(4.0)
                    .radius(6.0)
                    .cursor(rune::Cursor::Pointer)
                    .hover_fill(crate::theme::tok::text().alpha(0.06))
                    .label("打开备份目录")
                    .on_press(move |_s: &mut App, tx: &mut Tx| {
                        let _ = tx.open_path(dir_for_open.clone());
                    })
                    .child(icon(&FOLDER, 12.0).color(c.text_faint))
                    .child(
                        text("打开备份目录".to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
            ),
    );
    if exports.is_empty() {
        body = body.child(
            text("还没有导出过备份。点上面的「导出当前配置」会在这里生成一份。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    } else {
        let mut list = col().w_full().gap(0.0).radius(9.0).border(1.0, c.border_base);
        for (i, (path, name, size, mtime)) in exports.iter().take(6).enumerate() {
            let p = path.clone();
            let label = format!("{} · {}", human(*size), crate::data::format_relative(Some(*mtime)));
            let mut r = row()
                .w_full()
                .center_y()
                .gap(10.0)
                .px(12.0)
                .py(8.0)
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(name.clone())
                            .font(TextStyle::new(11.5, 500.0))
                            .color(c.text_base)
                            .truncate(),
                    ),
                )
                .child(
                    text(label)
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                )
                .child(
                    row()
                        .h(24.0)
                        .px(8.0)
                        .center_y()
                        .gap(4.0)
                        .radius(6.0)
                        .cursor(rune::Cursor::Pointer)
                        .hover_fill(crate::theme::tok::text().alpha(0.06))
                        .label("从这份备份导入")
                        .on_press(move |s: &mut App, _tx: &mut Tx| s.confirm_import_bundle(p.clone()))
                        .child(icon(&IMPORT, 12.0).color(c.text_faint))
                        .child(
                            text("导入".to_owned())
                                .font(TextStyle::new(11.5, 400.0))
                                .color(c.text_muted),
                        ),
                );
            if i + 1 < exports.len().min(6) {
                r = r.border_sides([0.0, 0.0, 1.0, 0.0], c.border_base);
            }
            list = list.child(r);
        }
        body = body.child(list);
    }

    Some(scrim(
        dialog_panel(k)
            .key("bundle-dialog")
            .w(560.0)
            .modal::<App>(true, |s: &mut App| s.dlg_bundle = None)
            .child(header(
                k,
                "配置备份",
                "导出 / 导入配置目录里的 JSON；覆盖前自动留一份 .before-import.bak",
                |s, _tx| s.dlg_bundle = None,
            ))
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
                    .child(button(k, "关闭", None, BtnKind::Ghost, true, |s: &mut App, _tx: &mut Tx| {
                        s.dlg_bundle = None
                    })),
            ),
    ))
}

/// 迁移 MOD 库：填新目录后把整个库搬过去。
pub fn migrate_dialog(s: &App, k: &Kit) -> Option<El> {
    let d = s.dlg_migrate.as_ref()?;
    let c = &k.c;
    let busy = s.migrate_busy;
    let mut body = col()
        .w_full()
        .gap(12.0)
        .px(18.0)
        .py(16.0)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("当前库目录".to_owned())
                        .font(TextStyle::new(11.0, 500.0))
                        .color(c.text_muted),
                )
                .child(
                    row()
                        .w_full()
                        .h(32.0)
                        .px(10.0)
                        .center_y()
                        .radius(8.0)
                        .fill(crate::theme::tok::panel())
                        .border(1.0, c.border_base)
                        .child(
                            text(d.source.clone())
                                .font(TextStyle::new(11.5, 400.0))
                                .color(c.text_muted)
                                .truncate(),
                        ),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(
                    text("迁移到（新目录）".to_owned())
                        .font(TextStyle::new(11.0, 500.0))
                        .color(c.text_muted),
                )
                .child(
                    TextInput::new(&d.target)
                        .placeholder("例如 E:\\L4D2-MODS")
                        .width(Some(460.0))
                        .clear_button()
                        .on_edit(|s: &mut App| s.migrate_input())
                        .build(k),
                )
                .child(
                    text("同盘会直接改名（瞬间完成）；跨盘会先完整复制再删原目录。目标目录必须不存在或为空。".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint)
                        .wrap(),
                ),
        );
    if let Some(e) = &d.error {
        body = body.child(error_box(k, e));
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
                text("整个目录（含启用状态、加载顺序、扫描缓存）都会跟着搬过去，库路径一并改写；游戏 addons 里的链接/副本指向库内文件，迁移后请在库页重新应用一次启用状态。".to_owned())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_muted)
                    .wrap(),
            ),
    );

    Some(scrim(
        dialog_panel(k)
            .key("migrate-dialog")
            .w(520.0)
            .modal::<App>(true, |s: &mut App| {
                if !s.migrate_busy {
                    s.dlg_migrate = None;
                }
            })
            .child(header(
                k,
                "迁移 MOD 库",
                "把整个库目录搬到新位置，并同步改写库路径",
                |s, _tx| {
                    if !s.migrate_busy {
                        s.dlg_migrate = None;
                    }
                },
            ))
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
                    .child(button(k, "取消", None, BtnKind::Ghost, true, |s: &mut App, _tx: &mut Tx| {
                        if !s.migrate_busy {
                            s.dlg_migrate = None;
                        }
                    }))
                    .child(button(
                        k,
                        if busy { "迁移中…" } else { "开始迁移" },
                        Some(&CHECK),
                        BtnKind::Primary,
                        true,
                        |s: &mut App, _tx: &mut Tx| s.submit_migrate_dialog(),
                    )),
            ),
    ))
}

/// 目录选择（游戏目录「浏览」）：当前路径 + 子目录列表 + 上一级 / 选择此目录。
pub fn browse_dialog(s: &App, k: &Kit) -> Option<El> {
    let d = s.dlg_browse.as_ref()?;
    let c = &k.c;
    let current = d.current.clone();
    let current_text = current.to_string_lossy().to_string();

    let parent = current.parent().map(|p| p.to_path_buf());
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&current)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    dirs.sort_by(|a, b| {
        a.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .cmp(&b.file_name().map(|n| n.to_string_lossy().to_lowercase()))
    });
    let total_dirs = dirs.len();
    dirs.truncate(200);

    let mut go_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            TextInput::new(&d.go_input)
                .placeholder("输入目录路径后回车")
                .width(Some(380.0))
                .on_edit(|s: &mut App| s.browse_go_input())
                .on_submit(|s: &mut App, _tx: &mut Tx| {
                    let p = s.browse_go_input().text.trim().to_owned();
                    s.browse_goto(&p);
                })
                .build(k),
        )
        .child(button(
            k,
            "前往",
            None,
            BtnKind::Normal,
            true,
            |s: &mut App, _tx: &mut Tx| {
                let p = s.browse_go_input().text.trim().to_owned();
                s.browse_goto(&p);
            },
        ));
    if let Some(p) = &parent {
        let up = p.to_string_lossy().to_string();
        go_row = go_row.child(button(
            k,
            "上一级",
            None,
            BtnKind::Ghost,
            true,
            move |s: &mut App, _tx: &mut Tx| s.browse_goto(&up),
        ));
    }

    let mut list = col()
        .w_full()
        .h(280.0)
        .radius(9.0)
        .border(1.0, c.border_base)
        .fill(crate::theme::tok::panel())
        .scroll(ScrollSpec { stick_bottom: false });
    if dirs.is_empty() {
        list = list.child(
            row().w_full().px(12.0).py(12.0).child(
                text("这个目录下没有子目录".to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_faint),
            ),
        );
    }
    for path in &dirs {
        let p = path.clone();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        list = list.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(7.0)
                .hover_fill(crate::theme::tok::text().alpha(0.04))
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    let t = p.to_string_lossy().to_string();
                    s.browse_goto(&t);
                })
                .child(icon(&FOLDER, 13.0).color(c.text_faint))
                .child(
                    text(name)
                        .font(TextStyle::new(12.0, 400.0))
                        .color(c.text_base)
                        .truncate(),
                ),
        );
    }

    let mut body = col()
        .w_full()
        .gap(10.0)
        .px(18.0)
        .py(14.0)
        .child(go_row)
        .child(
            text(format!("当前：{current_text}"))
                .font(TextStyle::new(11.0, 500.0))
                .color(c.text_muted)
                .truncate(),
        );
    if let Some(e) = &d.error {
        body = body.child(error_box(k, e));
    }
    body = body.child(list);
    if total_dirs > dirs.len() {
        body = body.child(
            text(format!("共 {total_dirs} 个子目录，只列出前 {} 个；可直接在上方输入路径前往。", dirs.len()))
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint),
        );
    }
    let chosen = current.clone();
    let chosen_text = current_text.clone();

    Some(scrim(
        dialog_panel(k)
            .key("browse-dialog")
            .w(540.0)
            .modal::<App>(true, |s: &mut App| s.dlg_browse = None)
            .child(header(
                k,
                "选择游戏目录",
                "选中包含 left4dead2 文件夹的那一层",
                |s, _tx| s.dlg_browse = None,
            ))
            .child(body)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .px(18.0)
                    .py(12.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                    .child(
                        text(format!("已选：{chosen_text}"))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint)
                            .truncate(),
                    )
                    .child(row().w(0.0).grow(1.0))
                    .child(button(k, "取消", None, BtnKind::Ghost, true, |s: &mut App, _tx: &mut Tx| {
                        s.dlg_browse = None
                    }))
                    .child(button(
                        k,
                        "使用此目录",
                        Some(&PACKAGE),
                        BtnKind::Primary,
                        true,
                        move |s: &mut App, _tx: &mut Tx| s.browse_choose(chosen.clone()),
                    )),
            ),
    ))
}
