//! MOD 详情抽屉（对应原版 `ModDetailDrawer.vue` 的 Rune 版）：
//! 右侧推入 + 遮罩，覆盖在库页之上。内容依次是封面（点开灯箱）、标题与重命名/校验、
//! 状态徽章、键值信息、前置依赖、标签、简介（链接可点）、工坊数据、拆包分析、
//! 校验与质检明细、底部文件栏；最上层是封面大图灯箱。

use std::path::Path;

use rune::{
    Anim, Color, Curve, Easing, Effect, El, Link, ScrollSpec, Shadow, Span, SpringPair, TextStyle,
    Transition, Tx, Vec2, col, el, icon, row, text,
};
use rune_kit::Kit;

use crate::audit::{ModCheck, Verdict};
use crate::data::{resolve_inside, ModItem};
use crate::icons::{
    CHECK, COPY, DOWNLOAD, EXTERNAL, FOLDER, PACKAGE, PENCIL, REFRESH, VPK, WORKSHOP, X,
};
use crate::theme::{BtnKind, button, fmt_size, icon_button, neutral_chip, tok};
use crate::App;

// ============================================================================
// 拆包分析（只读 VPK 目录树，不读数据段）
// ============================================================================

pub struct UnpackDir {
    pub dir: String,
    pub files: usize,
    pub bytes: u64,
}

pub struct Unpack {
    pub files: usize,
    pub total_bytes: u64,
    pub archives: usize,
    pub version: u32,
    pub dirs: Vec<UnpackDir>,
    /// 包内 `addoninfo.txt` 原文（没有就是 None）
    pub addoninfo: Option<String>,
}

/// 读一个 MOD 的 VPK 目录树并汇总：文件数、解包后体积、顶层目录分布。
pub fn unpack(root: &Path, key: &str) -> Option<Unpack> {
    let path = resolve_inside(root, key)?;
    let vpk = crate::vpk::parse(&path).ok()?;
    let mut map: std::collections::HashMap<String, (usize, u64)> = std::collections::HashMap::new();
    let mut total = 0u64;
    for e in &vpk.entries {
        let top = match e.path.find('/') {
            Some(i) => e.path[..i].to_owned(),
            None => "(根目录)".to_owned(),
        };
        let len = e.total_len();
        total += len;
        let ent = map.entry(top).or_insert((0, 0));
        ent.0 += 1;
        ent.1 += len;
    }
    let mut dirs: Vec<UnpackDir> = map
        .into_iter()
        .map(|(dir, (files, bytes))| UnpackDir { dir, files, bytes })
        .collect();
    dirs.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.dir.cmp(&b.dir)));
    let addoninfo = vpk
        .entries
        .iter()
        .find(|e| e.path.eq_ignore_ascii_case("addoninfo.txt"))
        .and_then(|e| vpk.read_entry(e).ok())
        .map(|b| String::from_utf8_lossy(&b).replace('\r', "").trim().to_owned())
        .filter(|s| !s.is_empty());
    Some(Unpack {
        files: vpk.entries.len(),
        total_bytes: total,
        archives: vpk.archives,
        version: vpk.version,
        dirs,
        addoninfo,
    })
}

// ============================================================================
// 小部件
// ============================================================================

fn mini_btn(
    label: &str,
    ic: Option<&'static rune::Icon>,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let mut b = row()
        .h(22.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .radius(5.0)
        .border(1.0, tok::border())
        .fill(tok::panel2())
        .hover_fill(tok::panel3())
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press);
    if let Some(ic) = ic {
        b = b.child(icon(ic, 11.0).color(tok::text2()));
    }
    b.child(
        text(label.to_owned())
            .font(TextStyle::new(10.5, 500.0))
            .color(tok::text2()),
    )
}

fn src_tag(label: &str) -> El {
    row()
        .h(17.0)
        .px(5.0)
        .center_y()
        .radius(4.0)
        .border(1.0, tok::border_weak())
        .fill(tok::fill_soft())
        .child(
            text(label.to_owned())
                .font(TextStyle::new(9.5, 500.0))
                .color(tok::text3()),
        )
}

fn block_head(title: &str, tag: &str, right: Option<El>) -> El {
    let mut r = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .child(
            text(title.to_owned())
                .font(TextStyle::new(13.0, 650.0))
                .color(tok::text()),
        )
        .child(src_tag(tag))
        .child(row().grow(1.0).min_w(0.0));
    if let Some(rt) = right {
        r = r.child(rt);
    }
    r
}

/// 主线详情 `DL.kv` 的单格：标签在上、值在下
fn kv_cell(label: &str, value: El) -> El {
    col()
        .w_full()
        .gap(3.0)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::text3()),
        )
        .child(value)
}

/// 两列一行，行高取左右较高者（对应主线 `display:grid; grid-template-columns:1fr 1fr`）
fn kv_pair(a: (&str, El), b: (&str, El)) -> El {
    row()
        .w_full()
        .gap(14.0)
        .items_start()
        .child(col().grow(1.0).min_w(0.0).child(kv_cell(a.0, a.1)))
        .child(col().grow(1.0).min_w(0.0).child(kv_cell(b.0, b.1)))
}

fn kv_text(v: &str) -> El {
    text(v.to_owned())
        .font(TextStyle::new(12.5, 400.0))
        .color(tok::text())
        .truncate()
}

