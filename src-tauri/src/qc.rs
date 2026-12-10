//! 「质检」：不玩游戏、也不解包，只看 VPK 的目录树，判断这个包装进去到底会不会生效。
//!
//! 依据是 `docs/tag-taxonomy-v2-edge-cases.md` 里那批真实案例：一个包「看起来有几百个
//! 文件」，但路径全是错的——`sounds/` 多一个 s、整包套在 `left4dead2/` 下面、资产直接扔在
//! 包根。游戏一个都不读，可列表里它和正常包长得一模一样，只有进游戏才发现没效果。
//!
//! 判定只有一条主线：**有多少文件落在游戏真的会读的目录里**。
//! - `live > 0`：能用（警告照列，比如夹着作者工程文件、有几个路径写错了）；
//! - `live == 0`：**无效** —— 界面上打红标「无效」，也可以直接筛掉。
//!
//! 这里刻意不判「好不好」「是不是重复投稿」，那是标签体系（`content_tags.rs`）的事；
//! 质检只管「装了到底有没有用」。
//!
//! 全部规则都是**纯字符串判定**，不读文件内容，所以几千个包跑一遍也只是读目录树。

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::l4d2::vpk::VpkArchive;

/// 规则版本：判定逻辑变了就加一，`meta.json` 里版本对不上的报告作废。
pub const VERSION: u32 = 1;

/// 游戏真的会去读的顶层目录（Source 的搜索路径，L4D2 实际用的那些）。
const ROOTS: &[&str] = &[
    "materials/",
    "models/",
    "sound/",
    "scripts/",
    "particles/",
    "maps/",
    "missions/",
    "modes/",
    "resource/",
    "media/",
    "scenes/",
    "expressions/",
    "cfg/",
    "platform/",
    "bin/",
];

/// 作者的工程目录：资产确实在里面，但游戏不会去这里找。
const PROJECT_DIRS: &[&str] = &[
    "source files/",
    "source flies/",
    "sourcefiles/",
    "modelsrc/",
    "mapsrc/",
    "materialsrc/",
    "decompiled/",
    "decompile/",
    "_backup/",
    "backup/",
    "raw files/",
    "tutorial/",
];

/// 说明文档：包里有它们很正常，但一个都不算「功能」。
const DOC_EXTS: &[&str] = &[
    "txt", "doc", "docx", "pdf", "rtf", "md", "html", "htm", "url", "lnk", "xls", "xlsx", "ppt",
    "pptx", "odt", "epub",
];

/// 图片：包内截图（不是贴图，贴图是 `.vtf`）。
const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];

/// 包中包：内容还没展开，光看外壳什么都判不了。
const ARCHIVE_EXTS: &[&str] = &["7z", "zip", "rar", "vpk", "tar", "gz", "bz2", "xz"];

/// 作者工程文件：`【作者】.smd` `.qc` `.psd` 这些只有源引擎编译工具读。
const PROJECT_EXTS: &[&str] = &[
    "smd", "qc", "dmx", "psd", "blend", "max", "ma", "mb", "vmf", "vmx", "fbx", "obj", "3ds",
];

/// 目录名写错：命中就说明这批文件引擎根本看不见。
///
/// 长度优先——`vgui/vgui/` 必须排在 `vgui/` 前面，否则永远只命中短的那个。
const TYPO_ROOTS: &[&str] = &[
    "materials/vgui/vgui/",
    "materials/materials/",
    "materials/model/",
    "vgui/vgui/",
    "sounds/",
    "material/",
    "textures/",
    "texture/",
    "vgui/",
    "model/",
];

/// 一个文件按「游戏会不会读」归到哪一类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// 落在游戏目录里，会生效
    Live,
    /// 说明 / 封面 / 截图：本来就不算内容
    Aux,
    /// 作者工程文件
    Source,
    /// 包中包（压缩文件）
    Wrapped,
    /// 整包多套了一层目录
    Nested,
    /// 目录名写错
    Typo,
    /// 不在游戏命名空间里（根目录直放资产等）
    Foreign,
}

