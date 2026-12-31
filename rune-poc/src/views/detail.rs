//! MOD 详情抽屉：逐项对齐主线 `src/components/ModDetailDrawer.vue`（雾璃皮肤）。
//!
//! 右侧推入 + 遮罩；内容顺序与主线一致：顶栏 → 16:9 封面 → 标题行 → 徽章 →
//! 质检入口 → 两列键值卡 → 前置依赖 → 标签 → 简介 → 工坊数据 → 多版本 → 拆包分析 →
//! 文件指纹 → 地图信息 → 附加信息 → 完整信息 → 底部文件栏（游戏库再有操作栏）。
//! 最上层是质检明细弹窗与封面大图灯箱。

use std::path::Path;

use rune::{
    Anim, Color, Curve, Easing, Effect, El, Link, ScrollSpec, Shadow, Span, SpringPair, TextStyle,
    Transition, Tx, Vec2, col, el, hex, icon, row, text,
};
use rune_kit::Kit;

use crate::data::{self, resolve_inside, ModItem};
use crate::icons::{
    ALERT, AUDIO, CHEVRON_RIGHT, COPY, DOWNLOAD, EXTERNAL, FILE, FOLDER, IMAGE, MAP, MODEL,
    PACKAGE, PENCIL, REFRESH, SERVERS, SHIELD, SPRAY, TAG, USER, VPK, WORKSHOP, X,
};
use crate::theme::{self, BtnKind, button, fmt_size, tok};
use crate::App;

const QC_VERSION: u64 = 43;

fn hx(s: &str) -> Color {
    hex(s).unwrap_or(Color::BLACK)
}

// ============================================================================
// 本地数据：VPK 目录树 / meta.json / 质检报告
// ============================================================================

pub struct UnpackDir {
    pub dir: String,
    pub files: usize,
    pub bytes: u64,
}

pub struct Analysis {
    pub files: usize,
    pub total_bytes: u64,
    pub stored_bytes: u64,
    pub dirs: Vec<UnpackDir>,
    pub analyzed_at: Option<u64>,
}

pub struct Unpack {
    pub files: usize,
    pub total_bytes: u64,
    pub stored_bytes: u64,
    pub dirs: Vec<UnpackDir>,
    /// `meta.json` 里存好的拆包分析（主线优先读它，含分析时间与原始目录分布）
    pub analysis: Option<Analysis>,
    /// 包内 `addoninfo.txt` 原文
    pub addoninfo: Option<String>,
    /// 包内 `missions/*.txt` + `maps/*.bsp` 解析出的地图信息
    pub map_info: Option<crate::mapinfo::MapInfo>,
}

/// 读一个 MOD 的 VPK 目录树并汇总：文件数、解包体积、顶层目录分布、addoninfo 原文。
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
    let mtime = std::fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let stored = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(total);
    let analysis = mod_meta(root, key, "").and_then(|v| {
        if v.get("analysisSize").and_then(|x| x.as_u64()) != Some(stored)
            || v.get("analysisMtime").and_then(|x| x.as_u64()) != Some(mtime)
        {
            return None;
        }
        let a = v.get("analysis")?;
        let dirs = a
            .get("topDirs")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|d| {
                        Some(UnpackDir {
                            dir: d.get("dir")?.as_str()?.to_owned(),
                            files: d.get("files")?.as_u64()? as usize,
                            bytes: d.get("bytes")?.as_u64()?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Analysis {
            files: a.get("fileCount").and_then(|x| x.as_u64())? as usize,
            total_bytes: a.get("totalBytes").and_then(|x| x.as_u64())?,
            stored_bytes: a.get("storedBytes").and_then(|x| x.as_u64())?,
            dirs,
            analyzed_at: a.get("analyzedAt").and_then(|x| x.as_u64()),
        })
    });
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
    let map_info = crate::mapinfo::read_map_info(&vpk);
    Some(Unpack {
        files: vpk.entries.len(),
        total_bytes: total,
        stored_bytes: stored,
        dirs,
        analysis,
        addoninfo,
        map_info,
    })
}

/// 读这个 MOD 自己的 `meta.json`（与 `data::meta_facts` 同一套候选目录）。
fn mod_meta(root: &Path, key: &str, wid: &str) -> Option<serde_json::Value> {
    let stem = Path::new(key).file_stem()?.to_str()?;
    for d in [wid, stem] {
        if d.is_empty() {
            continue;
        }
        let p = root.join(d).join("meta.json");
        if let Ok(raw) = std::fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}')) {
                return Some(v);
            }
        }
    }
    None
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
struct QcInfo {
    cls: &'static str,
    verdict: &'static str,
    live: u64,
    file_count: u64,
    content_files: u64,
    checked_at: Option<u64>,
    issues: Vec<String>,
}

fn qc_info(root: &Path, m: &ModItem) -> Option<QcInfo> {
    let vpk = resolve_inside(root, &m.key)?;
    let meta = std::fs::metadata(&vpk).ok()?;
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let v = mod_meta(root, &m.key, &m.workshop_id)?;
    let q = v.get("qc")?;
    if q.get("version").and_then(|x| x.as_u64()) != Some(QC_VERSION)
        || v.get("qcSize").and_then(|x| x.as_u64()) != Some(size)
        || v.get("qcMtime").and_then(|x| x.as_u64()) != Some(mtime)
    {
        return None;
    }
    let counts = q.get("counts")?;
    let num = |k: &str| counts.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let file_count = num("fileCount");
    let meta_files = num("meta");
    let issues = q
        .get("issues")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|it| it.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let (cls, verdict) = match q.get("verdict").and_then(|x| x.as_str()) {
        Some("invalid") => ("invalid", "装了不生效"),
        Some("warn") => ("warn", "能用，但有毛病"),
        Some("ok") => ("ok", "正常生效"),
        _ => return None,
    };
    Some(QcInfo {
        cls,
        verdict,
        live: num("live"),
        file_count,
        content_files: file_count.saturating_sub(meta_files),
        checked_at: q.get("checkedAt").and_then(|x| x.as_u64()),
        issues,
    })
}

fn base_key(key: &str) -> String {
    let lower = key.to_ascii_lowercase();
    let stem = lower.strip_suffix(".vpk").unwrap_or(&lower);
    match stem.rfind("_v") {
        Some(i) if stem[i + 2..].chars().all(|c| c.is_ascii_digit()) && !stem[i + 2..].is_empty() => {
            format!("{}.vpk", &key[..i])
        }
        _ => key.to_owned(),
    }
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches('"').trim_matches('\'').to_owned()
}

/// `addoninfo.txt` 的极简 KeyValues 展开（够用于「表格」视图）。
fn kv_pairs(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        let mut parts = line.split('"');
        let _ = parts.next();
        let (Some(k), Some(_), Some(val)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if !k.is_empty() {
            out.push((k.to_owned(), unquote(val)));
        }
    }
    out
}

fn fmt_num(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

// ============================================================================
// 基础小部件（尺寸 / 字号 / 圆角 / 颜色全部照抄主线 CSS）
// ============================================================================

fn mini_btn(label: &str, ic: Option<&'static rune::Icon>, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    let mut b = row()
        .h(22.0)
        .px(7.0)
        .gap(4.0)
        .center_y()
        .radius(6.0)
        .border(1.0, tok::border())
        .fill(tok::panel2())
        .color(tok::text2())
        .hover_fill(tok::accent_soft())
        .hover_border(tok::accent_line())
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press);
    if let Some(i) = ic {
        b = b.child(icon(i, 11.0).color(tok::text2()));
    }
    b.child(
        text(label.to_owned())
            .font(TextStyle::new(10.5, 400.0))
            .color(tok::text2()),
    )
}

fn mini_btn_toggle(label: &str, on: bool, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    row()
        .h(22.0)
        .px(7.0)
        .gap(4.0)
        .center_y()
        .radius(6.0)
        .border(1.0, if on { tok::accent_line() } else { tok::border() })
        .fill(if on { tok::accent_soft() } else { tok::panel2() })
        .cursor(rune::Cursor::Pointer)
        .label(label.to_owned())
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(if on { tok::accent_text() } else { tok::text2() }),
        )
}

