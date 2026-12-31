//! 质检结果弹窗（逐项对齐主线 `src/components/QcDialog.vue`）。
//!
//! 只读 `meta.json` 里由主线 `qc::VERSION = 43` 写下的完整 `QcReport`：
//! 基础页签给结论、分类统计和带路径样例的问题卡片；详细页签给目录树、
//! 多选图例筛选、选中文件的引用关系与「同一套文件」分组。
//! 旧报告没有 `graph` 时详细页签提示重新质检；Rune 自己算出的精简 `ModCheck`
//! 仍由详情抽屉那侧的入口展示。

use std::collections::HashMap;
use std::path::Path;

use rune::{Anim, Color, Curve, Easing, El, ScrollSpec, Shadow, TextStyle, Transition, Tx, col, el, icon, row, text};
use rune_kit::Kit;
use serde::Deserialize;

use crate::data::{resolve_inside, ModItem};
use crate::icons::{ARROW_DOWN, ARROW_UP, X};
use crate::theme::{fmt_size, tok};
use crate::App;

const QC_VERSION: u64 = 43;

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcCounts {
    pub file_count: u64,
    pub live: u64,
    pub meta: u64,
    pub aux: u64,
    pub unread: u64,
    pub backup: u64,
    pub source: u64,
    pub wrapped: u64,
    pub nested: u64,
    pub typo: u64,
    pub model_refs: u64,
    pub foreign: u64,
    pub redundant: u64,
    pub overrides: u64,
    pub bytes: u64,
    pub source_bytes: u64,
    pub aux_bytes: u64,
    pub unread_bytes: u64,
    pub backup_bytes: u64,
    pub foreign_bytes: u64,
    pub redundant_bytes: u64,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcIssue {
    pub code: String,
    pub level: String,
    pub title: String,
    pub detail: String,
    pub count: u64,
    pub samples: Vec<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BackupOf {
    pub path: String,
    pub source: String,
    pub crc: u32,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcRefFile {
    pub path: String,
    pub key: String,
    pub bytes: u64,
    pub category: String,
    pub companion: bool,
    pub redundant: bool,
    pub overrides: bool,
    pub overrides_in: Option<String>,
    pub backup_of: Option<BackupOf>,
    pub entry: bool,
    pub script: bool,
    pub map: bool,
    pub color_correction: bool,
    pub referenced: u64,
    /// 属于哪个分包（合集联合质检时才有）
    pub part: Option<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcRefEdge {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub resolved: bool,
    pub vanilla_in: Option<String>,
    pub embedded_in: Option<String>,
    /// 这条边是从哪个分包解析出来的（合集联合质检时才有）
    pub from_part: Option<String>,
}

/// 合集联合质检的范围：这次是和哪些分包一起算的（对应主线 `QcScope`）
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcScope {
    pub group_id: String,
    /// 合集名（界面显示「已联合合集『xxx』」）
    pub name: String,
    /// 参与联合建图的成员（库内文件名，合集成员顺序）
    pub members: Vec<String>,
    /// 指纹：成员 + 各自 size/mtime；任一变化旧报告即作废
    pub fp: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcGraph {
    pub files: Vec<QcRefFile>,
    pub edges: Vec<QcRefEdge>,
    pub redundant: Vec<String>,
    pub overrides: u64,
    pub scanned: u64,
    pub skipped: u64,
    pub truncated: bool,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QcReport {
    pub version: u64,
    pub verdict: String,
    pub checked_at: u64,
    pub counts: QcCounts,
    pub issues: Vec<QcIssue>,
    pub graph: Option<QcGraph>,
    /// 联合了合集里其他分包一起质检时才有；单包质检为 None
    pub scope: Option<QcScope>,
}

/// 弹窗的交互状态（挂 App 上，随窗口重建保留页签与筛选）
#[derive(Default)]
pub struct QcUi {
    pub tab: u8,
    /// 12 个图例筛选位的按位或；0 = 全部
    pub filters: u16,
    pub expanded: Vec<String>,
    pub selected: Option<String>,
    pub expanded_once: bool,
}

impl QcUi {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    fn has(&self, bit: u16) -> bool {
        self.filters & (1u16 << bit) != 0
    }
    fn toggle(&mut self, bit: u16) {
        self.filters ^= 1u16 << bit;
    }
    fn toggle_dir(&mut self, p: String) {
        if let Some(i) = self.expanded.iter().position(|x| x == &p) {
            self.expanded.remove(i);
        } else {
            self.expanded.push(p);
        }
    }
}

/// (标签, 悬停说明, 筛选位, 圆点色键)：与主线 `legendItems` + `.qc-legend-dot.*` 一致
const LEGEND: [(&str, &str, u16, &str); 12] = [
    ("覆盖", "会顶掉官方同名文件的", 0, "ok"),
    ("引用", "被包内其他活着的文件引用的", 1, "text3"),
    ("主件", "模型主件（MDL）", 2, "accent"),
    ("配套", "模型配套文件（VVD / VTX / PHY / ANI）", 3, "info"),
    ("冗余", "没有任何活着的文件引用（引用它的文件自己也没人要）", 4, "warn"),
    ("目标缺失", "它引用的文件不在包里，原版也没有", 5, "danger"),
    ("不读", "游戏不读的：路径不对、格式不认，或作者留的备份副本", 6, "info"),
    ("备份", "CRC32 确认与原版 VPK 文件相同的备份副本", 7, "accent2"),
    ("入口", "引擎按固定名自动加载的 VScript 入口，无需被任何文件引用", 8, "accent"),
    ("脚本", "普通 VScript（.nut）或 missions 战役脚本，靠入口/配置加载", 9, "info"),
    ("地图", "地图本体与同名导航网格（maps/*.bsp / .nav / .ain / .lmp）", 10, "info"),
    ("颜色校正", "颜色校正表（.vcc）及其色阶源数据（colorcorrection.raw）", 11, "accent2"),
];

fn legend_dot(key: &str) -> Color {
    match key {
        "ok" => tok::ok(),
        "warn" => tok::warn(),
        "danger" => tok::danger(),
        "info" => tok::info_text(),
        "accent" => tok::accent(),
        "accent2" => crate::theme::cur().accent2,
        _ => tok::text3(),
    }
}

const REF_KIND_TEXT: [(&str, &str); 15] = [
    ("vmtTexture", "材质贴图"),
    ("mdlTexture", "模型贴图"),
    ("scriptPath", "脚本引用"),
    ("resImage", "界面图片"),
    ("companion", "配套文件"),
    ("bspTexture", "地图贴图"),
    ("colorCorrection", "颜色校正引用"),
    ("bspSkybox", "天空盒"),
    ("bspSound", "地图音效引用"),
    ("bspModel", "地图模型引用"),
    ("bspScript", "地图脚本引用"),
    ("bspScene", "地图场景引用"),
    ("pcfMaterial", "粒子材质引用"),
    ("mdlModel", "模型引用"),
    ("unknown", "引用"),
];

fn ref_kind_text(k: &str) -> &'static str {
    REF_KIND_TEXT
        .iter()
        .find(|(key, _)| *key == k)
        .map(|(_, v)| *v)
        .unwrap_or("引用")
}

fn category_text(c: &str) -> String {
    match c {
        "live" => "会生效",
        "meta" => "元数据",
        "aux" => "说明/截图",
        "unread" => "不读",
        "backup" => "备份",
        "source" => "工程文件",
        "wrapped" => "压缩包",
        "nested" => "多套一层",
        "typo" => "路径不规范",
        "foreign" => "游戏不读",
        _ => c,
    }
    .to_owned()
}

fn fmt_relative(at: u64) -> String {
    if at == 0 {
        return String::new();
    }
    let now = crate::data::now_millis();
    let d = now.saturating_sub(at) / 1000;
    if d < 60 {
        "刚刚".to_owned()
    } else if d < 3600 {
        format!("{} 分钟前", d / 60)
    } else if d < 86400 {
        format!("{} 小时前", d / 3600)
    } else if d < 86400 * 30 {
        format!("{} 天前", d / 86400)
    } else {
        format!("{} 个月前", d / (86400 * 30))
    }
}

fn share(total: u64, n: u64) -> String {
    if total == 0 || n == 0 {
        return String::new();
    }
    let pct = (n as f64 / total as f64) * 100.0;
    if pct < 0.1 {
        "<0.1%".to_owned()
    } else if pct >= 10.0 {
        format!("{}%", pct.round() as u64)
    } else {
        format!("{pct:.1}%")
    }
}

fn size_label(total: u64, n: u64) -> String {
    if n == 0 {
        return String::new();
    }
    let pct = share(total, n);
    if pct.is_empty() {
        fmt_size(n)
    } else {
        format!("{}（{pct}）", fmt_size(n))
    }
}

/// 按要求读 `meta.json` 的完整质检报告；版本 / 大小 / 修改时间任一不匹配视为未质检。
pub fn load_report(root: &Path, m: &ModItem) -> Option<QcReport> {
    let vpk = resolve_inside(root, &m.key)?;
    let meta = std::fs::metadata(&vpk).ok()?;
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let stem = Path::new(&m.key)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let mut dirs: Vec<&str> = Vec::new();
    if !m.workshop_id.is_empty() {
        dirs.push(m.workshop_id.as_str());
    }
    if !stem.is_empty() && !dirs.contains(&stem) {
        dirs.push(stem);
    }
    for d in dirs {
        let Ok(txt) = std::fs::read_to_string(root.join(d).join("meta.json")) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(txt.trim_start_matches('\u{feff}'))
        else {
            continue;
        };
        let Some(q) = v.get("qc") else { continue };
        if q.get("version").and_then(|x| x.as_u64()) != Some(QC_VERSION)
            || v.get("qcSize").and_then(|x| x.as_u64()) != Some(size)
            || v.get("qcMtime").and_then(|x| x.as_u64()) != Some(mtime)
        {
            continue;
        }
        if let Ok(r) = serde_json::from_value::<QcReport>(q.clone()) {
            if r.verdict == "ok" || r.verdict == "warn" || r.verdict == "invalid" {
                return Some(r);
            }
        }
    }
    None
}

fn verdict_text(v: &str) -> &'static str {
    match v {
        "invalid" => "装了不生效",
        "warn" => "能用，但有毛病",
        "ok" => "正常生效",
        _ => "未质检",
    }
}

fn verdict_note(v: &str) -> &'static str {
    match v {
        "invalid" => "游戏一个文件都不会读，装进去等于没装。",
        "warn" => "主体能被读到，但下面这些问题值得看一眼。",
        "ok" => "包内路径都对得上，游戏会正常读取。",
        _ => "",
    }
}

/// 分包文件名只留主体（`3839417167/3839417167.vpk` → `3839417167`）
fn part_label(part: &str) -> String {
    let base = part.rsplit('/').next().unwrap_or(part);
    let b = base.as_bytes();
    if b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".vpk") {
        base[..base.len() - 4].to_owned()
    } else {
        base.to_owned()
    }
}

fn pill(label: String, fg: Color, bg: Color, border: Color, size: f32, pad: f32) -> El {
    row()
        .h(size + 8.0)
        .px(pad)
        .center_y()
        .radius(4.0)
        .fill(bg)
        .border(1.0, border)
        .child(text(label).font(TextStyle::new(size, 500.0)).color(fg))
}

fn badge(label: &str, tone: &str) -> El {
    let (fg, bg, bd) = match tone {
        "ok" => (tok::ok_text(), tok::ok_soft(), tok::ok_line()),
        "warn" => (tok::warn_text(), tok::warn_soft(), tok::warn_line()),
        "bad" => (tok::danger_text(), tok::danger_soft(), tok::danger_line()),
        "info" => (tok::info_text(), tok::info_soft(), tok::info_line()),
        // 页签计数：主线 .qc-tab-badge / .qc-tab-badge.weapon，无边框小胶囊
        "tab_warn" | "tab_accent" => {
            let (fg, bg) = if tone == "tab_warn" {
                (tok::warn_text(), tok::warn_soft())
            } else {
                (tok::accent_text(), tok::accent_soft())
            };
            return row()
                .h(15.0)
                .px(5.0)
                .center_y()
                .radius(8.0)
                .fill(bg)
                .child(text(label.to_owned()).font(TextStyle::new(10.0, 400.0)).color(fg));
        }
        _ => (tok::text2(), tok::fill(), tok::border()),
    };
    pill(label.to_owned(), fg, bg, bd, 9.5, 6.0)
}

/// 目录树上的小类型签，对应主线 `.qc-tag`（9px / 14px 行高，无边框）
fn tag(label: &str, tone: &str, tip: String) -> El {
    let (fg, bg) = match tone {
        "overrides" => (tok::ok_text(), tok::ok_soft()),
        "entry" | "model" => (tok::accent(), tok::info_soft()),
        "script" | "map" | "audio" | "companion" | "info" => (tok::info_text(), tok::info_soft()),
        "cc" | "backup" => (crate::theme::cur().accent2, tok::info_soft()),
        "redundant" => (tok::warn_text(), tok::warn_soft()),
        "note" => (tok::text3(), tok::hover_strong()),
        "referenced" => (tok::text2(), tok::hover_strong()),
        _ => (tok::text2(), tok::fill()),
    };
    row()
        .h(14.0)
        .px(4.0)
        .center_y()
        .radius(3.0)
        .fill(bg)
        .label(tip)
        .child(text(label.to_owned()).font(TextStyle::new(9.0, 400.0)).color(fg))
}

/// 单张问题卡片，对应主线 `.qc-issue`（左右两列瀑布流复用）
fn issue_card(issue: &QcIssue) -> El {
    let (dot, bg, bd) = match issue.level.as_str() {
        "error" => (tok::danger(), tok::danger_soft(), tok::danger_line()),
        "warn" => (tok::warn(), tok::warn_soft(), tok::warn_line()),
        _ => (tok::text2(), tok::fill(), tok::border()),
    };
    let mut card = col()
        .w_full()
        .gap(4.0)
        .px(11.0)
        .py(9.0)
        .radius(7.0)
        .fill(bg)
        .border(1.0, bd)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(el().size(6.0, 6.0).radius(999.0).fill(dot))
                .child(
                    text(issue.title.clone())
                        .font(TextStyle::new(12.5, 600.0))
                        .color(tok::text()),
                )
                // 主线 .qc-count { margin-left: auto }：计数顶到卡片右上
                .child(
                    row()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .justify_end()
                        .child(
                            text(if issue.count > 0 { issue.count.to_string() } else { String::new() })
                                .font(TextStyle::new(10.5, 400.0).mono())
                                .color(tok::text2()),
                        ),
                ),
        )
        .child(
            text(issue.detail.clone())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::text2())
                .wrap(),
        );
    if !issue.samples.is_empty() {
        let mut samples = col().w_full().gap(0.0).mt(3.0);
        for s in issue.samples.iter().take(200) {
            samples = samples.child(
                text(format!("· {s}"))
                    .font(TextStyle::new(10.5, 400.0).mono())
                    .color(tok::text3())
                    .label(s.clone())
                    .truncate(),
            );
        }
        if issue.samples.len() > 200 {
            samples = samples.child(
                text(format!("…… 还有 {} 条", issue.samples.len() - 200))
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3()),
            );
        }
        card = card.child(
            col()
                .w_full()
                .max_h(186.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .child(samples),
        );
    }
    card
}