/// 单个文件归类的过程结果。
struct Classified {
    kind: Kind,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct QcCounts {
    /// 包内全部条目
    pub file_count: usize,
    /// 会生效的文件
    pub live: usize,
    /// 说明 / 封面 / 截图
    pub aux: usize,
    /// 作者工程文件
    pub source: usize,
    /// 压缩包（未展开）
    pub wrapped: usize,
    /// 整包多套了一层目录
    pub nested: usize,
    /// 目录名写错
    pub typo: usize,
    /// 不在游戏目录里 / 格式不读
    pub foreign: usize,
    /// 解包后的总字节数
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum QcLevel {
    Info,
    Warn,
    Error,
}

impl QcLevel {
    fn rank(self) -> u8 {
        match self {
            QcLevel::Error => 0,
            QcLevel::Warn => 1,
            QcLevel::Info => 2,
        }
    }
}

/// 一条质检结论。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QcIssue {
    /// 稳定标识，前端按它决定图标 / 折叠（`nested-root`、`typo-root` …）
    pub code: String,
    pub level: QcLevel,
    /// 一句话结论（列表里直接显示）
    pub title: String,
    /// 为什么、后果是什么（详情页里展开看）
    pub detail: String,
    /// 涉及多少个文件
    pub count: usize,
    /// 路径样例（最多 6 条，给人复核用）
    pub samples: Vec<String>,
}

/// 质检报告。跟着 MOD 走，存在它自己的 `meta.json` 里。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QcReport {
    pub version: u32,
    /// `ok` / `warn` / `invalid`。**只有 `invalid` 才打「无效」标**。
    pub verdict: String,
    /// 质检时间（毫秒）
    pub checked_at: u64,
    pub counts: QcCounts,
    pub issues: Vec<QcIssue>,
}

impl Default for QcReport {
    fn default() -> Self {
        Self {
            version: VERSION,
            verdict: "ok".to_string(),
            checked_at: 0,
            counts: QcCounts::default(),
            issues: Vec::new(),
        }
    }
}

impl QcReport {
    /// 「无效」= 装了不会生效。界面上的红标和筛选项都只看这一个值。
    pub fn invalid(&self) -> bool {
        self.verdict == "invalid"
    }

    pub fn summary(&self) -> QcSummary {
        QcSummary {
            verdict: self.verdict.clone(),
            checked_at: self.checked_at,
            file_count: self.counts.file_count,
            live: self.counts.live,
            issues: self.issues.len(),
        }
    }

    /// 打不开 / 解析失败也算「无效」，而且是最确定的那种。
    pub fn broken(reason: &str, checked_at: u64) -> Self {
        Self {
            version: VERSION,
            verdict: "invalid".to_string(),
            checked_at,
            counts: QcCounts::default(),
            issues: vec![QcIssue {
                code: "unparsable".to_string(),
                level: QcLevel::Error,
                title: "VPK 目录树读不出来".to_string(),
                detail: format!("{reason}。游戏加载这个文件时同样会失败，只能重新下载或删掉。"),
                count: 0,
                samples: Vec::new(),
            }],
        }
    }
}

/// 列表用的精简版：一整库几千条，详情里的样例路径没必要每条都带着走。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct QcSummary {
    pub verdict: String,
    pub checked_at: u64,
    pub file_count: usize,
    pub live: usize,
    pub issues: usize,
}

/// 路径的小写副本 + 去 `./`，后面的判定全用它。
fn normalize(path: &str) -> String {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    lower.trim_start_matches("./").to_string()
}

fn ext_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => "",
    }
}

fn has_ext(ext: &str, set: &[&str]) -> bool {
    !ext.is_empty() && set.contains(&ext)
}