fn src_tag(label: &str) -> El {
    row()
        .h(14.4)
        .px(5.0)
        .center_y()
        .radius(999.0)
        .border(1.0, tok::border_strong())
        .child(
            text(label.to_owned())
                .font(TextStyle::new(9.5, 400.0).tracking(0.285))
                .color(tok::text3()),
        )
}

/// 主线 `.block h4` / `.block-head h4`
fn block_title(title: &str) -> El {
    text(title.to_owned())
        .font(TextStyle::new(11.0, 600.0).tracking(1.4))
        .color(tok::text3())
}

fn block_head(title: &str, tag: Option<&str>, right: Option<El>) -> El {
    let mut left = row().gap(4.0).center_y().child(block_title(title));
    if let Some(t) = tag {
        left = left.child(src_tag(t));
    }
    let mut r = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .mb(8.0)
        .child(left)
        .child(row().grow(1.0).min_w(0.0));
    if let Some(rt) = right {
        r = r.child(rt);
    }
    r
}

fn block(title: &str, tag: Option<&str>, right: Option<El>, body: El) -> El {
    col()
        .w_full()
        .mt(18.0)
        .child(block_head(title, tag, right))
        .child(body)
}

fn chip_text(label: &str, kind: &str) -> El {
    let (fg, _, _) = match kind {
        "on" => (tok::ok_text(), tok::ok_soft(), tok::ok_line()),
        "info" => (tok::info_text(), tok::info_soft(), tok::info_line()),
        "danger" => (tok::danger_text(), tok::danger_soft(), tok::danger_line()),
        _ => (tok::text2(), tok::fill(), tok::border()),
    };
    row()
        .h(22.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(999.0)
        .fill(match kind {
            "on" => tok::ok_soft(),
            "info" => tok::info_soft(),
            "danger" => tok::danger_soft(),
            _ => tok::fill(),
        })
        .border(
            1.0,
            match kind {
                "on" => tok::ok_line(),
                "info" => tok::info_line(),
                "danger" => tok::danger_line(),
                _ => tok::border(),
            },
        )
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0).tracking(0.2))
                .color(fg),
        )
}

fn state_chip(enabled: bool) -> El {
    let fg = if enabled { tok::ok_text() } else { tok::text2() };
    row()
        .h(22.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(999.0)
        .fill(if enabled { tok::ok_soft() } else { tok::fill() })
        .border(1.0, if enabled { tok::ok_line() } else { tok::border() })
        .child(el().size(5.0, 5.0).radius(3.0).fill(fg))
        .child(
            text(if enabled { "已启用" } else { "已禁用" }.to_owned())
                .font(TextStyle::new(11.5, 400.0).tracking(0.2))
                .color(fg),
        )
}

fn icon_chip(ic: &'static rune::Icon, label: &str, kind: &str) -> El {
    let fg = match kind {
        "on" => tok::ok_text(),
        "info" => tok::info_text(),
        "danger" => tok::danger_text(),
        _ => tok::text2(),
    };
    row()
        .h(22.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(999.0)
        .fill(match kind {
            "on" => tok::ok_soft(),
            "info" => tok::info_soft(),
            "danger" => tok::danger_soft(),
            _ => tok::fill(),
        })
        .border(
            1.0,
            match kind {
                "on" => tok::ok_line(),
                "info" => tok::info_line(),
                "danger" => tok::danger_line(),
                _ => tok::border(),
            },
        )
        .child(icon(ic, 11.0).color(fg))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(11.5, 400.0).tracking(0.2))
                .color(fg),
        )
}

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

fn kv_text(v: &str) -> El {
    text(v.to_owned())
        .font(TextStyle::new(12.5, 400.0))
        .color(tok::text())
        .truncate()
}

fn stat_card(num: String, label: &str) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .px(9.0)
        .py(8.0)
        .gap(2.0)
        .radius(8.0)
        .fill(tok::fill_soft())
        .border(1.0, tok::border())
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

/// 主线 `.tags .tag`（带类别图标，方角小胶囊）
fn detail_tag(label: &str, danger: bool, content: bool) -> El {
    let ic: &'static rune::Icon = if danger {
        &X
    } else if content {
        tag_icon(label)
    } else {
        &TAG
    };
    row()
        .h(22.8)
        .px(7.0)
        .gap(4.0)
        .center_y()
        .radius(5.0)
        .fill(if danger { tok::danger_soft() } else { tok::fill() })
        .border(1.0, if danger { tok::danger_line() } else { tok::border() })
        .child(
            icon(ic, 10.0).color(if danger {
                tok::danger_text()
            } else {
                tok::text2()
            }),
        )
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

fn tag_icon(label: &str) -> &'static rune::Icon {
    if label.starts_with("地图") || label.starts_with("战役") {
        &MAP
    } else if label.contains("模型") {
        &MODEL
    } else if label.contains("音效") || label.contains("语音") || label.contains("音乐") {
        &AUDIO
    } else if label.contains("角色") {
        &USER
    } else if label.contains("喷漆") {
        &SPRAY
    } else if label.contains("贴图") {
        &IMAGE
    } else if label.contains("服务器") {
        &SERVERS
    } else {
        &PACKAGE
    }
}

// ============================================================================
// 简介：单段文本 + 裸链接 / descSegs，匹配主线 DescText.vue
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