fn stat_cell(label: &str, value: String, size: String, tone: &str) -> El {
    let fg = match tone {
        "warn" => tok::warn_text(),
        "bad" => tok::danger_text(),
        _ => tok::text(),
    };
    col()
        .w(152.0)
        .gap(2.0)
        .px(9.0)
        .py(7.0)
        .radius(7.0)
        .fill(tok::fill())
        .border(1.0, tok::border())
        .label(if label == "会生效" {
            "落在游戏目录里、且不是冗余的文件数。分母是除元数据（addoninfo / 封面）外的全部文件；冗余和游戏不读的都没算进分子。".to_owned()
        } else {
            String::new()
        })
        .child(
            text(label.to_owned())
                .font(TextStyle::new(10.0, 400.0))
                .color(tok::text3()),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(5.0)
                .child(text(value).font(TextStyle::new(12.5, 600.0).mono()).color(fg))
                // 对齐主线 .qc-stat-size { margin-left: auto }：体积/占比顶到格子右下角
                .child(
                    row()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .justify_end()
                        .child(
                            text(size)
                                .font(TextStyle::new(9.5, 400.0).mono())
                                .color(tok::text3())
                                .truncate(),
                        ),
                ),
        )
}

fn basic_page(report: &QcReport, m: &ModItem, k: &Kit) -> El {
    let c = &report.counts;
    let mut body = col().w_full().gap(8.0).px(26.0).pt(14.0).pb(18.0);
    let redundant_live = report
        .graph
        .as_ref()
        .map(|g| {
            g.files
                .iter()
                .filter(|f| f.redundant && f.category == "live")
                .count() as u64
        })
        .unwrap_or(0);
    let content_files = c.file_count.saturating_sub(c.meta);
    let live_files = c.live.saturating_sub(redundant_live);
    let v = report.verdict.as_str();
    let (vfg, vbg, vbd) = match v {
        "invalid" => (
            tok::danger_text(),
            tok::danger().alpha(0.13),
            tok::danger().alpha(0.3),
        ),
        "warn" => (tok::warn_text(), tok::warn().alpha(0.13), tok::warn().alpha(0.3)),
        _ => (tok::ok_text(), tok::ok().alpha(0.13), tok::ok().alpha(0.3)),
    };
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child(
                row()
                    .h(21.0)
                    .px(9.0)
                    .center_y()
                    .radius(4.0)
                    .fill(vbg)
                    .border(1.0, vbd)
                    .child(
                        text(verdict_text(v).to_owned())
                            .font(TextStyle::new(12.0, 600.0))
                            .color(vfg),
                    ),
            )
            .child(
                text(format!(
                    "{} / {} 个文件会被游戏读取 · {}",
                    live_files,
                    content_files,
                    fmt_relative(report.checked_at)
                ))
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text2()),
            ),
    );
    body = body.child(
        text(verdict_note(v).to_owned())
            .font(TextStyle::new(12.0, 400.0))
            .color(tok::text2())
            .wrap(),
    );
    if let Some(sc) = &report.scope {
        body = body.child(
            col()
                .w_full()
                .label(format!("联合质检的分包：{}", sc.members.join("、")))
                .child(
                    text(format!(
                        "已联合合集「{}」的 {} 个分包一起质检（跨包引用按整个合集算）",
                        sc.name,
                        sc.members.len()
                    ))
                    .font(TextStyle::new(11.5, 400.0))
                    .color(tok::text2())
                    .wrap(),
                ),
        );
    }

    let mut stats: Vec<(&str, String, String, &str)> = vec![
        ("会生效", format!("{live_files} / {content_files}"), String::new(), ""),
        ("解包体积", fmt_size(c.bytes), String::new(), ""),
    ];
    if c.aux > 0 {
        stats.push(("说明/截图", c.aux.to_string(), size_label(c.bytes, c.aux_bytes), ""));
    }
    if c.unread > 0 {
        stats.push(("不读", c.unread.to_string(), size_label(c.bytes, c.unread_bytes), ""));
    }
    if c.backup > 0 {
        stats.push(("备份", c.backup.to_string(), size_label(c.bytes, c.backup_bytes), ""));
    }
    if c.source > 0 {
        stats.push(("工程文件", c.source.to_string(), size_label(c.bytes, c.source_bytes), "warn"));
    }
    if c.wrapped > 0 {
        stats.push(("压缩包", c.wrapped.to_string(), String::new(), "bad"));
    }
    if c.nested > 0 {
        stats.push(("多套一层", c.nested.to_string(), String::new(), "bad"));
    }
    if c.typo > 0 {
        stats.push(("路径不规范", c.typo.to_string(), String::new(), "warn"));
    }
    if c.model_refs > 0 {
        stats.push((
            "其中在用 / 没用",
            format!("{} / {}", c.model_refs, c.typo.saturating_sub(c.model_refs)),
            String::new(),
            "",
        ));
    }
    if c.foreign > 0 {
        stats.push(("游戏不读", c.foreign.to_string(), size_label(c.bytes, c.foreign_bytes), ""));
    }
    if c.redundant > 0 {
        stats.push((
            "冗余文件",
            c.redundant.to_string(),
            size_label(c.bytes, c.redundant_bytes),
            "warn",
        ));
    }
    // Rune 的 El 不支持 flex-wrap，按每行 4 格手动折行
    for chunk in stats.chunks(4) {
        let mut r = row().w_full().gap(8.0);
        for (label, value, size, tone) in chunk {
            r = r.child(stat_cell(label, value.clone(), size.clone(), tone));
        }
        body = body.child(r);
    }

    let mut issues: Vec<QcIssue> = report.issues.clone();
    if let Some(g) = &report.graph {
        if !g.redundant.is_empty() {
            issues.push(QcIssue {
                code: "redundant-files".into(),
                level: "info".into(),
                title: "冗余文件".into(),
                detail: format!(
                    "这些文件没有任何活着的文件引用，装进去也不会被游戏读取（共 {} 个，占 {}）。引用它的文件如果自己也没人要，一样算——所以作者改名留下的旧副本会成对出现在这里。地图、战役清单、脚本入口和模型配套文件已排除；只是占空间，不影响生效。",
                    g.redundant.len(),
                    fmt_size(c.redundant_bytes)
                ),
                count: g.redundant.len() as u64,
                samples: g.redundant.clone(),
            });
        }
    }
    if !issues.is_empty() {
        body = body.child(
            text(format!("发现 {} 项", issues.len()))
                .font(TextStyle::new(11.0, 600.0))
                .color(tok::text3()),
        );
        // 对齐主线 .qc-issues { columns: 2 }：左右两列，卡片按内容高度自然堆叠
        let mut left = col().w(0.0).grow(1.0).min_w(0.0).gap(10.0);
        let mut right = col().w(0.0).grow(1.0).min_w(0.0).gap(10.0);
        for (i, issue) in issues.iter().enumerate() {
            if i % 2 == 0 {
                left = left.child(issue_card(issue));
            } else {
                right = right.child(issue_card(issue));
            }
        }
        body = body.child(row().w_full().items_start().gap(10.0).child(left).child(right));
    } else {
        body = body.child(
            text("没有发现问题。".to_owned())
                .font(TextStyle::new(12.0, 400.0))
                .color(tok::text2()),
        );
    }
    let _ = (m, k);
    body
}