/// 这个文件在包里的归类。
fn classify(path: &str) -> Classified {
    let p = normalize(path);
    let base = p.rsplit('/').next().unwrap_or(&p);
    let ext = ext_of(&p);
    let first = p.split('/').next().unwrap_or("");
    let classified = |kind: Kind| Classified { kind };

    // —— 1. 元数据 / 说明 / 截图：永远不算功能性内容 ——
    if base.starts_with("addonimage")
        || base == "addoninfo.txt"
        || base == "thumbs.db"
        || base == "desktop.ini"
        || base.starts_with("readme")
        || base.starts_with("read me")
    {
        return classified(Kind::Aux);
    }
    // `resource/`、`scripts/` 下的 txt 是真配置（字幕、方案、武器数值），不是说明
    if has_ext(ext, DOC_EXTS) && !p.starts_with("resource/") && !p.starts_with("scripts/") {
        return classified(Kind::Aux);
    }
    if has_ext(ext, IMAGE_EXTS)
        && (!p.contains('/') || p.contains("screenshot") || p.contains("截图"))
    {
        return classified(Kind::Aux);
    }

    // —— 2. 包中包 ——
    if has_ext(ext, ARCHIVE_EXTS) {
        return classified(Kind::Wrapped);
    }

    // —— 3. 作者工程文件 ——
    if has_ext(ext, PROJECT_EXTS) {
        return classified(Kind::Source);
    }
    if PROJECT_DIRS.iter().any(|dir| p.starts_with(dir)) {
        return classified(Kind::Source);
    }

    // —— 4. 目录名写错（必须排在「正规根目录」前面，否则 `materials/model/` 会被当成正常） ——
    if TYPO_ROOTS.iter().any(|wrong| p.starts_with(wrong)) {
        return classified(Kind::Typo);
    }

    // —— 5. 正规根目录 ——
    if ROOTS.iter().any(|root| p.starts_with(root)) {
        // 目录对了、格式不对：`materials/xxx/x.png` 这种游戏照样不读
        if has_ext(ext, IMAGE_EXTS)
            || (ext == "txt" && (first == "materials" || first == "models" || first == "sound"))
        {
            return classified(Kind::Foreign);
        }
        return classified(Kind::Live);
    }

    // —— 6. 整包多套了一层：第一段是作者名 / `left4dead2`，第二段才是真正的根 ——
    if let Some((_, rest)) = p.split_once('/') {
        if ROOTS.iter().any(|root| rest.starts_with(root)) {
            return classified(Kind::Nested);
        }
    }

    // —— 7. 其余都在游戏找不到的地方 ——
    classified(Kind::Foreign)
}