fn desc_block(desc: &str, segs: &[data::DescSeg]) -> El {
    let trimmed = desc.trim();
    if trimmed.is_empty() {
        return text("这个 Mod 没有写简介。".to_owned())
            .font(TextStyle::new(12.5, 400.0).lh(21.875))
            .color(tok::text3());
    }
    // 主线 DescText 是一个 <p>（white-space: pre-wrap），段间不额外加 gap：
    // 把所有段按顺序拼成一个字符串，再给带 url 的段与裸链接上色/挂可点链接。
    let mut full = String::new();
    let mut styled: Vec<(usize, usize, String)> = Vec::new();
    if segs.is_empty() {
        full = trimmed.to_owned();
    } else {
        for seg in segs {
            let start = full.len();
            full.push_str(&seg.text);
            if let Some(url) = seg.url.as_deref().filter(|u| !u.is_empty()) {
                styled.push((start, full.len(), url.to_owned()));
            }
        }
        if full.trim().is_empty() {
            full = trimmed.to_owned();
        }
    }
    let mut links: Vec<LinkSeg> = Vec::new();
    for (s, e, url) in styled {
        links.push(LinkSeg {
            start: s,
            end: e,
            url,
        });
    }
    if links.is_empty() {
        // 无显式分段（接口原文 / 老缓存）：逐行识别裸链接
        let mut offset = 0usize;
        for line in full.split_inclusive('\n') {
            for l in find_links(line) {
                links.push(LinkSeg {
                    start: offset + l.start,
                    end: offset + l.end,
                    url: l.url,
                });
            }
            offset += line.len();
        }
    }
    let mut t = text(full)
        .font(TextStyle::new(12.5, 400.0).lh(21.875))
        .color(tok::text2())
        .wrap();
    if !links.is_empty() {
        let spans: Vec<Span> = links
            .iter()
            .map(|l| Span::new(l.start, l.end).color(tok::accent()))
            .collect();
        t = t.spans(spans);
        for l in &links {
            t = t.link(Link::new(l.start..l.end, l.url.clone()));
        }
        t = t.on_link(|_s: &mut App, url: &str, tx: &mut Tx| {
            let _ = tx.open_url(url);
        });
    }
    col().w_full().max_h(260.0).scroll(ScrollSpec { stick_bottom: false }).child(t)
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
// 各信息块
// ============================================================================

fn link_buttons(url: Option<&str>, ic: &'static rune::Icon, label: &'static str) -> El {
    let Some(url) = url else {
        return kv_text("—");
    };
    let u1 = url.to_owned();
    let u2 = url.to_owned();
    row()
        .gap(6.0)
        .center_y()
        .child(mini_btn("打开", Some(ic), move |_s, tx| {
            let _ = tx.open_url(&u1);
        }))
        .child(mini_btn("复制", None, move |s: &mut App, tx: &mut Tx| {
            tx.copy(u2.clone());
            s.toast_info(label);
        }))
}

/// 主线 `.kv`：两列网格，标签在上、值在下，只有一层卡
fn kv_block(s: &App, m: &ModItem, k: &Kit) -> El {
    let meta = mod_meta(&s.active_lib_root(), &m.key, &m.workshop_id);
    let ws_size = meta
        .as_ref()
        .and_then(|v| v.get("fileSize").and_then(|x| x.as_u64()))
        .filter(|v| *v > 0 && *v != m.size);
    let rating = meta
        .as_ref()
        .and_then(|v| v.get("rating").and_then(|x| x.as_u64()))
        .filter(|v| *v > 0);
    let rating_count = meta
        .as_ref()
        .and_then(|v| v.get("ratingCount").and_then(|x| x.as_u64()))
        .filter(|v| *v > 0);
    let source = if m.is_workshop || !m.workshop_id.is_empty() {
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
    let updated = m
        .workshop_updated
        .map(|t| data::format_relative(Some(t)))
        .unwrap_or_default();
    let author = if m.author.trim().is_empty() {
        "未知".to_owned()
    } else {
        let raw = m.author.trim();
        if raw.len() == 17 && raw.chars().all(|c| c.is_ascii_digit()) {
            format!("SteamID {raw}")
        } else {
            raw.to_owned()
        }
    };
    let workshop_file = m
        .filename
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or("—");

    let mut cells: Vec<El> = Vec::new();
    cells.push(kv_cell("作者", kv_text(&author)));
    let size_val = row()
        .gap(6.0)
        .center_y()
        .child(kv_text(&fmt_size(m.size)))
        .child(
            ws_size
                .map(|sz| {
                    text(format!("工坊 {}", fmt_size(sz)))
                        .font(TextStyle::new(10.5, 400.0))
                        .color(tok::text3())
                        .truncate()
                })
                .unwrap_or_else(|| el()),
        );
    cells.push(kv_cell("体积", size_val));
    cells.push(kv_cell(
        "安装时间",
        kv_text(&m.modified_at.map(data::format_date).unwrap_or_default()),
    ));
    if let Some(pub_at) = m.published_at {
        cells.push(kv_cell("发表时间", kv_text(&data::format_date(pub_at))));
    }
    let rating_val = if let Some(r) = rating {
        let mut rr = row()
            .gap(6.0)
            .center_y()
            .child(
                text(format!("★ {:.1}", r as f32))
                    .font(TextStyle::new(12.5, 500.0))
                    .color(tok::warn_text()),
            );
        if let Some(cnt) = rating_count {
            rr = rr.child(
                text(format!("{} 条评价", fmt_num(cnt)))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3()),
            );
        }
        rr
    } else {
        kv_text("—")
    };
    cells.push(kv_cell("评分", rating_val));
    cells.push(kv_cell("来源", kv_text(&source)));
    if !updated.is_empty() {
        cells.push(kv_cell("工坊更新", kv_text(&updated)));
    }
    if m.filename.is_some() {
        cells.push(kv_cell("工坊文件", kv_text(workshop_file)));
    }
    if m.file_url.is_some() {
        cells.push(kv_cell(
            "内容直链",
            link_buttons(m.file_url.as_deref(), &EXTERNAL, "已复制链接"),
        ));
    }
    if m.preview_url.is_some() {
        cells.push(kv_cell(
            "预览图",
            link_buttons(m.preview_url.as_deref(), &IMAGE, "已复制链接"),
        ));
    }
    // CSS grid 两列：每个 cell 各占一列，奇数个时最后一项自然落到左列
    let mut rows = col().w_full().gap(12.0);
    for pair in cells.chunks(2) {
        let mut r = row().w_full().gap(14.0).items_start();
        for c in pair {
            r = r.child(col().grow(1.0).min_w(0.0).child(c.clone()));
        }
        if pair.len() == 1 {
            r = r.child(col().grow(1.0).min_w(0.0));
        }
        rows = rows.child(r);
    }
    let _ = k;
    col()
        .w_full()
        .px(14.0)
        .py(14.0)
        .radius(10.0)
        .fill(tok::fill_soft())
        .border(1.0, tok::border())
        .child(rows)
}

fn deps_block(s: &App, m: &ModItem) -> Option<El> {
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
    let mut list = col().w_full().gap(6.0);
    for d in &m.deps {
        let local = local_of(&d.id);
        let title = if d.title.trim().is_empty() {
            format!("工坊物品 {}", d.id)
        } else {
            d.title.clone()
        };
        let mut r = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .px(8.0)
            .py(6.0)
            .radius(7.0)
            .fill(tok::fill())
            .border(1.0, tok::border())
            .child(
                row()
                    .size(30.0, 30.0)
                    .center()
                    .radius(5.0)
                    .fill(tok::panel2())
                    .child(icon(&WORKSHOP, 13.0).color(tok::text3())),
            )
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        text(title)
                            .font(TextStyle::new(12.0, 400.0))
                            .color(tok::text())
                            .truncate(),
                    )
                    .child(
                        text(format!("#{}", d.id))
                            .font(TextStyle::new(10.0, 400.0).mono())
                            .color(tok::text3()),
                    ),
            );
        r = r.child(chip_text(
            if local.is_some() { "已下载" } else { "未下载" },
            if local.is_some() { "on" } else { "warn" },
        ));
        match local {
            Some(li) => {
                r = r.child(mini_btn("查看", Some(&EXTERNAL), move |s: &mut App, _tx: &mut Tx| {
                    s.selected = Some(li);
                    s.detail_lightbox = false;
                }));
            }
            None => {
                let id = d.id.clone();
                let title2 = d.title.clone();
                r = r.child(mini_btn("下载", Some(&DOWNLOAD), move |s: &mut App, _tx: &mut Tx| {
                    s.start_mod_update(&id);
                    s.toast_info(&format!("已加入下载：{}", title2));
                }));
            }
        }
        list = list.child(r);
    }
    let mut b = col().w_full().gap(0.0);
    b = b.child(block_head(
        "前置依赖",
        Some(&format!("{downloaded}/{total} 已下载")),
        None,
    ));
    b = b.child(list);
    if downloaded < total {
        b = b.child(
            text("前置未全部下载时，当前 MOD 可能不会生效。".to_owned())
                .font(TextStyle::new(11.0, 400.0))
                .color(tok::warn_text())
                .mt(6.0),
        );
    }
    Some(b)
}

fn tags_block(m: &ModItem, content_source: bool, invalid: bool) -> El {
    let mut cells: Vec<El> = Vec::new();
    if invalid {
        cells.push(detail_tag("无效", true, false));
    }
    if content_source {
        for t in &m.content_tags {
            cells.push(detail_tag(t, false, true));
        }
    } else {
        for t in m.tags.iter().take(24) {
            cells.push(detail_tag(&crate::tags::workshop_tag_label(t), false, false));
        }
    }
    let body = if cells.is_empty() {
        text("无标签".to_owned())
            .font(TextStyle::new(11.0, 400.0))
            .color(tok::text3())
    } else {
        row().w_full().flex_wrap().gap(6.0).children(cells)
    };
    // 主线标签块没有 src-tag
    block("标签", None, None, body)
}

fn workshop_stats_block(m: &ModItem) -> Option<El> {
    if !m.is_workshop && m.workshop_id.is_empty() {
        return None;
    }
    let nums = [
        m.subscriptions,
        m.favorited,
        m.views,
        m.lifetime_subscriptions,
        m.lifetime_favorited,
    ];
    if nums.iter().all(|v| v.is_none()) {
        return None;
    }
    let num = |v: Option<u64>| v.map(fmt_num).unwrap_or_else(|| "—".to_owned());
    let labels = [
        "当前订阅者",
        "当前收藏",
        "不重复访客",
        "订阅总计",
        "收藏总计",
    ];
    let mut row1 = row().w_full().gap(7.0);
    for i in 0..3 {
        row1 = row1.child(stat_card(num(nums[i]), labels[i]));
    }
    let mut row2 = row().w_full().gap(7.0);
    for i in 3..5 {
        row2 = row2.child(stat_card(num(nums[i]), labels[i]));
    }
    row2 = row2.child(el().grow(1.0).min_w(0.0));
    let body = col().w_full().gap(7.0).child(row1).child(row2);
    Some(block("工坊数据", Some("meta.json"), None, body))
}

