//! 工具箱（对应原版 `src/views/ToolboxView.vue`）：9 个子页签。
//! 当前已实现：SteamID 转换、自定义准星、游戏路径；其余页签保留入口与占位。

use rune::{Color, El, Icon, ScrollSpec, TextStyle, TextEdit, Tx, col, el, hex, icon, row, text};
use rune_kit::{Kit, TextInput};

use crate::icons::{
    ALERT, AUDIO, CHECK, COPY, CROSSHAIR, EXTERNAL, FILE, FOLDER, LAYERS, PACKAGE, REFRESH, SEARCH, SPRAY,
    STEAMID, USER, VPK, WRENCH, X,
};
use crate::theme::{BtnKind, button, fmt_size};
use crate::App;

#[derive(Clone, Copy)]
pub struct Crosshair {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub alpha: u8,
    pub thickness: u8,
    pub dynamic: u8,
}

impl Default for Crosshair {
    fn default() -> Self {
        Self {
            r: 138,
            g: 182,
            b: 220,
            alpha: 255,
            thickness: 2,
            dynamic: 1,
        }
    }
}

struct Tab {
    label: &'static str,
    hint: &'static str,
    icon: &'static Icon,
}

fn tabs() -> [Tab; 9] {
    [
        Tab { label: "喷漆制作", hint: "图片 → VTF + VMT → VPK", icon: &SPRAY },
        Tab { label: "VPK 工具", hint: "拆包 / 封包 / 结构预览", icon: &VPK },
        Tab { label: "VTF 解析", hint: "看头部字段、mip 链、资源目录", icon: &LAYERS },
        Tab { label: "自定义准星", hint: "调颜色粗细，导出控制台代码", icon: &CROSSHAIR },
        Tab { label: "SteamID", hint: "任意格式的 SteamID 互转", icon: &STEAMID },
        Tab { label: "服务器", hint: "搜索、查询、直连", icon: &crate::icons::SERVERS },
        Tab { label: "游戏路径", hint: "官方 VPK / 散装路径与相互覆盖来源", icon: &LAYERS },
        Tab { label: "人物资源", hint: "按人物查看模型、贴图、脚本与语音", icon: &USER },
        Tab { label: "音效缓存", hint: "按目录里的 wav / mp3 重建 sound.cache", icon: &AUDIO },
    ]
}

fn head(k: &Kit) -> El {
    let c = &k.c;
    col()
        .w_full()
        .gap(3.0)
        .mb(14.0)
        .child(
            text("工具箱")
                .font(TextStyle::new(21.0, 650.0).tracking(0.4))
                .color(c.text_base),
        )
        .child(
            text("喷漆制作、VPK 拆包封包、服务器查询都在这里")
                .font(TextStyle::new(12.0, 400.0))
                .color(c.text_faint),
        )
}

fn tab_bar(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let mut bar = row()
        .key("tool-tabs")
        .w_full()
        .gap(2.0)
        .px(3.0)
        .py(3.0)
        .radius(10.0)
        .fill(hex("#16191f").unwrap().alpha(0.045))
        .border(1.0, c.border_base)
        .flex_wrap()
        .mb(14.0);
    for (i, t) in tabs().iter().enumerate() {
        let active = s.tool_tab == i;
        bar = bar.child(
            row()
                .h(30.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(7.0)
                .fill(if active { hex("#ffffff").unwrap() } else { Color::TRANSPARENT })
                .border(1.0, if active { c.border_base } else { Color::TRANSPARENT })
                .cursor(rune::Cursor::Pointer)
                .label(t.hint.to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| s.tool_tab = i)
                .child(icon(t.icon, 15.0).color(if active { c.text_accent } else { c.text_muted }))
                .child(
                    text(t.label.to_owned())
                        .font(TextStyle::new(12.5, if active { 600.0 } else { 500.0 }))
                        .color(if active { c.text_base } else { c.text_muted }),
                ),
        );
    }
    bar
}

fn panel(k: &Kit, title: &str) -> El {
    let c = &k.c;
    col()
        .w_full()
        .gap(12.0)
        .px(16.0)
        .py(14.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            text(title.to_owned())
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
}

fn mini_btn(k: &Kit, ic: &'static Icon, label: &str) -> El {
    let c = &k.c;
    row()
        .size(24.0, 24.0)
        .radius(6.0)
        .center()
        .fill(Color::TRANSPARENT)
        .border(1.0, c.border_base)
        .hover_fill(hex("#16191f").unwrap().alpha(0.05))
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .child(icon(ic, 13.0).color(c.text_faint))
}

// ---------------------------------------------------------------------------
// SteamID
// ---------------------------------------------------------------------------

fn steamid_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let res = crate::steamid::parse(&s.sid_input.text);
    let mut card = col()
        .w(780.0)
        .gap(12.0)
        .px(16.0)
        .py(14.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            text("SteamID 转换")
                .font(TextStyle::new(13.0, 600.0).tracking(0.3))
                .color(c.text_base),
        )
        .child(
            col()
                .gap(5.0)
                .child(
                    text("任意一种都能认")
                        .font(TextStyle::new(11.0, 400.0).tracking(0.3))
                        .color(c.text_faint),
                )
                .child(
                    TextInput::new(&s.sid_input)
                        .placeholder("SteamID64 / STEAM_1:0:11101 / [U:1:22202] / 好友代码 / 主页链接")
                        .width(Some(748.0))
                        .large()
                        .clear_button()
                        .on_edit(|s: &mut App| &mut s.sid_input)
                        .build(k)
                        .key("sid-input"),
                )
                .child(
                    text("支持 SteamID64（7656…）、旧版 STEAM_X:Y:Z、Steam3 [U:1:…]、纯好友代码、steamcommunity.com/profiles/… 链接和 steam://url/SteamIDPage/… 深链。")
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint)
                        .wrap(),
                ),
        );

    if let Some(id) = &res.id {
        card = card.child(
            row()
                .gap(4.0)
                .child(
                    text("识别为：")
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                )
                .child(
                    text(id.from.clone())
                        .font(TextStyle::new(11.0, 600.0))
                        .color(c.text_muted),
                ),
        );
        let rows: Vec<(&str, String, bool)> = vec![
            ("SteamID64", id.id64.clone(), false),
            ("旧版 SteamID", id.legacy.clone(), false),
            ("旧版（宇宙位 0）", id.legacy0.clone(), false),
            ("Steam3", id.steam3.clone(), false),
            ("账户 ID / 好友代码", id.account_id.clone(), false),
            ("个人主页", id.profile_url.clone(), true),
            ("L4D2 工坊作品", id.workshop_url.clone(), true),
        ];
        let mut list = col().w_full().gap(2.0);
        for (label, value, is_url) in rows {
            let v_copy = value.clone();
            let v_open = value.clone();
            let mut r = row()
                .w_full()
                .h(36.0)
                .center_y()
                .gap(8.0)
                .px(8.0)
                .radius(7.0)
                .hover_fill(hex("#16191f").unwrap().alpha(0.035))
                .child(
                    text(label.to_owned())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint)
                        .w(170.0),
                )
                .child(
                    text(value.clone())
                        .font(TextStyle::new(12.5, 500.0))
                        .color(c.text_base)
                        .truncate(),
                )
                .child(row().w(0.0).grow(1.0));
            if is_url {
                r = r.child(mini_btn(k, &EXTERNAL, "在浏览器里打开").on_press(
                    move |_s: &mut App, tx: &mut Tx| {
                        let _ = tx.open_url(&v_open);
                    },
                ));
            }
            r = r.child(mini_btn(k, &COPY, &format!("复制{label}")).on_press(
                move |_s: &mut App, tx: &mut Tx| tx.copy(v_copy.clone()),
            ));
            list = list.child(r);
        }
        card = card.child(list);
    } else if !s.sid_input.text.trim().is_empty() {
        let mut bad = col()
            .gap(4.0)
            .px(11.0)
            .py(9.0)
            .radius(8.0)
            .fill(hex("#c4392c").unwrap().alpha(0.07))
            .border(1.0, hex("#c4392c").unwrap().alpha(0.28))
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(icon(&ALERT, 13.0).color(hex("#ac261c").unwrap()))
                    .child(
                        text(res.error.clone().unwrap_or_default())
                            .font(TextStyle::new(11.5, 500.0))
                            .color(hex("#ac261c").unwrap()),
                    ),
            );
        if let Some(hint) = &res.hint {
            bad = bad.child(
                text(hint.clone())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(c.text_faint)
                    .wrap(),
            );
        }
        card = card.child(bad);
    }
    let _ = WRENCH;
    row().w_full().child(card)
}