fn pill(label: String, fg: Color, bg: Color, bd: Color) -> El {
    row()
        .h(20.0)
        .px(7.0)
        .center_y()
        .radius(999.0)
        .fill(bg)
        .border(1.0, bd)
        .child(
            text(label)
                .font(TextStyle::new(10.0, 550.0))
                .color(fg),
        )
}

fn state_chip(enabled: bool) -> El {
    row()
        .h(21.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(999.0)
        .fill(if enabled {
            tok::ok().alpha(0.12)
        } else {
            tok::text().alpha(0.06)
        })
        .border(
            1.0,
            if enabled {
                tok::ok().alpha(0.3)
            } else {
                tok::border()
            },
        )
        .child(
            el().size(6.0, 6.0).radius(3.0).fill(if enabled {
                tok::ok()
            } else {
                tok::text3()
            }),
        )
        .child(
            text(if enabled { "已启用" } else { "已禁用" }.to_owned())
                .font(TextStyle::new(10.5, 550.0))
                .color(if enabled {
                    tok::ok_text()
                } else {
                    tok::text3()
                }),
        )
}

fn chip_btn(label: &str, ic: &'static rune::Icon, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    row()
        .h(22.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(999.0)
        .fill(tok::accent_soft())
        .border(1.0, tok::accent_line())
        .hover_fill(tok::hover_strong())
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(icon(ic, 11.0).color(tok::accent_text()))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 500.0))
                .color(tok::accent_text()),
        )
}

fn stat_card(num: String, label: &str) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .px(10.0)
        .py(8.0)
        .gap(2.0)
        .radius(8.0)
        .fill(tok::fill_soft())
        .border(1.0, tok::border_weak())
        .child(
            text(num)
                .font(TextStyle::new(14.0, 650.0))
                .color(tok::text()),
        )
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.0, 400.0))
                .color(tok::text3()),
        )
}

// ============================================================================
// 简介：按行拆分，裸链接高亮 + 可点打开系统浏览器
// ============================================================================

struct LinkSeg {
    start: usize,
    end: usize,
    url: String,
}

fn find_links(line: &str) -> Vec<LinkSeg> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &line[i..];
        let scheme = if rest.starts_with("https://") {
            Some(8usize)
        } else if rest.starts_with("http://") {
            Some(7usize)
        } else {
            None
        };
        if let Some(min) = scheme {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if prev_ok {
                let mut j = i;
                while j < line.len() {
                    let ch = line[j..].chars().next().unwrap();
                    if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '【' | '】') {
                        break;
                    }
                    j += ch.len_utf8();
                }
                let mut end = j;
                while end > i {
                    let ch = line[i..end].chars().next_back().unwrap();
                    if ".,;:!?)]}）】』」、。".contains(ch) {
                        end -= ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if end.saturating_sub(i) > min {
                    out.push(LinkSeg {
                        start: i,
                        end,
                        url: line[i..end].to_owned(),
                    });
                    i = end;
                    continue;
                }
            }
        }
        let ch = line[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    out
}

fn desc_line(line: &str) -> El {
    let links = find_links(line);
    let mut t = text(line.to_owned())
        .font(TextStyle::new(12.0, 400.0).lh(19.5))
        .color(tok::text2())
        .wrap();
    if !links.is_empty() {
        let spans: Vec<Span> = links
            .iter()
            .map(|l| Span::new(l.start, l.end).color(tok::accent_text()))
            .collect();
        t = t.spans(spans);
        for l in &links {
            t = t.link(Link::new(l.start..l.end, l.url.clone()));
        }
        t = t.on_link(|_s: &mut App, url: &str, tx: &mut Tx| {
            let _ = tx.open_url(url);
        });
    }
    t
}

fn desc_block(desc: &str, segs: &[crate::data::DescSeg]) -> El {
    let mut body = col().w_full().gap(7.0);
    let trimmed = desc.trim();
    if trimmed.is_empty() {
        return body.child(
            text("这个 Mod 没有写简介。".to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::text3()),
        );
    }
    if segs.is_empty() {
        for line in trimmed.lines() {
            let line = line.trim_end();
            if line.trim().is_empty() {
                continue;
            }
            body = body.child(desc_line(line));
        }
        return body;
    }
    // 主线 descSegs：带 url 的段是可点链接，其余段仍做裸链接识别
    for seg in segs {
        for line in seg.text.split('\n') {
            let line = line.trim_end();
            if line.trim().is_empty() {
                continue;
            }
            if let Some(url) = seg.url.as_deref() {
                let u = url.to_owned();
                body = body.child(
                    text(line.to_owned())
                        .font(TextStyle::new(12.0, 400.0).lh(19.5))
                        .color(tok::accent_text())
                        .wrap()
                        .link(Link::new(0..line.len(), u.clone()))
                        .on_link(move |_s: &mut App, url: &str, tx: &mut Tx| {
                            let _ = tx.open_url(url);
                        }),
                );
            } else {
                body = body.child(desc_line(line));
            }
        }
    }
    body
}

// ============================================================================
// 抽屉过渡：遮罩淡入 + 面板自右推入
// ============================================================================

fn drawer_motion(s: &App) -> (Transition, Anim, Transition, Anim) {
    if s.applied.motion_ms == 0 {
        return (
            Transition::identity(),
            Anim::INSTANT,
            Transition::identity(),
            Anim::INSTANT,
        );
    }
    let secs = s.applied.motion_ms.min(260) as f32 / 1000.0;
    let mk = || Anim::new(Curve::tween(secs, Easing::cubic(0.22, 0.61, 0.36, 1.0)));
    let scrim = Transition {
        insertion: Effect {
            opacity: 0.0,
            ..Effect::IDENTITY
        },
        removal: Effect::IDENTITY,
        pop_layout: false,
        springs: SpringPair::NONE,
    };
    let panel = Transition {
        insertion: Effect {
            opacity: 0.0,
            offset: Vec2::new(64.0, 0.0),
            ..Effect::IDENTITY
        },
        removal: Effect::IDENTITY,
        pop_layout: true,
        springs: SpringPair::NONE,
    };
    (scrim, mk(), panel, mk())
}

// ============================================================================
// 校验 / 质检结果展示
// ============================================================================

fn verdict_pill(v: Verdict) -> El {
    match v {
        Verdict::Good => pill(
            "质检正常".to_owned(),
            tok::ok_text(),
            tok::ok().alpha(0.12),
            tok::ok().alpha(0.32),
        ),
        Verdict::Warn => pill(
            "质检提示".to_owned(),
            tok::warn_text(),
            tok::warn().alpha(0.14),
            tok::warn().alpha(0.34),
        ),
        Verdict::Invalid => pill(
            "无效包".to_owned(),
            tok::accent_text(),
            tok::danger().alpha(0.12),
            tok::danger().alpha(0.34),
        ),
    }
}

fn verdict_sentence(v: Verdict) -> &'static str {
    match v {
        Verdict::Good => "游戏会读取这个包里的有效内容，装上就能生效。",
        Verdict::Warn => "能生效，但包里有需要留意的文件（见下方步骤与样例）。",
        Verdict::Invalid => "装进游戏也不会生效：包结构异常，或者没有游戏会读取的文件。",
    }
}