/// 多版本：同名 VPK 的其它份（主线 `.ver-list`）
fn versions_block(s: &App, m: &ModItem, idx: usize) -> Option<El> {
    let base = base_key(&m.key);
    let mut siblings: Vec<(usize, &ModItem)> = s
        .mods
        .iter()
        .enumerate()
        .filter(|(_, x)| !x.archived && base_key(&x.key) == base)
        .collect();
    if siblings.len() < 2 {
        return None;
    }
    siblings.sort_by(|a, b| {
        let av = version_no(&a.1.key);
        let bv = version_no(&b.1.key);
        match (av, bv) {
            (None, Some(_)) => std::cmp::Ordering::Less,
            (Some(_), None) => std::cmp::Ordering::Greater,
            _ => (b.1.modified_at.unwrap_or(0)).cmp(&a.1.modified_at.unwrap_or(0)),
        }
    });
    let mut seen = std::collections::HashSet::new();
    siblings.retain(|(_, x)| seen.insert(x.key.to_ascii_lowercase()));
    if siblings.len() < 2 {
        return None;
    }
    let mut list = col().w_full().gap(2.0).mt(2.0);
    for (n, (si_ref, item)) in siblings.iter().enumerate() {
        let si = *si_ref;
        let cur = si == idx;
        let picked = item.key.eq_ignore_ascii_case(&m.key);
        let mut r = row()
            .w_full()
            .gap(6.0)
            .px(8.0)
            .py(5.0)
            .radius(6.0)
            .fill(if picked { tok::accent_soft() } else { tok::panel() })
            .hover_fill(if picked { tok::accent_soft() } else { tok::hover() })
            .cursor(rune::Cursor::Pointer)
            .label(format!("选择版本 {}", item.key))
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.selected = Some(si);
            });
        r = r.child(ver_tag(if n == 0 { "最新" } else { "旧版" }, n == 0))
            .child(
                text(item.key.clone())
                    .font(TextStyle::new(11.5, 400.0).mono())
                    .color(if cur || picked { tok::text() } else { tok::text3() })
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                text(fmt_size(item.size))
                    .font(TextStyle::new(11.5, 400.0))
                    .color(if cur { tok::text3() } else { tok::text3() })
                    .w(50.0),
            )
            .child(
                text(
                    item.modified_at
                        .map(data::format_date)
                        .unwrap_or_default()
                        .get(5..)
                        .unwrap_or("")
                        .to_owned(),
                )
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text3())
                .w(58.0),
            )
            .child(
                row()
                    .size(16.0, 16.0)
                    .center()
                    .radius(999.0)
                    .border(1.0, if picked { tok::accent_line() } else { tok::border() })
                    .fill(if picked { tok::accent_soft() } else { tok::panel2() })
                    .child(
                        el().size(8.0, 8.0).radius(999.0).fill(if picked {
                            tok::accent_text()
                        } else {
                            Color::TRANSPARENT
                        }),
                    ),
            )
            .child(
                row()
                    .h(18.0)
                    .w(74.0)
                    .center()
                    .radius(5.0)
                    .border(1.0, tok::border())
                    .fill(tok::panel2())
                    .child(
                        text(
                            item.sha1
                                .as_deref()
                                .map(|s| format!("{}…", s.chars().take(10).collect::<String>()))
                                .unwrap_or_else(|| "未计算".to_owned()),
                        )
                        .font(TextStyle::new(10.5, 400.0).mono())
                        .color(tok::text3()),
                    ),
            );
        list = list.child(r);
    }
    let note = text(
        "列表里只留当前版本这一行，旧版改名成 <id>_v1.vpk 存在库里。圆点选中的那一份就是启用时推给游戏的版本。".to_owned(),
    )
    .font(TextStyle::new(11.0, 400.0).lh(18.7))
    .color(tok::text3())
    .mt(8.0)
    .wrap();
    let body = col().w_full().child(list).child(note);
    Some(block(
        "多版本",
        None,
        Some(chip_text(&format!("{} 份", siblings.len()), "")),
        body,
    ))
}

fn version_no(key: &str) -> Option<u32> {
    let stem = key.strip_suffix(".vpk").unwrap_or(key);
    let i = stem.rfind("_v")?;
    stem[i + 2..].parse().ok()
}

fn ver_tag(label: &str, cur: bool) -> El {
    row()
        .h(if cur { 18.0 } else { 17.0 })
        .px(4.0)
        .center()
        .radius(4.0)
        .border(1.0, if cur { tok::ok_line() } else { Color::TRANSPARENT })
        .fill(if cur { tok::ok_soft() } else { tok::fill_soft() })
        .child(
            text(label.to_owned())
                .font(TextStyle::new(if cur { 10.5 } else { 9.5 }, if cur { 600.0 } else { 400.0 }))
                .color(if cur { tok::ok_text() } else { tok::text3() }),
        )
}

fn unpack_block(s: &App, m: &ModItem) -> El {
    let state = s
        .detail_unpack
        .as_ref()
        .filter(|(k2, sz, _)| k2 == &m.key && *sz == m.size)
        .map(|(_, _, u)| u);
    let live = state.and_then(|u| u.as_ref());
    let stored_analysis = live.and_then(|u| u.analysis.as_ref());
    let right = Some(mini_btn(
        if stored_analysis.is_some() { "重新分析" } else { "立即分析" },
        Some(&PACKAGE),
        move |_s: &mut App, _tx: &mut Tx| {},
    ));
    let mut body = col().w_full().gap(0.0);
    if let Some(u) = live {
        // 主线优先显示 meta.json 里存好的分析（含原始 topDirs 与分析时间），
        // 没有基线时才退回现场读 VPK 目录树的结果。
        let (n_files, n_bytes, n_stored, dirs, analyzed_at) = match stored_analysis {
            Some(a) => (
                a.files,
                a.total_bytes,
                a.stored_bytes,
                a.dirs.as_slice(),
                a.analyzed_at.map(|t| data::format_relative(Some(t))),
            ),
            None => (
                u.files,
                u.total_bytes,
                u.stored_bytes,
                u.dirs.as_slice(),
                Some("刚刚".to_owned()),
            ),
        };
        let mut stats = row().w_full().gap(7.0);
        stats = stats
            .child(stat_card(fmt_num(n_files as u64), "内含文件"))
            .child(stat_card(fmt_size(n_bytes), "解包后体积"));
        body = body.child(stats);
        let max_bytes = dirs.iter().map(|d| d.bytes).max().unwrap_or(1).max(1);
        if !dirs.is_empty() {
            let mut dcol = col().w_full().gap(6.0).mt(10.0);
            for d in dirs.iter().take(6) {
                let pct = ((d.bytes as f32 / max_bytes as f32) * 100.0).max(4.0);
                let (g1, g2) = theme::accent_grad(&theme::cur());
                dcol = dcol.child(
                    row()
                        .w_full()
                        .h(15.0)
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(d.dir.clone())
                                .font(TextStyle::new(10.5, 400.0))
                                .color(tok::text2())
                                .w(92.0)
                                .truncate(),
                        )
                        .child(
                            row()
                                .grow(1.0)
                                .min_w(0.0)
                                .h(5.0)
                                .radius(999.0)
                                .fill(tok::fill())
                                .child(
                                    row()
                                        .h(5.0)
                                        .w_frac((pct / 100.0).min(1.0))
                                        .radius(999.0)
                                        .gradient(g1, g2),
                                ),
                        )
                        .child(
                            text(format!("{} 个 · {}", d.files, fmt_size(d.bytes)))
                                .font(TextStyle::new(10.0, 400.0))
                                .color(tok::text3())
                                .truncate(),
                        ),
                );
            }
            body = body.child(dcol);
        }
        let mut note = row().w_full().gap(6.0).center_y().mt(10.0);
        if n_stored > 0 {
            let ratio = n_bytes as f32 / n_stored as f32;
            if ratio > 1.02 {
                note = note.child(
                    row()
                        .h(15.0)
                        .px(6.0)
                        .center_y()
                        .radius(4.0)
                        .border(1.0, tok::border())
                        .fill(tok::fill())
                        .child(
                            text(format!("压缩比 {:.2}×", ratio))
                                .font(TextStyle::new(10.5, 400.0))
                                .color(tok::text2()),
                        ),
                );
            }
        }
        note = note.child(
            text(format!("分析于 {}", analyzed_at.unwrap_or_else(|| "刚刚".to_owned())))
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::text3()),
        );
        body = body.child(note);
    } else {
        body = body.child(
            text("正在读取 VPK 目录树…".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text3()),
        );
    }
    block("拆包分析", Some("meta.json"), right, body)
}

