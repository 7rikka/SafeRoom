//! 库页三个批量检查的对话框：校验 / 质检 / 冲突检测。
//!
//! 结果由 `audit::run` 在后台线程算，`poll` 里塞进 `App::audit_dialog`；
//! 对话框只负责把它们按原版的样式列出来。

use rune::{Color, El, ScrollSpec, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Kit, SegmentedControl};

use crate::audit::{JobKind, ModCheck, Verdict};
use crate::icons::{ALERT, CHECK, CONFLICT, REFRESH, SHIELD, VERIFY, X};
use crate::theme::{BtnKind, button};
use crate::App;

fn scrim(panel: El) -> El {
    el()
        .fill(crate::theme::tok::overlay())
        .backdrop_blur(3.0)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(panel)
}

fn dialog_panel(k: &Kit) -> El {
    col()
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
}

fn close_btn(k: &Kit) -> El {
    row()
        .size(28.0, 28.0)
        .center()
        .radius(7.0)
        .hover_fill(crate::theme::tok::hover())
        .cursor(rune::Cursor::Pointer)
        .label("关闭".to_owned())
        .on_press(|s: &mut App, _tx: &mut Tx| {
            s.audit_dialog = None;
        })
        .child(icon(&X, 15.0).color(k.c.text_faint))
}

fn pill(label: String, fg: Color, bg: Color, border: Color) -> El {
    row()
        .h(20.0)
        .px(7.0)
        .center_y()
        .radius(6.0)
        .fill(bg)
        .border(1.0, border)
        .child(text(label).font(TextStyle::new(11.0, 500.0)).color(fg))
}

fn verdict_pill(v: Verdict) -> El {
    match v {
        Verdict::Good => pill(
            "正常".into(),
            crate::theme::tok::ok_text(),
            crate::theme::tok::ok().alpha(0.12),
            crate::theme::tok::ok().alpha(0.3),
        ),
        Verdict::Warn => pill(
            "提示".into(),
            crate::theme::tok::warn_text(),
            crate::theme::tok::warn().alpha(0.12),
            crate::theme::tok::warn().alpha(0.3),
        ),
        Verdict::Invalid => pill(
            "无效".into(),
            crate::theme::tok::accent_text(),
            crate::theme::tok::danger().alpha(0.1),
            crate::theme::tok::danger().alpha(0.3),
        ),
    }
}