struct TreeNode<'a> {
    name: String,
    path: String,
    folder: bool,
    file: Option<&'a QcRefFile>,
    children: Vec<TreeNode<'a>>,
}

fn build_tree(files: &[QcRefFile]) -> Vec<TreeNode<'_>> {
    let mut root: Vec<TreeNode<'_>> = Vec::new();
    for f in files {
        let parts: Vec<&str> = f.path.split('/').collect();
        let mut level = &mut root;
        let mut prefix = String::new();
        for (i, part) in parts.iter().enumerate() {
            let is_file = i + 1 == parts.len();
            let node_path = if is_file {
                f.path.clone()
            } else {
                format!("{prefix}{part}/")
            };
            let pos = level.iter().position(|n| n.name == *part && n.folder == !is_file);
            let idx = if let Some(p) = pos {
                p
            } else {
                level.push(TreeNode {
                    name: (*part).to_owned(),
                    path: node_path.clone(),
                    folder: !is_file,
                    file: if is_file { Some(f) } else { None },
                    children: Vec::new(),
                });
                level.len() - 1
            };
            if !is_file {
                prefix = node_path;
                level = &mut level[idx].children;
            }
        }
    }
    fn sort(nodes: &mut [TreeNode<'_>]) {
        nodes.sort_by(|a, b| {
            if a.folder == b.folder {
                a.name.cmp(&b.name)
            } else if a.folder {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            }
        });
        for n in nodes.iter_mut() {
            sort(&mut n.children);
        }
    }
    sort(&mut root);
    root
}