fn check_block(s: &App, m: &ModItem, k: &Kit) -> El {
    let checking = s.detail_checking.as_deref() == Some(m.key.as_str());
    let cached: Option<&ModCheck> = s
        .detail_check
        .as_ref()
        .filter(|(k2, sz, _)| k2 == &m.key && *sz == m.size)
        .map(|(_, _, c)| c);

    let mut col_el = col().w_full().gap(8.0);
    if checking && cached.is_none() {
        return col_el.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&REFRESH, 13.0).color(tok::accent_text()))
                .child(
                    text("正在校验：读取 VPK 并计算条目 CRC…".to_owned())
                        .font(TextStyle::new(11.5, 450.0))
                        .color(tok::text2()),
                ),
        );
    }
    let Some(mc) = cached else {
        return col_el.child(
            text("还没有校验记录，点右上角「校验」读一遍这个包。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text3()),
        );
    };

    col_el = col_el.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(verdict_pill(mc.verdict))
            .child(
                text(if checking {
                    "正在重新校验…".to_owned()
                } else {
                    verdict_sentence(mc.verdict).to_owned()
                })
                .font(TextStyle::new(11.5, 450.0))
                .color(tok::text2())
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
            ),
    );

    // 步骤清单
    let mut steps = col().w_full().gap(4.0);
    for st in &mc.steps {
        steps = steps.child(
            row()
                .w_full()
                .gap(7.0)
                .items_start()
                .child(
                    icon(if st.ok { &CHECK } else { &X }, 12.0).color(if st.ok {
                        tok::ok_text()
                    } else {
                        tok::accent_text()
                    }),
                )
                .child(
                    text(st.label.clone())
                        .w(64.0)
                        .font(TextStyle::new(11.0, 600.0))
                        .color(tok::text()),
                )
                .child(
                    text(st.detail.clone())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(if st.ok {
                            tok::text2()
                        } else {
                            tok::accent_text()
                        })
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    col_el = col_el.child(
        col()
            .w_full()
            .gap(4.0)
            .px(10.0)
            .py(8.0)
            .radius(8.0)
            .fill(tok::fill_soft())
            .border(1.0, tok::border_weak())
            .child(steps),
    );

    // 包内文件分类统计
    let mut counts: Vec<El> = Vec::new();
    counts.push(pill(
        format!("会生效 {}", mc.live),
        if mc.live > 0 {
            tok::ok_text()
        } else {
            tok::text3()
        },
        tok::text().alpha(0.05),
        tok::border_weak(),
    ));
    if mc.meta > 0 {
        counts.push(pill(
            format!("元数据 {}", mc.meta),
            tok::text2(),
            tok::text().alpha(0.05),
            tok::border_weak(),
        ));
    }
    if mc.aux > 0 {
        counts.push(pill(
            format!("附属文件 {}", mc.aux),
            tok::text2(),
            tok::text().alpha(0.05),
            tok::border_weak(),
        ));
    }
    if mc.source > 0 {
        counts.push(pill(
            format!("工程/源文件 {}", mc.source),
            tok::text2(),
            tok::text().alpha(0.05),
            tok::border_weak(),
        ));
    }
    if mc.typo > 0 {
        counts.push(pill(
            format!("目录写错 {}", mc.typo),
            tok::warn_text(),
            tok::warn().alpha(0.14),
            tok::warn().alpha(0.32),
        ));
    }
    if mc.foreign > 0 {
        counts.push(pill(
            format!("不在游戏目录 {}", mc.foreign),
            tok::warn_text(),
            tok::warn().alpha(0.14),
            tok::warn().alpha(0.32),
        ));
    }
    col_el = col_el.child(row().w_full().gap(6.0).flex_wrap().children(counts));

    if !mc.typo_samples.is_empty() {
        let mut samples = col().w_full().gap(2.0);
        for smp in mc.typo_samples.iter().take(4) {
            samples = samples.child(
                text(format!("目录写错样例：{smp}"))
                    .font(TextStyle::new(10.0, 400.0).mono())
                    .color(tok::warn_text())
                    .truncate(),
            );
        }
        col_el = col_el.child(samples);
    }
    let _ = k;
    col_el
}

// ============================================================================
// 抽屉正文
// ============================================================================

fn link_buttons(url: Option<&str>, label: &'static str) -> El {
    let Some(url) = url else {
        return kv_text("—");
    };
    let u1 = url.to_owned();
    let u2 = url.to_owned();
    row()
        .gap(6.0)
        .center_y()
        .child(mini_btn("打开", Some(&EXTERNAL), move |_s, tx| {
            let _ = tx.open_url(&u1);
        }))
        .child(mini_btn("复制", None, move |s: &mut App, tx: &mut Tx| {
            tx.copy(u2.clone());
            s.toast_info(label);
        }))
}

/// 主线详情 `DL.kv`：两列键值卡，标签在上、值在下
fn kv_block(s: &App, m: &ModItem, idx: usize, k: &Kit) -> El {
    let files_txt = match s.detail_unpack.as_ref() {
        Some((k2, sz, Some(u))) if k2 == &m.key && *sz == m.size => format!("{} 个", u.files),
        Some((k2, sz, _)) if k2 == &m.key && *sz == m.size => "无法解析".to_owned(),
        _ => "—".to_owned(),
    };
    let source = if m.is_workshop {
        "创意工坊".to_owned()
    } else if let Some(dir) = s.settings.game_dir() {
        let game_addons = Path::new(&dir).join("left4dead2").join("addons");
        let cur = s.active_lib_root();
        if cur.to_string_lossy().to_lowercase() == game_addons.to_string_lossy().to_lowercase() {
            "本地 addons".to_owned()
        } else {
            "自建库".to_owned()
        }
    } else {
        "自建库".to_owned()
    };
    let updated = m.workshop_updated.map(|t| {
        let mut v = format!("{}", crate::data::format_date(t));
        let rel = crate::data::format_relative(Some(t));
        if !rel.is_empty() {
            v.push_str(&format!("（{rel}）"));
        }
        v
    });
    let author = if m.author.trim().is_empty() {
        "未知"
    } else {
        m.author.trim()
    };
    let workshop_file = m
        .filename
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or("—");

    let mut kv = col().w_full().gap(12.0);
    kv = kv.child(kv_pair(
        ("作者", kv_text(author)),
        ("体积", kv_text(&fmt_size(m.size))),
    ));
    kv = kv.child(kv_pair(
        (
            "安装时间",
            kv_text(&m.modified_at.map(crate::data::format_date).unwrap_or_default()),
        ),
        (
            "发表时间",
            kv_text(&m.published_at.map(crate::data::format_date).unwrap_or_default()),
        ),
    ));
    kv = kv.child(kv_pair(
        ("文件", kv_text(&files_txt)),
        ("来源", kv_text(&source)),
    ));
    kv = kv.child(kv_pair(
        ("工坊更新", kv_text(updated.as_deref().unwrap_or("—"))),
        ("工坊文件", kv_text(workshop_file)),
    ));
    kv = kv.child(kv_pair(
        ("内容直链", link_buttons(m.file_url.as_deref(), "已复制内容直链")),
        ("预览图", link_buttons(m.preview_url.as_deref(), "已复制预览图地址")),
    ));
    let _ = (idx, k);
    col()
        .w_full()
        .px(14.0)
        .py(14.0)
        .radius(10.0)
        .fill(tok::accent().alpha(0.04))
        .border(1.0, tok::border())
        .child(kv)
}

/// 独立的「文件指纹」块（主线在校验与质检之后单列一块）
fn sha_block(m: &ModItem) -> El {
    let sha_el = match &m.sha1 {
        Some(sha) if !sha.trim().is_empty() => {
            let full = sha.trim().to_owned();
            let short = if full.len() > 20 {
                format!("{}…", &full[..20])
            } else {
                full.clone()
            };
            let copy_value = full.clone();
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    text(short)
                        .font(TextStyle::new(10.5, 450.0).mono())
                        .color(tok::text2())
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(mini_btn("复制", Some(&COPY), move |s: &mut App, tx: &mut Tx| {
                    tx.copy(copy_value.clone());
                    s.toast_info("已复制 SHA-1");
                }))
        }
        _ => text("未计算".to_owned())
            .font(TextStyle::new(11.0, 400.0))
            .color(tok::text3()),
    };
    col()
        .w_full()
        .gap(8.0)
        .child(block_head("文件指纹", "meta.json", None))
        .child(
            col()
                .w_full()
                .px(10.0)
                .py(8.0)
                .radius(8.0)
                .fill(tok::fill_soft())
                .border(1.0, tok::border_weak())
                .child(kv_row_compat("SHA-1", sha_el)),
        )
}

fn kv_row_compat(label: &str, value: El) -> El {
    row()
        .w_full()
        .gap(8.0)
        .py(2.0)
        .center_y()
        .child(
            text(label.to_owned())
                .w(72.0)
                .font(TextStyle::new(11.0, 400.0))
                .color(tok::text3()),
        )
        .child(col().grow(1.0).min_w(0.0).child(value))
}

fn deps_block(s: &App, m: &ModItem, k: &Kit) -> Option<El> {
    if m.deps.is_empty() {
        return None;
    }
    let total = m.deps.len();
    let local_of = |id: &str| -> Option<usize> {
        s.mods
            .iter()
            .position(|x| !x.archived && !x.workshop_id.is_empty() && x.workshop_id == id)
    };
    let downloaded = m.deps.iter().filter(|d| local_of(&d.id).is_some()).count();

    let mut list = col().w_full().gap(2.0);
    for d in &m.deps {
        let local = local_of(&d.id);
        let title = if d.title.trim().is_empty() {
            format!("#{}", d.id)
        } else {
            d.title.clone()
        };
        let mut r = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .px(6.0)
            .py(5.0)
            .radius(7.0)
            .hover_fill(tok::hover())
            .child(
                row()
                    .size(28.0, 28.0)
                    .center()
                    .radius(6.0)
                    .fill(tok::panel2())
                    .border(1.0, tok::border_weak())
                    .child(icon(&WORKSHOP, 14.0).color(tok::text3())),
            )
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        text(title)
                            .font(TextStyle::new(11.5, 550.0))
                            .color(tok::text())
                            .truncate(),
                    )
                    .child(
                        text(format!("#{}", d.id))
                            .font(TextStyle::new(10.0, 400.0).mono())
                            .color(tok::text3()),
                    ),
            );
        r = r.child(match local {
            Some(_) => pill(
                "已下载".to_owned(),
                tok::ok_text(),
                tok::ok().alpha(0.12),
                tok::ok().alpha(0.3),
            ),
            None => pill(
                "未下载".to_owned(),
                tok::warn_text(),
                tok::warn().alpha(0.14),
                tok::warn().alpha(0.32),
            ),
        });
        match local {
            Some(li) => {
                r = r.child(mini_btn("查看", Some(&EXTERNAL), move |s: &mut App, _tx: &mut Tx| {
                    s.selected = Some(li);
                    s.detail_lightbox = false;
                }));
            }
            None => {
                let id = d.id.clone();
                let busy = s.upd_fetching.as_deref() == Some(d.id.as_str());
                r = r.child(mini_btn(
                    if busy { "解析中…" } else { "下载" },
                    Some(&DOWNLOAD),
                    move |s: &mut App, _tx: &mut Tx| {
                        s.start_mod_update(&id);
                    },
                ));
            }
        }
        list = list.child(r);
    }

    let right = row()
        .h(18.0)
        .px(6.0)
        .center_y()
        .radius(4.0)
        .fill(tok::fill_soft())
        .border(1.0, tok::border_weak())
        .child(
            text(format!("{downloaded}/{total} 已下载"))
                .font(TextStyle::new(9.5, 550.0))
                .color(if downloaded == total {
                    tok::ok_text()
                } else {
                    tok::warn_text()
                }),
        );
    let mut b = col().w_full().gap(6.0);
    b = b.child(block_head("前置依赖", "工坊必需物品", Some(right)));
    b = b.child(list);
    if downloaded < total {
        b = b.child(
            text("前置未全部下载时，当前 MOD 可能不会生效。".to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::warn_text()),
        );
    }
    let _ = k;
    Some(b)
}