// ---------------------------------------------------------------------------
// 自定义准星
// ---------------------------------------------------------------------------

fn stepper_row(
    k: &Kit,
    label: &str,
    value: String,
    dec: impl Fn(&mut App) + 'static,
    inc: impl Fn(&mut App) + 'static,
) -> El {
    let c = &k.c;
    row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_muted)
                .w(90.0),
        )
        .child(
            text(value)
                .font(TextStyle::new(12.0, 600.0))
                .color(c.text_base)
                .w(44.0),
        )
        .child(
            mini_btn(k, &crate::icons::MINUS, "减小").on_press(move |s: &mut App, _tx: &mut Tx| dec(s)),
        )
        .child(
            mini_btn(k, &crate::icons::PLUS, "增大").on_press(move |s: &mut App, _tx: &mut Tx| inc(s)),
        )
}

fn crosshair_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let xh = s.xh;
    let color = hex(&format!("#{:02x}{:02x}{:02x}", xh.r, xh.g, xh.b))
        .unwrap_or(Color::WHITE)
        .alpha(xh.alpha as f32 / 255.0);

    let presets: [(&str, &str, Crosshair); 5] = [
        ("默认", "官方原始配色（淡蓝）", Crosshair { r: 138, g: 182, b: 220, alpha: 255, ..xh }),
        ("纯绿", "在沼泽等绿植场景最扎眼", Crosshair { r: 0, g: 255, b: 0, ..xh }),
        ("纯红", "高对比，背景亮时更清楚", Crosshair { r: 255, g: 0, b: 0, ..xh }),
        ("亮青", "深色背景下的经典选择", Crosshair { r: 0, g: 255, b: 255, ..xh }),
        ("隐形", "全透明，准星完全不可见", Crosshair { alpha: 0, ..xh }),
    ];
    let mut preset_row = row().gap(6.0).flex_wrap();
    for (name, note, st) in presets {
        preset_row = preset_row.child(
            row()
                .px(10.0)
                .py(5.0)
                .radius(8.0)
                .fill(hex("#f7f8fa").unwrap())
                .border(1.0, c.border_base)
                .hover_fill(hex("#ebedf2").unwrap())
                .cursor(rune::Cursor::Pointer)
                .label(note.to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| s.xh = st)
                .child(
                    text(name.to_owned())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(c.text_base),
                ),
        );
    }

    let clamp_u8 = |v: i32| -> u8 { v.clamp(0, 255) as u8 };
    let left = col()
        .w(340.0)
        .gap(12.0)
        .child(
            panel(k, "常用配色")
                .child(preset_row)
                .child(
                    text("只改颜色，粗细 / 动态保持不动。")
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                ),
        )
        .child(
            panel(k, "参数")
                .child(stepper_row(
                    k,
                    "红 R",
                    xh.r.to_string(),
                    move |s| s.xh.r = clamp_u8(s.xh.r as i32 - 5),
                    move |s| s.xh.r = clamp_u8(s.xh.r as i32 + 5),
                ))
                .child(stepper_row(
                    k,
                    "绿 G",
                    xh.g.to_string(),
                    move |s| s.xh.g = clamp_u8(s.xh.g as i32 - 5),
                    move |s| s.xh.g = clamp_u8(s.xh.g as i32 + 5),
                ))
                .child(stepper_row(
                    k,
                    "蓝 B",
                    xh.b.to_string(),
                    move |s| s.xh.b = clamp_u8(s.xh.b as i32 - 5),
                    move |s| s.xh.b = clamp_u8(s.xh.b as i32 + 5),
                ))
                .child(stepper_row(
                    k,
                    "透明度",
                    xh.alpha.to_string(),
                    move |s| s.xh.alpha = clamp_u8(s.xh.alpha as i32 - 5),
                    move |s| s.xh.alpha = clamp_u8(s.xh.alpha as i32 + 5),
                ))
                .child(stepper_row(
                    k,
                    "粗细",
                    xh.thickness.to_string(),
                    move |s| s.xh.thickness = (s.xh.thickness as i32 - 1).clamp(1, 5) as u8,
                    move |s| s.xh.thickness = (s.xh.thickness as i32 + 1).clamp(1, 5) as u8,
                ))
                .child(stepper_row(
                    k,
                    "动态张合",
                    xh.dynamic.to_string(),
                    move |s| s.xh.dynamic = (s.xh.dynamic as i32 - 1).clamp(0, 1) as u8,
                    move |s| s.xh.dynamic = (s.xh.dynamic as i32 + 1).clamp(0, 1) as u8,
                ))
                .child(button(
                    k,
                    "恢复 L4D2 默认准星",
                    Some(&crate::icons::REFRESH),
                    BtnKind::Normal,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.xh = Crosshair::default(),
                )),
        );

    // 预览：按实拍几何（内空隙 10、臂长 20、臂宽 = thickness）画四段短线
    let bgs: [(&str, Color); 4] = [
        ("游戏场景", hex("#343a33").unwrap()),
        ("亮墙", hex("#d9d4c8").unwrap()),
        ("暗处", hex("#0d0e10").unwrap()),
        ("草地", hex("#4a6b3a").unwrap()),
    ];
    let (bg_name, bg_color) = bgs[s.xh_bg.min(bgs.len() - 1)];
    let gap = 20.0;
    let arm_len = 40.0;
    let tw = (xh.thickness.max(1) as f32) * 2.0;
    let cross = col()
        .center()
        .child(el().w(tw).h(arm_len).fill(color))
        .child(el().h(gap))
        .child(
            row()
                .center_y()
                .child(el().w(arm_len).h(tw).fill(color))
                .child(el().w(gap * 2.0).h(tw))
                .child(el().w(arm_len).h(tw).fill(color)),
        )
        .child(el().h(gap))
        .child(el().w(tw).h(arm_len).fill(color));
    let preview = row()
        .w(260.0)
        .h(260.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(bg_color)
        .center()
        .child(cross);

    let mut bg_row = row().gap(6.0);
    for (i, (name, col)) in bgs.iter().enumerate() {
        let active = s.xh_bg == i;
        bg_row = bg_row.child(
            row()
                .gap(5.0)
                .center_y()
                .px(8.0)
                .py(4.0)
                .radius(7.0)
                .fill(if active {
                    hex("#c62f24").unwrap().alpha(0.08)
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if active {
                        hex("#c62f24").unwrap().alpha(0.3)
                    } else {
                        c.border_base
                    },
                )
                .cursor(rune::Cursor::Pointer)
                .label(format!("预览背景：{name}"))
                .on_press(move |s: &mut App, _tx: &mut Tx| s.xh_bg = i)
                .child(
                    row()
                        .size(12.0, 12.0)
                        .radius(3.0)
                        .fill(*col)
                        .border(1.0, c.border_base),
                )
                .child(
                    text((*name).to_owned())
                        .font(TextStyle::new(11.0, 500.0))
                        .color(c.text_muted),
                ),
        );
    }

    let commands = vec![
        format!("cl_crosshair_red {}", xh.r),
        format!("cl_crosshair_green {}", xh.g),
        format!("cl_crosshair_blue {}", xh.b),
        format!("cl_crosshair_alpha {}", xh.alpha),
        format!("cl_crosshair_thickness {}", xh.thickness),
        format!("cl_crosshair_dynamic {}", xh.dynamic),
    ];
    let console_code = commands
        .iter()
        .map(|c| format!("{c};"))
        .collect::<Vec<_>>()
        .join(" ");
    let autoexec = {
        let mut lines = vec![
            "// ===== L4D2 准星（由 SafeRoom 工具箱 · 自定义准星 导出）=====".to_owned(),
            "// 粘进 left4dead2\\cfg\\autoexec.cfg，每次开游戏自动生效".to_owned(),
        ];
        lines.extend(commands.iter().cloned());
        lines.join("\n")
    };
    let code_console = console_code.clone();
    let code_autoexec = autoexec.clone();

    let right = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(12.0)
        .child(
            panel(k, "预览")
                .child(
                    row()
                        .w_full()
                        .gap(16.0)
                        .center_y()
                        .child(preview)
                        .child(
                            col()
                                .gap(8.0)
                                .child(bg_row)
                                .child(
                                    text(format!(
                                        "取景框代表屏幕中心 120×120 像素（{bg_name}）"
                                    ))
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(c.text_faint),
                                ),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(8.0)
                        .child(
                            text("控制台代码（整段粘贴回车一次生效）".to_owned())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(c.text_faint),
                        )
                        .child(
                            button(
                                k,
                                "复制控制台代码",
                                Some(&COPY),
                                BtnKind::Normal,
                                true,
                                move |_s: &mut App, tx: &mut Tx| tx.copy(code_console.clone()),
                            ),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(8.0)
                        .radius(8.0)
                        .fill(hex("#16191f").unwrap().alpha(0.035))
                        .child(
                            text(console_code)
                                .font(TextStyle::new(11.5, 500.0))
                                .color(c.text_base)
                                .wrap(),
                        ),
                ),
        )
        .child(
            panel(k, "autoexec.cfg 片段")
                .child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(8.0)
                        .radius(8.0)
                        .fill(hex("#16191f").unwrap().alpha(0.035))
                        .child(
                            text(autoexec)
                                .font(TextStyle::new(11.0, 400.0))
                                .color(c.text_muted)
                                .wrap(),
                        ),
                )
                .child(
                    button(
                        k,
                        "复制 autoexec 片段",
                        Some(&COPY),
                        BtnKind::Normal,
                        true,
                        move |_s: &mut App, tx: &mut Tx| tx.copy(code_autoexec.clone()),
                    ),
                ),
        );

    row().w_full().gap(14.0).child(left).child(right)
}

// ---------------------------------------------------------------------------
// 游戏路径（简版：列出游戏目录里的官方 VPK / 关键路径）
// ---------------------------------------------------------------------------

fn vanilla_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let Some(dir) = s.settings.game_dir() else {
        return row().w_full().child(
            panel(k, "游戏路径").child(
                text("还没有定位到游戏目录，请先在「设置 → 游戏目录」里指定")
                    .font(TextStyle::new(12.0, 400.0))
                    .color(c.text_faint),
            ),
        );
    };
    let root = std::path::Path::new(&dir);
    let mut rows: Vec<El> = Vec::new();
    let mut total = 0u64;
    let mut count = 0usize;
    let mut entries: Vec<(String, u64, String)> = Vec::new();
    for sub in ["", "left4dead2", "update", "left4dead2_dlc1", "left4dead2_dlc2", "left4dead2_dlc3"] {
        let d = if sub.is_empty() { root.to_path_buf() } else { root.join(sub) };
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.to_lowercase().ends_with(".vpk") {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                let rel = if sub.is_empty() { name } else { format!("{sub}/{name}") };
                entries.push((rel, size, sub.to_owned()));
                total += size;
                count += 1;
            }
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (rel, size, _) in entries {
        rows.push(
            row()
                .w_full()
                .h(32.0)
                .center_y()
                .gap(10.0)
                .px(8.0)
                .radius(6.0)
                .hover_fill(hex("#16191f").unwrap().alpha(0.035))
                .child(icon(&VPK, 14.0).color(c.text_faint))
                .child(
                    text(rel)
                        .font(TextStyle::new(12.0, 500.0))
                        .color(c.text_base)
                        .truncate(),
                )
                .child(row().w(0.0).grow(1.0))
                .child(
                    text(fmt_size(size))
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_faint),
                ),
        );
    }
    let mut card = panel(k, "游戏路径")
        .child(
            text(dir)
                .font(TextStyle::new(11.5, 500.0))
                .color(c.text_muted)
                .truncate(),
        )
        .child(
            text(format!("找到 {count} 个官方 VPK · 合计 {}", fmt_size(total)))
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    if rows.is_empty() {
        card = card.child(
            text("游戏目录里没有找到 .vpk 文件")
                .font(TextStyle::new(12.0, 400.0))
                .color(c.text_faint),
        );
    } else {
        card = card.child(col().w_full().gap(1.0).children(rows));
    }
    card = card.child(
        text("说明：完整版会解析五份 pak01_dir.vpk 与散装资源索引，按搜索顺序列出每条路径的全部来源与生效项。")
            .font(TextStyle::new(10.5, 400.0))
            .color(c.text_faint)
            .wrap(),
    );
    row().w_full().child(card)
}

fn vpk_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;

    // 顶部：标题 + 事实串 + 操作按钮
    let mut title = row()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .child(
            text("结构预览")
                .font(TextStyle::new(13.5, 600.0))
                .color(c.text_base),
        );
    if let Some(v) = &s.vpk {
        title = title
            .child(
                text(v.file_name.clone())
                    .font(TextStyle::new(11.5, 500.0))
                    .color(c.text_muted)
                    .truncate(),
            )
            .child(crate::theme::neutral_chip(&format!("v{}", v.version), k))
            .child(crate::theme::neutral_chip(
                &format!("{} 个文件 · {}", v.entries.len(), fmt_size(v.total_bytes)),
                k,
            ));
    }
    let actions = row()
        .gap(6.0)
        .center_y()
        .child(button(
            k,
            "打开",
            Some(&FOLDER),
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| s.open_vpk(),
        ))
        .child(button(
            k,
            "关闭",
            Some(&X),
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| {
                s.vpk = None;
                s.vpk_preview = None;
                s.vpk_error = None;
                s.vpk_msg = None;
                s.vpk_filter = TextEdit::new("");
                s.vpk_input = TextEdit::new("");
            },
        ))
        .child(button(
            k,
            "解包",
            Some(&PACKAGE),
            BtnKind::Ghost,
            true,
            |s: &mut App, _tx: &mut Tx| s.extract_vpk(),
        ))
        .child(button(
            k,
            "封包",
            Some(&PACKAGE),
            BtnKind::Ghost,
            true,
            |_s: &mut App, _tx: &mut Tx| {},
        ));

    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .flex_wrap()
        .pb(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(title)
        .child(actions);

    let open_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            TextInput::new(&s.vpk_input)
                .placeholder("输入 .vpk 文件路径（留空自动从当前库取第一个）")
                .width(Some(520.0))
                .clear_button()
                .on_edit(|s: &mut App| &mut s.vpk_input)
                .on_submit(|s: &mut App, _tx: &mut Tx| s.open_vpk())
                .build(k)
                .key("vpk-path"),
        )
        .child(button(
            k,
            "解析",
            Some(&SEARCH),
            BtnKind::Primary,
            true,
            |s: &mut App, _tx: &mut Tx| s.open_vpk(),
        ));

    let mut card = col()
        .key("vpk-card")
        .w_full()
        .px(16.0)
        .pt(14.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head)
        .child(open_row);

    if let Some(err) = &s.vpk_error {
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(hex("#c4392c").unwrap().alpha(0.07))
                .border(1.0, hex("#c4392c").unwrap().alpha(0.28))
                .child(icon(&ALERT, 15.0).color(hex("#ac261c").unwrap()))
                .child(
                    text(err.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(hex("#ac261c").unwrap())
                        .wrap(),
                ),
        );
    }
    if let Some(msg) = &s.vpk_msg {
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(hex("#2f9e57").unwrap().alpha(0.09))
                .border(1.0, hex("#2f9e57").unwrap().alpha(0.28))
                .child(icon(&CHECK, 14.0).color(hex("#1d7a41").unwrap()))
                .child(
                    text(msg.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(hex("#1d7a41").unwrap())
                        .wrap(),
                ),
        );
    }

    let Some(v) = &s.vpk else {
        return row().w_full().child(
            card.child(
                col()
                    .w_full()
                    .h(200.0)
                    .center()
                    .gap(6.0)
                    .child(icon(&PACKAGE, 24.0).color(c.text_faint))
                    .child(
                        text("选一个 vpk 文件看它的内部结构".to_owned())
                            .font(TextStyle::new(12.5, 500.0))
                            .color(c.text_muted),
                    )
                    .child(
                        text("只读目录树，不会解压出文件".to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
            ),
        );
    };

    let q = s.vpk_filter.text.trim().to_lowercase();
    let filtered: Vec<&crate::vpk::VpkEntry> = v
        .entries
        .iter()
        .filter(|e| q.is_empty() || e.path.contains(&q))
        .collect();
    let shown_max = 200usize;

    let tools = row()
        .w_full()
        .center_y()
        .gap(10.0)
        .flex_wrap()
        .child(
            TextInput::new(&s.vpk_filter)
                .placeholder("筛选文件名，可带目录（hud/vgui）")
                .leading_icon(&SEARCH)
                .width(Some(300.0))
                .clear_button()
                .on_edit(|s: &mut App| &mut s.vpk_filter)
                .build(k)
                .key("vpk-filter"),
        )
        .child(
            text(if q.is_empty() {
                format!(
                    "共 {} 个文件 · {} 个分卷{}",
                    v.entries.len(),
                    v.archives,
                    if v.archives > 0 {
                        format!(" · 目录树 {} KB", (v.tree_size / 1024).max(1))
                    } else {
                        String::new()
                    }
                )
            } else {
                format!("筛出 {} 个文件", filtered.len())
            })
            .font(TextStyle::new(11.5, 400.0))
            .color(c.text_faint),
        );

    let mut rows: Vec<El> = Vec::new();
    for e in filtered.iter().take(shown_max) {
        let path = e.path.clone();
        let size = e.total_len();
        let active = s
            .vpk_preview
            .as_ref()
            .map(|(p, _)| p == &e.path)
            .unwrap_or(false);
        rows.push(
            row()
                .w_full()
                .h(28.0)
                .center_y()
                .gap(8.0)
                .px(8.0)
                .radius(6.0)
                .fill(if active {
                    hex("#c62f24").unwrap().alpha(0.08)
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(hex("#16191f").unwrap().alpha(0.035))
                .cursor(rune::Cursor::Pointer)
                .label(path.clone())
                .on_press(move |s: &mut App, _tx: &mut Tx| preview_vpk_entry(s, &path))
                .child(icon(&FILE, 12.0).color(c.text_faint))
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(e.path.clone())
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_base)
                            .truncate(),
                    ),
                )
                .child(
                    text(fmt_size(size))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint),
                ),
        );
    }

    let mut body = col().w_full().gap(0.0);
    body = body.child(tools);
    if filtered.is_empty() {
        body = body.child(
            row().w_full().h(80.0).center().child(
                text("没有文件名包含该关键字的条目".to_owned())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(c.text_faint),
            ),
        );
    } else {
        body = body.child(col().w_full().gap(0.0).children(rows));
        if filtered.len() > shown_max {
            body = body.child(
                text(format!(
                    "仅显示前 {shown_max} 条（共 {} 条），输入关键字缩小范围。",
                    filtered.len()
                ))
                .font(TextStyle::new(11.0, 400.0))
                .color(c.text_faint)
                .mt(8.0),
            );
        }
    }

    if let Some((ppath, ptext)) = &s.vpk_preview {
        let p = ppath.clone();
        let t = ptext.clone();
        body = body.child(
            col()
                .w_full()
                .mt(12.0)
                .px(12.0)
                .py(10.0)
                .gap(6.0)
                .radius(8.0)
                .fill(hex("#f7f8fa").unwrap())
                .border(1.0, c.border_base)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .child(
                            row().w(0.0).grow(1.0).min_w(0.0).child(
                                text(p.clone())
                                    .font(TextStyle::new(11.5, 600.0))
                                    .color(c.text_base)
                                    .truncate(),
                            ),
                        )
                        .child(button(
                            k,
                            "复制",
                            Some(&COPY),
                            BtnKind::Ghost,
                            true,
                            move |_s: &mut App, tx: &mut Tx| tx.copy(t.clone()),
                        )),
                )
                .child(
                    text(ptext.clone())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted)
                        .wrap(),
                ),
        );
    }

    card = card.child(body);
    row().w_full().child(card)
}