fn is_mission_script(p: &str) -> bool {
    let p = p.to_ascii_lowercase();
    p.starts_with("missions/") && p.ends_with(".txt")
}

fn is_sound_cache(p: &str) -> bool {
    let p = p.to_ascii_lowercase();
    p.ends_with("/sound.cache") || p == "sound.cache"
}

fn file_kind_tag(p: &str) -> Option<&'static str> {
    let p = p.to_ascii_lowercase();
    if is_mission_script(&p) { return Some("战役脚本"); }
    if is_sound_cache(&p) { return Some("音频缓存"); }
    if p.ends_with(".dx90.vtx") { return Some("DX9 顶点索引"); }
    if p.ends_with(".dx80.vtx") { return Some("DX8 顶点索引"); }
    if p.ends_with(".sw.vtx") { return Some("软件顶点索引"); }
    if p.ends_with(".vtx") { return Some("顶点索引"); }
    if p.ends_with(".vvd") { return Some("顶点数据"); }
    if p.ends_with(".phy") { return Some("物理碰撞"); }
    if p.ends_with(".ani") { return Some("动画数据"); }
    if p.ends_with(".mdl") { return Some("模型"); }
    if p.ends_with(".bsp") { return Some("地图本体"); }
    if p.ends_with(".nav") { return Some("导航网格"); }
    if p.ends_with(".ain") { return Some("AI 导航"); }
    if p.ends_with(".lmp") { return Some("地图附加数据"); }
    None
}

fn by_key_of(g: &QcGraph, key: &str) -> String {
    g.files
        .iter()
        .find(|f| f.key == key)
        .map(|f| f.path.clone())
        .unwrap_or_else(|| key.to_owned())
}

/// 树上「这类文件本来就不进游戏」的标签，对应主线 `noteTag`
fn note_tag(f: &QcRefFile) -> Option<(&'static str, &'static str, String)> {
    match f.category.as_str() {
        "meta" => Some((
            "元数据",
            "note",
            "游戏只在「附加内容」列表里用它显示标题和缩略图，不进游戏世界".to_owned(),
        )),
        "foreign" => Some(("不读", "info", "路径或扩展名游戏不认，装了也不会被读取".to_owned())),
        "unread" => Some((
            "不读",
            "info",
            "作者留的备份副本，游戏只认 maps/<地图>_commentary.txt，不会读这个文件".to_owned(),
        )),
        "backup" => {
            let tip = if let Some(b) = &f.backup_of {
                format!(
                    "是原版 {} 的备份（来自 {}，CRC32 0x{:x} 一致）",
                    b.path, b.source, b.crc
                )
            } else {
                "与原版 VPK 里的某个文件 CRC32 一致".to_owned()
            };
            Some(("备份", "backup", tip))
        }
        "source" => Some((
            "工程文件",
            "note",
            "作者的源文件 / 工程文件，游戏运行时不读取".to_owned(),
        )),
        _ => None,
    }
}

fn companion_sets(g: &QcGraph) -> (HashMap<String, Vec<String>>, HashMap<String, String>) {
    let mut by_model: HashMap<String, Vec<String>> = HashMap::new();
    let mut by_member: HashMap<String, String> = HashMap::new();
    for e in &g.edges {
        if e.kind != "companion" || !e.resolved {
            continue;
        }
        let m = by_model.entry(e.from.clone()).or_insert_with(|| vec![e.from.clone()]);
        if !m.contains(&e.to) {
            m.push(e.to.clone());
        }
    }
    for (model, members) in &mut by_model {
        members.sort();
        members.retain(|x| x != model);
        members.insert(0, model.clone());
        for m in members.iter() {
            by_member.insert(m.clone(), model.clone());
        }
    }
    (by_model, by_member)
}

fn match_filter(g: &QcGraph, bit: u16, f: &QcRefFile) -> bool {
    match bit {
        0 => f.overrides,
        1 => f.referenced > 0 && !f.companion,
        2 => companion_sets(g).1.get(&f.key).is_some_and(|m| m == &f.key && !f.map),
        3 => f.companion,
        4 => f.redundant,
        5 => g.edges.iter().any(|e| e.from == f.key && !e.resolved && e.vanilla_in.is_none()),
        6 => f.category == "foreign" || f.category == "unread",
        7 => f.category == "backup",
        8 => f.entry,
        9 => f.script,
        10 => f.map,
        11 => f.color_correction,
        _ => true,
    }
}

fn hit_filter(ui: &QcUi, g: &QcGraph, f: &QcRefFile) -> bool {
    if ui.filters == 0 {
        return true;
    }
    (0..12u16).any(|b| ui.has(b) && match_filter(g, b, f))
}