fn loading(k: &Kit, n: usize, what: &str) -> El {
    col()
        .w_full()
        .h(300.0)
        .center()
        .gap(10.0)
        .child(icon(&REFRESH, 26.0).color(crate::theme::tok::accent()))
        .child(
            text(format!("正在{what} {n} 个 MOD…"))
                .font(TextStyle::new(13.5, 550.0))
                .color(k.c.text_base),
        )
        .child(
            text("在后台线程里跑，不会卡住界面；跑完自动显示结果".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(k.c.text_faint),
        )
}

fn locate(s: &mut App, key: &str) {
    if let Some(i) = s.mods.iter().position(|m| m.key == key) {
        s.selected = Some(i);
    }
    s.nav = 1;
    s.audit_dialog = None;
}

fn locate_link(key: String) -> El {
    row()
        .px(4.0)
        .cursor(rune::Cursor::Pointer)
        .label("在库中查看".to_owned())
        .on_press(move |s: &mut App, _tx: &mut Tx| locate(s, &key))
        .child(
            text("在库中查看".to_owned())
                .font(TextStyle::new(11.0, 500.0))
                .color(crate::theme::tok::accent_text()),
        )
}

fn row_title(r: &ModCheck) -> El {
    col()
        .gap(2.0)
        .min_w(0.0)
        .grow(1.0)
        .child(
            text(r.title.clone())
                .font(TextStyle::new(12.5, 550.0))
                .color(crate::theme::tok::text())
                .truncate(),
        )
        .child(
            text(r.key.clone())
                .font(TextStyle::new(10.5, 400.0))
                .color(crate::theme::tok::text3())
                .truncate(),
        )
}

fn step_chip(st: &crate::audit::Step) -> El {
    let fg = if st.ok {
        crate::theme::tok::ok_text()
    } else {
        crate::theme::tok::accent_text()
    };
    let bg = if st.ok {
        crate::theme::tok::ok().alpha(0.1)
    } else {
        crate::theme::tok::danger().alpha(0.1)
    };
    let bd = if st.ok {
        crate::theme::tok::ok().alpha(0.25)
    } else {
        crate::theme::tok::danger().alpha(0.3)
    };
    row()
        .h(22.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .radius(5.0)
        .fill(bg)
        .border(1.0, bd)
        .label(format!("{}：{}", st.label, st.detail))
        .child(icon(if st.ok { &CHECK } else { &X }, 11.0).color(fg))
        .child(
            text(format!("{}：{}", st.label, st.detail))
                .font(TextStyle::new(10.5, 450.0))
                .color(fg),
        )
}

fn verify_body(s: &App, k: &Kit) -> El {
    let d = s.audit_dialog.as_ref().unwrap();
    if d.running {
        return loading(k, d.scanned, "校验");
    }
    let mut body = col().w_full().gap(0.0);
    for r in &d.rows {
        let mut item = col()
            .w_full()
            .px(20.0)
            .py(10.0)
            .gap(6.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft());
        let mut head = row().w_full().gap(8.0).center_y();
        head = head.child(pill(
            if r.verify_ok { "通过" } else { "异常" }.into(),
            if r.verify_ok {
                crate::theme::tok::ok_text()
            } else {
                crate::theme::tok::accent_text()
            },
            if r.verify_ok {
                crate::theme::tok::ok().alpha(0.12)
            } else {
                crate::theme::tok::danger().alpha(0.1)
            },
            if r.verify_ok {
                crate::theme::tok::ok().alpha(0.3)
            } else {
                crate::theme::tok::danger().alpha(0.3)
            },
        ));
        head = head.child(row_title(r));
        head = head.child(locate_link(r.key.clone()));
        item = item.child(head);
        item = item.child(
            row()
                .w_full()
                .gap(5.0)
                .flex_wrap()
                .children(r.steps.iter().map(step_chip)),
        );
        body = body.child(item);
    }
    if d.rows.is_empty() {
        body = body.child(
            row().w_full().h(120.0).center().child(
                text("没有结果".to_owned())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(crate::theme::tok::text3()),
            ),
        );
    }
    col()
        .w_full()
        .min_h(0.0)
        .max_h(470.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(body)
}

fn qc_body(s: &App, k: &Kit) -> El {
    let d = s.audit_dialog.as_ref().unwrap();
    if d.running {
        return loading(k, d.scanned, "质检");
    }
    let mut body = col().w_full().gap(0.0);
    let mut shown = 0usize;
    for r in &d.rows {
        if d.only_bad && r.verdict == Verdict::Good {
            continue;
        }
        shown += 1;
        let mut item = col()
            .w_full()
            .px(20.0)
            .py(10.0)
            .gap(5.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft());
        let mut head = row().w_full().gap(8.0).center_y();
        head = head.child(verdict_pill(r.verdict));
        head = head.child(row_title(r));
        head = head.child(
            text(format!(
                "会生效 {} / {} 条",
                r.live, r.entries
            ))
            .font(TextStyle::new(11.0, 500.0))
            .color(crate::theme::tok::text2()),
        );
        head = head.child(locate_link(r.key.clone()));
        item = item.child(head);
        let mut notes: Vec<String> = Vec::new();
        if r.verdict == Verdict::Invalid {
            notes.push(format!(
                "包里没有游戏会读取的文件（说明文档 {} 条、作者工程 {} 条）",
                r.aux, r.source
            ));
        }
        if r.meta > 0 {
            notes.push(format!("元数据（addoninfo / 封面）{} 条", r.meta));
        }
        if r.typo > 0 {
            notes.push(format!(
                "目录名写错 {} 条：{}",
                r.typo,
                r.typo_samples.join("、")
            ));
        }
        if r.foreign > 0 {
            notes.push(format!("不在游戏目录里的文件 {} 条", r.foreign));
        }
        if !notes.is_empty() {
            item = item.child(
                text(notes.join(" · "))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(crate::theme::tok::text3())
                    .wrap(),
            );
        }
        body = body.child(item);
    }
    if shown == 0 {
        body = body.child(
            row().w_full().h(110.0).center().child(
                text(if d.rows.is_empty() {
                    "没有结果".to_owned()
                } else {
                    "全部正常，没有需要处理的 MOD".to_owned()
                })
                .font(TextStyle::new(12.0, 400.0))
                .color(crate::theme::tok::text3()),
            ),
        );
    }
    col()
        .w_full()
        .min_h(0.0)
        .max_h(470.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(body)
}

fn conflict_body(s: &App, k: &Kit) -> El {
    let d = s.audit_dialog.as_ref().unwrap();
    if d.running {
        return loading(k, d.scanned, "扫描");
    }
    let mut body = col().w_full().gap(0.0);
    let focus_title = d
        .focus
        .as_ref()
        .and_then(|fk| {
            d.conflicts
                .iter()
                .flat_map(|g| g.owners.iter())
                .find(|(key, _)| key == fk)
                .map(|(_, t)| t.clone())
        });
    let mut shown = 0usize;
    for g in &d.conflicts {
        if let Some(fk) = &d.focus {
            if !g.owners.iter().any(|(key, _)| key == fk) {
                continue;
            }
        }
        shown += 1;
        let mut item = col()
            .w_full()
            .px(20.0)
            .py(10.0)
            .gap(6.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft());
        item = item.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&CONFLICT, 13.0).color(crate::theme::tok::warn()))
                .child(
                    text(g.path.clone())
                        .font(TextStyle::new(12.0, 550.0))
                        .color(crate::theme::tok::text())
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(format!("{} 个 MOD", g.owners.len()))
                        .font(TextStyle::new(10.5, 500.0))
                        .color(crate::theme::tok::text3()),
                ),
        );
        let mut owners = row().w_full().gap(6.0).flex_wrap();
        for (key, title) in &g.owners {
            let k2 = key.clone();
            let active = d.focus.as_deref() == Some(key.as_str());
            let chip_el = row()
                .h(22.0)
                .px(7.0)
                .center_y()
                .radius(5.0)
                .fill(if active {
                    crate::theme::tok::accent_soft()
                } else {
                    crate::theme::tok::panel2()
                })
                .border(
                    1.0,
                    if active {
                        crate::theme::tok::accent_line()
                    } else {
                        crate::theme::tok::border()
                    },
                )
                .cursor(rune::Cursor::Pointer)
                .label(title.clone())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if let Some(d) = s.audit_dialog.as_mut() {
                        d.focus = if d.focus.as_deref() == Some(k2.as_str()) {
                            None
                        } else {
                            Some(k2.clone())
                        };
                    }
                })
                .child(
                    text(title.clone())
                        .font(TextStyle::new(11.0, 450.0))
                        .color(if active {
                            crate::theme::tok::accent_text()
                        } else {
                            crate::theme::tok::text2()
                        }),
                );
            owners = owners.child(chip_el);
        }
        item = item.child(owners);
        body = body.child(item);
    }
    if shown == 0 {
        let (title, sub) = if d.conflicts.is_empty() {
            (
                "没有发现文件冲突".to_owned(),
                if d.failed.is_empty() {
                    format!("{} 个 MOD 的 {} 条包内路径互不重叠", d.scanned, d.total_paths)
                } else {
                    format!(
                        "{} 个 MOD 的 {} 条包内路径互不重叠（{} 个包解析失败）",
                        d.scanned,
                        d.total_paths,
                        d.failed.len()
                    )
                },
            )
        } else {
            (
                "当前筛选下没有冲突".to_owned(),
                format!("还有 {} 处冲突在其他 MOD 之间", d.conflicts.len()),
            )
        };
        body = body.child(
            col()
                .w_full()
                .h(160.0)
                .center()
                .gap(6.0)
                .child(icon(&CHECK, 26.0).color(crate::theme::tok::ok()))
                .child(
                    text(title)
                        .font(TextStyle::new(13.5, 550.0))
                        .color(crate::theme::tok::text()),
                )
                .child(
                    text(sub)
                        .font(TextStyle::new(11.5, 400.0))
                        .color(crate::theme::tok::text3()),
                ),
        );
    }
    // 解析失败的包在列表末尾提示
    if !d.failed.is_empty() && !d.conflicts.is_empty() {
        body = body.child(
            row()
                .w_full()
                .px(20.0)
                .py(8.0)
                .gap(6.0)
                .center_y()
                .child(icon(&ALERT, 12.0).color(crate::theme::tok::warn()))
                .child(
                    text(format!(
                        "{} 个包解析失败，未参与冲突比对：{}",
                        d.failed.len(),
                        d.failed.join("、")
                    ))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(crate::theme::tok::text3())
                    .wrap(),
                ),
        );
    }
    let _ = focus_title;
    col()
        .w_full()
        .min_h(0.0)
        .max_h(470.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(body)
}