fn preview_vpk_entry(s: &mut App, path: &str) {
    let Some(v) = &s.vpk else { return };
    let Some(e) = v.entries.iter().find(|e| e.path == path) else {
        return;
    };
    let len = e.total_len();
    let mut out = String::new();
    if len <= 96 * 1024 {
        match v.read_entry(e) {
            Ok(bytes) => {
                let text_like = bytes
                    .iter()
                    .take(512)
                    .all(|&b| b == b'\n' || b == b'\r' || b == b'\t' || (0x20..0x7f).contains(&b) || b >= 0x80);
                if text_like {
                    let lossy = String::from_utf8_lossy(&bytes);
                    let mut lines: Vec<&str> = lossy.lines().collect();
                    if lines.len() > 80 {
                        lines.truncate(80);
                        out.push_str(&lines.join("\n"));
                        out.push_str("\n…（已截断）");
                    } else {
                        out.push_str(&lines.join("\n"));
                    }
                    if out.trim().is_empty() {
                        out = "（空文本文件）".to_owned();
                    }
                } else {
                    out.push_str(&format!("二进制文件 · {len} 字节\n"));
                    let head: Vec<String> = bytes
                        .iter()
                        .take(96)
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    for chunk in head.chunks(16) {
                        out.push_str(&chunk.join(" "));
                        out.push('\n');
                    }
                }
            }
            Err(err) => out = format!("读取失败：{err}"),
        }
    } else {
        out = format!("文件较大（{}），不在此处预览；可点「解包」导出后查看。", fmt_size(len));
    }
    s.vpk_preview = Some((path.to_owned(), out));
}