/// 主线 `.qc-entry`：单行质检入口，明细在 QcDialog
/// 主线 `.qc-block > .qc-entry`：结论标题 + 统计副文案 + 「查看明细」，独立成块
fn qc_entry(root: &Path, m: &ModItem) -> El {
    let qc = qc_info(root, m);
    let (cls, title, sub) = match &qc {
        Some(q) => (
            q.cls,
            match q.cls {
                "ok" => "质检通过 · 无冲突",
                "warn" => "质检提醒 · 能用但有毛病",
                _ => "质检不通过 · 装了不生效",
            }
            .to_owned(),
            format!(
                "已核对 {} 个条目，{} 个会被游戏读取 · {}",
                fmt_num(q.file_count),
                fmt_num(q.live),
                q.checked_at
                    .map(|t| data::format_relative(Some(t)))
                    .unwrap_or_default()
            ),
        ),
        None => (
            "none",
            "尚未质检".to_owned(),
            "点开看明细，确认这个包会不会生效".to_owned(),
        ),
    };
    let (bg, bd, fg) = match cls {
        "ok" => (tok::ok_soft(), tok::ok_line(), tok::ok_text()),
        "warn" => (tok::warn_soft(), tok::warn_line(), tok::warn_text()),
        "invalid" => (tok::danger_soft(), tok::danger_line(), tok::danger_text()),
        _ => (tok::fill_soft(), tok::border(), tok::text2()),
    };
    col()
        .w_full()
        .mt(14.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .px(10.0)
                .py(9.0)
                .radius(12.0)
                .fill(bg)
                .border(1.0, bd)
                .center_y()
                .cursor(rune::Cursor::Pointer)
                .label("查看质检明细")
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    if !s.detail_qc_open {
                        s.qc_ui.reset();
                    }
                    s.detail_qc_open = true;
                    // 顺带解析这个 MOD 的武器改动（有武器改动时质检弹窗会多出「武器」页签）
                    crate::views::qc_weapon::ensure_report(s);
                })
                .child(
                    row()
                        .size(32.0, 32.0)
                        .center()
                        .radius(999.0)
                        .fill(tok::panel())
                        .child(icon(&SHIELD, 16.0).color(fg)),
                )
                .child(
                    col()
                        .gap(1.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text(title)
                                .font(TextStyle::new(13.0, 700.0))
                                .color(fg)
                                .truncate(),
                        )
                        .child(
                            text(sub)
                                .font(TextStyle::new(11.0, 400.0))
                                .color(tok::text3())
                                .truncate(),
                        ),
                )
                .child(
                    row()
                        .h(26.0)
                        .px(8.0)
                        .gap(2.0)
                        .center_y()
                        .radius(8.0)
                        .fill(tok::panel())
                        .border(1.0, tok::border())
                        .child(
                            text("查看明细".to_owned())
                                .font(TextStyle::new(11.5, 400.0))
                                .color(tok::text2()),
                        )
                        .child(icon(&CHEVRON_RIGHT, 12.0).color(tok::text2())),
                ),
        )
}

// ============================================================================
// 地图信息（对齐主线 ModDetailDrawer.vue 的 mapInfo 区块）
// ============================================================================

const MODE_LABELS: [(&str, &str); 6] = [
    ("coop", "战役"),
    ("versus", "对抗"),
    ("survival", "生存"),
    ("scavenge", "清道夫"),
    ("realism", "写实"),
    ("versus_survival", "对抗生存"),
];

fn mode_label(key: &str) -> String {
    MODE_LABELS
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| (*v).to_owned())
        .unwrap_or_else(|| key.to_owned())
}

fn map_choice_key(c: &crate::mapinfo::MapCampaign, i: usize) -> String {
    if !c.file.is_empty() {
        c.file.clone()
    } else if !c.name.is_empty() {
        c.name.clone()
    } else if !c.title.is_empty() {
        c.title.clone()
    } else {
        format!("campaign-{i}")
    }
}

fn map_default_mode(c: &crate::mapinfo::MapCampaign) -> &str {
    c.modes
        .iter()
        .find(|m| m.key.eq_ignore_ascii_case("coop"))
        .or_else(|| c.modes.first())
        .map(|m| m.key.as_str())
        .unwrap_or("")
}

fn map_selected_mode(s: &App, c: &crate::mapinfo::MapCampaign, i: usize) -> String {
    s.detail_map_modes
        .get(&map_choice_key(c, i))
        .cloned()
        .unwrap_or_else(|| map_default_mode(c).to_owned())
}

fn map_build_cmd(s: &App, c: &crate::mapinfo::MapCampaign, i: usize, map: Option<&str>) -> String {
    let mode = map_selected_mode(s, c, i);
    let m = map.or(c.start_map.as_deref()).unwrap_or("");
    if mode.is_empty() {
        format!("map {m}")
    } else {
        format!("map {m} {mode}")
    }
}

fn map_info_block(s: &App, m: &ModItem) -> Option<El> {
    let info = s
        .detail_unpack
        .as_ref()
        .filter(|(k, sz, _)| k == &m.key && *sz == m.size)
        .and_then(|(_, _, u)| u.as_ref())
        .and_then(|u| u.map_info.as_ref())?;
    let tag = if info.has_mission {
        "missions/*.txt"
    } else {
        "maps/*.bsp"
    };
    let mut campaigns = col().gap(12.0);
    for (ci, c) in info.campaigns.iter().enumerate() {
        let mut cc = col().gap(0.0);
        if ci > 0 {
            cc = cc.pt(12.0).border_sides([1.0, 0.0, 0.0, 0.0], tok::border());
        }
        let head_name = if !c.title.is_empty() {
            &c.title
        } else {
            &c.name
        };
        if !head_name.is_empty() {
            cc = cc.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        text(head_name.clone())
                            .font(TextStyle::new(12.5, 600.0))
                            .color(tok::text())
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(chip_text(&format!("{} 关", c.chapters.len()), "")),
            );
        }
        if let Some(start) = c.start_map.as_deref() {
            let cmd = map_build_cmd(s, c, ci, Some(start));
            let cmd_copy = cmd.clone();
            cc = cc.mt(9.0).child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .px(9.0)
                    .py(5.0)
                    .radius(8.0)
                    .fill(tok::fill_soft())
                    .border(1.0, tok::border())
                    .child(
                        text("建图代码".to_owned())
                            .font(TextStyle::new(10.5, 400.0))
                            .color(tok::text3()),
                    )
                    .child(
                        text(cmd)
                            .font(TextStyle::new(11.5, 400.0).mono())
                            .color(tok::text())
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        row()
                            .h(22.0)
                            .px(7.0)
                            .gap(3.0)
                            .center_y()
                            .radius(6.0)
                            .fill(tok::panel())
                            .border(1.0, tok::border())
                            .cursor(rune::Cursor::Pointer)
                            .label("复制建图代码")
                            .on_press(move |s: &mut App, tx: &mut Tx| {
                                tx.copy(cmd_copy.clone());
                                s.toast_info(format!("已复制建图代码 {cmd_copy}"));
                            })
                            .child(icon(&COPY, 11.0).color(tok::text2()))
                            .child(
                                text("复制".to_owned())
                                    .font(TextStyle::new(10.5, 400.0))
                                    .color(tok::text2()),
                            ),
                    ),
            );
        }
        if !c.modes.is_empty() {
            let mut modes_row = row().w_full().gap(6.0).mt(9.0).flex_wrap().center_y().child(
                text("支持模式".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3()),
            );
            let cur = map_selected_mode(s, c, ci);
            for mm in &c.modes {
                let key = mm.key.clone();
                let label = mode_label(&key);
                let on = cur == key;
                let ckey = map_choice_key(c, ci);
                modes_row = modes_row.child(
                    row()
                        .h(22.0)
                        .px(8.0)
                        .center_y()
                        .radius(999.0)
                        .fill(if on { tok::accent_soft() } else { tok::fill() })
                        .border(1.0, if on { tok::accent() } else { tok::border() })
                        .cursor(rune::Cursor::Pointer)
                        .label(format!("{} · {} 关", label, mm.chapters))
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            s.detail_map_modes.insert(ckey.clone(), key.clone());
                        })
                        .child(
                            text(label)
                                .font(TextStyle::new(11.0, if on { 600.0 } else { 400.0 }))
                                .color(if on { tok::accent_text() } else { tok::text2() }),
                        ),
                );
            }
            cc = cc.child(modes_row);
        } else {
            cc = cc.mt(8.0).child(
                text("包里没有战役文件，支持的模式只能进游戏里看；下面是从 maps/ 里找到的地图。".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3())
                    .wrap(),
            );
        }
        let mut chapters = col().w_full().gap(1.0).mt(8.0);
        for ch in &c.chapters {
            let cmd = map_build_cmd(s, c, ci, Some(&ch.map));
            chapters = chapters.child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .px(8.0)
                    .py(5.0)
                    .radius(7.0)
                    .hover_fill(tok::fill_soft())
                    .cursor(rune::Cursor::Pointer)
                    .label(format!("复制建图代码 {cmd}"))
                    .on_press(move |s: &mut App, tx: &mut Tx| {
                        tx.copy(cmd.clone());
                        s.toast_info(format!("已复制建图代码 {cmd}"));
                    })
                    .child(
                        text(ch.index.to_string())
                            .font(TextStyle::new(10.5, 400.0).mono())
                            .color(tok::text3()),
                    )
                    .child(
                        text(if ch.title.is_empty() {
                            ch.map.clone()
                        } else {
                            ch.title.clone()
                        })
                        .font(TextStyle::new(11.5, 400.0))
                        .color(if ch.in_vpk { tok::text() } else { tok::text3() })
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        text(ch.map.clone())
                            .font(TextStyle::new(10.5, 400.0).mono())
                            .color(tok::text3())
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(icon(&COPY, 11.0).color(tok::text3())),
            );
        }
        cc = cc.child(chapters);
        let missing = c.chapters.iter().filter(|ch| !ch.in_vpk).count();
        if missing > 0 {
            cc = cc.mt(8.0).child(
                text(format!(
                    "有 {missing} 关的 bsp 不在这个包里——合集按分卷下载时，这部分在别的 VPK 里。"
                ))
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::text3())
                .wrap(),
            );
        }
        campaigns = campaigns.child(cc);
    }
    Some(block("地图信息", Some(tag), None, campaigns))
}