fn detail_page(s: &App, g: &QcGraph, scope: Option<&QcScope>, ui: &QcUi, k: &Kit) -> El {
    let mut body = col().w_full().gap(10.0).px(26.0).pt(12.0).pb(16.0);
    // 统计行：覆盖原版绿色、冗余琥珀色，与主线 .qc-overrides-text / .qc-redundant-text 一致
    let mut stat_line = row().gap(4.0).center_y().flex_wrap();
    stat_line = stat_line.child(
        text(format!("共 {} 个文件 · {} 条引用 · ", g.files.len(), g.edges.len()))
            .font(TextStyle::new(11.5, 400.0))
            .color(tok::text2()),
    );
    stat_line = stat_line.child(
        text(format!("{} 个覆盖原版", g.overrides))
            .font(TextStyle::new(11.5, 600.0))
            .color(tok::ok_text()),
    );
    stat_line = stat_line.child(
        text(" · ".to_owned())
            .font(TextStyle::new(11.5, 400.0))
            .color(tok::text2()),
    );
    stat_line = stat_line.child(
        text(format!("{} 个冗余", g.redundant.len()))
            .font(TextStyle::new(11.5, 600.0))
            .color(tok::warn_text()),
    );
    if g.truncated {
        stat_line = stat_line.child(
            text("（不完整）".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::warn_text())
                .label(format!(
                    "{} 个文件太大没解析，它们引用谁看不到，冗余数字可能多算",
                    g.skipped
                )),
        );
    }
    if let Some(sc) = scope {
        stat_line = stat_line.child(
            pill(
                format!("合集「{}」{} 个分包联合质检", sc.name, sc.members.len()),
                tok::text2(),
                tok::panel(),
                tok::border(),
                10.5,
                6.0,
            )
            .ml(8.0)
            .label(format!("联合质检的分包：{}", sc.members.join("、"))),
        );
    }
    // 图例兼多选筛选器：与主线 .qc-legend 一致，默认透明，右侧对齐；「全部」清除筛选
    let mut legend = row().gap(2.0).center_y().flex_wrap();
    let all_on = ui.filters == 0;
    legend = legend.child(
        row()
            .h(20.0)
            .px(6.0)
            .gap(4.0)
            .center_y()
            .radius(5.0)
            .fill(if all_on { tok::hover_strong() } else { Color::TRANSPARENT })
            .border(1.0, if all_on { tok::border() } else { Color::TRANSPARENT })
            .cursor(rune::Cursor::Pointer)
            .label("显示全部文件（清除筛选）".to_owned())
            .on_press(|s: &mut App, _tx: &mut Tx| s.qc_ui.filters = 0)
            .child(
                text("全部".to_owned())
                    .font(TextStyle::new(10.0, 400.0))
                    .color(if all_on { tok::text() } else { tok::text3() }),
            ),
    );
    for (label, tip, bit, color_key) in LEGEND {
        let on = ui.has(bit);
        let l = label.to_string();
        let t = format!("{tip}（可多选，取并集；再点取消）");
        let b = bit;
        let dot = legend_dot(color_key);
        legend = legend.child(
            row()
                .h(20.0)
                .px(6.0)
                .gap(4.0)
                .center_y()
                .radius(5.0)
                .fill(if on { tok::hover_strong() } else { Color::TRANSPARENT })
                .border(1.0, if on { tok::border() } else { Color::TRANSPARENT })
                .cursor(rune::Cursor::Pointer)
                .label(t)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    s.qc_ui.toggle(b);
                })
                .child(el().size(7.0, 7.0).radius(2.0).fill(dot))
                .child(
                    text(l)
                        .font(TextStyle::new(10.0, 400.0))
                        .color(if on { tok::text() } else { tok::text3() }),
                ),
        );
    }
    // 主线 .qc-detail-bar { justify-content: space-between }：统计在左，图例靠右
    body = body.child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .flex_wrap()
            .child(stat_line)
            .child(row().w(0.0).grow(1.0).min_w(0.0))
            .child(legend),
    );

    let tree = build_tree(&g.files);
    // 首次打开默认展开第一层目录（渲染期只读，点击时由回调改写 s.qc_ui）
    let mut expanded = ui.expanded.clone();
    if !ui.expanded_once {
        for n in &tree {
            if n.folder && !expanded.iter().any(|x| x == &n.path) {
                expanded.push(n.path.clone());
            }
        }
    }
    let is_expanded = |p: &str| expanded.iter().any(|x| x == p);
    let filtering = ui.filters != 0;
    let mut rows: Vec<(usize, &TreeNode<'_>)> = Vec::new();
    fn walk<'a>(
        nodes: &'a [TreeNode<'a>],
        depth: usize,
        filtering: bool,
        ui: &QcUi,
        g: &QcGraph,
        expanded: &[String],
        out: &mut Vec<(usize, &'a TreeNode<'a>)>,
    ) {
        for n in nodes {
            if n.folder {
                let before = out.len();
                out.push((depth, n));
                let show_children = filtering || expanded.iter().any(|x| x == &n.path);
                if show_children {
                    walk(&n.children, depth + 1, filtering, ui, g, expanded, out);
                }
                if filtering && out.len() == before + 1 {
                    out.pop();
                }
            } else if n.file.is_some_and(|f| hit_filter(ui, g, f)) {
                out.push((depth, n));
            }
            if out.len() >= 3000 {
                return;
            }
        }
    }
    walk(&tree, 0, filtering, ui, g, &expanded, &mut rows);

    let expand_all = {
        let mut v: Vec<String> = Vec::new();
        fn collect(nodes: &[TreeNode<'_>], out: &mut Vec<String>) {
            for n in nodes {
                if n.folder && !n.children.is_empty() {
                    out.push(n.path.clone());
                    collect(&n.children, out);
                }
            }
        }
        collect(&tree, &mut v);
        v
    };
    let has_dirs = !expand_all.is_empty();
    let all_expanded = has_dirs && expand_all.iter().all(|p| is_expanded(p));
    let all_paths = expand_all.clone();

    let (by_model, by_member) = companion_sets(g);
    let mut tree_col = col().w_full().gap(0.0).py(3.0);
    for (depth, n) in rows {
        let in_set = n.file.is_some_and(|f| by_member.contains_key(&f.key));
        let is_host = n.file.is_some_and(|f| by_member.get(&f.key).is_some_and(|m| m == &f.key));
        let mut r = row()
            .w_full()
            .h(22.0)
            .center_y()
            .gap(4.0)
            .pr(8.0)
            .pl(8.0 + depth as f32 * 15.0)
            .radius(4.0)
            .cursor(rune::Cursor::Pointer)
            .label(n.path.clone());
        if n.folder {
            let p = n.path.clone();
            r = r.on_press(move |s: &mut App, _tx: &mut Tx| s.qc_ui.toggle_dir(p.clone()));
        } else if let Some(f) = n.file {
            let p = f.path.clone();
            r = r.on_press(move |s: &mut App, tx: &mut Tx| {
                s.qc_ui.selected = Some(p.clone());
                tx.scroll_to_y("qc-ref-scroll", 0.0);
            });
        }
        let selected = n
            .file
            .is_some_and(|f| ui.selected.as_deref() == Some(f.path.as_str()));
        if selected {
            r = r.fill(tok::hover_strong());
        } else {
            r = r.hover_fill(tok::hover());
        }
        if in_set {
            r = r.child(el().size(2.0, 14.0).radius(1.0).fill(tok::info_line()));
        }
        r = r.child(
            text(if n.folder {
                if is_expanded(&n.path) { "▾" } else { "▸" }
            } else {
                ""
            }
            .to_owned())
            .font(TextStyle::new(10.0, 400.0))
            .color(tok::text3())
            .w(11.0),
        );
        r = r.child(
            text(n.name.clone())
                .font(TextStyle::new(11.5, if n.folder || (is_host && !n.file.is_some_and(|f| f.map)) { 600.0 } else { 400.0 }))
                .color(if n.folder || is_host { tok::text() } else { tok::text2() })
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
        if let Some(f) = n.file {
            let mut tags = row().gap(3.0).center_y();
            let set_tip = by_model
                .get(by_member.get(&f.key).map(String::as_str).unwrap_or(""))
                .map(|members| {
                    let paths = members
                        .iter()
                        .map(|k| by_key_of(g, k))
                        .collect::<Vec<_>>()
                        .join(" / ");
                    format!("同一套（{}）：{paths}", members.len())
                })
                .unwrap_or_default();
            if f.overrides {
                tags = tags.child(tag(
                    "覆盖",
                    "overrides",
                    format!("覆盖原版：{}", f.overrides_in.as_deref().unwrap_or("原版")),
                ));
            }
            if f.entry {
                tags = tags.child(tag(
                    "入口",
                    "entry",
                    "引擎按固定名自动加载的脚本入口，无需任何文件引用".to_owned(),
                ));
            }
            if f.script {
                let mission = is_mission_script(&f.path);
                tags = tags.child(tag(
                    if mission { "战役脚本" } else { "脚本" },
                    "script",
                    if mission {
                        "战役脚本：定义战役名称、地图顺序、模式与结局配置；引擎扫描 missions/ 下的 txt 自动加载，不需要别处引用".to_owned()
                    } else {
                        "普通 VScript：靠入口或其它脚本 IncludeScript 加载".to_owned()
                    },
                ));
            }
            if f.map {
                tags = tags.child(tag(
                    "地图",
                    "map",
                    "地图本体或同名导航网格（.bsp / .nav / .ain / .lmp）".to_owned(),
                ));
            }
            if f.color_correction {
                tags = tags.child(tag(
                    "颜色校正",
                    "cc",
                    "颜色校正表（.vcc）或色阶源数据（colorcorrection.raw）".to_owned(),
                ));
            }
            if f.referenced > 0 && !f.companion {
                tags = tags.child(tag(
                    "引用",
                    "referenced",
                    format!("被 {} 个文件引用", f.referenced),
                ));
            }
            if is_host {
                let cnt = by_model.get(&f.key).map(|v| v.len()).unwrap_or(0);
                tags = tags.child(tag("主件", "model", set_tip.clone()).child(
                    text(format!(" · {cnt}"))
                        .font(TextStyle::new(9.0, 400.0))
                        .color(tok::accent()),
                ));
            } else if f.companion {
                tags = tags.child(tag("配套", "companion", set_tip));
            }
            if f.path.to_ascii_lowercase().ends_with(".mdl")
                && !f.companion
                && !f.map
                && !is_host
            {
                tags = tags.child(tag(
                    "模型",
                    "model",
                    "模型文件（MDL）：骨架、动画与模型引用；没有同名的 VVD / VTX / PHY / ANI 配套文件".to_owned(),
                ));
            }
            if is_sound_cache(&f.path) {
                tags = tags.child(tag(
                    "音频缓存",
                    "audio",
                    "音效缓存（sound.cache）：记录 sound/ 下每个音效的格式、时长与口型数据的二进制缓存，由素材目录生成".to_owned(),
                ));
            }
            if f.redundant {
                tags = tags.child(tag(
                    "冗余",
                    "redundant",
                    "没有任何活着的文件引用它（引用它的文件自己也没人要）".to_owned(),
                ));
            }
            if let Some((label, tone, tip)) = note_tag(f) {
                tags = tags.child(tag(label, tone, tip));
            }
            r = r.child(tags);
        }
        tree_col = tree_col.child(r);
    }

    // 主线 .qc-detail-panes { grid-template-columns: minmax(240px, 42%) 1fr; gap: 12px }
    let mut left = col().w(0.0).grow(0.42).min_w(240.0).gap(5.0);
    // 主线 .qc-tree-bar：展开/收起靠右、灰色文字 + 箭头，筛选或已全展开时禁用
    let link_color = if filtering || all_expanded {
        tok::text3().alpha(0.45)
    } else {
        tok::text3()
    };
    left = left.child(
        row().w_full().center_y().gap(10.0).child(row().w(0.0).grow(1.0)).child(
            row()
                .gap(10.0)
                .center_y()
                .child(
                    row()
                        .gap(3.0)
                        .center_y()
                        .label(if filtering { "筛选时命中的分支已经全部展开" } else { "展开所有目录" }.to_owned())
                        .cursor(rune::Cursor::Pointer)
                        .on_press(move |s: &mut App, _tx: &mut Tx| {
                            if s.qc_ui.filters == 0 {
                                s.qc_ui.expanded = all_paths.clone();
                                s.qc_ui.expanded_once = true;
                            }
                        })
                        .child(icon(&ARROW_DOWN, 11.0).color(link_color))
                        .child(text("全部展开".to_owned()).font(TextStyle::new(11.0, 400.0)).color(link_color)),
                )
                .child(
                    row()
                        .gap(3.0)
                        .center_y()
                        .label(if filtering { "筛选时命中的分支已经全部展开" } else { "只留第一层目录" }.to_owned())
                        .cursor(rune::Cursor::Pointer)
                        .on_press(|s: &mut App, _tx: &mut Tx| {
                            if s.qc_ui.filters == 0 {
                                s.qc_ui.expanded.clear();
                                s.qc_ui.expanded_once = true;
                            }
                        })
                        .child(icon(&ARROW_UP, 11.0).color(link_color))
                        .child(text("全部收起".to_owned()).font(TextStyle::new(11.0, 400.0)).color(link_color)),
                ),
        ),
    );
    left = left.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .radius(8.0)
            .fill(tok::fill())
            .border(1.0, tok::border())
            .scroll(ScrollSpec { stick_bottom: false })
            .child(tree_col),
    );

    // 右侧：选中文件的引用关系。内容列按选中路径加 key + 淡入淡出，
    // 外层滚动容器固定复用，切文件时滚回顶部，避免原地硬切与残留滚动位置。
    let by_path: HashMap<&str, &QcRefFile> = g.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let by_key: HashMap<&str, &QcRefFile> = g.files.iter().map(|f| (f.key.as_str(), f)).collect();
    let mut right = col().w_full().gap(10.0);
    let (by_model, by_member) = companion_sets(g);
    if let Some(f) = ui.selected.as_deref().and_then(|p| by_path.get(p).copied()) {
        let set_model = by_member.get(&f.key).map(String::as_str);
        let model_host = !f.map && set_model.is_some_and(|m| m == &f.key);
        let mut head = col().w_full().gap(6.0).pb(10.0).border_sides([0.0, 0.0, 1.0, 0.0], tok::border());
        head = head.child(
            text(f.path.clone()).font(TextStyle::new(12.0, 400.0).mono()).color(tok::text()).wrap(),
        );
        let mut bgs = row().w_full().gap(5.0).flex_wrap();
        bgs = bgs
            .child(badge(&category_text(&f.category), ""))
            .child(badge(&fmt_size(f.bytes), ""));
        if f.overrides {
            bgs = bgs.child(badge("覆盖原版", "ok"));
        }
        if f.entry {
            bgs = bgs.child(badge("脚本入口", "info"));
        }
        if f.script {
            bgs = bgs.child(badge(
                if is_mission_script(&f.path) { "战役脚本" } else { "脚本" },
                "info",
            ));
        }
        if f.map {
            bgs = bgs.child(badge("地图", "info"));
        }
        if f.color_correction {
            bgs = bgs.child(badge("颜色校正", "info"));
        }
        if f.referenced > 0 {
            bgs = bgs.child(
                badge(&format!("被引用 {}", f.referenced), "")
                    .label("只算活着的引用方".to_owned()),
            );
        }
        if let Some(m) = set_model {
            bgs = bgs.child(badge(
                if f.map { "地图主件" } else { "模型主件" },
                "info",
            ));
            if m != &f.key {
                bgs = bgs.child(badge("配套文件", "info"));
            }
        }
        if f.path.to_ascii_lowercase().ends_with(".mdl")
            && !f.companion
            && !f.map
            && !model_host
        {
            bgs = bgs.child(badge("模型", "info"));
        }
        if is_sound_cache(&f.path) {
            bgs = bgs.child(badge("音频缓存", "info"));
        }
        if f.redundant {
            bgs = bgs.child(badge("冗余", "warn"));
        }
        right = right.child(head.child(bgs));
        // 解释性提示（对齐主线右侧 qc-ref-note 全量文案）
        if f.overrides {
            right = right.child(
                text(format!(
                    "覆盖原版：官方游戏里本来就有 {}（{}）。装进 addons 后这一份会顶掉官方文件。",
                    f.path,
                    f.overrides_in.as_deref().unwrap_or("原版")
                ))
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::ok_text())
                .wrap(),
            );
        }
        if let Some(b) = &f.backup_of {
            right = right.child(
                text(format!(
                    "原版备份：这个文件是官方游戏里 {}（{}）的备份，两份 CRC32 一致 0x{:x}。引擎不会读这份带后缀的副本，真正生效的是原路径那份。",
                    b.path, b.source, b.crc
                ))
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::ok_text())
                .wrap(),
            );
        }
        if f.entry {
            right = right.child(
                text("脚本入口：引擎在地图/模式启动时按固定文件名直接执行这个脚本，不需要任何文件引用它。多个 MOD 的同名入口都会执行、共享同一张 Squirrel 根表，所以同名全局函数会互相覆盖——它是脚本冲突最该留意的一类文件。".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::ok_text())
                    .wrap(),
            );
        }
        if f.script {
            right = right.child(
                text(if is_mission_script(&f.path) {
                    "战役脚本：定义战役名称、地图顺序、模式与结局配置；引擎启动或枚举战役时直接扫描 missions/ 下的 .txt 自动加载，不需要别处引用它。"
                } else {
                    "脚本：这个文件不会被引擎直接执行，而是由入口脚本或其它脚本用 IncludeScript 加载后才生效。它本身不算入口，改它时只要调用方没变就不会影响加载。"
                }
                .to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::ok_text())
                .wrap(),
            );
        }
        if f.map {
            right = right.child(
                text(if f.key.to_ascii_lowercase().ends_with(".bsp") {
                    "地图：引擎按地图名从 maps/ 直接加载，不需要任何文件引用它。同名的 .nav / .ain / .lmp 配套文件按文件名配对，列在下面「同一套文件」。"
                } else {
                    "地图：引擎按地图名从 maps/ 直接加载，不需要任何文件引用它。这是地图的配套文件，按文件名和同名 .bsp 配对，内容里不写路径。"
                }
                .to_owned())
                .font(TextStyle::new(10.5, 400.0))
                .color(tok::ok_text())
                .wrap(),
            );
        }
        if f.color_correction {
            let cc_tip = if f.key.to_ascii_lowercase().ends_with(".vcc") {
                "颜色校正：这是调色工具的工程文件（VCC，DMX 调色操作列表：色彩平衡、色阶、曲线等），用来编辑和导出颜色校正；游戏运行时不读取它。L4D2 实际加载的是导出后的 .raw / .pwl.raw 查找表，放在 materials/correction/ 下。".to_owned()
            } else {
                let ext = if f.key.to_ascii_lowercase().ends_with(".pwl.raw") { ".pwl.raw" } else { ".raw" };
                let typo = if f.category == "typo" {
                    format!(" 现在它放在 materials/materials/… 多套了一层，引擎读不到，实际不会生效；正确位置应是 materials/correction/{}。", f.key.rsplit('/').next().unwrap_or(""))
                } else {
                    String::new()
                };
                format!("颜色校正：颜色校正查找表（{ext}）：由地图里的 color_correction 实体的 filename 按路径加载，标准位置是 materials/correction/<名字>.raw（.pwl.raw 是配套的分段线性版本）。{typo}")
            };
            right = right.child(
                text(cc_tip)
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3())
                    .wrap(),
            );
        }
        if model_host {
            right = right.child(
                text("模型主件：同名 .vvd / .dx90.vtx / .dx80.vtx / .sw.vtx / .phy / .ani 按文件名配对，已列在下面「同一套文件」，点一个就能跳过去。".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3())
                    .wrap(),
            );
        }
        if f.companion && !f.map {
            right = right.child(
                text("配套文件按文件名和 MDL 配对（.vvd / .dx90.vtx / .dx80.vtx / .sw.vtx / .phy / .ani），内容里不写路径，所以正文看不到引用边。".to_owned())
                    .font(TextStyle::new(10.5, 400.0))
                    .color(tok::text3())
                    .wrap(),
            );
        }
        if let Some(model) = set_model {
            if let Some(members) = by_model.get(model) {
                right = right.child(
                    text(format!("同一套文件 {}", members.len()))
                        .font(TextStyle::new(11.0, 600.0))
                        .color(tok::text3()),
                );
                for m in members {
                    let label = by_key.get(m.as_str()).map(|x| x.path.clone()).unwrap_or_else(|| m.clone());
                    let target = by_key.get(m.as_str()).map(|x| x.path.clone());
                    let current = m == &f.key;
                    let mut item = row()
                        .w_full()
                        .gap(6.0)
                        .px(7.0)
                        .py(5.0)
                        .radius(5.0)
                        .fill(if current { tok::hover_strong() } else { tok::panel() })
                        .border(1.0, tok::border());
                    if let Some(t) = target {
                        item = item
                            .cursor(rune::Cursor::Pointer)
                            .on_press(move |s: &mut App, tx: &mut Tx| {
                                s.qc_ui.selected = Some(t.clone());
                                tx.scroll_to_y("qc-ref-scroll", 0.0);
                            });
                    }
                    item = item
                        .child(badge(if m == model { "主件" } else { "配套" }, "info"))
                        .child(text(label.clone()).font(TextStyle::new(10.5, 400.0).mono()).color(tok::text()).truncate());
                    if let Some(tag) = file_kind_tag(&label) {
                        item = item.child(badge(tag, ""));
                    }
                    right = right.child(item);
                }
            }
        }
        for (title, edges, outgoing) in [
            ("引用了", g.edges.iter().filter(|e| e.from == f.key).collect::<Vec<_>>(), true),
            ("被引用", g.edges.iter().filter(|e| e.to == f.key).collect::<Vec<_>>(), false),
        ] {
            right = right.child(
                text(format!("{title} {}", edges.len()))
                    .font(TextStyle::new(11.0, 600.0))
                    .color(tok::text3()),
            );
            if edges.is_empty() {
                right = right.child(
                    text(if outgoing { "没有引用其他文件。" } else { "没有被任何文件引用。" }.to_owned())
                        .font(TextStyle::new(10.5, 400.0))
                        .color(tok::text3()),
                );
            }
            for e in edges.iter().take(300) {
                let other = if outgoing { &e.to } else { &e.from };
                let label = by_key.get(other.as_str()).map(|x| x.path.clone()).unwrap_or_else(|| other.clone());
                let jump = by_key.get(other.as_str()).map(|x| x.path.clone());
                let can_jump = jump.is_some();
                let mut item = row()
                    .w_full()
                    .gap(6.0)
                    .px(7.0)
                    .py(5.0)
                    .radius(5.0)
                    .fill(tok::panel())
                    .border(1.0, tok::border());
                if let Some(t) = jump {
                    item = item
                        .cursor(rune::Cursor::Pointer)
                        .on_press(move |s: &mut App, tx: &mut Tx| {
                            s.qc_ui.selected = Some(t.clone());
                            tx.scroll_to_y("qc-ref-scroll", 0.0);
                        });
                }
                item = item
                    .child(badge(ref_kind_text(&e.kind), ""))
                    .child(text(label.clone()).font(TextStyle::new(10.5, 400.0).mono()).color(tok::text()).truncate());
                if can_jump {
                    item = item.child(
                        text("跳转".to_owned())
                            .font(TextStyle::new(9.5, 400.0))
                            .color(tok::accent_text())
                            .label(format!("点击跳到 {label}")),
                    );
                }
                if let Some(emb) = &e.embedded_in {
                    item = item.child(
                        badge("内嵌", "info").label(format!(
                            "内嵌在 {emb} 的 pakfile 里，引擎加载地图时会自动挂载，不在 VPK 目录树里"
                        )),
                    );
                } else if !e.resolved && e.vanilla_in.is_some() {
                    item = item.child(
                        badge("原版", "info")
                            .label(format!("游戏原版自带的文件（{}），不在包里是正常的", e.vanilla_in.as_deref().unwrap_or("原版"))),
                    );
                } else if !e.resolved {
                    item = item.child(badge("缺失", "bad").label("包里没有这个文件，原版也没有"));
                    item = item.child(badge("原版", "info"));
                } else if !e.resolved {
                    item = item.child(badge("缺失", "bad"));
                } else if outgoing && scope.is_some() && !by_key.contains_key(e.to.as_str()) {
                    item = item
                        .child(badge("合集内", "info"))
                        .label(format!("目标在合集的其他分包里，已一起质检：{}", e.to));
                }
                if !outgoing {
                    if let Some(fp) = &e.from_part {
                        if !by_key.contains_key(e.from.as_str()) {
                            item = item
                                .child(badge(&format!("分包 {}", part_label(fp)), "info"))
                                .label(format!("引用方在合集的其他分包里：{fp}"));
                        }
                    }
                }
                if !outgoing && by_key.get(other.as_str()).is_some_and(|x| x.redundant) {
                    item = item.child(badge("引用方已死", "warn"));
                }
                right = right.child(item);
            }
        }
    } else {
        right = right.child(
            text("点击左侧目录树里的文件，查看它引用了谁、又被谁引用；成套的 MDL 与配套文件会一起列出来。".to_owned())
                .font(TextStyle::new(11.5, 400.0))
                .color(tok::text3())
                .wrap(),
        );
    }

    let (ref_t, ref_in, ref_out) = qc_fade_motion(s);
    right = right
        .key(ui.selected.clone().unwrap_or_default())
        .transition(ref_t)
        .transition_motion(ref_in, ref_out);
    let right = col()
        .key("qc-ref-scroll")
        .w(0.0)
        .grow(0.58)
        .min_w(0.0)
        .px(14.0)
        .py(12.0)
        .radius(8.0)
        .fill(tok::fill())
        .border(1.0, tok::border())
        .scroll(ScrollSpec { stick_bottom: false })
        .child(right);

    body = body.child(row().w_full().grow(1.0).min_h(0.0).gap(12.0).child(left).child(right));
    let _ = k;
    body
}