/// 按包内文件清单出报告。`entries` 是 `(路径, 解包后字节数)`。
///
/// 纯函数（除了时间戳），可以直接拿路径清单测，不用真造一个 VPK。
pub fn inspect<'a, I>(entries: I, checked_at: u64) -> QcReport
where
    I: IntoIterator<Item = (&'a str, u64)>,
{
    let mut counts = QcCounts::default();
    /// 样例按「类别」收集，一条问题字段里直接取对应那类的前几条
    fn sample_key(kind: Kind) -> &'static str {
        match kind {
            Kind::Live => "live",
            Kind::Aux => "aux",
            Kind::Source => "source",
            Kind::Wrapped => "wrapped",
            Kind::Nested => "nested",
            Kind::Typo => "typo",
            Kind::Foreign => "foreign",
        }
    }
    let mut samples: std::collections::BTreeMap<&'static str, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut garble: Vec<String> = Vec::new();
    let mut zero_byte = 0usize;
    let mut has_addoninfo = false;

    for (path, bytes) in entries {
        let c = classify(path);
        counts.file_count += 1;
        counts.bytes = counts.bytes.saturating_add(bytes);
        if bytes == 0 {
            zero_byte += 1;
        }
        if path.contains('\u{FFFD}') && garble.len() < 6 {
            garble.push(path.to_string());
        }
        if normalize(path).ends_with("addoninfo.txt") {
            has_addoninfo = true;
        }
        match c.kind {
            Kind::Live => counts.live += 1,
            Kind::Aux => counts.aux += 1,
            Kind::Source => counts.source += 1,
            Kind::Wrapped => counts.wrapped += 1,
            Kind::Nested => counts.nested += 1,
            Kind::Typo => counts.typo += 1,
            Kind::Foreign => counts.foreign += 1,
        }
        if c.kind != Kind::Live {
            let slot = samples.entry(sample_key(c.kind)).or_default();
            if slot.len() < 6 {
                slot.push(path.to_string());
            }
        }
    }

    let mut issues: Vec<QcIssue> = Vec::new();
    {
        let mut push = |code: &str,
                        level: QcLevel,
                        title: String,
                        detail: String,
                        count: usize,
                        sample_key: &str| {
            issues.push(QcIssue {
                code: code.to_string(),
                level,
                title,
                detail,
                count,
                samples: samples.get(sample_key).cloned().unwrap_or_default(),
            });
        };

        // 1. 空包
        if counts.file_count == 0 {
            push(
                "empty",
                QcLevel::Error,
                "包是空的".to_string(),
                "目录树里一个文件都没有。游戏会把它当成空 addon，装了等于没装。".to_string(),
                0,
                "",
            );
        }

        // 2. 没有任何文件落在游戏目录里 —— 判定「无效」的唯一充分条件
        if counts.file_count > 0 && counts.live == 0 {
            let mut why = Vec::new();
            if counts.aux > 0 {
                why.push(format!("{} 个说明 / 截图", counts.aux));
            }
            if counts.wrapped > 0 {
                why.push(format!("{} 个压缩包", counts.wrapped));
            }
            if counts.source > 0 {
                why.push(format!("{} 个作者工程文件", counts.source));
            }
            if counts.nested > 0 {
                why.push(format!("{} 个文件多套了一层目录", counts.nested));
            }
            if counts.typo > 0 {
                why.push(format!("{} 个文件目录名写错", counts.typo));
            }
            if counts.foreign > 0 {
                why.push(format!("{} 个文件不在游戏目录里", counts.foreign));
            }
            push(
                "no-functional",
                QcLevel::Error,
                "没有任何文件会被游戏读取".to_string(),
                format!(
                    "{}。这个包装进 addons 里不会改变游戏里的任何东西。",
                    why.join("、")
                ),
                counts.file_count,
                "",
            );
        }

        // 3. 整包多套一层（哪怕还有别的文件能用，也值得说）
        if counts.nested > 0 {
            push(
                "nested-root",
                if counts.live == 0 {
                    QcLevel::Error
                } else {
                    QcLevel::Warn
                },
                format!("{} 个文件多套了一层目录", counts.nested),
                "路径以 left4dead2/、addons/ 或作者自建的名字开头。游戏只从 addons 根往下找，\
             这一层不会被剥掉——要么重新打包去掉它，要么这些文件就白放了。"
                    .to_string(),
                counts.nested,
                "nested",
            );
        }

        // 4. 目录名写错
        if counts.typo > 0 {
            push(
                "typo-root",
                if counts.live == 0 {
                    QcLevel::Error
                } else {
                    QcLevel::Warn
                },
                format!("{} 个文件的目录名写错", counts.typo),
                "典型是 sounds/（多一个 s）、material/（少一个 s）、materials/model/（少一个 s）。\
             名字不对，引擎就当这些文件不存在。"
                    .to_string(),
                counts.typo,
                "typo",
            );
        }

        // 5. 不在游戏目录里（根目录直放资产、格式不对）
        if counts.foreign > 0 {
            push(
                "foreign-paths",
                if counts.live == 0 {
                    QcLevel::Error
                } else {
                    QcLevel::Warn
                },
                format!("{} 个文件不在游戏目录里", counts.foreign),
                "资产要么直接扔在包根，要么塞在 tutorial/、source files/ 里，或者扩展名不对\
             （materials 里放 png 而不是 vmt/vtf）。这几类游戏都不会读。"
                    .to_string(),
                counts.foreign,
                "foreign",
            );
        }

        // 6. 包中包
        if counts.wrapped > 0 {
            push(
                "wrapped",
                if counts.live == 0 {
                    QcLevel::Error
                } else {
                    QcLevel::Warn
                },
                format!("{} 个压缩包没有展开", counts.wrapped),
                "真正的内容还在 .7z/.zip 里，得自己解出来再打成 VPK。质检不会去解压它。"
                    .to_string(),
                counts.wrapped,
                "wrapped",
            );
        }

        // 7. 工程文件 / 说明：只是噪音，不影响能不能用
        if counts.source > 0 {
            push(
                "project-files",
                QcLevel::Info,
                format!("夹带 {} 个作者工程文件", counts.source),
                "占体积、不影响使用。作者把自己的 .smd/.qc/psd 一起打进来了。".to_string(),
                counts.source,
                "source",
            );
        }
        if counts.aux > 0 {
            push(
                "docs",
                QcLevel::Info,
                format!("{} 个说明 / 截图", counts.aux),
                "这类文件游戏不读，正常情况下无害；包里只剩它们时这个包就是「无效」。".to_string(),
                counts.aux,
                "aux",
            );
        }
    }

    // 8. 文件名乱码（GBK 被按 UTF-8 读）——不影响判定，但影响可信度
    if !garble.is_empty() {
        issues.push(QcIssue {
            code: "garble".to_string(),
            level: QcLevel::Info,
            title: format!("{} 个文件名是乱码", garble.len()),
            detail:
                "作者打包时文件名编码是 GBK，读出来就成了问号。文件本身没坏，只是名字认不出来。"
                    .to_string(),
            count: garble.len(),
            samples: garble,
        });
    }

    if !has_addoninfo {
        issues.push(QcIssue {
            code: "no-addoninfo".to_string(),
            level: QcLevel::Info,
            title: "没有 addoninfo.txt".to_string(),
            detail: "不影响加载，但游戏里的名字会退回文件名，标题和作者也不会显示。".to_string(),
            count: 0,
            samples: Vec::new(),
        });
    }

    if zero_byte > 0 {
        issues.push(QcIssue {
            code: "zero-byte".to_string(),
            level: QcLevel::Warn,
            title: format!("{zero_byte} 个文件是 0 字节"),
            detail: "占位文件或打包时漏了数据。模型、贴图是 0 字节的话游戏里显示不出来。"
                .to_string(),
            count: zero_byte,
            samples: Vec::new(),
        });
    }

    // 严重度排序：错误在前，同级里涉及文件多的在前
    issues.sort_by(|a, b| {
        a.level
            .rank()
            .cmp(&b.level.rank())
            .then(b.count.cmp(&a.count))
    });

    let verdict = if counts.file_count == 0 || counts.live == 0 {
        "invalid"
    } else if issues.iter().any(|i| i.level != QcLevel::Info) {
        "warn"
    } else {
        "ok"
    };

    QcReport {
        version: VERSION,
        verdict: verdict.to_string(),
        checked_at,
        counts,
        issues,
    }
}