/// 主线 `.fingerprint` + 右上「重算 sha1」
fn sha_block(m: &ModItem) -> El {
    let right = Some(mini_btn("重算 sha1", Some(&REFRESH), move |_s: &mut App, _tx: &mut Tx| {}));
    let sha = m.sha1.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let mut head = row().w_full().gap(10.0).center_y();
    if let Some(s) = sha {
        let copy = s.to_owned();
        head = head.child(
            text(s.to_owned())
                .font(TextStyle::new(12.5, 400.0).lh(19.375).tracking(-0.2).mono())
                .color(tok::text())
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
        head = head.child(mini_btn("复制", Some(&COPY), move |s: &mut App, tx: &mut Tx| {
            tx.copy(copy.clone());
            s.toast_info("已复制 sha1");
        }));
    } else {
        head = head.child(
            text("未计算".to_owned())
                .font(TextStyle::new(12.5, 400.0).lh(19.375).mono())
                .color(tok::text()),
        );
    }
    let body = col()
        .w_full()
        .px(14.0)
        .py(12.0)
        .radius(10.0)
        .fill(tok::fill_soft())
        .border(1.0, tok::border())
        .child(head)
        .child(
            text(if sha.is_some() { "校验通过" } else { "未计算" }.to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text3())
                .mt(6.0),
        );
    block("文件指纹", Some("meta.json"), right, body)
}

/// 附加信息：addoninfo.txt 的原文 / JSON / 表格（主线 `.field-list`）
fn addoninfo_block(s: &App, raw: Option<&str>) -> Option<El> {
    let raw = raw?;
    let view = s.detail_addon_view;
    let mut sw = row().gap(4.0).center_y();
    for (i, name) in ["原文", "JSON", "表格"].iter().enumerate() {
        let on = view == i;
        sw = sw.child(mini_btn_toggle(name, on, move |s: &mut App, _tx: &mut Tx| {
            s.detail_addon_view = i;
        }));
    }
    sw = sw.child(mini_btn("复制", Some(&FILE), {
        let text = raw.to_owned();
        move |s: &mut App, tx: &mut Tx| {
            tx.copy(text.clone());
            s.toast_info("已复制 addoninfo.txt 原文");
        }
    }));
    let body = if view == 0 {
        json_pre(raw)
    } else if view == 1 {
        let pairs = kv_pairs(raw);
        let j = serde_json::to_string_pretty(&pairs).unwrap_or_default();
        json_pre(&j)
    } else {
        field_list(&kv_pairs(raw))
    };
    Some(block("附加信息", Some("addoninfo.txt"), Some(sw), body))
}

/// 完整信息：meta.json 表格 / JSON（主线 `.field-list`）
fn meta_block(s: &App, meta: Option<&serde_json::Value>, raw: Option<&str>) -> El {
    let view = s.detail_field_view;
    let mut sw = row().gap(4.0).center_y();
    for (i, name) in ["表格", "JSON"].iter().enumerate() {
        sw = sw.child(mini_btn_toggle(name, view == i, move |s: &mut App, _tx: &mut Tx| {
            s.detail_field_view = i;
        }));
    }
    let copy = raw.unwrap_or("").to_owned();
    sw = sw.child(mini_btn("复制", Some(&FILE), move |s: &mut App, tx: &mut Tx| {
        tx.copy(copy.clone());
        s.toast_info("已复制 meta.json 原文");
    }));
    let body = if let Some(v) = meta {
        if view == 1 {
            let j = serde_json::to_string_pretty(v).unwrap_or_default();
            json_pre(&j)
        } else {
            let mut pairs = Vec::new();
            if let Some(obj) = v.as_object() {
                for (k, val) in obj {
                    let text = meta_value(k, val);
                    if let Some(t) = text {
                        pairs.push((k.clone(), t));
                    }
                }
            }
            field_list(&pairs)
        }
    } else {
        text("这个 MOD 没有自己的 meta.json。".to_owned())
            .font(TextStyle::new(11.5, 400.0))
            .color(tok::text3())
    };
    block("完整信息", Some("meta.json"), Some(sw), body)
}

fn meta_value(key: &str, v: &serde_json::Value) -> Option<String> {
    if v.is_null() {
        return None;
    }
    if let Some(n) = v.as_u64() {
        if key.ends_with("At") || key.ends_with("updated") || key.ends_with("mtime") {
            return Some(if n > 0 { data::format_date(n) } else { "—".to_owned() });
        }
        if key.ends_with("Size") || key.ends_with("Bytes") {
            return Some(fmt_size(n));
        }
        return Some(fmt_num(n));
    }
    if let Some(b) = v.as_bool() {
        return Some(if b { "是" } else { "否" }.to_owned());
    }
    if let Some(arr) = v.as_array() {
        if arr.is_empty() {
            return Some("空".to_owned());
        }
        if key == "files" {
            return Some(format!("{} 条路径", fmt_num(arr.len() as u64)));
        }
        return Some(format!("{} 项", fmt_num(arr.len() as u64)));
    }
    if let Some(s) = v.as_str() {
        let t = s.trim();
        if t.is_empty() {
            return None;
        }
        if key == "desc" && t.chars().count() > 80 {
            let head: String = t.chars().take(80).collect();
            return Some(format!("{}…（{} 字）", head, t.chars().count()));
        }
        return Some(t.to_owned());
    }
    Some(v.to_string())
}

fn field_list(rows: &[(String, String)]) -> El {
    let mut list = col().w_full().gap(3.0);
    for (i, (k, v)) in rows.iter().enumerate() {
        list = list.child(
            row()
                .w_full()
                .gap(10.0)
                .px(6.0)
                .py(3.0)
                .radius(6.0)
                .fill(if i % 2 == 0 { tok::panel2() } else { Color::TRANSPARENT })
                .child(
                    text(k.clone())
                        .font(TextStyle::new(11.0, 400.0).mono())
                        .color(tok::text3())
                        .w(160.0)
                        .truncate(),
                )
                .child(
                    text(v.clone())
                        .font(TextStyle::new(11.5, 400.0))
                        .color(tok::text2())
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        );
    }
    list
}

fn json_pre(s: &str) -> El {
    text(s.to_owned())
        .font(TextStyle::new(11.0, 400.0).mono().lh(17.6))
        .color(tok::text2())
        .wrap()
}

// ============================================================================
// 抽屉正文
// ============================================================================

/// 右侧抽屉 + 遮罩
pub fn detail_drawer(s: &App, k: &Kit) -> Option<El> {
    let idx = s.selected?;
    let m = s.mods.get(idx)?;
    let c = &k.c;
    let root = s.active_lib_root();
    let (scrim_t, scrim_a, panel_t, panel_a) = drawer_motion(s);
    let meta = mod_meta(&root, &m.key, &m.workshop_id);
    let meta_raw = std::fs::read_to_string(
        [&m.workshop_id, Path::new(&m.key).file_stem().and_then(|x| x.to_str()).unwrap_or("")]
            .into_iter()
            .filter(|d| !d.is_empty())
            .map(|d| root.join(d).join("meta.json"))
            .find(|p| p.exists())
            .unwrap_or_default(),
    )
    .ok();

    // ---- 封面：16:9 通栏 ----
    let img = s
        .store
        .lock()
        .ok()
        .and_then(|mut st| st.thumb(&m.key, m.cover.as_deref(), 900.0));
    let has_img = img.is_some();
    let mut hero = el()
        .w_full()
        .h(252.0)
        .fill(c.layer_02)
        .border_sides([0.0, 0.0, 1.0, 0.0], tok::border());
    if let Some(im) = img {
        hero = hero
            .pixels_fit(im.pixels(), crate::theme::cover_fit(s.set_fit[3]))
            .cursor(rune::Cursor::ZoomIn)
            .label("点击查看大图")
            .on_press(|s: &mut App, _tx: &mut Tx| s.detail_lightbox = true);
    } else {
        hero = hero
            .center()
            .child(icon(&PACKAGE, 46.0).color(tok::text3()));
    }
    if m.is_workshop || !m.workshop_id.is_empty() {
        hero = hero.child(
            row()
                .pin(Some(10.0), Some(10.0), None, None)
                .h(18.4)
                .px(7.0)
                .center_y()
                .radius(5.0)
                .fill(hx("#1a3458c2"))
                .border(1.0, hx("#78aee680"))
                .child(
                    text("创意工坊".to_owned())
                        .font(TextStyle::new(10.0, 400.0).tracking(0.8))
                        .color(hx("#cfe3ff")),
                ),
        );
    }

    // ---- 标题行 ----
    let t_copy = m.title.clone();
    let title_row = row()
        .w_full()
        .gap(7.0)
        .items_start()
        .child(
            text(m.title.clone())
                .font(TextStyle::new(17.0, 650.0).lh(23.8))
                .color(tok::text())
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
        .children(if m.archive.is_none() {
            let checking_this = s.detail_checking.as_deref() == Some(m.key.as_str());
            vec![
                row()
                    .size(24.0, 24.0)
                    .mt(3.0)
                    .center()
                    .radius(6.0)
                    .border(1.0, tok::border())
                    .fill(tok::panel2())
                    .hover_fill(tok::accent_soft())
                    .cursor(rune::Cursor::Pointer)
                    .label("重命名")
                    .on_press(move |s: &mut App, _tx: &mut Tx| s.open_rename_mod(idx))
                    .child(icon(&PENCIL, 13.0).color(tok::text3())),
                row()
                    .h(24.0)
                    .mt(3.0)
                    .px(7.0)
                    .gap(4.0)
                    .center_y()
                    .radius(6.0)
                    .border(1.0, tok::border())
                    .fill(tok::panel2())
                    .hover_fill(tok::accent_soft())
                    .cursor(rune::Cursor::Pointer)
                    .label("校验")
                    .on_press(move |s: &mut App, _tx: &mut Tx| s.detail_verify(idx))
                    .child(icon(&REFRESH, 12.0).color(tok::text2()))
                    .child(
                        text(if checking_this { "校验中" } else { "校验" }.to_owned())
                            .font(TextStyle::new(12.0, 400.0))
                            .color(tok::text2()),
                    ),
            ]
        } else {
            Vec::new()
        });

    let mut content = col().w_full().px(18.0).pb(22.0).pt(16.0);
    content = content.child(title_row);
    if let Some(ct) = &m.custom_title {
        if !m.orig_title.is_empty() && m.orig_title != *ct {
            content = content.child(
                text(format!("原名：{}", m.orig_title))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(tok::text3())
                    .mt(5.0)
                    .truncate(),
            );
        }
    }

    // ---- 徽章 ----
    let mut chips: Vec<El> = Vec::new();
    chips.push(state_chip(if m.archive.is_some() { false } else { m.enabled }));
    if let Some(ext) = m.archive.as_deref() {
        chips.push(
            icon_chip(&ALERT, &format!("{} 压缩包 · 仅存档", ext.to_ascii_uppercase()), "danger")
                .label(crate::archive::warning_of(ext)),
        );
    }
    let wid = m.workshop_id.trim().to_owned();
    if m.is_workshop || !wid.is_empty() {
        if !wid.is_empty() {
            let u = wid.clone();
            chips.push(
                row()
                    .h(22.0)
                    .center_y()
                    .radius(999.0)
                    .fill(tok::info_soft())
                    .border(1.0, tok::info_line())
                    .child(
                        row()
                            .h(22.0)
                            .px(7.0)
                            .gap(4.0)
                            .center_y()
                            .cursor(rune::Cursor::Pointer)
                            .label("去工坊解析页看这一条")
                            .on_press(move |s: &mut App, tx: &mut Tx| {
                                s.selected = None;
                                s.detail_lightbox = false;
                                s.nav = 2;
                                s.ws_tab = 1;
                                s.ws_input = rune::TextEdit::new(&u);
                                s.resolve_workshop(tx);
                            })
                            .child(icon(&WORKSHOP, 11.0).color(tok::info_text()))
                            .child(
                                text(format!("工坊 #{wid}"))
                                    .font(TextStyle::new(11.5, 400.0).tracking(0.2))
                                    .color(tok::info_text()),
                            ),
                    )
                    .child(
                        row()
                            .h(22.0)
                            .px(6.0)
                            .center_y()
                            .border_sides([0.0, 0.0, 0.0, 1.0], tok::info_line())
                            .cursor(rune::Cursor::Pointer)
                            .label("复制工坊 ID")
                            .on_press({
                                let id = wid.clone();
                                move |s: &mut App, tx: &mut Tx| {
                                    tx.copy(id.clone());
                                    s.toast_info("已复制工坊 ID");
                                }
                            })
                            .child(icon(&COPY, 11.0).color(tok::info_text())),
                    ),
            );
            let url = format!("https://steamcommunity.com/sharedfiles/filedetails/?id={wid}");
            chips.push(
                row()
                    .h(22.0)
                    .px(8.0)
                    .gap(4.0)
                    .center_y()
                    .radius(999.0)
                    .fill(tok::info_soft())
                    .border(1.0, tok::info_line())
                    .cursor(rune::Cursor::Pointer)
                    .label("用系统浏览器打开这个 MOD 的工坊页面")
                    .on_press(move |_s: &mut App, tx: &mut Tx| {
                        let _ = tx.open_url(&url);
                    })
                    .child(icon(&EXTERNAL, 11.0).color(tok::info_text()))
                    .child(
                        text("浏览器打开".to_owned())
                            .font(TextStyle::new(11.5, 400.0).tracking(0.2))
                            .color(tok::info_text()),
                    ),
            );
        } else {
            chips.push(chip_text("创意工坊", "info"));
        }
    }
    chips.push(chip_text(&format!("加载顺序 #{}", idx + 1), ""));
    if !m.valid && m.archive.is_none() {
        chips.push(icon_chip(&ALERT, "文件异常", "danger"));
    }
    content = content.child(row().w_full().gap(6.0).flex_wrap().mt(10.0).children(chips));

    // 压缩包安全警告：不支持推送到游戏，且提醒不要运行包里可执行文件
    if let Some(ext) = m.archive.as_deref() {
        content = content.child(
            row()
                .w_full()
                .mt(12.0)
                .px(12.0)
                .py(10.0)
                .gap(9.0)
                .items_start()
                .radius(9.0)
                .fill(tok::danger_soft())
                .border(1.0, tok::danger_line())
                .child(icon(&ALERT, 15.0).color(tok::danger_text()))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text(format!(
                                "{} 压缩包 · 不支持推送到游戏",
                                ext.to_ascii_uppercase()
                            ))
                            .font(TextStyle::new(12.5, 650.0))
                            .color(tok::danger_text()),
                        )
                        .child(
                            text(crate::archive::warning_of(ext))
                                .font(TextStyle::new(11.5, 400.0))
                                .color(tok::danger_text())
                                .wrap(),
                        ),
                ),
        );
    }

    // ---- 质检入口（主线在档案包警告之后、键值卡之前） ----
    if m.archive.is_none() {
        content = content.child(qc_entry(&root, m));
    }

    // ---- 键值卡（紧贴 chips，主线 `.kv` margin-top 16） ----
    content = content.child(kv_block(s, m, k).mt(16.0));

    if let Some(deps) = deps_block(s, m) {
        content = content.child(deps);
    }

    let invalid_verdict = qc_info(&root, m)
        .map(|q| q.verdict == "装了不生效")
        .unwrap_or(false);
    content = content.child(tags_block(m, s.tag_source_content(), invalid_verdict));

    // ---- 简介 ----
    let refresh_btn = mini_btn(
        if m.is_workshop || !wid.is_empty() {
            "重新获取"
        } else {
            "重新获取"
        },
        Some(&REFRESH),
        move |s: &mut App, _tx: &mut Tx| {
            s.toast_info("简介只读本地 meta.json，点「校验」可更新");
        },
    );
    content = content.child(block(
        "简介",
        Some(m.desc_source),
        Some(refresh_btn),
        desc_block(&m.desc, &m.desc_segs),
    ));

    if let Some(ws) = workshop_stats_block(m) {
        content = content.child(ws);
    }
    if let Some(vb) = versions_block(s, m, idx) {
        content = content.child(vb);
    }
    content = content.child(unpack_block(s, m));
    content = content.child(sha_block(m));
    if let Some(mb) = map_info_block(s, m) {
        content = content.child(mb);
    }
    let unpack_addon = s
        .detail_unpack
        .as_ref()
        .filter(|(k2, sz, _)| k2 == &m.key && *sz == m.size)
        .and_then(|(_, _, u)| u.as_ref())
        .and_then(|u| u.addoninfo.as_deref());
    if let Some(ab) = addoninfo_block(s, unpack_addon) {
        content = content.child(ab);
    }
    content = content.child(meta_block(s, meta.as_ref(), meta_raw.as_deref()));

    // ---- 底部文件栏 ----
    let abs = resolve_inside(&root, &m.key);
    let abs_reveal = abs.clone();
    let abs_vpk = abs.clone();
    let mut file_bar = row()
        .w_full()
        .h(38.0)
        .center_y()
        .gap(8.0)
        .px(16.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], tok::border())
        .fill(tok::panel2())
        .child(icon(&VPK, 13.0).color(tok::text3()))
        .child(
            text(m.key.clone())
                .font(TextStyle::new(11.5, 400.0).mono())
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
            "在 VPK 工具里预览",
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

    // 抽屉内容宽 448.8（主线 460 宽减去约 10px 滚动条槽），使左右 18px 留白一致
    let content = col()
        .w(448.8)
        .max_w(448.8)
        .child(hero)
        .child(content);

    let panel = col()
        .key(format!("detail-panel-{}", m.key))
        .w(460.0)
        .h_full()
        .fill(tok::panel())
        .border_sides([0.0, 0.0, 0.0, 1.0], c.border_strong)
        .box_shadow(Shadow {
            x: -18.0,
            y: 0.0,
            blur: 40.0,
            spread: 0.0,
            color: hx("#6d28d929"),
            inset: false,
        })
        .transition(panel_t)
        .transition_motion(panel_a, Anim::INSTANT)
        .modal::<App>(true, |s: &mut App| {
            s.selected = None;
            s.detail_lightbox = false;
            s.detail_qc_open = false;
        })
        .child(
            row()
                .w_full()
                .h(46.0)
                .center_y()
                .justify_between()
                .px(18.0)
                .pl(18.0)
                .pr(14.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], tok::border())
                .child(
                    text("MOD 详情".to_owned())
                        .font(TextStyle::new(10.5, 400.0).tracking(2.0))
                        .color(tok::text3()),
                )
                .child(
                    row()
                        .size(28.0, 28.0)
                        .center()
                        .radius(7.0)
                        .hover_fill(tok::hover_strong())
                        .cursor(rune::Cursor::Pointer)
                        .label("关闭 (Esc)")
                        .on_press(|s: &mut App, _tx: &mut Tx| {
                            s.selected = None;
                            s.detail_lightbox = false;
                            s.detail_qc_open = false;
                        })
                        .child(icon(&X, 15.0).color(tok::text2())),
                ),
        )
        .child(
            col()
                .key("detail-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .pb(16.0)
                .child(content),
        )
        .child(file_bar)
        .child(if s.settings.active_library().map(|l| l.kind == "game").unwrap_or(false) {
            let key = m.key.clone();
            row()
                .w_full()
                .gap(8.0)
                .px(16.0)
                .py(12.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], tok::border())
                .fill(tok::panel2())
                .child(button(
                    k,
                    "在文件夹中显示",
                    Some(&FOLDER),
                    BtnKind::Primary,
                    false,
                    move |s: &mut App, tx: &mut Tx| {
                        let root = s.active_lib_root();
                        if let Some(p) = resolve_inside(&root, &key) {
                            let _ = tx.reveal_path(p);
                        }
                    },
                ))
        } else {
            el()
        });

    let mut overlay = row()
        .key("detail-overlay")
        .fill(tok::overlay())
        .backdrop_blur(2.0) // 主线 ModDetailDrawer .overlay: blur(2px)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .justify_end()
        .transition(scrim_t)
        .transition_motion(scrim_a, Anim::INSTANT)
        .child(panel);
    if !has_img {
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
    let _ = k;
    let inner = col()
        .center()
        .modal::<App>(true, |s: &mut App| s.detail_lightbox = false)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.detail_lightbox = false)
        .child(
            el()
                .max_w((s.win_w as f32 - 100.0).max(320.0))
                .max_h((s.win_h as f32 - 140.0).max(220.0))
                .radius(10.0)
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 28.0,
                    blur: 72.0,
                    spread: 0.0,
                    color: Color::BLACK.alpha(0.55),
                    inset: false,
                })
                .pixels_fit(img.pixels(), rune::SurfaceFit::Fit),
        );
    Some(
        el()
            .key("detail-lightbox")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.74))
            .center()
            .child(inner)
            .child(
                row()
                    .size(34.0, 34.0)
                    .pin(None, Some(18.0), Some(16.0), None)
                    .center()
                    .radius(999.0)
                    .fill(Color::WHITE.alpha(0.14))
                    .cursor(rune::Cursor::Pointer)
                    .label("关闭大图")
                    .on_press(|s: &mut App, _tx: &mut Tx| s.detail_lightbox = false)
                    .child(icon(&X, 18.0).color(Color::WHITE)),
            )
            .child(
                text("点击空白处或按 Esc 关闭".to_owned())
                    .font(TextStyle::new(12.0, 400.0))
                    .color(Color::WHITE.alpha(0.62))
                    .pin(None, None, Some(18.0), None),
            ),
    )
}