/// 质检页签切换与右侧预览切文件的淡入淡出过渡：
/// 进出同一时长与缓动，跟随系统动效设置。
/// `Transition::opacity()` 默认 `pop_layout = true`：退出的旧内容立刻离开布局流、原地淡出，
/// 新内容同时淡入，避免在纵向列里两份内容叠着把弹窗高度撑跳一下。
fn qc_fade_motion(s: &App) -> (Transition, Anim, Anim) {
    let ms = s.applied.motion_ms.min(180);
    if ms == 0 {
        return (Transition::none(), Anim::INSTANT, Anim::INSTANT);
    }
    let anim = Anim::new(Curve::tween(ms as f32 / 1000.0, Easing::EASE_IN_OUT));
    (Transition::opacity(), anim, anim)
}

/// 质检明细弹窗（压在详情抽屉之上，对应主线 QcDialog.vue）
pub fn qc_dialog(s: &App, k: &Kit) -> Option<El> {
    if !s.detail_qc_open {
        return None;
    }
    let idx = s.selected?;
    let m = s.mods.get(idx)?;
    let root = s.active_lib_root();
    let report = load_report(&root, m);
    let busy = s.detail_checking.as_deref() == Some(m.key.as_str());
    let redundant_cnt = report
        .as_ref()
        .and_then(|r| r.graph.as_ref())
        .map(|g| g.redundant.len())
        .unwrap_or(0);

    let header = row()
        .w_full()
        .px(26.0)
        .pt(18.0)
        .pb(12.0)
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            col()
                .gap(3.0)
                .min_w(0.0)
                .grow(1.0)
                .child(
                    text("质检结果".to_owned())
                        .font(TextStyle::new(14.5, 600.0))
                        .color(tok::text()),
                )
                .child(
                    text(format!(
                        "{} · {}",
                        m.custom_title.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or(&m.title),
                        m.key
                    ))
                        .font(TextStyle::new(11.5, 400.0))
                        .color(tok::text2())
                        .truncate(),
                ),
        )
        .child(
            row()
                .size(28.0, 28.0)
                .center()
                .radius(7.0)
                .hover_fill(tok::hover_strong())
                .cursor(rune::Cursor::Pointer)
                .label("关闭 (Esc)".to_owned())
                .on_press(|s: &mut App, _tx: &mut Tx| s.detail_qc_open = false)
                .child(icon(&X, 16.0).color(tok::text2())),
        );

    let mut dialog = col()
        .key("qc-dialog")
        .w(1120.0)
        .max_w((s.win_w as f32 - 64.0).max(420.0))
        .h(680.0)
        .max_h((s.win_h as f32 - 64.0).max(360.0))
        .radius(14.0)
        .fill(tok::panel())
        .border(1.0, tok::border_strong())
        .box_shadow(Shadow {
            x: 0.0,
            y: 24.0,
            blur: 64.0,
            spread: 0.0,
            color: tok::shadow().alpha(0.3),
            inset: false,
        })
        .modal::<App>(true, |s: &mut App| s.detail_qc_open = false)
        .on_escape(|s: &mut App, _tx: &mut Tx| s.detail_qc_open = false)
        .child(header);

    // 基础 / 详细 / 武器 页签：对齐主线 .qc-tabs / .qc-tab / .qc-tab-badge
    let mut tabs = row().w_full().gap(4.0).px(26.0).border_sides([0.0, 0.0, 1.0, 0.0], tok::border());
    let has_weapon = s.qc_weapon_report.as_ref().map(|r| r.is_weapon).unwrap_or(false);
    let weapon_count = s.qc_weapon_report.as_ref().map(|r| r.weapons.len()).unwrap_or(0);
    let mut tab_list: Vec<(u8, &str)> = vec![(0u8, "基础"), (1u8, "详细")];
    if has_weapon {
        tab_list.push((2u8, "武器"));
    }
    let tab = if s.qc_ui.tab == 2 && !has_weapon { 0 } else { s.qc_ui.tab };
    for (i, name) in tab_list {
        let active = tab == i;
        let mut t = row()
            .h(34.0)
            .px(14.0)
            .gap(5.0)
            .center_y()
            .cursor(rune::Cursor::Pointer)
            .label(name.to_owned())
            .on_press(move |s: &mut App, _tx: &mut Tx| {
                s.qc_ui.tab = i;
                if i == 2 {
                    crate::views::qc_weapon::ensure_report(s);
                }
            })
            .child(
                text(name.to_owned())
                    .font(TextStyle::new(12.0, if active { 600.0 } else { 400.0 }))
                    .color(if active { tok::text() } else { tok::text2() }),
            );
        if i == 1 && redundant_cnt > 0 {
            t = t.child(badge(&redundant_cnt.to_string(), "tab_warn").ml(5.0));
        }
        if i == 2 && weapon_count > 0 {
            t = t.child(badge(&weapon_count.to_string(), "tab_accent").ml(5.0));
        }
        if active {
            t = t.border_sides([0.0, 0.0, 2.0, 0.0], tok::accent());
        }
        tabs = tabs.child(t);
    }
    dialog = dialog.child(tabs);

    let mut content: El;
    if tab == 2 {
        content = crate::views::qc_weapon::weapon_page(s, k);
    } else {
        match &report {
            Some(r) => {
                if tab == 1 {
                    if let Some(g) = r.graph.as_ref() {
                        content = detail_page(s, g, r.scope.as_ref(), &s.qc_ui, k);
                    } else {
                        content = col().w_full().grow(1.0).center().child(
                            text("这份质检记录还没有引用图，点右下角「重新质检」生成。".to_owned())
                                .font(TextStyle::new(12.5, 400.0))
                                .color(tok::text3()),
                        );
                    }
                } else {
                    content = basic_page(r, m, k);
                }
            }
            None => {
                content = col().w_full().grow(1.0).center().child(
                    text(if busy { "正在读取 VPK 目录树…" } else { "这个包还没有质检记录。" }.to_owned())
                        .font(TextStyle::new(12.5, 400.0))
                        .color(tok::text3()),
                );
            }
        }
    }
    let (tab_t, tab_in, tab_out) = qc_fade_motion(s);
    content = content
        .key(format!("qc-page-{tab}"))
        .grow(1.0)
        .min_h(0.0)
        .transition(tab_t)
        .transition_motion(tab_in, tab_out)
        .scroll(ScrollSpec { stick_bottom: false });
    dialog = dialog.child(content);

    let ridx = idx;
    let rerun_label = if busy {
        "质检中…"
    } else if report.is_some() {
        "重新质检"
    } else {
        "立即质检"
    };
    dialog = dialog.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(10.0)
            .px(26.0)
            .pt(12.0)
            .pb(14.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], tok::border())
            .child(
                text(
                    if tab == 2 {
                        "武器改动 · 射速 / 伤害没改时取原版游戏数据，改了取 MOD 的 · 试听按实际射击循环连发（含拉栓 / 装填）"
                    } else {
                        "目录树 + 引用关系 · 配套文件按「主件 / 配套」成套标记"
                    }
                    .to_owned(),
                )
                .font(TextStyle::new(11.0, 400.0))
                .color(tok::text3())
                .truncate(),
            )
            .child(
                row()
                    .gap(6.0)
                    .child(
                        row()
                            .h(28.0)
                            .px(12.0)
                            .center_y()
                            .radius(7.0)
                            .fill(tok::fill())
                            .border(1.0, tok::border_strong())
                            .cursor(rune::Cursor::Pointer)
                            .label(rerun_label.to_owned())
                            .on_press(move |s: &mut App, _tx: &mut Tx| s.detail_verify(ridx))
                            .child(
                                text(rerun_label.to_owned())
                                    .font(TextStyle::new(11.5, 500.0))
                                    .color(tok::text()),
                            ),
                    )
                    .child(
                        row()
                            .h(28.0)
                            .px(12.0)
                            .center_y()
                            .radius(7.0)
                            .fill(tok::fill())
                            .border(1.0, tok::border_strong())
                            .cursor(rune::Cursor::Pointer)
                            .label("关闭".to_owned())
                            .on_press(|s: &mut App, _tx: &mut Tx| s.detail_qc_open = false)
                            .child(
                                text("关闭".to_owned())
                                    .font(TextStyle::new(11.5, 500.0))
                                    .color(tok::text()),
                            ),
                    ),
            ),
    );
    Some(
        el()
            .key("qc-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(crate::theme::tok::overlay())
            .backdrop_blur(3.0) // 主线 QcDialog .overlay: blur(3px)
            .center()
            .child(dialog),
    )
}