fn kv_tile(k: &Kit, label: &str, value: &str) -> El {
    let c = &k.c;
    col()
        .w(146.0)
        .gap(3.0)
        .px(11.0)
        .py(8.0)
        .radius(8.0)
        .fill(hex("#16191f").unwrap().alpha(0.028))
        .border(1.0, c.border_base)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint),
        )
        .child(
            text(value.to_owned())
                .font(TextStyle::new(12.0, 600.0))
                .color(c.text_base)
                .truncate(),
        )
}

fn sub_title(k: &Kit, title: &str) -> El {
    text(title.to_owned())
        .font(TextStyle::new(12.5, 600.0))
        .color(k.c.text_base)
        .mt(4.0)
}

fn vtf_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;

    let mut title = row()
        .center_y()
        .gap(8.0)
        .flex_wrap()
        .child(
            text("VTF 解析")
                .font(TextStyle::new(13.5, 600.0))
                .color(c.text_base),
        );
    if let Some(v) = &s.vtf {
        title = title
            .child(
                text(v.file_name.clone())
                    .font(TextStyle::new(11.5, 500.0))
                    .color(c.text_muted)
                    .truncate(),
            )
            .child(crate::theme::neutral_chip(
                &format!("{}.{}", v.major, v.minor),
                k,
            ))
            .child(crate::theme::neutral_chip(
                &format!("{}×{}", v.width, v.height),
                k,
            ))
            .child(crate::theme::neutral_chip(
                &format!("{}", v.format_name),
                k,
            ))
            .child(crate::theme::neutral_chip(&fmt_size(v.file_size), k));
    }
    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .flex_wrap()
        .pb(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(title);

    let open_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            TextInput::new(&s.vtf_input)
                .placeholder("输入 .vtf 文件路径，例如 D:////mod////123////materials////vgui////spray.vtf")
                .width(Some(560.0))
                .clear_button()
                .on_edit(|s: &mut App| &mut s.vtf_input)
                .on_submit(|s: &mut App, _tx: &mut Tx| s.open_vtf())
                .build(k)
                .key("vtf-path"),
        )
        .child(button(
            k,
            "解析",
            Some(&SEARCH),
            BtnKind::Primary,
            true,
            |s: &mut App, _tx: &mut Tx| s.open_vtf(),
        ));

    let mut card = col()
        .key("vtf-card")
        .w_full()
        .px(16.0)
        .pt(14.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head)
        .child(open_row);

    if let Some(err) = &s.vtf_error {
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(hex("#c4392c").unwrap().alpha(0.07))
                .border(1.0, hex("#c4392c").unwrap().alpha(0.28))
                .child(icon(&ALERT, 15.0).color(hex("#ac261c").unwrap()))
                .child(
                    text(err.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(hex("#ac261c").unwrap())
                        .wrap(),
                ),
        );
    }

    let Some(v) = &s.vtf else {
        return row().w_full().child(
            card.child(
                col()
                    .w_full()
                    .h(200.0)
                    .center()
                    .gap(6.0)
                    .child(icon(&LAYERS, 24.0).color(c.text_faint))
                    .child(
                        text("选一个 vtf 文件查看头部字段、mip 链与资源目录".to_owned())
                            .font(TextStyle::new(12.5, 500.0))
                            .color(c.text_muted),
                    )
                    .child(
                        text("只解析头部与目录，不解码像素".to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
            ),
        );
    };

    let flags_names = crate::vtf::flags_list(v.flags);
    let flags_text = if flags_names.is_empty() {
        "无".to_owned()
    } else {
        flags_names.join(" | ")
    };

    // 概览
    let mut tiles = row().w_full().flex_wrap().gap(8.0);
    for (label, value) in [
        ("版本", format!("{}.{}", v.major, v.minor)),
        ("尺寸", format!("{}×{}", v.width, v.height)),
        ("像素格式", v.format_name.clone()),
        ("帧数", format!("{}（首帧 {}）", v.frames, v.first_frame)),
        ("深度", v.depth.to_string()),
        ("Mipmap 级数", v.mip_count.to_string()),
        ("头部大小", format!("{} 字节", v.header_size)),
        ("文件大小", fmt_size(v.file_size)),
        (
            "反射率",
            format!(
                "{:.2}, {:.2}, {:.2}",
                v.reflectivity[0], v.reflectivity[1], v.reflectivity[2]
            ),
        ),
        ("Bump 缩放", format!("{:.2}", v.bump_scale)),
        ("Flags", format!("0x{:04x}", v.flags)),
        (
            "低分辨率图",
            if v.low_res_format >= 0 {
                format!("{}×{} · {}", v.low_res_w, v.low_res_h, v.low_res_name)
            } else {
                "无".to_owned()
            },
        ),
    ] {
        tiles = tiles.child(kv_tile(k, label, &value));
    }
    card = card.child(tiles);

    // 提示
    if !v.warnings.is_empty() {
        let mut wbox = col()
            .w_full()
            .gap(4.0)
            .px(12.0)
            .py(9.0)
            .radius(9.0)
            .fill(hex("#d69e2e").unwrap().alpha(0.14))
            .border(1.0, hex("#c48d26").unwrap().alpha(0.32));
        for w in &v.warnings {
            wbox = wbox.child(
                text(format!("· {w}"))
                    .font(TextStyle::new(11.5, 400.0))
                    .color(hex("#96631a").unwrap())
                    .wrap(),
            );
        }
        card = card.child(wbox);
    }

    // Flags
    let mut flag_row = row().w_full().flex_wrap().gap(6.0);
    flag_row = flag_row.child(crate::theme::neutral_chip(
        &format!("0x{:04x}", v.flags),
        k,
    ));
    if flags_names.is_empty() {
        flag_row = flag_row.child(
            text("无".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    } else {
        for name in &flags_names {
            flag_row = flag_row.child(crate::theme::neutral_chip(name, k));
        }
    }
    card = card
        .child(sub_title(k, "Flags"))
        .child(flag_row)
        .child(
            text(format!("0x{:04x} = {flags_text}", v.flags))
                .font(TextStyle::new(10.5, 400.0))
                .color(c.text_faint)
                .wrap(),
        );

    // 文件布局
    card = card.child(sub_title(k, "文件布局"));
    let mut layout_rows = col().w_full().gap(2.0);
    for (label, start, len) in &v.layout {
        layout_rows = layout_rows.child(
            row()
                .w_full()
                .h(28.0)
                .center_y()
                .gap(10.0)
                .px(8.0)
                .radius(6.0)
                .fill(hex("#16191f").unwrap().alpha(0.028))
                .child(
                    row().w(120.0).child(
                        text((*label).to_owned())
                            .font(TextStyle::new(11.5, 500.0))
                            .color(c.text_muted),
                    ),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(format!("偏移 0x{start:x}"))
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
                )
                .child(
                    text(fmt_size(*len))
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted),
                ),
        );
    }
    card = card.child(layout_rows);

    // Mip 链
    card = card.child(sub_title(k, "Mip 链"));
    let mut mips = col().w_full().gap(2.0);
    mips = mips.child(
        row()
            .w_full()
            .h(24.0)
            .center_y()
            .gap(10.0)
            .px(8.0)
            .child(
                row().w(56.0).child(
                    text("级别".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint),
                ),
            )
            .child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    text("尺寸".to_owned())
                        .font(TextStyle::new(10.5, 500.0))
                        .color(c.text_faint),
                ),
            )
            .child(
                text("单帧字节数".to_owned())
                    .font(TextStyle::new(10.5, 500.0))
                    .color(c.text_faint),
            ),
    );
    for (level, w, h, bytes) in &v.mips {
        mips = mips.child(
            row()
                .w_full()
                .h(26.0)
                .center_y()
                .gap(10.0)
                .px(8.0)
                .radius(6.0)
                .hover_fill(hex("#16191f").unwrap().alpha(0.028))
                .child(
                    row().w(56.0).child(
                        text(format!("mip {level}"))
                            .font(TextStyle::new(11.5, 500.0))
                            .color(c.text_muted),
                    ),
                )
                .child(
                    row().w(0.0).grow(1.0).min_w(0.0).child(
                        text(format!("{w}×{h}"))
                            .font(TextStyle::new(11.5, 400.0))
                            .color(c.text_base),
                    ),
                )
                .child(
                    text(fmt_size(*bytes))
                        .font(TextStyle::new(11.0, 400.0))
                        .color(c.text_muted),
                ),
        );
    }
    mips = mips.child(
        text(format!(
            "合计 {} 帧 × {} 深度 → 图像数据 {}",
            v.frames,
            v.depth,
            fmt_size(v.image_bytes)
        ))
        .font(TextStyle::new(10.5, 400.0))
        .color(c.text_faint)
        .mt(4.0),
    );
    card = card.child(mips);

    // 资源目录
    card = card.child(sub_title(k, "资源目录"));
    if v.resources.is_empty() {
        card = card.child(
            text(format!(
                "无资源条目（numResources = {}，7.3 以下版本没有资源目录）",
                v.num_resources
            ))
            .font(TextStyle::new(11.5, 400.0))
            .color(c.text_faint),
        );
    } else {
        let mut res = col().w_full().gap(2.0);
        for r in &v.resources {
            res = res.child(
                row()
                    .w_full()
                    .h(28.0)
                    .center_y()
                    .gap(10.0)
                    .px(8.0)
                    .radius(6.0)
                    .hover_fill(hex("#16191f").unwrap().alpha(0.028))
                    .child(
                        row().w(96.0).child(
                            text(r.tag_hex())
                                .font(TextStyle::new(11.0, 500.0))
                                .color(c.text_muted),
                        ),
                    )
                    .child(
                        row().w(0.0).grow(1.0).min_w(0.0).child(
                            text(r.kind().to_owned())
                                .font(TextStyle::new(11.5, 400.0))
                                .color(c.text_base),
                        ),
                    )
                    .child(
                        text(format!("flags 0x{:02x}", r.flags))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint),
                    )
                    .child(
                        text(format!("0x{:08x}", r.data))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_muted),
                    ),
            );
        }
        card = card.child(res);
    }

    row().w_full().child(card)
}

