//! 设置页的三个对话框：配置备份（导出 / 导入）、迁移 MOD 库、目录选择（游戏目录「浏览」）。

use std::path::PathBuf;

use rune::{Color, El, Icon, ScrollSpec, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::icons::{ALERT, CHECK, DOWNLOAD, FILE, FOLDER, IMPORT, INFO, PACKAGE, VERIFY, X};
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

fn tab_btn(k: &Kit, label: &str, ic: &'static Icon, active: bool, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let c = &k.c;
    row()
        .h(28.0)
        .px(11.0)
        .center_y()
        .gap(6.0)
        .radius(7.0)
        .border(1.0, if active { crate::theme::tok::accent().alpha(0.3) } else { Color::TRANSPARENT })
        .fill(if active { crate::theme::tok::accent().alpha(0.08) } else { Color::TRANSPARENT })
        .hover_fill(crate::theme::tok::text().alpha(0.05))
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(icon(ic, 13.0).color(if active { crate::theme::tok::accent_text() } else { c.text_faint }))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(12.0, if active { 600.0 } else { 400.0 }))
                .color(if active { crate::theme::tok::accent_text() } else { c.text_muted }),
        )
}

fn check_box(k: &Kit, on: bool, disabled: bool) -> El {
    let c = &k.c;
    let mut b = row().size(16.0, 16.0).radius(4.0).center();
    if on {
        b = b
            .fill(crate::theme::tok::accent())
            .border(1.4, crate::theme::tok::accent())
            .child(icon(&CHECK, 11.0).color(Color::WHITE));
    } else {
        b = b
            .fill(crate::theme::tok::panel())
            .border(1.4, c.border_strong);
    }
    if disabled {
        b = b.opacity(0.45);
    }
    b
}