/// 对一个真实的 VPK 跑质检。**打不开也算结果**（`invalid` + 原因），不抛错：
/// 用户点质检就是想听结论，报个 IO 错误等于什么都没说。
pub fn run(path: &Path) -> QcReport {
    let checked_at = crate::l4d2::addons::now_millis();
    match VpkArchive::open(path) {
        Ok(vpk) => inspect(
            vpk.entries
                .iter()
                .map(|e| (e.path.as_str(), e.preload.len() as u64 + e.length as u64)),
            checked_at,
        ),
        Err(err) => QcReport::broken(&err.to_string(), checked_at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(paths: &[&str]) -> QcReport {
        inspect(paths.iter().map(|p| (*p, 1024u64)), 1)
    }

    fn codes(r: &QcReport) -> Vec<&str> {
        r.issues.iter().map(|i| i.code.as_str()).collect()
    }

    #[test]
    fn healthy_pack_is_ok() {
        let r = report(&[
            "addoninfo.txt",
            "materials/models/v_models/v_ak47.vmt",
            "materials/models/v_models/v_ak47.vtf",
            "models/v_models/v_ak47.mdl",
            "models/v_models/v_ak47.vvd",
            "sound/weapons/ak47_fire.wav",
        ]);
        assert_eq!(r.verdict, "ok", "{:?}", r.issues);
        assert_eq!(r.counts.live, 5);
        assert_eq!(r.counts.aux, 1);
        assert!(!r.invalid());
        // 没有 addoninfo 才提示，这里有，不该出现
        assert!(!codes(&r).contains(&"no-addoninfo"));
    }

    #[test]
    fn shell_pack_is_invalid() {
        // 3115433358 / 3705096470 那种「只有说明/截图」的空壳
        let r = report(&[
            "read me!!.docx",
            "screenshot 2026-04-12.png",
            "addoninfo.txt",
        ]);
        assert_eq!(r.verdict, "invalid");
        assert!(codes(&r).contains(&"no-functional"), "{:?}", r.issues);
        assert_eq!(r.counts.live, 0);
    }

    #[test]
    fn wrapped_archive_alone_is_invalid() {
        let r = report(&["skadi voice replace louis.7z", "addoninfo.txt"]);
        assert_eq!(r.verdict, "invalid");
        assert!(r
            .issues
            .iter()
            .any(|i| i.code == "wrapped" && i.level == QcLevel::Error));
    }

    #[test]
    fn nested_root_is_not_readable() {
        // E03：整包多套一层
        let r = report(&[
            "left4dead2/sound/player/coach/voice_01.wav",
            "left4dead2/materials/vgui/hud.vmt",
        ]);
        assert_eq!(r.verdict, "invalid");
        assert_eq!(r.counts.nested, 2);
        assert_eq!(r.counts.live, 0);
        assert!(codes(&r).contains(&"nested-root"));
    }

    #[test]
    fn arbitrary_wrapper_dir_also_counts_as_nested() {
        // 作者把整个包塞进自己起的目录里（E03 的 bluearchive_music_mod/）
        let r = report(&["bluearchive_music_mod/sound/music/bgm.wav"]);
        assert_eq!(r.counts.nested, 1);
        assert_eq!(r.verdict, "invalid");
    }

    #[test]
    fn typo_root_is_called_out() {
        // E05：sounds/ 多一个 s
        let r = report(&[
            "sounds/player/hunter/hurt1.wav",
            "materials/models/x.vmt",
            "materials/models/x.vtf",
        ]);
        assert_eq!(r.verdict, "warn", "{:?}", r.issues);
        assert_eq!(r.counts.typo, 1);
        let issue = r
            .issues
            .iter()
            .find(|i| i.code == "typo-root")
            .expect("要有写错目录");
        assert!(issue.detail.contains("多一个 s"), "{}", issue.detail);
    }

    #[test]
    fn materials_model_missing_s_is_typo_not_live() {
        // `materials/model/` 少了 s：不能因为前缀是 materials/ 就当正常
        let r = report(&[
            "materials/model/props/crate.vmt",
            "materials/model/props/crate.vtf",
        ]);
        assert_eq!(r.counts.typo, 2);
        assert_eq!(r.verdict, "invalid");
    }

    #[test]
    fn root_level_assets_are_foreign() {
        // E06：资产直接扔在包根
        let r = report(&["v_ak47.mdl", "v_ak47.vtf", "ak47.wav"]);
        assert_eq!(r.counts.foreign, 3);
        assert_eq!(r.verdict, "invalid");
    }

    #[test]
    fn tutorial_assets_are_project_files() {
        // E04：资产埋在 tutorial/ 里
        let r = report(&["tutorial/materials/models/x.vmt", "tutorial/models/x.mdl"]);
        assert_eq!(r.counts.source, 2);
        assert_eq!(r.verdict, "invalid");
    }

    #[test]
    fn png_inside_materials_is_not_live() {
        let r = report(&[
            "materials/models/x.png",
            "materials/models/x.vmt",
            "materials/models/x.vtf",
        ]);
        assert_eq!(r.counts.foreign, 1);
        assert_eq!(r.counts.live, 2);
        assert_eq!(r.verdict, "warn");
    }

    #[test]
    fn project_files_and_docs_stay_ok() {
        // 工程文件和说明只是噪音：有活文件就还是能用，所以只出 Info、不降级
        let r = report(&[
            "models/v_models/v_ak47.mdl",
            "modelsrc/v_ak47.smd",
            "materials/models/v_ak47.vmt",
            "readme.txt",
        ]);
        assert_eq!(r.verdict, "ok", "{:?}", r.issues);
        assert_eq!(r.counts.source, 1);
        assert_eq!(r.counts.live, 2);
        assert!(r.issues.iter().all(|i| i.level == QcLevel::Info));
    }

    #[test]
    fn zero_byte_files_are_reported() {
        let r = inspect(
            [
                ("models/x.mdl", 0u64),
                ("materials/x.vmt", 10),
                ("materials/x.vtf", 10),
            ],
            1,
        );
        assert!(codes(&r).contains(&"zero-byte"));
        assert_eq!(r.verdict, "warn");
    }

    #[test]
    fn garble_names_only_raise_info() {
        let r = report(&[
            "sound/player/x/hurt1.wav",
            "sound/player/x/\u{FFFD}\u{FFFD}\u{FFFD}.wav",
            "materials/x.vmt",
        ]);
        let issue = r
            .issues
            .iter()
            .find(|i| i.code == "garble")
            .expect("要认出乱码");
        assert_eq!(issue.level, QcLevel::Info);
        assert_eq!(r.verdict, "ok", "乱码不影响能不能用");
    }

    #[test]
    fn broken_archive_is_invalid_with_reason() {
        let r = QcReport::broken("签名不匹配", 1);
        assert!(r.invalid());
        assert_eq!(r.issues[0].code, "unparsable");
    }

    #[test]
    fn summary_carries_verdict_for_list() {
        let r = report(&["readme.txt"]);
        let s = r.summary();
        assert_eq!(s.verdict, "invalid");
        assert_eq!(s.file_count, 1);
    }
}