fn characters_pane(s: &App, k: &Kit) -> El {
    let c = &k.c;

    let badge = match &s.char_catalog {
        Some(cat) => crate::theme::neutral_chip(&format!("{} 条资源", cat.resources.len()), k),
        None => crate::theme::neutral_chip("未扫描", k),
    };

    let head = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .flex_wrap()
        .pb(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            row()
                .center_y()
                .gap(9.0)
                .child(icon(&USER, 16.0).color(c.text_muted))
                .child(
                    text("人物资源")
                        .font(TextStyle::new(13.5, 600.0))
                        .color(c.text_base),
                ),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(badge)
                .child(button(
                    k,
                    if s.char_catalog.is_some() {
                        "重新扫描"
                    } else {
                        "扫描官方资源"
                    },
                    Some(&REFRESH),
                    BtnKind::Primary,
                    true,
                    |s: &mut App, _tx: &mut Tx| s.scan_characters(),
                )),
        );

    let mut card = col()
        .key("char-card")
        .w_full()
        .px(16.0)
        .pt(14.0)
        .pb(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(head)
        .child(
            text("把官方游戏资源按具体人物归档，分模型 / 贴图 / 脚本 / 语音四类。只读官方 pak01_dir.vpk 的目录树，不解包、不改动任何文件。")
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint)
                .wrap(),
        );

    if let Some(err) = &s.char_error {
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .px(12.0)
                .py(9.0)
                .radius(9.0)
                .fill(hex("#c4392c").unwrap().alpha(0.07))
                .border(1.0, hex("#c4392c").unwrap().alpha(0.28))
                .child(icon(&ALERT, 15.0).color(hex("#ac261c").unwrap()))
                .child(
                    text(err.clone())
                        .font(TextStyle::new(12.0, 500.0))
                        .color(hex("#ac261c").unwrap())
                        .wrap(),
                ),
        );
    }

    let Some(cat) = &s.char_catalog else {
        return row().w_full().child(
            card.child(
                col()
                    .w_full()
                    .h(180.0)
                    .center()
                    .gap(6.0)
                    .child(icon(&USER, 24.0).color(c.text_faint))
                    .child(
                        text("点「扫描官方资源」按人物归档模型、贴图、脚本与语音".to_owned())
                            .font(TextStyle::new(12.5, 500.0))
                            .color(c.text_muted),
                    )
                    .child(
                        text("需要先在「设置 → 游戏目录」里定位 Left 4 Dead 2".to_owned())
                            .font(TextStyle::new(11.0, 400.0))
                            .color(c.text_faint),
                    ),
            ),
        );
    };

    // 统计
    let mut counts = vec![[0usize; 4]; crate::characters::CHARACTERS.len()];
    for r in &cat.resources {
        counts[r.ch][r.category as usize] += 1;
    }
    let survivors = crate::characters::CHARACTERS
        .iter()
        .filter(|c| c.faction == "幸存者")
        .count();

    card = card.child(
        row()
            .w_full()
            .center_y()
            .gap(10.0)
            .flex_wrap()
            .child(
                text(format!(
                    "共 {} 条资源 · 扫描 {} 个 VPK（{} 条目） · 幸存者 {} 人 / 感染者 {} 人",
                    cat.resources.len(),
                    cat.scanned_vpks,
                    cat.total_entries,
                    survivors,
                    crate::characters::CHARACTERS.len() - survivors
                ))
                .font(TextStyle::new(11.5, 500.0))
                .color(c.text_muted),
            )
            .child(
                row().w(0.0).grow(1.0).min_w(0.0).child(
                    text(cat.game_dir.clone())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(c.text_faint)
                        .truncate(),
                ),
            ),
    );

    // 人物卡片
    let mut grid = row().w_full().flex_wrap().gap(8.0);
    for (i, ch) in crate::characters::CHARACTERS.iter().enumerate() {
        let cnt = counts[i];
        let total: usize = cnt.iter().sum();
        if total == 0 {
            continue;
        }
        let active = s.char_sel == Some(i);
        let mut counts_row = row().w_full().flex_wrap().gap(6.0);
        for (ci, label) in crate::characters::CAT_LABELS.iter().enumerate() {
            if cnt[ci] == 0 {
                continue;
            }
            counts_row = counts_row.child(
                row()
                    .gap(3.0)
                    .center_y()
                    .child(
                        text((*label).to_owned())
                            .font(TextStyle::new(10.0, 400.0))
                            .color(c.text_faint),
                    )
                    .child(
                        text(cnt[ci].to_string())
                            .font(TextStyle::new(10.5, 600.0))
                            .color(c.text_muted),
                    ),
            );
        }
        grid = grid.child(
            col()
                .w(168.0)
                .gap(5.0)
                .px(11.0)
                .py(9.0)
                .radius(10.0)
                .border(
                    1.0,
                    if active {
                        hex("#c62f24").unwrap().alpha(0.3)
                    } else {
                        c.border_base
                    },
                )
                .fill(if active {
                    hex("#c62f24").unwrap().alpha(0.08)
                } else {
                    hex("#f7f8fa").unwrap()
                })
                .hover_border(c.border_strong)
                .cursor(rune::Cursor::Pointer)
                .label(ch.name.to_owned())
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    s.char_sel = if s.char_sel == Some(i) { None } else { Some(i) };
                })
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(
                            text(ch.name.to_owned())
                                .font(TextStyle::new(12.5, 600.0))
                                .color(if active { accent_text_color() } else { c.text_base }),
                        )
                        .child(
                            text(ch.faction.to_owned())
                                .font(TextStyle::new(10.0, 500.0))
                                .color(c.text_faint),
                        ),
                )
                .child(counts_row),
        );
    }
    if grid_has_children(&counts) {
        card = card.child(grid);
    } else {
        card = card.child(
            text("官方 VPK 里没有匹配到人物相关资源（可能缺少 pak01_dir.vpk 或游戏版本不同）。".to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(c.text_faint),
        );
    }

    // 选中人物的资源清单
    if let Some(sel) = s.char_sel {
        if let Some(ch) = crate::characters::CHARACTERS.get(sel) {
            let list: Vec<&crate::characters::CharRes> =
                cat.resources.iter().filter(|r| r.ch == sel).collect();
            let mut detail = col()
                .w_full()
                .gap(4.0)
                .pt(8.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], c.border_base)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .child(
                            text(format!("{} 的资源", ch.name))
                                .font(TextStyle::new(13.0, 600.0))
                                .color(c.text_base),
                        )
                        .child(crate::theme::neutral_chip(
                            &format!("{} 条", list.len()),
                            k,
                        )),
                );
            let mut shown_any = false;
            for (ci, label) in crate::characters::CAT_LABELS.iter().enumerate() {
                let items: Vec<&&crate::characters::CharRes> = list
                    .iter()
                    .filter(|r| r.category == ci as u8)
                    .collect();
                if items.is_empty() {
                    continue;
                }
                shown_any = true;
                detail = detail.child(
                    text(format!("{label} · {} 条", items.len()))
                        .font(TextStyle::new(11.5, 600.0))
                        .color(c.text_muted)
                        .mt(8.0),
                );
                for r in items.iter().take(40) {
                    detail = detail.child(
                        row()
                            .w_full()
                            .h(26.0)
                            .center_y()
                            .gap(8.0)
                            .px(8.0)
                            .radius(6.0)
                            .hover_fill(hex("#16191f").unwrap().alpha(0.028))
                            .child(
                                row().w(0.0).grow(1.0).min_w(0.0).child(
                                    text(r.path.clone())
                                        .font(TextStyle::new(11.0, 400.0))
                                        .color(c.text_base)
                                        .truncate(),
                                ),
                            )
                            .child(crate::theme::neutral_chip(r.vpk.as_str(), k))
                            .child(
                                text(fmt_size(r.size))
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(c.text_faint),
                            ),
                    );
                }
                if items.len() > 40 {
                    detail = detail.child(
                        text(format!("… 还有 {} 条未显示", items.len() - 40))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(c.text_faint),
                    );
                }
            }
            if !shown_any {
                detail = detail.child(
                    text("没有可显示的条目".to_owned())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(c.text_faint),
                );
            }
            card = card.child(detail);
        }
    } else if grid_has_children(&counts) {
        card = card.child(
            text("点上面的人物查看它的资源清单。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(c.text_faint),
        );
    }

    row().w_full().child(card)
}