/// 配置备份：导出 / 导入两个页签，勾选要带走的配置或要恢复的条目。
pub fn bundle_dialog(s: &App, k: &Kit) -> Option<El> {
    let d = s.dlg_bundle.as_ref()?;
    let c = &k.c;
    let tab = d.mode;

    let tabs = row()
        .w_full()
        .gap(4.0)
        .px(18.0)
        .pt(10.0)
        .pb(2.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(tab_btn(k, "导出", &PACKAGE, tab == 0, |s, _tx| {
            if let Some(d) = s.dlg_bundle.as_mut() {
                d.error = None;
                d.mode = 0;
            }
        }))
        .child(tab_btn(k, "导入", &IMPORT, tab == 1, |s, _tx| {
            if let Some(d) = s.dlg_bundle.as_mut() {
                d.error = None;
                d.mode = 1;
            }
        }));

    let mut body = col().w_full().gap(10.0).px(18.0).py(12.0);
    if let Some(e) = &d.error {
        body = body.child(error_box(k, e));
    }

    if tab == 0 {
        let files = crate::bundle::list();
        let exportable: Vec<_> = files.iter().filter(|f| f.exists).collect();
        let all_on = !exportable.is_empty()
            && exportable.iter().all(|f| d.picked_export.iter().any(|p| p == &f.name));
        body = body.child(
            text("勾选要带走的内容，会打成一个备份文件（默认名 saferoom-config-<时间>.json），换机器时导回去就行。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_muted)
                .wrap(),
        );
        // 全选行
        let all_names: Vec<String> = exportable.iter().map(|f| f.name.clone()).collect();
        body = body.child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .px(2.0)
                .py(2.0)
                .child(
                    row()
                        .cursor(rune::Cursor::Pointer)
                        .label("全选 / 全不选".to_owned())
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            if let Some(d) = s.dlg_bundle.as_mut() {
                                let all = !all_names.is_empty()
                                    && all_names.iter().all(|n| d.picked_export.iter().any(|p| p == n));
                                d.picked_export = if all { Vec::new() } else { all_names.clone() };
                                d.exported = None;
                            }
                        })
                        .child(check_box(k, all_on, exportable.is_empty()))
                        .child(
                            text("全选".to_owned())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(c.text_faint),
                        ),
                )
                .child(
                    text(format!("共 {} 项可导出", exportable.len()))
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        );
        let mut list = col()
            .w_full()
            .gap(0.0)
            .radius(9.0)
            .border(1.0, c.border_base)
            .fill(crate::theme::tok::panel());
        for (i, f) in files.iter().enumerate() {
            let on = f.exists && d.picked_export.iter().any(|p| p == &f.name);
            let name = f.name.clone();
            let can = f.exists;
            let mut r = row()
                .w_full()
                .items_start()
                .gap(10.0)
                .px(11.0)
                .py(8.0)
                .child(check_box(k, on, !can));
            if can {
                r = r
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("勾选 {}", f.name))
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        if let Some(d) = s.dlg_bundle.as_mut() {
                            if let Some(pos) = d.picked_export.iter().position(|p| p == &name) {
                                d.picked_export.remove(pos);
                            } else {
                                d.picked_export.push(name.clone());
                            }
                            d.exported = None;
                        }
                    });
            } else {
                r = r.opacity(0.5);
            }
            r = r
                .child(
                    col()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .wrap()
                                .child(
                                    text(f.title.to_owned())
                                        .font(TextStyle::new(12.0, 550.0))
                                        .color(c.text_base),
                                )
                                .child(
                                    text(f.name.clone())
                                        .font(TextStyle::new(10.5, 400.0).mono())
                                        .color(c.text_faint),
                                ),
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
                        "暂无".to_owned()
                    })
                    .font(TextStyle::new(11.0, 500.0).mono())
                    .color(if f.exists { c.text_muted } else { c.text_faint }),
                );
            if i + 1 < files.len() {
                r = r.border_sides([0.0, 0.0, 1.0, 0.0], c.border_base);
            }
            list = list.child(r);
        }
        body = body.child(list);
        if let Some((path, count, bytes)) = &d.exported {
            body = body.child(
                row()
                    .w_full()
                    .items_start()
                    .gap(6.0)
                    .px(2.0)
                    .child(icon(&CHECK, 14.0).color(crate::theme::tok::ok_text()))
                    .child(
                        text(format!(
                            "已导出 {count} 项（{}）：{path}",
                            human(*bytes)
                        ))
                        .font(TextStyle::new(11.5, 400.0))
                        .color(crate::theme::tok::ok_text())
                        .wrap(),
                    ),
            );
        }
    } else {
        // 导入页签
        body = body.child(
            text("选一份配置备份，勾选要恢复的内容。导入会覆盖本机同名文件，旧文件会先备份成 .bak。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_muted)
                .wrap(),
        );
        let zip_text = d
            .zip_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "还没有选择备份包".to_owned());
        let has_zip = d.zip_path.is_some();
        let mut picker = row()
            .w_full()
            .center_y()
            .gap(8.0)
            .px(10.0)
            .py(7.0)
            .radius(8.0)
            .border(1.0, c.border_base)
            .fill(crate::theme::tok::panel())
            .child(icon(&FILE, 14.0).color(c.text_faint))
            .child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    text(zip_text)
                        .font(TextStyle::new(11.5, 400.0).mono())
                        .color(if has_zip { c.text_base } else { c.text_faint })
                        .truncate(),
                ),
            )
            .child(button(
                k,
                if has_zip { "换一个…" } else { "选择 zip…" },
                None,
                BtnKind::Normal,
                true,
                |s: &mut App, _tx: &mut Tx| {
                    if let Some(d) = s.dlg_bundle.as_mut() {
                        d.show_pick = !d.show_pick;
                    }
                },
            ));
        body = body.child(picker);
        if d.show_pick {
            let backups = crate::bundle::exports();
            let mut plist = col()
                .w_full()
                .gap(0.0)
                .radius(8.0)
                .border(1.0, c.border_base)
                .fill(crate::theme::tok::panel());
            if backups.is_empty() {
                plist = plist.child(
                    row().w_full().px(10.0).py(8.0).child(
                        text("备份目录里还没有导出过的备份。先切到「导出」页签导出一份。".to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
                );
            } else {
                for (i, (path, name, size, mtime)) in backups.iter().enumerate() {
                    let p = path.clone();
                    let mut r = row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .px(10.0)
                        .py(6.0)
                        .hover_fill(crate::theme::tok::text().alpha(0.05))
                        .cursor(rune::Cursor::Pointer)
                        .label(format!("选择备份 {name}"))
                        .on_press(move |s: &mut App, _tx: &mut Tx| s.bundle_pick_zip(p.clone()))
                        .child(
                            row().w(0.0).grow(1.0).min_w(0.0).child(
                                text(name.clone())
                                    .font(TextStyle::new(11.5, 500.0))
                                    .color(c.text_base)
                                    .truncate(),
                            ),
                        )
                        .child(
                            text(format!("{} · {}", human(*size), crate::data::format_relative(Some(*mtime))))
                                .font(TextStyle::new(10.5, 400.0))
                                .color(c.text_faint),
                        );
                    if i + 1 < backups.len() {
                        r = r.border_sides([0.0, 0.0, 1.0, 0.0], c.border_base);
                    }
                    plist = plist.child(r);
                }
            }
            body = body.child(plist);
        }
        if !d.zip_entries.is_empty() {
            let entries = d.zip_entries.clone();
            let all_on = !entries.is_empty()
                && entries.iter().all(|(n, _, _, _)| d.picked_import.iter().any(|p| p == n));
            let all_names: Vec<String> = entries.iter().map(|(n, _, _, _)| n.clone()).collect();
            body = body.child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .px(2.0)
                    .py(2.0)
                    .child(
                        row()
                            .cursor(rune::Cursor::Pointer)
                            .label("全选 / 全不选".to_owned())
                            .on_press(move |s: &mut App, _tx: &mut Tx| {
                                if let Some(d) = s.dlg_bundle.as_mut() {
                                    let all = !all_names.is_empty()
                                        && all_names
                                            .iter()
                                            .all(|n| d.picked_import.iter().any(|p| p == n));
                                    d.picked_import =
                                        if all { Vec::new() } else { all_names.clone() };
                                    d.imported = None;
                                }
                            })
                            .child(check_box(k, all_on, entries.is_empty()))
                            .child(
                                text("全选".to_owned())
                                    .font(TextStyle::new(11.0, 400.0))
                                    .color(c.text_faint),
                            ),
                    )
                    .child(
                        text(format!("包里 {} 项可恢复", entries.len()))
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
            );
            let mut list = col()
                .w_full()
                .gap(0.0)
                .radius(9.0)
                .border(1.0, c.border_base)
                .fill(crate::theme::tok::panel());
            for (i, (name, title, note, size)) in entries.iter().enumerate() {
                let on = d.picked_import.iter().any(|p| p == name);
                let nm = name.clone();
                let mut r = row()
                    .w_full()
                    .items_start()
                    .gap(10.0)
                    .px(11.0)
                    .py(8.0)
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("勾选恢复 {name}"))
                    .on_press(move |s: &mut App, _tx: &mut Tx| {
                        if let Some(d) = s.dlg_bundle.as_mut() {
                            if let Some(pos) = d.picked_import.iter().position(|p| p == &nm) {
                                d.picked_import.remove(pos);
                            } else {
                                d.picked_import.push(nm.clone());
                            }
                            d.imported = None;
                        }
                    })
                    .child(check_box(k, on, false))
                    .child(
                        col()
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(1.0)
                            .child(
                                row()
                                    .gap(6.0)
                                    .center_y()
                                    .wrap()
                                    .child(
                                        text((*title).to_owned())
                                            .font(TextStyle::new(12.0, 550.0))
                                            .color(c.text_base),
                                    )
                                    .child(
                                        text(name.clone())
                                            .font(TextStyle::new(10.5, 400.0).mono())
                                            .color(c.text_faint),
                                    ),
                            )
                            .child(
                                text((*note).to_owned())
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(c.text_faint)
                                    .wrap(),
                            ),
                    )
                    .child(
                        text(human(*size))
                            .font(TextStyle::new(11.0, 500.0).mono())
                            .color(c.text_muted),
                    );
                if i + 1 < entries.len() {
                    r = r.border_sides([0.0, 0.0, 1.0, 0.0], c.border_base);
                }
                list = list.child(r);
            }
            body = body.child(list);
        }
        if !d.zip_others.is_empty() {
            body = body.child(
                text(format!(
                    "另有 {} 个不认识的条目会被忽略：{}",
                    d.zip_others.len(),
                    d.zip_others.join("、")
                ))
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint)
                .wrap(),
            );
        }
        if let Some((count, backup)) = &d.imported {
            let mut msg = format!("已恢复 {count} 项");
            if *backup > 0 {
                msg.push_str(&format!("，覆盖前留了 {backup} 份 .bak"));
            }
            msg.push_str("。重启程序后全部生效。");
            body = body.child(
                row()
                    .w_full()
                    .items_start()
                    .gap(6.0)
                    .px(2.0)
                    .child(icon(&CHECK, 14.0).color(crate::theme::tok::ok_text()))
                    .child(
                        text(msg)
                            .font(TextStyle::new(11.5, 400.0).lh(18.4))
                            .color(crate::theme::tok::ok_text())
                            .wrap(),
                    ),
            );
        }
    }

    // 底部
    let can_export = tab == 0
        && crate::bundle::list()
            .iter()
            .any(|f| f.exists && d.picked_export.iter().any(|p| p == &f.name));
    let can_import = tab == 1
        && !d.zip_entries.is_empty()
        && d.zip_entries
            .iter()
            .any(|(n, _, _, _)| d.picked_import.iter().any(|p| p == n));
    let foot_hint = if tab == 0 {
        "只打包配置文件，不含 MOD 本体"
    } else {
        "导入只认上面列出的这几份文件"
    };
    let mut foot = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .px(18.0)
        .py(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
        .child(
            text(foot_hint.to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint),
        )
        .child(row().w(0.0).grow(1.0));
    foot = foot.child(button(k, "关闭", None, BtnKind::Normal, false, |s: &mut App, _tx: &mut Tx| {
        s.dlg_bundle = None;
    }));
    if tab == 0 {
        let mut b = button(
            k,
            "导出 zip",
            Some(&PACKAGE),
            BtnKind::Primary,
            false,
            |s: &mut App, _tx: &mut Tx| s.bundle_export_now(),
        );
        if !can_export {
            b = b.opacity(0.45);
        }
        foot = foot.child(b);
    } else {
        let mut b = button(
            k,
            "导入选中项",
            Some(&IMPORT),
            BtnKind::Primary,
            false,
            |s: &mut App, _tx: &mut Tx| s.bundle_import_now(),
        );
        if !can_import {
            b = b.opacity(0.45);
        }
        foot = foot.child(b);
    }

    Some(scrim(
        dialog_panel(k)
            .key("bundle-dialog")
            .w(620.0)
            .modal::<App>(true, |s: &mut App| s.dlg_bundle = None)
            .child(header(
                k,
                "配置备份",
                "把配置打成包，或者从包里恢复",
                |s, _tx| s.dlg_bundle = None,
            ))
            .child(tabs)
            .child(body)
            .child(foot),
    ))
}