/// 主线详情 `.tags .tag`：方角小标签（h 22.8, px7 py3, r5, accent 6%）
fn detail_tag(label: &str, danger: bool) -> El {
    row()
        .h(22.8)
        .px(7.0)
        .py(3.0)
        .center_y()
        .radius(5.0)
        .fill(if danger {
            tok::danger_soft()
        } else {
            tok::accent().alpha(0.06)
        })
        .border(1.0, if danger {
            tok::danger_line()
        } else {
            tok::border()
        })
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.0, if danger { 600.0 } else { 400.0 }))
                .color(if danger {
                    tok::danger_text()
                } else {
                    tok::text2()
                }),
        )
}

fn tags_block(m: &ModItem, content_source: bool, _k: &Kit, invalid: bool) -> El {
    let mut cells: Vec<El> = Vec::new();
    if invalid {
        cells.push(detail_tag("无效", true));
    }
    if content_source {
        for t in &m.content_tags {
            cells.push(detail_tag(t, false));
        }
    } else {
        for t in m.tags.iter().take(24) {
            cells.push(detail_tag(&crate::tags::workshop_tag_label(t), false));
        }
    }
    let body = if cells.is_empty() {
        text("无标签".to_owned())
            .font(TextStyle::new(11.0, 400.0))
            .color(tok::text3())
    } else {
        row().w_full().flex_wrap().gap(6.0).children(cells)
    };
    col()
        .w_full()
        .gap(6.0)
        .child(block_head("标签", if content_source { "内容" } else { "工坊" }, None))
        .child(body)
}