/// 当前应该显示的检查对话框
pub fn audit_dialog(s: &App, k: &Kit) -> Option<El> {
    let d = s.audit_dialog.as_ref()?;
    let kind = d.kind;
    let (title, icon_ref, width) = match kind {
        JobKind::Verify => ("校验 MOD", &VERIFY, 780.0),
        JobKind::Qc => ("质检", &SHIELD, 820.0),
        JobKind::Conflict => ("冲突检测", &CONFLICT, 880.0),
    };
    // 头部副标题
    let sub = if d.running {
        match kind {
            JobKind::Verify => format!("正在校验 {} 个 MOD（文件、包结构、条目数据 CRC、质检）…", d.scanned),
            JobKind::Qc => format!("正在检查 {} 个 MOD 的包内文件结构…", d.scanned),
            JobKind::Conflict => format!("正在读取 {} 个 MOD 的包内路径…", d.scanned),
        }
    } else {
        let secs = d.elapsed_ms as f32 / 1000.0;
        match kind {
            JobKind::Verify => {
                let bad = d.rows.iter().filter(|r| !r.verify_ok).count();
                format!(
                    "共 {} 个 · 通过 {} · 异常 {} · 耗时 {:.1} 秒",
                    d.rows.len(),
                    d.rows.len() - bad,
                    bad,
                    secs
                )
            }
            JobKind::Qc => {
                let good = d
                    .rows
                    .iter()
                    .filter(|r| r.verdict == Verdict::Good)
                    .count();
                let warn = d
                    .rows
                    .iter()
                    .filter(|r| r.verdict == Verdict::Warn)
                    .count();
                format!(
                    "共 {} 个 · 正常 {} · 提示 {} · 无效 {} · 耗时 {:.1} 秒",
                    d.rows.len(),
                    good,
                    warn,
                    d.rows.len() - good - warn,
                    secs
                )
            }
            JobKind::Conflict => format!(
                "{} 个 MOD · {} 条包内路径 · {} 处冲突 · 耗时 {:.1} 秒",
                d.scanned,
                d.total_paths,
                d.conflicts.len(),
                secs
            ),
        }
    };

    let mut panel = dialog_panel(k)
        .key("audit-dialog")
        .w(width)
        .modal::<App>(true, |s: &mut App| s.audit_dialog = None)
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
                                .child(icon(icon_ref, 16.0).color(crate::theme::tok::accent_text())),
                        )
                        .child(
                            col()
                                .gap(2.0)
                                .min_w(0.0)
                                .grow(1.0)
                                .child(
                                    text(title.to_owned())
                                        .font(TextStyle::new(14.5, 650.0))
                                        .color(k.c.text_base),
                                )
                                .child(
                                    text(sub)
                                        .font(TextStyle::new(11.5, 400.0))
                                        .color(k.c.text_muted)
                                        .truncate(),
                                ),
                        ),
                )
                .child(close_btn(k)),
        );

    // 质检：过滤（全部 / 仅异常）+ 冲突：当前聚焦的 MOD
    if !d.running && kind == JobKind::Qc && !d.rows.is_empty() {
        let bad = d.rows.iter().filter(|r| r.verdict != Verdict::Good).count();
        let labels = vec![
            format!("全部 {}", d.rows.len()),
            format!("仅异常 {}", bad),
        ];
        panel = panel.child(
            row()
                .w_full()
                .px(20.0)
                .py(8.0)
                .gap(8.0)
                .center_y()
                .child(
                    SegmentedControl::new(&labels, Some(if d.only_bad { 1 } else { 0 }))
                        .on_pick(|s: &mut App, i, _| {
                            if let Some(d) = s.audit_dialog.as_mut() {
                                d.only_bad = i == 1;
                            }
                        })
                        .fit()
                        .build(k)
                        .key("qc-filter"),
                ),
        );
    }
    if !d.running && kind == JobKind::Conflict {
        if let Some(fk) = &d.focus {
            let name = d
                .conflicts
                .iter()
                .flat_map(|g| g.owners.iter())
                .find(|(key, _)| key == fk)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| fk.clone());
            panel = panel.child(
                row()
                    .w_full()
                    .px(20.0)
                    .py(8.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        row()
                            .h(24.0)
                            .px(8.0)
                            .gap(6.0)
                            .center_y()
                            .radius(6.0)
                            .fill(crate::theme::tok::accent_soft())
                            .border(1.0, crate::theme::tok::accent_line())
                            .child(
                                text(format!("只看：{name}"))
                                    .font(TextStyle::new(11.0, 500.0))
                                    .color(crate::theme::tok::accent_text()),
                            )
                            .child(
                                row()
                                    .cursor(rune::Cursor::Pointer)
                                    .label("取消筛选")
                                    .on_press(|s: &mut App, _tx: &mut Tx| {
                                        if let Some(d) = s.audit_dialog.as_mut() {
                                            d.focus = None;
                                        }
                                    })
                                    .child(icon(&X, 11.0).color(crate::theme::tok::accent_text())),
                            ),
                    )
                    .child(
                        text("点任意 MOD 标签可以只看和它有关的冲突".to_owned())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(crate::theme::tok::text3()),
                    ),
            );
        }
    }

    panel = panel.child(match kind {
        JobKind::Verify => verify_body(s, k),
        JobKind::Qc => qc_body(s, k),
        JobKind::Conflict => conflict_body(s, k),
    });

    // 底部
    let mut foot = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .px(20.0)
        .py(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], crate::theme::tok::border())
        .child(
            text(match kind {
                JobKind::Verify => "校验只读检查文件，不会改动库里的任何东西".to_owned(),
                JobKind::Qc => "质检判断的是「装进去会不会生效」，无效的包不会进游戏".to_owned(),
                JobKind::Conflict => "同一包内路径被多个启用/选中的 MOD 覆盖时，只有加载顺序靠后的生效".to_owned(),
            })
            .font(TextStyle::new(10.5, 400.0))
            .color(crate::theme::tok::text3())
            .truncate(),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(button(
                    k,
                    "重新检查",
                    Some(&REFRESH),
                    BtnKind::Normal,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        let kind = s.audit_dialog.as_ref().map(|d| d.kind);
                        if let Some(kind) = kind {
                            s.start_audit(kind);
                        }
                    },
                ))
                .child(button(
                    k,
                    "关闭",
                    None,
                    BtnKind::Primary,
                    true,
                    |s: &mut App, _tx: &mut Tx| {
                        s.audit_dialog = None;
                    },
                )),
        );
    if d.running {
        // 运行中「重新检查」按钮不响应（start_audit 里也有防重入）
        foot = foot.opacity(1.0);
    }
    panel = panel.child(foot);
    Some(scrim(panel))
}