const VSTEP_KEYS: [&str; 5] = ["workshop", "version", "cover", "paths", "sha1"];
const VSTEP_TITLES: [&str; 5] = [
    "查工坊数据",
    "比对版本",
    "同步封面",
    "解析 vpk、记录包内路径并质检",
    "重算 sha1",
];
const VSTEP_DETAILS: [&str; 5] = [
    "接口取版本、订阅/收藏数、标签、直链，同时抓网页里的中文标题与简介；拿到后重写进 meta.json。",
    "本地记的「这份对应工坊哪一版」和工坊现值比大小；有新版就加入下载队列，旧文件留成 _v1.vpk 备查。",
    "只有预览图地址变过才真去比字节；本地缺图、工坊换了图时按 <MOD id>.jpg 补一张。",
    "直接读文件、不走扫描缓存，只解目录树不解压；顺手算内容标签，并按同一棵树判质检（装进去会不会生效）。",
    "整份 vpk 读一遍，和上次记的比；不一致说明文件被覆盖过，会一并清掉上一版的拆包分析缓存。",
];
const VSTEP_NET: [bool; 5] = [true, false, true, false, false];
const VERIFY_ALWAYS_TEXT: &str =
    "全部走完才写 meta.json；中途哪一步出错，磁盘上还是上一份记录，不会留半份。";