fn workshop_stats_block(m: &ModItem) -> Option<El> {
    // 工坊页数据：发表 / 更新 / 工坊 id / 版本数
    if !m.is_workshop {
        return None;
    }
    // 主线「工坊数据」：3 列 × 2 行共 5 个统计卡（meta.json）
    let num = |v: Option<u64>| v.map(|n| n.to_string()).unwrap_or_else(|| "—".to_owned());
    let mut b = col().w_full().gap(6.0).child(block_head("工坊数据", "meta.json", None));
    if m.subscriptions.is_some()
        || m.favorited.is_some()
        || m.views.is_some()
        || m.lifetime_subscriptions.is_some()
        || m.lifetime_favorited.is_some()
    {
        b = b.child(
            row()
                .w_full()
                .gap(7.0)
                .child(stat_card(num(m.subscriptions), "当前订阅者"))
                .child(stat_card(num(m.favorited), "当前收藏"))
                .child(stat_card(num(m.views), "不重复访客")),
        );
        b = b.child(
            row()
                .w_full()
                .gap(7.0)
                .child(stat_card(num(m.lifetime_subscriptions), "订阅总计"))
                .child(stat_card(num(m.lifetime_favorited), "收藏总计"))
                .child(el().grow(1.0).min_w(0.0)),
        );
    } else {
        let mut cards: Vec<El> = Vec::new();
        cards.push(stat_card(format!("{}", m.versions), "同名版本"));
        cards.push(stat_card(
            if m.is_workshop { "工坊".to_owned() } else { "本地".to_owned() },
            "来源",
        ));
        cards.push(stat_card(
            if m.valid { "正常".to_owned() } else { "异常".to_owned() },
            "文件状态",
        ));
        b = b.child(row().w_full().gap(8.0).children(cards));
    }
    Some(b)
}