fn accent_text_color() -> Color {
    hex("#ac261c").unwrap()
}

fn grid_has_children(counts: &[[usize; 4]]) -> bool {
    counts.iter().any(|c| c.iter().sum::<usize>() > 0)
}

fn placeholder_pane(k: &Kit, idx: usize) -> El {
    let c = &k.c;
    let t = &tabs()[idx];
    row().w_full().child(
        panel(k, t.label)
            .child(
                text(t.hint.to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(c.text_faint),
            )
            .child(
                col()
                    .w_full()
                    .h(180.0)
                    .center()
                    .gap(6.0)
                    .child(icon(t.icon, 26.0).color(c.text_faint))
                    .child(
                        text("此工具正在复刻中…".to_owned())
                            .font(TextStyle::new(12.5, 500.0))
                            .color(c.text_faint),
                    ),
            ),
    )
}

pub fn toolbox_view(s: &App, k: &Kit) -> El {
    let c = &k.c;
    let pane = match s.tool_tab {
        1 => vpk_pane(s, k),
        2 => vtf_pane(s, k),
        3 => crosshair_pane(s, k),
        4 => steamid_pane(s, k),
        6 => vanilla_pane(s, k),
        7 => characters_pane(s, k),
        i => placeholder_pane(k, i),
    };
    col()
        .key("toolbox-view")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(c.page)
        .px(26.0)
        .pt(22.0)
        .pb(26.0)
        .child(head(k))
        .child(tab_bar(s, k))
        .child(
            col()
                .key("tool-pane")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .pb(8.0)
                .child(pane),
        )
}