/// 点「校验全部 MOD」先弹这个：勾要跑哪几项，再开始。
pub fn verify_steps_dialog(s: &App, k: &Kit) -> Option<El> {
    if !s.dlg_verify_steps {
        return None;
    }
    let c = &k.c;
    let lib_name = s
        .settings
        .active_library()
        .map(|l| l.name.clone())
        .unwrap_or_default();
    let count = s.mods.len();
    let picked: usize = s.verify_steps.iter().filter(|v| **v).count();
    let net_count = VSTEP_NET
        .iter()
        .enumerate()
        .filter(|(i, net)| **net && s.verify_steps[*i])
        .count();
    let mut sub = format!("库：{lib_name} · 共 {count} 个 MOD · 已勾 {picked} 项");
    if net_count > 0 {
        sub.push_str(&format!("（其中 {net_count} 项要联网）"));
    }

    let mut steps = col()
        .w_full()
        .gap(2.0)
        .max_h(340.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .px(10.0)
        .pt(6.0);
    for i in 0..5 {
        let on = s.verify_steps[i];
        let blocked = i == 1 && !s.verify_steps[0];
        let idx = i;
        let mut r = row()
            .w_full()
            .items_start()
            .gap(10.0)
            .px(8.0)
            .py(8.0)
            .radius(8.0)
            .hover_fill(crate::theme::tok::text().alpha(0.04));
        if !blocked {
            r = r.cursor(rune::Cursor::Pointer).label(VSTEP_TITLES[i].to_owned()).on_press(
                move |s: &mut App, _tx: &mut Tx| s.toggle_verify_step(idx),
            );
        }
        let mut txt = col()
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .gap(3.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(7.0)
                    .flex_wrap()
                    .child(
                        row()
                            .size(15.0, 15.0)
                            .radius(999.0)
                            .center()
                            .fill(crate::theme::tok::fill())
                            .border(1.0, c.border_base)
                            .child(
                                text(format!("{}", i + 1))
                                    .font(TextStyle::new(9.5, 400.0))
                                    .color(c.text_faint),
                            ),
                    )
                    .child(
                        text(VSTEP_TITLES[i].to_owned())
                            .font(TextStyle::new(12.5, if on { 600.0 } else { 550.0 }))
                            .color(if on { c.text_base } else { c.text_faint }),
                    )
                    .child(
                        row()
                            .px(5.0)
                            .h(15.0)
                            .center_y()
                            .radius(4.0)
                            .border(
                                1.0,
                                if VSTEP_NET[i] {
                                    crate::theme::tok::accent().alpha(0.3)
                                } else {
                                    c.border_base
                                },
                            )
                            .fill(if VSTEP_NET[i] {
                                crate::theme::tok::accent().alpha(0.08)
                            } else {
                                crate::theme::tok::fill()
                            })
                            .child(
                                text(if VSTEP_NET[i] { "联网" } else { "本地" }.to_owned())
                                    .font(TextStyle::new(10.0, 400.0))
                                    .color(if VSTEP_NET[i] {
                                        crate::theme::tok::accent_text()
                                    } else {
                                        c.text_faint
                                    }),
                            ),
                    ),
            );
        if blocked {
            txt = txt.child(
                row()
                    .px(6.0)
                    .h(16.0)
                    .center_y()
                    .radius(4.0)
                    .border(1.0, c.border_strong)
                    .child(
                        text("需要先勾「查工坊数据」".to_owned())
                            .font(TextStyle::new(10.0, 400.0))
                            .color(crate::theme::tok::danger_text()),
                    ),
            );
        }
        txt = txt.child(
            text(VSTEP_DETAILS[i].to_owned())
                .font(TextStyle::new(11.5, 400.0).lh(18.4))
                .color(c.text_faint)
                .wrap()
                .opacity(if on && !blocked { 1.0 } else { 0.55 }),
        );
        if blocked {
            r = r.opacity(0.5);
        }
        r = r.child(check_box(k, on, blocked)).child(txt);
        steps = steps.child(r);
    }

    let all_on = s.verify_steps.iter().all(|v| *v);
    let mut foot = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .px(18.0)
        .py(12.0)
        .mt(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base);
    if all_on {
        foot = foot.child(
            text("这就是一整套校验（和右键「校验」一致）".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint),
        );
    } else {
        foot = foot.child(
            row()
                .cursor(rune::Cursor::Pointer)
                .label("全选".to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| s.select_all_verify_steps())
                .child(
                    text("全选".to_owned())
                        .font(TextStyle::new(11.5, 500.0))
                        .color(crate::theme::tok::accent_text()),
                ),
        );
    }
    foot = foot.child(row().w(0.0).grow(1.0));
    foot = foot.child(button(k, "取消", None, BtnKind::Ghost, false, |s: &mut App, _tx: &mut Tx| {
        s.close_verify_steps_dialog();
    }));
    let mut start = button(
        k,
        "开始校验",
        Some(&VERIFY),
        BtnKind::Primary,
        false,
        |s: &mut App, _tx: &mut Tx| {
            if s.verify_steps.iter().any(|v| *v) {
                s.start_verify_from_dialog();
            }
        },
    );
    if picked == 0 {
        start = start.opacity(0.45);
    }
    foot = foot.child(start);

    Some(scrim(
        dialog_panel(k)
            .key("verify-steps-dialog")
            .w(600.0)
            .modal::<App>(true, |s: &mut App| s.close_verify_steps_dialog())
            .child(
                col()
                    .w_full()
                    .px(18.0)
                    .pt(16.0)
                    .pb(10.0)
                    .child(
                        text("校验整个库".to_owned())
                            .font(TextStyle::new(15.0, 650.0))
                            .color(c.text_base),
                    )
                    .child(
                        text(sub)
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_faint)
                            .mt(3.0),
                    ),
            )
            .child(steps)
            .child(
                row()
                    .w_full()
                    .items_start()
                    .gap(6.0)
                    .mx(16.0)
                    .px(9.0)
                    .py(7.0)
                    .radius(7.0)
                    .fill(crate::theme::tok::fill())
                    .border(1.0, c.border_base)
                    .child(icon(&INFO, 12.0).color(c.text_faint))
                    .child(
                        text(VERIFY_ALWAYS_TEXT.to_owned())
                            .font(TextStyle::new(11.0, 400.0).lh(17.6))
                            .color(c.text_faint)
                            .wrap(),
                    ),
            )
            .child(foot),
    ))
}