fn unpack_block(s: &App, m: &ModItem) -> El {
    let state = s
        .detail_unpack
        .as_ref()
        .filter(|(k2, sz, _)| k2 == &m.key && *sz == m.size)
        .map(|(_, _, u)| u);
    let tag = match state {
        Some(Some(u)) => format!("VPK v{}", u.version),
        _ => "VPK 目录树".to_owned(),
    };
    let mut b = col().w_full().gap(8.0).child(block_head("拆包分析", &tag, None));
    match state {
        None => {
            b = b.child(
                text("正在读取 VPK 目录树…".to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(tok::text3()),
            );
        }
        Some(None) => {
            b = b.child(
                text("这个 VPK 打不开：文件可能不在库里，或者目录树已损坏。".to_owned())
                    .font(TextStyle::new(11.5, 400.0))
                    .color(tok::warn_text()),
            );
        }
        Some(Some(u)) => {
            let mut stats = row().w_full().gap(8.0).child(stat_card(
                format!("{}", u.files),
                "内含文件",
            ));
            stats = stats.child(stat_card(fmt_size(u.total_bytes), "解包后体积"));
            if u.archives > 0 {
                stats = stats.child(stat_card(format!("{}", u.archives), "分卷数量"));
            }
            b = b.child(stats);
            if u.dirs.is_empty() {
                b = b.child(
                    text("包是空的，没有任何条目。".to_owned())
                        .font(TextStyle::new(11.0, 400.0))
                        .color(tok::text3()),
                );
            } else {
                let max_bytes = u.dirs.iter().map(|d| d.bytes).max().unwrap_or(1).max(1);
                let mut dirs = col().w_full().gap(5.0);
                for d in u.dirs.iter().take(10) {
                    let ratio = (d.bytes as f32 / max_bytes as f32).max(0.03);
                    dirs = dirs.child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(
                                text(d.dir.clone())
                                    .w(104.0)
                                    .font(TextStyle::new(10.5, 550.0).mono())
                                    .color(tok::text2())
                                    .truncate(),
                            )
                            .child(
                                row()
                                    .w(96.0)
                                    .h(5.0)
                                    .radius(999.0)
                                    .fill(tok::track())
                                    .child(
                                        row()
                                            .h(5.0)
                                            .radius(999.0)
                                            .fill(tok::accent())
                                            .w(0.0)
                                            .grow(ratio),
                                    ),
                            )
                            .child(
                                text(format!("{} 个 · {}", d.files, fmt_size(d.bytes)))
                                    .font(TextStyle::new(10.0, 400.0))
                                    .color(tok::text3())
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .truncate(),
                            ),
                    );
                }
                b = b.child(dirs);
                if u.dirs.len() > 10 {
                    b = b.child(
                        text(format!("还有 {} 个目录未列出", u.dirs.len() - 10))
                            .font(TextStyle::new(10.0, 400.0))
                            .color(tok::text3()),
                    );
                }
            }
            if let Some(ai) = &u.addoninfo {
                let mut preview: Vec<&str> = ai.lines().take(10).collect();
                if ai.lines().count() > 10 {
                    preview.push("…");
                }
                b = b.child(
                    col()
                        .w_full()
                        .gap(4.0)
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .child(
                                    text("addoninfo.txt".to_owned())
                                        .font(TextStyle::new(10.5, 600.0).mono())
                                        .color(tok::text2()),
                                )
                                .child(src_tag("包内文件")),
                        )
                        .child(
                            text(preview.join("\n"))
                                .font(TextStyle::new(10.0, 400.0).mono().lh(15.5))
                                .color(tok::text3())
                                .wrap(),
                        ),
                );
            }
        }
    }
    b
}