// ============================================================================
// 检查更新（对应原版 `UpdateModsDialog.vue`）
// ============================================================================

/// 检查更新对话框
pub fn update_dialog(s: &App, k: &Kit) -> Option<El> {
    let d = s.update_dialog.as_ref()?;
    let sub = if d.running {
        format!("正在向 Steam 查询 {} 个工坊 MOD 的最新版本…", d.scanned)
    } else {
        let newer = d.rows.iter().filter(|r| r.newer).count();
        let failed = d.rows.iter().filter(|r| !r.is_ok()).count();
        let fresh = d.rows.len() - newer - failed;
        format!(
            "共 {} 个 · 有新版 {} · 最新 {} · 失败 {} · 耗时 {:.1} 秒",
            d.rows.len(),
            newer,
            fresh,
            failed,
            d.elapsed_ms as f32 / 1000.0
        )
    };
    let mut panel = dialog_panel(k)
        .key("update-dialog")
        .w(780.0)
        .modal::<App>(true, |s: &mut App| s.update_dialog = None)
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
                                .child(icon(&crate::icons::UPDATE, 16.0).color(crate::theme::tok::accent_text())),
                        )
                        .child(
                            col()
                                .gap(2.0)
                                .min_w(0.0)
                                .grow(1.0)
                                .child(
                                    text("检查更新".to_owned())
                                        .font(TextStyle::new(14.5, 650.0))
                                        .color(k.c.text_base),
                                )
                                .child(
                                    text(sub)
                                        .font(TextStyle::new(11.5, 400.0))
                                        .color(k.c.text_muted)
                                        .truncate(),
                                ),
                        ),
                )
                .child(close_btn(k)),
        );

    if !d.running && !d.rows.is_empty() {
        let newer = d.rows.iter().filter(|r| r.newer).count();
        let labels = vec![format!("全部 {}", d.rows.len()), format!("有新版 {}", newer)];
        panel = panel.child(
            row()
                .w_full()
                .px(20.0)
                .py(8.0)
                .gap(8.0)
                .center_y()
                .child(
                    SegmentedControl::new(&labels, Some(if d.only_newer { 1 } else { 0 }))
                        .on_pick(|s: &mut App, i, _| {
                            if let Some(d) = s.update_dialog.as_mut() {
                                d.only_newer = i == 1;
                            }
                        })
                        .fit()
                        .build(k)
                        .key("update-filter"),
                ),
        );
    }

    if d.running {
        panel = panel.child(loading(k, d.scanned, "查询"));
    } else {
        let mut body = col().w_full().gap(0.0);
        let mut shown = 0usize;
        for r in &d.rows {
            if d.only_newer && !r.newer {
                continue;
            }
            shown += 1;
            let mut item = col()
                .w_full()
                .px(20.0)
                .py(10.0)
                .gap(4.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], crate::theme::tok::line_soft());
            let state = if let Some(_err) = &r.error {
                pill(
                    "检查失败".into(),
                    crate::theme::tok::accent_text(),
                    crate::theme::tok::danger().alpha(0.1),
                    crate::theme::tok::danger().alpha(0.3),
                )
            } else if r.newer {
                pill(
                    "有新版".into(),
                    crate::theme::tok::accent_text(),
                    crate::theme::tok::accent().alpha(0.12),
                    crate::theme::tok::accent().alpha(0.32),
                )
            } else if r.first_check {
                pill(
                    "首次检查".into(),
                    crate::theme::tok::text2(),
                    crate::theme::tok::text().alpha(0.06),
                    crate::theme::tok::border(),
                )
            } else {
                pill(
                    "最新".into(),
                    crate::theme::tok::ok_text(),
                    crate::theme::tok::ok().alpha(0.12),
                    crate::theme::tok::ok().alpha(0.3),
                )
            };
            let mut head = row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    col()
                        .gap(2.0)
                        .min_w(0.0)
                        .grow(1.0)
                        .child(
                            text(r.title.clone())
                                .font(TextStyle::new(12.5, 550.0))
                                .color(crate::theme::tok::text())
                                .truncate(),
                        )
                        .child(
                            text(format!("{} · 工坊 id {}", r.key, r.workshop_id))
                                .font(TextStyle::new(10.5, 400.0))
                                .color(crate::theme::tok::text3())
                                .truncate(),
                        ),
                )
                .child(state);
            if r.newer {
                let id = r.workshop_id.clone();
                let busy = s.upd_fetching.as_deref() == Some(r.workshop_id.as_str());
                head = head.child(button(
                    k,
                    if busy { "解析中…" } else { "更新" },
                    None,
                    BtnKind::Primary,
                    true,
                    move |s: &mut App, _tx: &mut Tx| {
                        s.start_mod_update(&id);
                    },
                ));
            }
            item = item.child(head);

            // 第二行：更新日期对比 + 远程大小
            let mut meta: Vec<String> = Vec::new();
            if let Some(err) = &r.error {
                meta.push(err.clone());
            } else {
                meta.push(format!(
                    "工坊更新 {}",
                    if r.remote_updated > 0 {
                        crate::data::format_date(r.remote_updated)
                    } else {
                        "—".to_owned()
                    }
                ));
                if let Some(local) = r.local_updated {
                    meta.push(format!("上次记录 {}", crate::data::format_date(local)));
                } else if r.first_check {
                    meta.push("第一次检查，这一轮只记基线".to_owned());
                }
                if r.remote_size > 0 {
                    meta.push(crate::theme::fmt_size(r.remote_size));
                }
            }
            item = item.child(
                text(meta.join(" · "))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(if r.error.is_some() {
                        crate::theme::tok::accent_text()
                    } else {
                        crate::theme::tok::text2()
                    })
                    .wrap(),
            );
            body = body.child(item);
        }
        if shown == 0 {
            body = body.child(
                row().w_full().h(140.0).center().child(
                    text(if d.rows.is_empty() {
                        "选中的 MOD 里没有工坊来源的物品".to_owned()
                    } else {
                        "没有有新版或检查失败的 MOD".to_owned()
                    })
                    .font(TextStyle::new(12.0, 400.0))
                    .color(crate::theme::tok::text3()),
                ),
            );
        }
        panel = panel.child(
            col()
                .w_full()
                .min_h(0.0)
                .max_h(470.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(body),
        );
    }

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
                text("更新会加入下载页任务，下载完成后替换库里的同名 VPK".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(crate::theme::tok::text3())
                    .truncate(),
            )
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(button(
                        k,
                        "重新检查",
                        Some(&REFRESH),
                        BtnKind::Normal,
                        true,
                        |s: &mut App, _tx: &mut Tx| s.start_update_check(),
                    ))
                    .child(button(
                        k,
                        "关闭",
                        None,
                        BtnKind::Primary,
                        true,
                        |s: &mut App, _tx: &mut Tx| {
                            s.update_dialog = None;
                        },
                    )),
            ),
    );
    Some(scrim(panel))
}