fn beta_label(latest: &str, channel: &str) -> String {
    let raw = latest.trim();
    if raw.is_empty() {
        return String::new();
    }
    if channel != "beta" || raw.to_ascii_lowercase().contains("-beta") {
        raw.to_owned()
    } else {
        format!("{raw}-beta")
    }
}

/// 「发现新版本」弹窗：当前 → 最新、发行说明、发布时间与「稍后 / 立即更新」。
pub fn update_info_dialog(s: &App, k: &Kit) -> Option<El> {
    if !s.update_info_open {
        return None;
    }
    let Some(Ok(uc)) = &s.app_update_result else {
        return None;
    };
    if !uc.newer {
        return None;
    }
    let c = &k.c;
    let latest = beta_label(&uc.latest, &uc.channel);
    let notes: Vec<String> = uc
        .notes
        .as_deref()
        .unwrap_or("")
        .split(|ch| ch == '\n' || ch == '\r')
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();

    let mut sub = row()
        .center_y()
        .flex_wrap()
        .gap(7.0)
        .child(
            text(uc.current.clone())
                .font(TextStyle::new(11.5, 400.0).mono())
                .color(c.text_muted),
        )
        .child(
            text("→".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        )
        .child(
            text(latest.clone())
                .font(TextStyle::new(11.5, 600.0).mono())
                .color(crate::theme::tok::accent_text()),
        );
    if uc.channel == "beta" {
        sub = sub.child(
            row()
                .px(7.0)
                .h(18.0)
                .center_y()
                .radius(999.0)
                .fill(crate::theme::tok::warn().alpha(0.12))
                .border(1.0, crate::theme::tok::warn().alpha(0.35))
                .child(
                    text("测试版".to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(crate::theme::tok::warn_text()),
                ),
        );
    }
    if let Some(size) = uc.size.filter(|n| *n > 0) {
        sub = sub.child(
            text(human(size))
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    }

    let mut body = col()
        .w_full()
        .gap(0.0)
        .px(20.0)
        .pt(18.0)
        .pb(16.0)
        .child(
            row()
                .w_full()
                .items_start()
                .gap(11.0)
                .child(
                    row()
                        .size(34.0, 34.0)
                        .radius(10.0)
                        .center()
                        .fill(crate::theme::tok::accent().alpha(0.08))
                        .border(1.0, crate::theme::tok::accent().alpha(0.3))
                        .child(icon(&DOWNLOAD, 18.0).color(crate::theme::tok::accent_text())),
                )
                .child(
                    col()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(0.0)
                        .child(
                            text("发现新版本".to_owned())
                                .font(TextStyle::new(14.5, 600.0))
                                .color(c.text_base),
                        )
                        .child(sub.mt(5.0)),
                ),
        );
    if notes.is_empty() {
        body = body.child(
            text("这个版本没有写更新说明。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint)
                .mt(13.0),
        );
    } else {
        let mut notes_col = col()
            .w_full()
            .gap(4.0)
            .mt(13.0)
            .px(13.0)
            .py(11.0)
            .radius(10.0)
            .fill(crate::theme::tok::panel2())
            .border(1.0, crate::theme::tok::line_soft());
        for line in notes {
            notes_col = notes_col.child(
                text(line)
                    .font(TextStyle::new(12.0, 400.0).lh(20.4))
                    .color(c.text_muted)
                    .wrap(),
            );
        }
        body = body.child(notes_col);
    }
    if let Some(at) = &uc.published_at {
        let day: String = at.chars().take(10).collect();
        if !day.is_empty() {
            body = body.child(
                text(format!("发布时间：{day}"))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c.text_faint)
                    .mt(9.0),
            );
        }
    }
    let url = uc.url.clone();
    body = body.child(
        row()
            .w_full()
            .justify_end()
            .gap(8.0)
            .mt(16.0)
            .child(button(k, "稍后", None, BtnKind::Normal, false, |s: &mut App, _tx: &mut Tx| {
                s.update_info_open = false;
            }))
            .child(button(
                k,
                "立即更新",
                Some(&DOWNLOAD),
                BtnKind::Primary,
                false,
                move |s: &mut App, tx: &mut Tx| {
                    s.update_info_open = false;
                    if !url.is_empty() {
                        let _ = tx.open_url(&url);
                    }
                    s.toast_info("Rune 原型不支持自动安装更新，已打开下载地址");
                },
            )),
    );

    Some(scrim(
        dialog_panel(k)
            .key("update-info-dialog")
            .w(460.0)
            .modal::<App>(true, |s: &mut App| s.update_info_open = false)
            .child(body),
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