/// 右侧抽屉 + 遮罩（`s.selected` 为空或下标失效时返回 None）
pub fn detail_drawer(s: &App, k: &Kit) -> Option<El> {
    let idx = s.selected?;
    let m = s.mods.get(idx)?;
    let c = &k.c;
    let root = s.active_lib_root();
    let (scrim_t, scrim_a, panel_t, panel_a) = drawer_motion(s);

    // ---- 封面 ----
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 900.0));
    let has_img = img.is_some();
    // 主线 `.hero` 通栏、高 252，左上角叠「创意工坊」角标
    let mut hero = el()
        .w_full()
        .h(252.0)
        .fill(c.layer_02);
    if let Some(im) = img {
        hero = hero
            .pixels_fit(im.pixels(), crate::theme::cover_fit(s.set_fit[3]))
            .cursor(rune::Cursor::Pointer)
            .label("点击查看大图")
            .on_press(|s: &mut App, _tx: &mut Tx| s.detail_lightbox = true);
    } else {
        hero = hero
            .center()
            .child(icon(&PACKAGE, 46.0).color(tok::text3()));
    }
    if m.is_workshop {
        hero = hero.child(
            row()
                .pin(Some(12.0), Some(12.0), None, None)
                .h(18.0)
                .px(6.0)
                .center_y()
                .radius(4.0)
                .fill(tok::accent_deep().alpha(0.88))
                .child(
                    text("创意工坊".to_owned())
                        .font(TextStyle::new(9.5, 600.0))
                        .color(rune::Color::WHITE),
                ),
        );
    }

    // ---- 标题行：标题（点击复制）+ 重命名 + 校验 ----
    let t_copy = m.title.clone();
    let mut title_row = row()
        .w_full()
        .gap(6.0)
        .items_start()
        .child(
            text(m.title.clone())
                .font(TextStyle::new(17.0, 650.0))
                .color(k.c.text_base)
                .wrap()
                .grow(1.0)
                .min_w(0.0)
                .cursor(rune::Cursor::Pointer)
                .label("点击复制标题")
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    tx.copy(t_copy.clone());
                    s.toast_info("已复制标题");
                }),
        )
        .child(icon_button(k, &PENCIL, "重命名", move |s: &mut App, _tx: &mut Tx| {
            s.open_rename_mod(idx)
        }));
    let checking_this = s.detail_checking.as_deref() == Some(m.key.as_str());
    title_row = title_row.child(button(
        k,
        if checking_this { "校验中…" } else { "校验" },
        Some(&REFRESH),
        BtnKind::Normal,
        true,
        move |s: &mut App, _tx: &mut Tx| s.detail_verify(idx),
    ));

    let mut content = col().w_full().gap(13.0).px(18.0);
    content = content.child(title_row);
    if let Some(ct) = &m.custom_title {
        if !m.orig_title.is_empty() && m.orig_title != *ct {
            content = content.child(
                text(format!("原名：{}", m.orig_title))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(tok::text3())
                    .truncate(),
            );
        }
    }

    // ---- 徽章区 ----
    let mut chips: Vec<El> = Vec::new();
    chips.push(state_chip(m.enabled));
    if m.is_workshop {
        if !m.workshop_id.is_empty() {
            let wid = m.workshop_id.clone();
            chips.push(chip_btn(
                &format!("工坊 #{}", m.workshop_id),
                &WORKSHOP,
                move |s: &mut App, tx: &mut Tx| {
                    s.selected = None;
                    s.detail_lightbox = false;
                    s.nav = 2;
                    s.ws_tab = 1;
                    s.ws_input = rune::TextEdit::new(&wid);
                    s.resolve_workshop(tx);
                },
            ));
            let wid2 = m.workshop_id.clone();
            chips.push(
                row()
                    .h(22.0)
                    .w(24.0)
                    .center()
                    .radius(999.0)
                    .fill(tok::accent_soft())
                    .border(1.0, tok::accent_line())
                    .hover_fill(tok::hover_strong())
                    .cursor(rune::Cursor::Pointer)
                    .label("复制工坊 ID")
                    .on_press(move |s: &mut App, tx: &mut Tx| {
                        tx.copy(wid2.clone());
                        s.toast_info("已复制工坊 ID");
                    })
                    .child(icon(&COPY, 11.0).color(tok::accent_text())),
            );
            let url = format!(
                "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
                m.workshop_id
            );
            chips.push(chip_btn("浏览器打开", &EXTERNAL, move |_s, tx| {
                let _ = tx.open_url(&url);
            }));
        } else {
            chips.push(neutral_chip("创意工坊", k));
        }
    } else {
        chips.push(neutral_chip("本地导入", k));
    }
    chips.push(neutral_chip(&format!("加载顺序 #{}", idx + 1), k));
    if m.versions > 1 {
        chips.push(neutral_chip(&format!("多版本 ×{}", m.versions), k));
    }
    if !m.valid {
        chips.push(pill(
            "文件异常".to_owned(),
            tok::accent_text(),
            tok::danger().alpha(0.12),
            tok::danger().alpha(0.34),
        ));
    }
    content = content.child(row().w_full().gap(6.0).flex_wrap().children(chips));

    // ---- 键值信息 ----
    content = content.child(
        col()
            .w_full()
            .gap(0.0)
            .px(10.0)
            .py(6.0)
            .radius(9.0)
            .fill(tok::fill_soft())
            .border(1.0, tok::border_weak())
            .child(kv_block(s, m, idx, k)),
    );

    // ---- 前置依赖 ----
    if let Some(deps) = deps_block(s, m, k) {
        content = content.child(deps);
    }

    // ---- 标签 ----
    let invalid = s
        .detail_check
        .as_ref()
        .filter(|(k2, sz, _)| k2 == &m.key && *sz == m.size)
        .map(|(_, _, mc)| mc.verdict == Verdict::Invalid)
        .unwrap_or(false);
    content = content.child(tags_block(m, s.tag_source_content(), k, invalid));

    // ---- 简介 ----
    content = content.child(
        col()
            .w_full()
            .gap(7.0)
            .child(block_head("简介", m.desc_source, None))
            .child(desc_block(&m.desc, &m.desc_segs)),
    );

    // ---- 工坊数据 ----
    if let Some(ws) = workshop_stats_block(m) {
        content = content.child(ws);
    }

    // ---- 拆包分析 ----
    content = content.child(unpack_block(s, m));

    // ---- 校验与质检 ----
    content = content.child(
        col()
            .w_full()
            .gap(8.0)
            .child(block_head("校验与质检", "本地离线检查", None))
            .child(check_block(s, m, k)),
    );

    // ---- 文件指纹 ----
    content = content.child(sha_block(m));

    // ---- 底部文件栏 ----
    let abs = resolve_inside(&root, &m.key);
    let abs_reveal = abs.clone();
    let abs_vpk = abs.clone();
    let mut file_bar = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .px(16.0)
        .py(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], tok::border())
        .child(icon(&VPK, 14.0).color(tok::text3()))
        .child(
            text(m.key.clone())
                .font(TextStyle::new(11.0, 500.0).mono())
                .color(tok::text2())
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if abs_reveal.is_some() {
        file_bar = file_bar.child(mini_btn("定位", Some(&FOLDER), move |_s: &mut App, tx: &mut Tx| {
            if let Some(p) = &abs_reveal {
                let _ = tx.reveal_path(p);
            }
        }));
    }
    if abs_vpk.is_some() {
        file_bar = file_bar.child(mini_btn(
            "VPK 预览",
            Some(&VPK),
            move |s: &mut App, _tx: &mut Tx| {
                if let Some(p) = &abs_vpk {
                    s.open_vpk_path(&p.to_string_lossy());
                    s.nav = 4;
                    s.tool_tab = 1;
                    s.selected = None;
                    s.detail_lightbox = false;
                }
            },
        ));
    }

    let content = col()
        .w_full()
        .gap(16.0)
        .child(hero)
        .child(content);

    let panel = col()
        .key(format!("detail-panel-{}", m.key))
        .w(460.0)
        .h_full()
        .fill(tok::panel())
        .border_sides([0.0, 0.0, 0.0, 1.0], k.c.border_strong)
        .box_shadow(Shadow {
            x: -14.0,
            y: 0.0,
            blur: 48.0,
            spread: 0.0,
            color: tok::shadow().alpha(0.28),
            inset: false,
        })
        .transition(panel_t)
        .transition_motion(panel_a, Anim::INSTANT)
        .modal::<App>(true, |s: &mut App| {
            s.selected = None;
            s.detail_lightbox = false;
        })
        // 顶栏
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .px(18.0)
                .py(11.0)
                .child(
                    text("MOD 详情".to_owned())
                        .font(TextStyle::new(10.5, 650.0).tracking(1.2))
                        .color(tok::text3()),
                )
                .child(
                    row()
                        .size(28.0, 28.0)
                        .center()
                        .radius(7.0)
                        .hover_fill(tok::hover())
                        .cursor(rune::Cursor::Pointer)
                        .label("关闭 (Esc)")
                        .on_press(|s: &mut App, _tx: &mut Tx| {
                            s.selected = None;
                            s.detail_lightbox = false;
                        })
                        .child(icon(&X, 15.0).color(k.c.text_faint)),
                ),
        )
        // 滚动区
        .child(
            col()
                .key("detail-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .pb(16.0)
                .child(content),
        )
        .child(file_bar);

    let mut overlay = row()
        .key("detail-overlay")
        .fill(tok::scrim().alpha(0.42))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .justify_end()
        .transition(scrim_t)
        .transition_motion(scrim_a, Anim::INSTANT)
        .child(panel);
    if !has_img {
        // 没封面时 hero 不可点，但仍然允许点遮罩关闭（modal 已挂在面板上）
        overlay = overlay.label("MOD 详情");
    }
    Some(overlay)
}

/// 封面大图灯箱：压在抽屉之上，点空白处或 Esc 关闭
pub fn detail_lightbox(s: &App, k: &Kit) -> Option<El> {
    if !s.detail_lightbox {
        return None;
    }
    let idx = s.selected?;
    let m = s.mods.get(idx)?;
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 1600.0))?;
    let w = (s.win_w - 160.0).max(320.0);
    let h = (s.win_h - 170.0).max(220.0);
    let _ = k;
    // 关键：点遮罩关闭的 modal 挂在内层内容上（挂在全屏遮罩上会把遮罩内的点击都算成「内部」）
    let inner = col()
        .center()
        .gap(10.0)
        .modal::<App>(true, |s: &mut App| s.detail_lightbox = false)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.detail_lightbox = false)
        .child(
            row()
                .cursor(rune::Cursor::Pointer)
                .label("关闭大图")
                .on_press(|s: &mut App, _tx: &mut Tx| s.detail_lightbox = false)
                .child(
                    text("关闭大图".to_owned())
                        .font(TextStyle::new(11.0, 550.0))
                        .color(Color::WHITE.alpha(0.85)),
                ),
        )
        .child(el().w(w).h(h).pixels_fit(img.pixels(), rune::SurfaceFit::Fit))
        .child(
            text("点击空白处或按 Esc 关闭".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(Color::WHITE.alpha(0.68)),
        );
    Some(
        el()
            .key("detail-lightbox")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.86))
            .center()
            .child(inner),
    )
}
