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

use crate::qc_engine::vpk::VpkArchive;

/// 规则版本：判定逻辑变了就加一，`meta.json` 里版本对不上的报告作废。
///
/// 2：`missions/*.txt`、`maps/*_particles.txt`、`maps/*_level_sounds.txt` 从「说明」改判为「会生效」。
/// 3：`addoninfo.txt` / `addonimage.*` / `thumbs.db` / `desktop.ini` 单独归为元数据，不再当问题列。
/// 4：`maps/*_entities*.txt`（各模式实体表）从「说明」改判为「会生效」。
/// 5：目录名写错的材质若被模型贴图引用（双前缀 `materials/materials/…`），改判为「会生效」，
///    并单列一条说明；只有没有任何模型引用的才算真写错。
/// 6：报告带引用图（VMT→VTF / MDL→VMT / 脚本→资源 / RES→图片 + 配套文件），
///    并标出「没有任何入边」的冗余文件。
/// 7：冗余判定参考原版 pak01 音效脚本里的 `"wave"` 引用。
/// 8：引用图带「覆盖原版」标记（官方 pak + 散装目录的路径索引）与每个文件的入边数；
///    修 VMT 解析（带引号的键）、补 `$lightwarptexture`。
/// 9：覆盖原版的文件不再算冗余（引用它的是官方包里的 VMT / 模型，我们不解官方包）。
/// 10：引用图修了五处误判——不读 VVD/VTX/PHY/ANI 省预算并把「没读成」计入结论、
///     BSP 的 lump 43/44 用内容自证、VMT 参数补全、脚本补 `particles/` 与图片键、
///     原版散装索引覆盖 DLC / update。
/// 11：模型贴图名的负偏移（`szNameIndex` 相对结构体，Valve 的枪模全是负数）、
///     脚本清单里的反斜杠路径（`materials\x\y.vmt`）。
/// 12：BSP 的 lump 表字段顺序按版本走（v20 是 fileofs 在前、v21 是 version 在前），
///     移植来的老地图（jap / dworld 那类）否则一张贴图都认不出来。
/// 13：300 个包复核出来的六处——路径里的连续 `/` 折叠（`materials//…` 的边全废）、
///     `missions` 的 `OuttroImage` 图片键、`maps/missions/modes` 不再整片豁免冗余、
///     VMT 值不合法时只前进一格（`$frame` 吞掉后面的真键）、`.vpk` 扩展名不再被剥、
///     原版散装索引补上内容根直属文件（`lights.rad` / `cfg` / `maplist.txt` / `reslists`）。
/// 14：MDL 的配套后缀补上 `.dx80.vtx` / `.sw.vtx`（`vtx` 的三种顶点格式都成套显示，
///     原先只列 `.dx90.vtx`，另两种在质检树里没有「配套」标）。
/// 15：`source` / `aux` / `foreign` / `redundant` 各带一份体积（`*Bytes`），
///     界面上能直接看出「这几类垃圾占了多少」。老报告没有这四个字段，`default` 补 0，
///     所以版本号要跟着走——否则旧报告会显示成「0 字节」。
/// 16：冗余判「传递性」——引用方自己也是冗余的，被它引用的文件跟着算冗余
///     （作者改名留下的死 VMT 指着的那张 VTF，以前会显示「被引用 1」）。
///     `referenced` 的含义也跟着变：只数**活着的**引用方。
/// 17：`.qci`（QC 的 include 片段）/ `.vta`（顶点动画源文件）补进工程文件表——
///     它们是 studiomdl 的输入，游戏一个字节都不读。`.qci` 原先漏在表外，
///     落在 `models/` 根下就被算成「会生效」。
/// 18：`maps/*_commentary.txt`（地图旁白/实体注入文件，如 3603551558 覆盖
///     `c7m3_port_commentary.txt` 来加实体）从「说明」改判为「会生效」。
/// 19：`maps/*_commentary_original.txt` 单独归为「不读」（作者备份，不是说明/截图），
///     计数与文件标签都和说明文档分开；引用图的边标注目标是否为原版自带文件。
/// 20：用 VPK 目录里的 CRC32 比对 MOD 文件与原版 VPK 文件：命中备份后缀且 CRC 一致
///     的归为「备份」，标签写明是哪一个原版文件的备份。只比 VPK 对 VPK，不读内容。
/// 21：引用图的文件节点新增 `entry` 标记：引擎按固定名自动加载的 VScript 入口
///     （`mapspawn[_addon].nut` 等）在质检树上单独标「入口」，这类文件无需引用。
/// 22：再新增 `script` 标记：`scripts/vscripts/` 下的普通 `.nut`（非入口、靠
///     `IncludeScript` 加载，如 `unlimited_throwables.nut`）标「脚本」。
/// 26：工程文件提示文案重写（补 `.vcc` 等类型，去掉「一个字节都不读」这种口语），
///     旧缓存里的报告要重算一次才会换成新文案。
/// 27：引用图解析 BSP 实体直接挂的音频（`ambient_generic.message`、
///     `func_tracktrain` 的 StartSound / StopSound / MoveSound），
///     地图里的音乐不再被误判成冗余（141632373 的 9 首音乐）。
/// 28：BSP 实体引用补全：worldspawn `skyname` → 六面天空盒材质、实体 `model` → 模型、
///     贴花 / 绳子 / 精灵 / 太阳 / 烟雾等材质字段、`vscripts` → 脚本、`SceneFile` → 场景；
///     音频字段改为按扩展名识别（补上 `func_door` / `func_elevator` 等的声音键）。
///     skybox 目录不再被误判成冗余。
/// 29：天空盒材质从「地图贴图」拆出单独的引用类型「天空盒」。
/// 30：地图套件组补上关卡脚本：`maps/<地图>_level_sounds.txt`、`_particles.txt`、
///     `_commentary.txt`、`_entities*.txt` 与同名 `.bsp` 归为同一套（Companion 边）。
/// 31：BSP 实体材质字段过滤数字枚举：`func_breakable.material` 的 0/1/2 不是贴图路径，
///     不再拼出假的 `materials/0.vmt` 报缺失。
/// 32：缺失引用核查后的解析修复：
///     - SoundScript `"wave"` 值剥掉任意组合的前缀控制符（`(@#`、`^)`、`@#(`…）；
///     - VMT：`$bottommaterial` / `$crackmaterial` 按材质补 `.vmt`，贴图名误带 `.vmt`
///       扩展名时剥掉，跳过纯数字值与 `animatedTextureVar` 这类代理变量；
///     - 模型材质按贴图名分组：多个 cdtexture 目录只取命中的候选，不再成倍报缺失；
///     - `light_spot.texturename` 是投影灯 cookie，按 `.vtf` 查（原版 flashlight001 命中）；
///     - 近战脚本 TextureData 的 `"file"` 键名不再被当成图标名；
///     - `missions/*.txt` 在文件树里标「战役脚本」。
/// 33：冗余核查后的解析补漏：
///     - 粒子文件（.pcf）里的 `material` 字段 → `materials/...vmt`（粒子材质引用）；
///     - 战役清单 `posterImage_widescreen` 宽屏加载海报；
///     - 近战脚本 TextureData 的 `"file"` 值（HUD 图标）真正被解析出来。
/// 34：解析 BSP 内嵌 pakfile 里的 VMT 补丁（`include` 基础材质、wvt_patch 贴图），
///     overlay 贴过的基础材质不再被误判冗余；原版 VMT 点名的包内贴图
///     （给原版材质补缺失贴图）也算被引用。
/// 35：解析 `.nut` / `.nuc` 脚本里的路径，以及相对 `sound/` 写的声音名
///     （`PrecacheSound("cloaker/cloaker_attack.wav")`）。
/// 36：解析 MDL 内嵌的模型组引用（`anim_*.mdl` → `xnim_*.mdl` / `xdreanims/*.mdl`）
/// 37：零引用且不覆盖原版的独立 `.mdl` 也纳入冗余判定；BSP game lump `prps`
///     静态道具字典补全地图对模型的引用（避免静态道具模型被误判冗余）
/// 38：补全 BSP cubemap 区块（lump 42）与水体深度补丁对贴图 / 材质的引用；
///     MDL 贴图目录允许空串（Portal 2 模型把完整路径写在贴图名里）
/// 39：新增「没有封面 addonimage」提示（Info 级，不影响 verdict）；旧报告重算一次才会出现。
/// 40：合集联合质检——同一合集的多个分包并成一张引用图再按包投影（跨包引用不再算缺失，
///     只被兄弟包引用的文件不再算冗余）；报告带 `scope`，引用图带 `part` / `fromPart`。
/// 41：VMT `$fallbackmaterial` 按回退材质（.vmt）建边、BSP `env_screenoverlay`
///     的 `OverlayNameN` 按屏幕叠加材质建边（Back To School 的 `_dx8/_dx60` 材质、
///     `bts/screen_vaccine1..4`、`bts/100_alpha` 不再被误判冗余）。
/// 42：`.phy` `break` 块点名的碎块（gib）模型建边（内嵌 VPK 音效脚本那条已撤，见 43）。
/// 43：撤掉「内嵌 VPK 里的脚本」建边——引擎不会挂载 addon VPK 内部的子 VPK
///     （`pak01_dir.vpk` 只是个普通文件条目，这里它甚至位于 ` /` 目录下、不在根上），
///     只被它 `"wave"` 点名的语音按实际不会被加载算，仍归冗余。
/// 44：喷漆包清单 `scripts/sprays_manifest.txt` 点名的 vtf 建边到 `materials/vgui/logos/`
///     下的 vmt/vtf（工坊喷漆包整包 32 个材质原被误判冗余）。
/// 45：引用图补两类漏解析的引用——普通武器脚本（`scripts/weapon_*.txt`）的
///     `TextureData "file"` HUD 图标（规则 33 只覆盖了近战脚本，Volk/EMC 这类
///     武器 HUD 包的图标 vmt/vtf 被误判冗余），以及 RES 的 `"resourcefile"` /
///     `"#base"` res→res 引用（自定义主菜单的整批弹窗 res 被误判冗余）。
pub const VERSION: u32 = 45;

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
///
/// `qci` 是 `.qc` 的 include 片段（`$include` 进来的一段素材声明），`vta` 是
/// 顶点动画的源文件——两者都只给 studiomdl 当输入，游戏运行时不会打开。
/// `vcc` 是调色工具的颜色校正工程文件（DMX 操作列表），导出成 `.raw` /
/// `.pwl.raw` 后才被游戏加载。
const PROJECT_EXTS: &[&str] = &[
    "smd", "qc", "qci", "vta", "dmx", "psd", "blend", "max", "ma", "mb", "vmf", "vmx", "fbx",
    "obj", "3ds", "vcc",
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
    /// 元数据：`addoninfo.txt`、`addonimage.*`、系统垃圾文件
    ///
    /// 游戏只在「附加内容」列表里用它们显示标题和缩略图，不进游戏世界。
    /// 每个正常的包都有一份，**不算问题**，所以单独一类：不产生结论文，也不进
    /// 「会生效 x / y」的分母。
    Meta,
    /// 说明 / 封面 / 截图：本来就不算内容
    Aux,
    /// 游戏明确不会读的备份副本（如 `maps/*_commentary_original.txt`）
    ///
    /// 不是说明文档，也不是路径写错：作者把原版文件拷了一份放在包里，
    /// 引擎只认 `maps/<地图>_commentary.txt`，这份带后缀的不会被读取。
    Unread,
    /// CRC32 确认与原版 VPK 文件相同的备份副本（`*_original.txt` 等）
    Backup,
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
    /// 元数据（`addoninfo.txt` / 封面 / 系统垃圾）：不进游戏，但也不算问题
    pub meta: usize,
    /// 说明 / 封面 / 截图
    pub aux: usize,
    /// 游戏明确不会读的备份副本（`maps/*_commentary_original.txt`）
    pub unread: usize,
    /// CRC32 确认与原版 VPK 文件相同的备份副本
    pub backup: usize,
    /// 作者工程文件
    pub source: usize,
    /// 压缩包（未展开）
    pub wrapped: usize,
    /// 整包多套了一层目录
    pub nested: usize,
    /// 目录名写错（且没有任何模型引用）
    pub typo: usize,
    /// 看着像目录名写错、但被模型贴图引用因而会生效
    pub model_refs: usize,
    /// 不在游戏目录里 / 格式不读
    pub foreign: usize,
    /// 冗余文件：属于「被引用才加载」的资源，但没有任何文件指向它
    pub redundant: usize,
    /// 覆盖原版同名路径的文件数（装了会顶掉官方文件）
    pub overrides: usize,
    /// 解包后的总字节数
    pub bytes: u64,
    /// 作者工程文件占的体积
    pub source_bytes: u64,
    /// 说明 / 封面 / 截图占的体积
    pub aux_bytes: u64,
    /// 游戏不会读的备份副本占的体积
    pub unread_bytes: u64,
    /// CRC32 确认的原版备份副本占的体积
    pub backup_bytes: u64,
    /// 游戏目录里没有、因而不读的文件占的体积
    pub foreign_bytes: u64,
    /// 冗余文件占的体积
    pub redundant_bytes: u64,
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
    /// 涉及的完整路径清单（可能几百条，界面限高滚动）
    pub samples: Vec<String>,
}

/// 合集联合质检的范围（哪些分包一起算的、当时各自的文件状态）。
///
/// 只在「这个文件属于一个有多个有效成员（vpk 且存在）的合集」时才写；
/// 单包质检（不在合集 / 合集只剩自己）为 `None`。缓存比对靠 `fp`：
/// 成员名单或任一成员的 size / mtime 变了，旧报告就作废重算。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct QcScope {
    /// 合集 id（`groups.json` 的 `id`）
    pub group_id: String,
    /// 合集名（界面显示「已联合合集『xxx』」）
    pub name: String,
    /// 参与联合建图的成员（库内文件名，合集成员顺序）
    pub members: Vec<String>,
    /// 指纹：成员 + 各自 size/mtime；任一变化即作废
    pub fp: String,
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
    /// 引用图：目录树 + 四类引用关系 + 冗余清单。老报告没有这段，`default` 补空。
    #[serde(default)]
    pub graph: crate::qc_engine::ref_graph::RefGraph,
    /// 这次是联合合集里其他分包一起算的（单包质检为 `None`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<QcScope>,
}

impl Default for QcReport {
    fn default() -> Self {
        Self {
            version: VERSION,
            verdict: "ok".to_string(),
            checked_at: 0,
            counts: QcCounts::default(),
            issues: Vec::new(),
            graph: crate::qc_engine::ref_graph::RefGraph::default(),
            scope: None,
        }
    }
}

impl QcReport {
    /// 「无效」= 装了不会生效。界面上的红标和筛选项都只看这一个值。
    pub fn invalid(&self) -> bool {
        self.verdict == "invalid"
    }

    /// 规则版本还对不对得上。对不上就当没质检过——旧规则算出来的「冗余 / 覆盖」
    /// 可能是错的，宁可让用户重跑一次，也不能把旧结论当新事实显示。
    pub fn is_current(&self) -> bool {
        self.version == VERSION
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
            graph: crate::qc_engine::ref_graph::RefGraph::default(),
            scope: None,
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

/// 只取分类名字，给引用图的目录树标颜色用。
pub(crate) fn category_of(path: &str) -> &'static str {
    match classify(path).kind {
        Kind::Live => "live",
        Kind::Meta => "meta",
        Kind::Aux => "aux",
        Kind::Unread => "unread",
        Kind::Backup => "backup",
        Kind::Source => "source",
        Kind::Wrapped => "wrapped",
        Kind::Nested => "nested",
        Kind::Typo => "typo",
        Kind::Foreign => "foreign",
    }
}

/// 从「备份文件名」反推它备份的原版路径。
///
/// 只认常见备份后缀，避免把普通文件错认成备份：
/// `maps/c7m3_port_commentary_original.txt` → `maps/c7m3_port_commentary.txt`，
/// `foo.nut.bak` → `foo.nut`，`bar.txt~` → `bar.txt`。
fn backup_base(path: &str) -> Option<String> {
    let p = normalize(path);
    let (dir, file) = match p.rsplit_once('/') {
        Some((d, f)) => (d, f),
        None => ("", p.as_str()),
    };
    if file.is_empty() {
        return None;
    }
    let with_dir = |name: String| {
        if dir.is_empty() {
            name
        } else {
            format!("{dir}/{name}")
        }
    };
    // 整段后缀：`.bak` / `.orig` / `~` 这类直接加在文件名后
    let lower = file.to_ascii_lowercase();
    for marker in [".bak", ".orig", ".original", ".backup", "~"] {
        if lower.ends_with(marker) {
            let stem = &file[..file.len() - marker.len()];
            if !stem.is_empty() {
                return Some(with_dir(stem.to_string()));
            }
        }
    }
    // 主名尾部标记：`xxx_original.txt` 这种，标记在扩展名之前
    let (stem, ext) = match file.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, e),
        _ => (file, ""),
    };
    let lower_stem = stem.to_ascii_lowercase();
    for marker in [
        "_original",
        "_backup",
        "_bak",
        "_orig",
        "-original",
        "-backup",
        "_copy",
        " (copy)",
        "（副本）",
        "_old",
    ] {
        if lower_stem.ends_with(marker) {
            let base = &stem[..stem.len() - marker.len()];
            if base.is_empty() {
                continue;
            }
            let name = if ext.is_empty() {
                base.to_string()
            } else {
                format!("{base}.{ext}")
            };
            return Some(with_dir(name));
        }
    }
    None
}

/// 用 VPK 目录树里的 CRC32 找「MOD 文件是原版文件的备份」。
///
/// 只比 VPK 对 VPK：原版散装文件没有目录 CRC，不参与；不读任何文件内容。
/// CRC 只覆盖数据段，带 preload 的条目跳过（两边都跳过，避免误判）。
fn detect_backups(vpk: &VpkArchive) -> std::collections::HashMap<String, crate::qc_engine::ref_graph::BackupInfo> {
    detect_backups_with(vpk, crate::qc_engine::vanilla::get())
}

/// `detect_backups` 的可注入版本：测试里传一份临时 `Vanilla`，不依赖全局 OnceCell。
fn detect_backups_with(
    vpk: &VpkArchive,
    vanilla: &crate::qc_engine::vanilla::Vanilla,
) -> std::collections::HashMap<String, crate::qc_engine::ref_graph::BackupInfo> {
    let mut out = std::collections::HashMap::new();
    for entry in &vpk.entries {
        if entry.crc == 0 || !entry.preload.is_empty() {
            continue;
        }
        let Some(base) = backup_base(&entry.path) else {
            continue;
        };
        let Some(vanilla) = vanilla.entry_of(&base) else {
            continue;
        };
        // sources 按优先级排好，先命中哪个就把「原版的哪一份」记成哪个
        for src in &vanilla.sources {
            if src.kind != "vpk" || src.crc == 0 || src.crc != entry.crc {
                continue;
            }
            out.insert(
                normalize(&entry.path),
                crate::qc_engine::ref_graph::BackupInfo {
                    path: vanilla.path.clone(),
                    source: src.label.clone(),
                    crc: entry.crc,
                },
            );
            break;
        }
    }
    out
}

/// 路径的小写副本 + 去 `./`、去前导与连续 `/`，后面的判定全用它。
/// `model_refs` 也要用同一份规范，才能和 VPK 里的路径对上。
///
/// **连续 `/` 必须折叠**：VMT 里 `$basetexture "/brophis/gate/horizonb"` 是合法写法
/// （作者把路径当绝对路径写），拼上 `materials/` 前缀后就成了 `materials//…`，
/// 与目录树里的 `materials/brophis/gate/horizonb.vtf` 永远对不上——整张引用图的
/// 边全废，真在用的贴图被算成「没人引用」。前导 `/` 同理（引擎的路径都相对于
/// 游戏目录，绝对的写法在 Windows 上也不成立）。
pub(crate) fn normalize(path: &str) -> String {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let mut out = String::with_capacity(lower.len());
    for ch in lower.trim_start_matches("./").chars() {
        if ch == '/' && (out.is_empty() || out.ends_with('/')) {
            continue;
        }
        out.push(ch);
    }
    out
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

/// 名字像说明文档、但引擎真的会读的那几个 `.txt`。
///
/// 它们本来就在 `ROOTS` 里，只是因为扩展名是 txt，被「说明文档」那条规则提前截走了：
///
/// - `missions/<战役>.txt` —— 战役清单：关卡顺序、支持的模式都写在里面；
/// - `maps/<地图>_particles.txt` —— 每图粒子清单（2011-03-11 更新开始支持）；
/// - `maps/<地图>_level_sounds.txt` —— 关卡音效清单，`ambient_generic` 按名字取用；
/// - `maps/<地图>_entities*.txt` —— 各模式的实体表：`_entities.txt` 是基础那份，
///   `_entities_holdout`（生存）、`_entities_versus`、`_entities_scavenge`、
///   `_entities_gunhunt`、`_entities_gdef` 这些按模式各一份。新变异还会加新后缀，
///   所以这里按 `_entities` 前缀认，不写死清单。
/// - `maps/<地图>_commentary.txt` —— 地图的 `"Entities"` 块（原版放 `info_remarkable`，
///   也有 MOD 整份覆盖它来给原版地图加实体/逻辑，如 3603551558）。
///   只认 `<地图>_commentary.txt` 本身；作者备份的 `*_commentary_original.txt` 不读。
///
/// 只认 `maps/` 下直接放的那几种，别处的 txt 仍然是说明。
fn engine_txt(path: &str) -> bool {
    if path.starts_with("missions/") {
        return true;
    }
    let Some(file) = path.strip_prefix("maps/") else {
        return false;
    };
    if file.contains('/') || !file.ends_with(".txt") {
        return false;
    }
    file.ends_with("_particles.txt")
        || file.ends_with("_level_sounds.txt")
        || file.contains("_entities")
        || file.ends_with("_commentary.txt")
}

/// 这个文件在包里的归类。
fn classify(path: &str) -> Classified {
    let p = normalize(path);
    let base = p.rsplit('/').next().unwrap_or(&p);
    let ext = ext_of(&p);
    let first = p.split('/').next().unwrap_or("");
    let classified = |kind: Kind| Classified { kind };

    // —— 1. 元数据：addoninfo / 封面 / 系统垃圾 ——
    //
    // 游戏确实会读 addoninfo.txt 和 addonimage，但只用来在「附加内容」列表里显示
    // 标题和缩略图，不进游戏世界；少了它们包照样能生效。每个正常包都有，不该当问题。
    if base.starts_with("addonimage")
        || base == "addoninfo.txt"
        || base == "thumbs.db"
        || base == "desktop.ini"
    {
        return classified(Kind::Meta);
    }
    // —— 1b. 作者备份的地图 txt：游戏只认原名的那份，带后缀的不会被读取 ——
    // 3603551558 把原版 c7m3_port_commentary.txt 拷了一份 _original.txt 留在包里，
    // 它不是说明文档，也不是路径写错，界面上要单独标「不读」。
    if p.starts_with("maps/") && !base.contains('/') && base.ends_with("_commentary_original.txt") {
        return classified(Kind::Unread);
    }
    // —— 1c. 说明文档 / 截图 ——
    if base.starts_with("readme") || base.starts_with("read me") {
        return classified(Kind::Aux);
    }
    // `resource/`、`scripts/` 下的 txt 是真配置（字幕、方案、武器数值），不是说明；
    // `missions/`、`maps/*_particles.txt`、`maps/*_level_sounds.txt`、`maps/*_commentary.txt` 同理，见 `engine_txt`
    if has_ext(ext, DOC_EXTS)
        && !p.starts_with("resource/")
        && !p.starts_with("scripts/")
        && !engine_txt(&p)
    {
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
/// 没有模型引用信息时按「只看目录树」判；生产路径请走 [`inspect_with_refs`]。
#[cfg(test)]
pub fn inspect<'a, I>(entries: I, checked_at: u64) -> QcReport
where
    I: IntoIterator<Item = (&'a str, u64)>,
{
    inspect_with_refs(
        entries,
        &crate::qc_engine::model_refs::ModelRefs::default(),
        crate::qc_engine::ref_graph::RefGraph::default(),
        &std::collections::HashMap::new(),
        checked_at,
    )
}

/// 带模型引用检查的报告。
///
/// `refs` 来自 VPK 里 `.mdl` 的贴图目录 + 贴图名。只有那些被判为 `Typo` 的路径
/// 才会去查它——写错的材质如果被模型引用（`materials/materials/…` 那种双前缀），
/// 实际上引擎能读到，不能算失效。
pub fn inspect_with_refs<'a, I>(
    entries: I,
    refs: &crate::qc_engine::model_refs::ModelRefs,
    graph: crate::qc_engine::ref_graph::RefGraph,
    backups: &std::collections::HashMap<String, crate::qc_engine::ref_graph::BackupInfo>,
    checked_at: u64,
) -> QcReport
where
    I: IntoIterator<Item = (&'a str, u64)>,
{
    inspect_full(entries, refs, graph, backups, checked_at, None)
}

/// [`inspect_with_refs`] 的本体，多带一个「本次是联合哪个合集算的」（单包传 `None`）。
fn inspect_full<'a, I>(
    entries: I,
    refs: &crate::qc_engine::model_refs::ModelRefs,
    graph: crate::qc_engine::ref_graph::RefGraph,
    backups: &std::collections::HashMap<String, crate::qc_engine::ref_graph::BackupInfo>,
    checked_at: u64,
    scope: Option<QcScope>,
) -> QcReport
where
    I: IntoIterator<Item = (&'a str, u64)>,
{
    // 备份信息要在引用图的文件清单上也带一份，详情面板才能显示「备份」标签
    let mut graph = graph;
    for file in &mut graph.files {
        if let Some(info) = backups.get(&file.key) {
            file.backup_of = Some(info.clone());
            // 分类文本也跟着改：树上不能一边标「备份」一边写「不读/说明」
            file.category = "backup".to_string();
        }
    }
    let mut counts = QcCounts::default();
    counts.redundant = graph.redundant.len();
    counts.overrides = graph.overrides;
    // 冗余体积直接按图的标记累加：清单和 `files[].redundant` 出自 `ref_graph` 的同一次
    // 遍历（同一个 `is_redundant`），两边口径一致，不会出现「28 个」配「0 MB」。
    counts.redundant_bytes = graph
        .files
        .iter()
        .filter(|f| f.redundant)
        .fold(0u64, |acc, f| acc.saturating_add(f.bytes));
    // 引用图残了没有：有文件因为体积/预算没读，它们的引用边全缺
    let graph_skipped = graph.skipped;
    /// 路径按「类别」收集，一条问题字段里直接取对应那一类的全部路径
    fn sample_key(kind: Kind) -> &'static str {
        match kind {
            Kind::Live => "live",
            Kind::Meta => "meta",
            Kind::Aux => "aux",
            Kind::Unread => "unread",
            Kind::Backup => "backup",
            Kind::Source => "source",
            Kind::Wrapped => "wrapped",
            Kind::Nested => "nested",
            Kind::Typo => "typo",
            Kind::Foreign => "foreign",
        }
    }
    let mut samples: std::collections::BTreeMap<&'static str, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut model_refs_samples: Vec<String> = Vec::new();
    let mut garble: Vec<String> = Vec::new();
    let mut zero_byte = 0usize;
    let mut has_addoninfo = false;
    let mut has_addonimage = false;

    for (path, bytes) in entries {
        let c = classify(path);
        // 两层判定，顺序不能反：
        //   1) 路径规不规范——只看写法，凡是 Typo 都算「不规范」，不管有没有被引用；
        //   2) 是否在使用——在不规范这批里，被模型贴图引用拼到的才算「在用」。
        // 被引用的仍算会生效（引擎真的会读），但不会从「不规范」里摘出去。
        // 只查 Typo，不动 Foreign/Nested——那些没有「拼路径」的机制能把它们捞回来。
        // CRC32 命中的原版备份优先级最高：它不是「会生效」的文件，也不能再算路径不规范
        let backup = backups.get(&normalize(path));
        let irregular = c.kind == Kind::Typo && backup.is_none();
        let in_use = irregular && refs.contains(path);
        let kind = if backup.is_some() {
            Kind::Backup
        } else if in_use {
            Kind::Live
        } else {
            c.kind
        };
        counts.file_count += 1;
        counts.bytes = counts.bytes.saturating_add(bytes);
        if bytes == 0 {
            zero_byte += 1;
        }
        if path.contains('\u{FFFD}') {
            garble.push(path.to_string());
        }
        let norm = normalize(path);
        if norm.ends_with("addoninfo.txt") {
            has_addoninfo = true;
        }
        if norm.rsplit('/').next().unwrap_or("").starts_with("addonimage") {
            has_addonimage = true;
        }
        // 第一层：凡是判为 Typo 的，全计入「路径不规范」，包括后面会在用的那些
        if irregular {
            counts.typo += 1;
            samples.entry("typo").or_default().push(path.to_string());
        }
        // 第二层：其中被模型贴图引用、确实在用的
        if in_use {
            counts.model_refs += 1;
            model_refs_samples.push(path.to_string());
        }
        match kind {
            Kind::Live => counts.live += 1,
            Kind::Meta => counts.meta += 1,
            Kind::Aux => {
                counts.aux += 1;
                counts.aux_bytes = counts.aux_bytes.saturating_add(bytes);
            }
            Kind::Unread => {
                counts.unread += 1;
                counts.unread_bytes = counts.unread_bytes.saturating_add(bytes);
            }
            Kind::Backup => {
                counts.backup += 1;
                counts.backup_bytes = counts.backup_bytes.saturating_add(bytes);
            }
            Kind::Source => {
                counts.source += 1;
                counts.source_bytes = counts.source_bytes.saturating_add(bytes);
            }
            Kind::Wrapped => counts.wrapped += 1,
            Kind::Nested => counts.nested += 1,
            // Typo 已在上面按第一层计入，这里不再重复
            Kind::Typo => {}
            Kind::Foreign => {
                counts.foreign += 1;
                counts.foreign_bytes = counts.foreign_bytes.saturating_add(bytes);
            }
        }
        if kind != Kind::Live && !irregular {
            // 全量留：界面上每条问题下面是「到底哪些路径」，截断了用户就得自己回包里翻
            let slot = samples.entry(sample_key(kind)).or_default();
            slot.push(path.to_string());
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
            if counts.meta > 0 {
                why.push(format!("{} 个元数据文件", counts.meta));
            }
            if counts.aux > 0 {
                why.push(format!("{} 个说明 / 截图", counts.aux));
            }
            if counts.unread > 0 {
                why.push(format!("{} 个游戏不读的备份副本", counts.unread));
            }
            if counts.backup > 0 {
                why.push(format!("{} 个原版文件的备份副本", counts.backup));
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
                why.push(format!("{} 个文件路径不规范", counts.typo));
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
                format!("{} 个文件的路径不规范", counts.typo),
                format!(
                    "典型是 sounds/（多一个 s）、material/（少一个 s）、materials/ 多套了一层。\
                     这类路径不合游戏惯例。其中 {} 个被模型贴图引用、仍会生效；\
                     剩下 {} 个没有任何引用，引擎会当它们不存在。",
                    counts.model_refs,
                    counts.typo.saturating_sub(counts.model_refs)
                ),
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
                format!(
                    "{} 个文件不在游戏目录里（占 {}）",
                    counts.foreign,
                    crate::qc_engine::disk::human(counts.foreign_bytes)
                ),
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
                format!(
                    "夹带 {} 个作者工程文件（占 {}）",
                    counts.source,
                    crate::qc_engine::disk::human(counts.source_bytes)
                ),
                "这些是作者的源文件 / 工程文件（建模用的 .smd/.qc/.qci、贴图源文件 .psd、\
             调色工程 .vcc 等），只有制作工具会读，游戏运行时不加载。不影响使用，\
             只是多占体积；想瘦身可以删掉，删了不影响生效。"
                    .to_string(),
                counts.source,
                "source",
            );
        }
        if counts.aux > 0 {
            push(
                "docs",
                QcLevel::Info,
                format!(
                    "{} 个说明 / 截图（占 {}）",
                    counts.aux,
                    crate::qc_engine::disk::human(counts.aux_bytes)
                ),
                "这类文件游戏不读，正常情况下无害；包里只剩它们时这个包就是「无效」。".to_string(),
                counts.aux,
                "aux",
            );
        }
    }

    // 7b. 第二层：不规范的那批里，哪些确实被用上了（看在运行，不影响生效）
    if counts.model_refs > 0 {
        issues.push(QcIssue {
            code: "model-refs".to_string(),
            level: QcLevel::Info,
            title: format!("其中 {} 个被模型贴图引用、仍会生效", counts.model_refs),
            detail: "模型贴图把目录写成了 materials/tt/ 这类双层路径，引擎前面还会再补一层 \
                 materials/，正好命中这些文件。它们路径虽不规范，游戏却真的会读，不算白装。"
                .to_string(),
            count: counts.model_refs,
            samples: model_refs_samples,
        });
    }

    // 7c. 引用图不完整：冗余数字只是下限，别让用户当成权威结论
    if graph_skipped > 0 {
        issues.push(QcIssue {
            code: "graph-partial".to_string(),
            level: QcLevel::Info,
            title: format!("引用图不完整：{graph_skipped} 个文件没读"),
            detail: "这些文件单个超过 8 MB，或者这次质检的读取预算用完了，内容没有解析。\
                它们引用的贴图 / 音效因此没被算进「被引用」——上面的冗余清单可能偏多，\
                只能当下限看，不影响能不能生效的判定。"
                .to_string(),
            count: graph_skipped,
            samples: Vec::new(),
        });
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

    if !has_addonimage {
        issues.push(QcIssue {
            code: "no-addonimage".to_string(),
            level: QcLevel::Info,
            title: "没有封面 addonimage".to_string(),
            detail: "不影响加载，但游戏「附加内容」列表里会显示默认图标，看不出这是什么 MOD。"
                .to_string(),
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
        graph,
        scope,
    }
}

/// 对一份已经打开的 VPK 出报告。三个入口（单条质检 / 批量质检 / 校验第 4 步）
/// 共用这一条路，保证同一份包不会在两个地方得出不同结论。
///
/// 只有包里真有「目录名写错」的路径时才去读模型：正常包不需要为这条规则付读盘
/// 代价（几千个模型挨个打开会让批量质检明显变慢）。
pub fn inspect_vpk(vpk: &VpkArchive, checked_at: u64) -> QcReport {
    let need_refs = vpk
        .entries
        .iter()
        .any(|e| classify(&e.path).kind == Kind::Typo);
    let refs = if need_refs {
        crate::qc_engine::model_refs::ModelRefs::collect(vpk)
    } else {
        crate::qc_engine::model_refs::ModelRefs::default()
    };
    // 引用图：读 VMT / MDL / txt / res 的内容建边，同时按「没有入边」标冗余。
    // 单条质检和校验第 4 步都走这里，同一份包不会两处结论不同。
    let graph = crate::qc_engine::ref_graph::build(vpk);
    // 只比 VPK 目录里的 CRC32，不读内容；散装原版没有 CRC，不参与
    let backups = detect_backups(vpk);
    inspect_with_refs(
        vpk.entries
            .iter()
            .map(|e| (e.path.as_str(), e.preload.len() as u64 + e.length as u64)),
        &refs,
        graph,
        &backups,
        checked_at,
    )
}

/// 对一个真实的 VPK 跑质检。**打不开也算结果**（`invalid` + 原因），不抛错：
/// 用户点质检就是想听结论，报个 IO 错误等于什么都没说。
pub fn run(path: &Path) -> QcReport {
    let checked_at = crate::qc_engine::addons::now_millis();
    match VpkArchive::open(path) {
        Ok(vpk) => inspect_vpk(&vpk, checked_at),
        Err(err) => QcReport::broken(&err.to_string(), checked_at),
    }
}

/* ---------------- 质检作用域：单包，或它所属的整个合集 ---------------- */

/// 库内文件名的比对键（正斜杠 + 小写，和 `groups` 的成员表一致）
pub(crate) fn file_key(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

/// 作用域里的一个成员（一个分包 vpk）。
#[derive(Debug, Clone)]
pub struct ScopeMember {
    /// 库内文件名（`groups.json` / `ModEntry.fileName` 同款，正斜杠相对路径）
    pub file: String,
    pub path: std::path::PathBuf,
    /// 这次算质检时看到的文件状态（写回 meta 当失效基线）
    pub size: u64,
    pub mtime: u64,
}

/// 一次质检要覆盖的范围：目标自己，或它所属合集里**盘上真有的全部 vpk 成员**。
///
/// 合集成员是用户显式分组的语义整体（分包地图最典型），所以质检把它们并成一张
/// 引用图算、再投影回每个包；不在合集里 / 合集只剩自己时退化成单包，
/// 结论与旧版单包质检完全一致。
#[derive(Debug, Clone)]
pub struct ScopePlan {
    pub group_id: Option<String>,
    pub group_name: String,
    pub members: Vec<ScopeMember>,
    /// 成员名单 + 每个成员的 size/mtime 的指纹，写进报告 `scope.fp`
    pub fp: String,
}

impl ScopePlan {
    /// 是否真的需要联合（至少两个可用的 vpk 成员）
    pub fn is_group(&self) -> bool {
        self.members.len() > 1
    }

    /// 写进报告的 scope 描述；单包（含合集只剩自己）返回 `None`
    pub fn scope_of(&self) -> Option<QcScope> {
        if !self.is_group() {
            return None;
        }
        Some(QcScope {
            group_id: self.group_id.clone().unwrap_or_default(),
            name: self.group_name.clone(),
            members: self.members.iter().map(|m| m.file.clone()).collect(),
            fp: self.fp.clone(),
        })
    }
}

/// 看盘解析作用域：读 `groups.json` 找到目标所属合集，把它盘上存在的 vpk 成员
/// （按合集成员顺序）全纳入，逐个 stat 记下 size/mtime。
///
/// 目标不在合集里（或合集里只有它一个活着的 vpk 成员）→ 只剩目标一个成员，
/// `is_group()` 为假，调用方照旧按单包质检。
pub fn plan(mods_dir: &Path, file_name: &str) -> ScopePlan {
    let snap = crate::qc_engine::groups::GroupStore::load(mods_dir).snapshot();
    plan_with(mods_dir, file_name, &snap)
}

/// [`plan`] 的本体，合集快照由调用方读一次传进来（批量质检逐条调它，不必每条重读
/// 一遍 `groups.json`）。
pub fn plan_with(
    mods_dir: &Path,
    file_name: &str,
    snap: &crate::qc_engine::groups::GroupsFile,
) -> ScopePlan {
    let target_key = file_key(file_name);
    let mut members: Vec<ScopeMember> = Vec::new();
    let mut group_id: Option<String> = None;
    let mut group_name = String::new();

    if let Some(group) = snap
        .groups
        .iter()
        .find(|g| g.members.iter().any(|m| file_key(m) == target_key))
    {
        for name in &group.members {
            // 只算真的能质检的 vpk：压缩包 / 非 vpk / 盘上已删的成员跳过
            if !name.to_ascii_lowercase().ends_with(".vpk") {
                continue;
            }
            let Ok(path) = crate::qc_engine::addons::resolve_inside(mods_dir, name) else {
                continue;
            };
            if !path.is_file() {
                continue;
            }
            let (size, mtime) = crate::qc_engine::addons::file_stamp(&path);
            members.push(ScopeMember {
                file: name.clone(),
                path,
                size,
                mtime,
            });
        }
        if members.len() > 1 {
            group_id = Some(group.id.clone());
            group_name = group.name.clone();
        }
    }

    if !members.iter().any(|m| file_key(&m.file) == target_key) {
        // 不在合集里（或合集里没找到它）：退化成只管它自己
        members.clear();
        if let Ok(path) = crate::qc_engine::addons::resolve_inside(mods_dir, file_name) {
            let (size, mtime) = crate::qc_engine::addons::file_stamp(&path);
            members.push(ScopeMember {
                file: file_name.to_string(),
                path,
                size,
                mtime,
            });
        }
        group_id = None;
        group_name.clear();
    }

    let is_group = members.len() > 1;
    let fp = if is_group {
        let mut bits: Vec<String> = members
            .iter()
            .map(|m| format!("{}:{}:{}", file_key(&m.file), m.size, m.mtime))
            .collect();
        bits.sort();
        format!("{}|{}", group_id.as_deref().unwrap_or(""), bits.join(";"))
    } else {
        String::new()
    };
    ScopePlan {
        group_id,
        group_name,
        members,
        fp,
    }
}

/// 合集联合质检：所有成员并成一张引用图（跨包引用能互相命中、冗余传递也跨包），
/// 再逐包投影成各自的报告。返回与 `packs` 同序的报告。
pub fn inspect_group(
    packs: &[(String, &VpkArchive)],
    scope: Option<QcScope>,
    checked_at: u64,
) -> Vec<QcReport> {
    let built = crate::qc_engine::ref_graph::build_packs(packs);
    let group = &built.graph;
    let mut out = Vec::with_capacity(packs.len());
    for (i, (file, vpk)) in packs.iter().enumerate() {
        let need_refs = vpk
            .entries
            .iter()
            .any(|e| classify(&e.path).kind == Kind::Typo);
        let refs = if need_refs {
            crate::qc_engine::model_refs::ModelRefs::collect(vpk)
        } else {
            crate::qc_engine::model_refs::ModelRefs::default()
        };
        let backups = detect_backups(vpk);
        let (scanned, skipped) = built.stats[i];
        let projected = group.project(file, &built.keys[i], scanned, skipped);
        out.push(inspect_full(
            vpk.entries
                .iter()
                .map(|e| (e.path.as_str(), e.preload.len() as u64 + e.length as u64)),
            &refs,
            projected,
            &backups,
            checked_at,
            scope.clone(),
        ));
    }
    out
}

/// 按作用域跑质检。
///
/// - 单包（`plan.is_group()` 为假）：就是原来的 [`run`]，报告 `scope` 为 `None`；
/// - 合集：成员全部打开，联合建图后逐包投影；打不开的成员单独出 `broken` 报告，
///   不影响其它成员。
///
/// 返回与 `plan.members` 同序的 `(成员文件名, 报告)`。
pub fn run_plan(plan: &ScopePlan, checked_at: u64) -> Vec<(String, QcReport)> {
    if !plan.is_group() {
        return plan
            .members
            .iter()
            .map(|m| (m.file.clone(), run(&m.path)))
            .collect();
    }
    let scope = plan.scope_of();
    let mut reports: Vec<Option<QcReport>> = vec![None; plan.members.len()];
    let mut opened: Vec<usize> = Vec::new();
    let mut vpks: Vec<VpkArchive> = Vec::new();
    for (i, m) in plan.members.iter().enumerate() {
        match VpkArchive::open(&m.path) {
            Ok(vpk) => {
                opened.push(i);
                vpks.push(vpk);
            }
            Err(err) => {
                let mut rep = QcReport::broken(&err.to_string(), checked_at);
                rep.scope = scope.clone();
                reports[i] = Some(rep);
            }
        }
    }
    if !vpks.is_empty() {
        let packs: Vec<(String, &VpkArchive)> = opened
            .iter()
            .zip(vpks.iter())
            .map(|(&i, vpk)| (plan.members[i].file.clone(), vpk))
            .collect();
        let built = inspect_group(&packs, scope, checked_at);
        for (&i, rep) in opened.iter().zip(built) {
            reports[i] = Some(rep);
        }
    }
    plan.members
        .iter()
        .zip(reports)
        .map(|(m, rep)| {
            (
                m.file.clone(),
                rep.unwrap_or_else(|| QcReport::broken("成员读取失败", checked_at)),
            )
        })
        .collect()
}

/// 按作用域算质检，并把每个成员的报告写回各自的 meta.json。
/// 返回与 `plan.members` 同序的 `(成员文件名, 报告, 是否写盘成功)`。
pub fn refresh_scope(mods_dir: &Path, plan: &ScopePlan) -> Vec<(String, QcReport, bool)> {
    let now = crate::qc_engine::addons::now_millis();
    let reports = run_plan(plan, now);
    let mut out = Vec::with_capacity(reports.len());
    for ((file, report), member) in reports.into_iter().zip(plan.members.iter()) {
        let stored =
            crate::qc_engine::addons::store_qc(&member.path, mods_dir, &report, member.size, member.mtime);
        out.push((file, report, stored));
    }
    out
}

/// 某个成员的缓存报告还作数吗：版本对、scope 指纹一致、基线（size/mtime）对得上。
fn member_cached(m: &ScopeMember, fp: &str) -> bool {
    let Some(meta) = crate::qc_engine::addons::read_folder_meta(&m.path) else {
        return false;
    };
    let Some(rep) = meta.qc.as_ref() else {
        return false;
    };
    rep.is_current()
        && meta.qc_size == Some(m.size)
        && meta.qc_mtime == Some(m.mtime)
        && rep.scope.as_ref().is_some_and(|s| s.fp == fp)
}

/// 整个作用域的缓存都还作数吗（成员名单或任一文件变了就该重算）。
pub fn scope_cached(plan: &ScopePlan) -> bool {
    plan.is_group() && plan.members.iter().all(|m| member_cached(m, &plan.fp))
}

/// 作用域缓存有效时，取目标文件那份缓存报告（只读 meta，不重算）。
pub fn cached_report_for(plan: &ScopePlan, file_name: &str) -> Option<QcReport> {
    if !scope_cached(plan) {
        return None;
    }
    let want = file_key(file_name);
    let member = plan.members.iter().find(|m| file_key(&m.file) == want)?;
    crate::qc_engine::addons::read_folder_meta(&member.path)?.qc
}

/// 给一个文件算一份「感知合集作用域」的质检：返回它自己的报告，**不写任何 meta**
/// （目标那份由调用方写；其它分包的报告交给它们自己的质检 / 打开详情时的刷新去写）。
///
/// 不在这里顺手写兄弟分包的 meta：全库校验是 4 条线路并发的，各成员自己的 meta
/// 由各自线路在收尾时整份落盘，这边再插一脚做「读-改-写」会和它们抢同一个文件。
/// 全组缓存都还作数时直接读缓存，不重复建图。
///
/// 单包 / 不在合集时等价于对目标跑 [`run`]。
pub fn inspect_for(mods_dir: &Path, file_name: &str, checked_at: u64) -> QcReport {
    let plan = plan(mods_dir, file_name);
    if let Some(cached) = cached_report_for(&plan, file_name) {
        return cached;
    }
    let want = file_key(file_name);
    let reports = run_plan(&plan, checked_at);
    let mut found: Option<QcReport> = None;
    for (file, report) in reports {
        if file_key(&file) == want {
            found = Some(report);
        }
    }
    found.unwrap_or_else(|| {
        // 目标解析不到（文件不在 / 名字对不上）：退回单文件直跑，坏文件也要有结论
        match crate::qc_engine::addons::resolve_inside(mods_dir, file_name) {
            Ok(path) => run(&path),
            Err(err) => QcReport::broken(&err.to_string(), checked_at),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_correction_vcc_is_a_project_file() {
        // .vcc 是调色工具的工程源文件，游戏运行时不读，按「工程文件」归类
        assert_eq!(category_of("materials/materials/colorcorrection.vcc"), "source");
        assert_eq!(category_of("materials/colorcorrection.vcc"), "source");
        assert_eq!(category_of("materials/correction/cc_c1_main.raw"), "live");
    }

    #[test]
    fn normalize_folds_double_slash() {
        // VMT 里 `$basetexture "/brophis/gate/horizonb"` 是合法写法；拼上 `materials/`
        // 前缀会得到 `materials//…`，不折叠就与目录树里的真实路径永远对不上。
        assert_eq!(normalize("/materials//foo//bar.vtf"), "materials/foo/bar.vtf");
        assert_eq!(normalize("Materials\\Foo\\Bar.VTF"), "materials/foo/bar.vtf");
        assert_eq!(normalize("./materials///x.vmt"), "materials/x.vmt");
        // 正常路径不受影响
        assert_eq!(normalize("materials/foo/bar.vmt"), "materials/foo/bar.vmt");
    }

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
        // addoninfo 归元数据，不是问题，也不该出现在结论文里
        assert_eq!(r.counts.meta, 1);
        assert_eq!(r.counts.aux, 0);
        assert!(!codes(&r).contains(&"docs"));
        assert!(!r.invalid());
        // 没有 addoninfo 才提示，这里有，不该出现
        assert!(!codes(&r).contains(&"no-addoninfo"));
    }

    #[test]
    fn waste_categories_carry_their_bytes() {
        // 工程文件 / 说明 / 游戏不读 三类各自带体积：界面上的「占 x MB」直接读这几个字段，
        // 不再自己拿条目数估。
        let r = inspect(
            [
                ("materials/models/x.vmt", 100u64),
                ("modelsrc/v_ak47.smd", 3_000_000),
                ("readme.txt", 1_200),
                // 目录对、格式不对：materials 里放 png，游戏照样不读
                ("materials/models/x.png", 500_000),
            ],
            1,
        );
        assert_eq!(r.counts.source, 1);
        assert_eq!(r.counts.source_bytes, 3_000_000);
        assert_eq!(r.counts.aux, 1);
        assert_eq!(r.counts.aux_bytes, 1_200);
        assert_eq!(r.counts.foreign, 1);
        assert_eq!(r.counts.foreign_bytes, 500_000);
        assert_eq!(r.counts.bytes, 3_501_300);
        // 体积也要写进那条提示的标题里，不然「夹带 1 个」看不出值不值得清
        let issue = r
            .issues
            .iter()
            .find(|i| i.code == "project-files")
            .expect("要有 project-files");
        assert!(issue.title.contains("2.9 MB"), "{}", issue.title);
    }

    #[test]
    fn qci_and_vta_are_project_files() {
        // 编译器输入，不是运行时资产：`.qci` 是 `.qc` 的 include 片段，
        // `.vta` 是顶点动画源文件。它们落在 `models/` 下面，光看根目录像正常资产，
        // 早先表里没有 `qci`，于是被算成「会生效」。
        let r = report(&[
            "models/infected/smoker_$declaresequence.qci",
            "models/infected/smoker.vta",
            "models/infected/smoker.qc",
        ]);
        assert_eq!(r.counts.source, 3, "{:?}", r.counts);
        assert_eq!(r.counts.live, 0);
        // 一条提示覆盖三个文件
        let issue = r
            .issues
            .iter()
            .find(|i| i.code == "project-files")
            .expect("要有 project-files");
        assert!(issue.title.contains('3'), "{}", issue.title);
    }

    #[test]
    fn addoninfo_and_cover_are_not_issues() {
        // Back To School / Mimic Mary 那种包：addoninfo + addonimage 是标配，别当毛病报
        let r = report(&[
            "addoninfo.txt",
            "addonimage.jpg",
            "materials/models/x.vmt",
            "materials/models/x.vtf",
        ]);
        assert_eq!(r.verdict, "ok", "{:?}", r.issues);
        assert_eq!(r.counts.meta, 2);
        assert_eq!(r.counts.aux, 0);
        assert!(r.issues.is_empty(), "{:?}", r.issues);
    }

    #[test]
    fn meta_only_pack_is_invalid_with_reason() {
        // 只有 addoninfo 的空壳：仍然无效，但原因要写出来，不能留一句空话
        let r = report(&["addoninfo.txt", "addonimage.png"]);
        assert_eq!(r.verdict, "invalid");
        let issue = r
            .issues
            .iter()
            .find(|i| i.code == "no-functional")
            .expect("要有 no-functional");
        assert!(issue.detail.contains("元数据"), "{}", issue.detail);
    }

    #[test]
    fn mission_and_map_side_txt_are_live() {
        // 这三个 txt 引擎真的读：战役清单、每图粒子清单、关卡音效清单
        let r = report(&[
            "missions/bts.txt",
            "maps/l4d2_bts06_school_particles.txt",
            "maps/l4d2_bts06_school_level_sounds.txt",
            "addoninfo.txt",
            "addonimage.jpg",
        ]);
        assert_eq!(r.counts.live, 3, "{:?}", r.issues);
        assert_eq!(r.counts.meta, 2);
        assert_eq!(r.counts.aux, 0);
        assert!(!r.invalid());
    }

    #[test]
    fn campaign_manifest_alone_is_not_invalid() {
        // 纯战役定义的包（地图 bsp 在别的 vpk 里）不该被当成空壳
        let r = report(&["missions/bts.txt", "addoninfo.txt"]);
        assert_eq!(r.verdict, "ok", "{:?}", r.issues);
    }

    #[test]
    fn map_entity_scripts_are_live() {
        // Diescraper 那种包：每个模式一份实体表，全在 maps/ 下
        let r = report(&[
            "maps/l4d2_diescraper4_top_361_entities.txt",
            "maps/l4d2_diescraper4_top_361_entities_holdout.txt",
            "maps/l4d2_diescraper4_top_361_entities_gunhunt.txt",
            "maps/l4d2_diescraper4_top_361_entities_gdef.txt",
            "maps/l4d2_diescraper4_top_361_entities_gdef_single.txt",
            "maps/l4d2_diescraper2_streets_361_entities_gdef_single.txt",
        ]);
        assert_eq!(r.counts.live, 6, "{:?}", r.issues);
        assert_eq!(r.counts.aux, 0);
        assert!(!codes(&r).contains(&"docs"), "{:?}", r.issues);
    }

    #[test]
    fn map_commentary_file_is_live() {
        // 3603551558：整份覆盖 maps/c7m3_port_commentary.txt，靠引擎加载它的
        // "Entities" 块给原版地图加实体/逻辑。它以前被当成说明文档，整包被判无效。
        let r = report(&[
            "maps/c7m3_port_commentary.txt",
            "maps/c7m3_port_commentary_original.txt",
            "addoninfo.txt",
            "addonimage.jpg",
        ]);
        assert_eq!(r.counts.live, 1, "{:?}", r.issues);
        // 备份副本不是说明文档，单独归「不读」，不该再冒出 docs 提示
        assert_eq!(r.counts.aux, 0, "{:?}", r.issues);
        assert_eq!(r.counts.unread, 1, "{:?}", r.issues);
        assert_eq!(r.verdict, "ok", "{:?}", r.issues);
        assert!(!codes(&r).contains(&"docs"), "{:?}", r.issues);
        assert!(!codes(&r).contains(&"no-functional"), "{:?}", r.issues);
    }

    #[test]
    fn other_txt_under_maps_stays_docs() {
        // 只有那两种后缀算引擎文件，maps/ 里别的 txt 还是说明
        let r = report(&["maps/l4d2_bts06_school_notes.txt"]);
        assert_eq!(r.counts.aux, 1);
        assert_eq!(r.counts.live, 0);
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
    fn model_referenced_typo_counts_as_live() {
        // 2755063790 那种：materials/materials/tt/ 看着写错，但模型贴图目录
        // 写的就是 materials\tt\，引擎拼出来正好命中，不能判成失效
        let paths = [
            "materials/materials/tt/trash_new04.vmt",
            "materials/materials/tt/kt.vmt",
            "materials/materials/tt/woodnew.vmt",
            "models/props/trash_new.mdl",
        ];
        let refs = crate::qc_engine::model_refs::ModelRefs::from_paths(&[
            "materials/materials/tt/trash_new04.vmt",
            "materials/materials/tt/kt.vmt",
        ]);
        let r = inspect_with_refs(
            paths.iter().map(|p| (*p, 1024u64)),
            &refs,
            crate::qc_engine::ref_graph::RefGraph::default(),
            &std::collections::HashMap::new(),
            1,
        );
        assert_eq!(r.counts.model_refs, 2);
        assert_eq!(r.counts.typo, 3, "三份都路径不规范（两层判定：先看规范，再看用没用）");
        assert_eq!(r.counts.live, 3, "被救的两份 + 模型本体");
        assert_eq!(r.verdict, "warn", "{:?}", r.issues);
        let note = r
            .issues
            .iter()
            .find(|i| i.code == "model-refs")
            .expect("要有模型引用说明");
        assert_eq!(note.level, QcLevel::Info);
        assert_eq!(note.samples.len(), 2);
        let typo = r.issues.iter().find(|i| i.code == "typo-root").unwrap();
        assert_eq!(typo.count, 3, "不规范清单含全部三份，包括在用和没用");
    }

    #[test]
    fn model_refs_do_not_rescue_nested_or_foreign() {
        // 引用集只用来捞 Typo；套了一层 / 根目录直放的资产不会因为名字碰巧
        // 和某张贴图相同就变成能读
        let paths = ["left4dead2/materials/materials/tt/kt.vmt", "kt.vmt"];
        let refs = crate::qc_engine::model_refs::ModelRefs::from_paths(&[
            "left4dead2/materials/materials/tt/kt.vmt",
            "kt.vmt",
        ]);
        let r = inspect_with_refs(
            paths.iter().map(|p| (*p, 1024u64)),
            &refs,
            crate::qc_engine::ref_graph::RefGraph::default(),
            &std::collections::HashMap::new(),
            1,
        );
        assert_eq!(r.counts.model_refs, 0);
        assert_eq!(r.counts.nested, 1);
        assert_eq!(r.counts.foreign, 1);
        assert_eq!(r.verdict, "invalid");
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

    #[test]
    fn incomplete_graph_is_said_out_loud() {
        // 有文件太大没读 → 冗余数只能当下限。要说出来，但不能把它变成「有问题」：
        // 这是「我们没看全」，不是「这个包有毛病」。
        let graph = crate::qc_engine::ref_graph::RefGraph {
            skipped: 3,
            truncated: true,
            ..Default::default()
        };
        let r = inspect_with_refs(
            [("materials/models/x.vmt", 1024u64)],
            &crate::qc_engine::model_refs::ModelRefs::default(),
            graph,
            &std::collections::HashMap::new(),
            1,
        );
        assert_eq!(r.verdict, "ok", "{:?}", r.issues);
        let issue = r
            .issues
            .iter()
            .find(|i| i.code == "graph-partial")
            .expect("要说明引用图不完整");
        assert_eq!(issue.level, QcLevel::Info);
        assert_eq!(issue.count, 3);
        assert_eq!(r.graph.skipped, 3);
    }

    #[test]
    fn backup_base_strips_backup_markers() {
        assert_eq!(
            backup_base("maps/c7m3_port_commentary_original.txt").as_deref(),
            Some("maps/c7m3_port_commentary.txt")
        );
        assert_eq!(
            backup_base("scripts/foo.nut.bak").as_deref(),
            Some("scripts/foo.nut")
        );
        assert_eq!(
            backup_base("maps/x_commentary.txt~").as_deref(),
            Some("maps/x_commentary.txt")
        );
        assert_eq!(backup_base("scripts/foo.nut"), None);
    }

    #[test]
    fn crc_match_marks_backup_of_vanilla_vpk_file() {
        use crate::qc_engine::vpk::fixtures::build_vpk;

        let dir = std::env::temp_dir().join("saferoom_qc_backup_test");
        let _ = std::fs::remove_dir_all(&dir);
        let game = dir.join("game");
        std::fs::create_dir_all(game.join("update")).unwrap();
        let payload = b"\"Entities\" {}\n";
        // 官方 update 包里有一份 maps/x_commentary.txt
        std::fs::write(
            game.join("update/pak01_dir.vpk"),
            build_vpk(&[("txt", "maps/", "x_commentary", payload)]),
        )
        .unwrap();
        let vanilla = crate::qc_engine::vanilla::load(Some(game.to_str().unwrap()));

        // MOD 里同名备份：CRC 一致 → 认出备份
        let mod_path = dir.join("mod.vpk");
        std::fs::write(
            &mod_path,
            build_vpk(&[("txt", "maps/", "x_commentary_original", payload)]),
        )
        .unwrap();
        let vpk = VpkArchive::open(&mod_path).unwrap();
        let backups = detect_backups_with(&vpk, &vanilla);
        let info = backups
            .get("maps/x_commentary_original.txt")
            .expect("要认出备份");
        assert_eq!(info.path, "maps/x_commentary.txt");
        assert_eq!(info.source, "pak01 · update");
        assert_ne!(info.crc, 0);

        let graph = crate::qc_engine::ref_graph::build(&vpk);
        let report = inspect_with_refs(
            vpk.entries
                .iter()
                .map(|e| (e.path.as_str(), e.length as u64)),
            &crate::qc_engine::model_refs::ModelRefs::default(),
            graph,
            &backups,
            1,
        );
        assert_eq!(report.counts.backup, 1);
        assert_eq!(report.counts.live, 0);
        let file = report
            .graph
            .files
            .iter()
            .find(|f| f.path == "maps/x_commentary_original.txt")
            .unwrap();
        assert_eq!(file.category, "backup");
        assert_eq!(
            file.backup_of.as_ref().map(|b| b.path.as_str()),
            Some("maps/x_commentary.txt")
        );

        // 内容不同 → 不算备份
        std::fs::write(
            &mod_path,
            build_vpk(&[("txt", "maps/", "x_commentary_original", b"different")]),
        )
        .unwrap();
        let vpk2 = VpkArchive::open(&mod_path).unwrap();
        assert!(detect_backups_with(&vpk2, &vanilla).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_cover_is_reported_as_info() {
        // 没封面：给一条 Info 提示，不影响 verdict
        let r = report(&[
            "addoninfo.txt",
            "materials/models/x.vmt",
            "materials/models/x.vtf",
        ]);
        assert_eq!(r.verdict, "ok", "{:?}", r.issues);
        let issue = r
            .issues
            .iter()
            .find(|i| i.code == "no-addonimage")
            .expect("缺封面要提示");
        assert_eq!(issue.level, QcLevel::Info);
        assert!(!codes(&r).contains(&"no-addoninfo"));

        // 任意 addonimage.* 都算有封面
        let r = report(&[
            "addoninfo.txt",
            "addonimage.png",
            "materials/models/x.vmt",
            "materials/models/x.vtf",
        ]);
        assert!(!codes(&r).contains(&"no-addonimage"), "{:?}", r.issues);
    }

    /// 造一个跨包引用的合集夹具：a.vpk 的音效脚本点名 b.vpk 里的音效
    /// （声音脚本不是冗余候选，能当「活引用方」；材质还需要模型/地图来引用才活）
    fn write_group_fixture(tag: &str) -> (std::path::PathBuf, VpkArchive, VpkArchive) {
        use crate::qc_engine::vpk::fixtures::build_vpk;
        let dir = std::env::temp_dir().join(format!("saferoom_qc_group_{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a_path = dir.join("a.vpk");
        let b_path = dir.join("b.vpk");
        std::fs::write(
            &a_path,
            build_vpk(&[(
                "txt",
                "scripts",
                "x_weapons",
                b"\"GameSounds\"\n{\n  \"MyEvent.Hit\"\n  {\n    \"wave\" \"weapons/test_hit.wav\"\n  }\n}\n",
            )]),
        )
        .unwrap();
        std::fs::write(
            &b_path,
            build_vpk(&[("wav", "sound/weapons", "test_hit", b"riff-bytes")]),
        )
        .unwrap();
        (
            dir,
            VpkArchive::open(&a_path).unwrap(),
            VpkArchive::open(&b_path).unwrap(),
        )
    }

    #[test]
    fn group_qc_does_not_call_sibling_references_missing_or_redundant() {
        let (dir, a, b) = write_group_fixture("join");
        // 旧的单包视角：B 的音效在本包内没人引用 → 判冗余；A 的引用目标是「缺失」
        let alone_b = inspect_vpk(&b, 1);
        assert_eq!(alone_b.counts.redundant, 1, "单包时 B 的音效没人引用");
        assert_eq!(alone_b.scope, None);
        let alone_a = inspect_vpk(&a, 1);
        assert!(
            alone_a
                .graph
                .edges
                .iter()
                .any(|e| !e.resolved && e.to == "sound/weapons/test_hit.wav"),
            "单包时 A 的引用落到包外，算未解析：{:?}",
            alone_a.graph.edges
        );

        // 联合质检：跨包命中，B 的音效被 A 的脚本引用 → 不再冗余；A 的边 resolved
        let scope = QcScope {
            group_id: "g1".to_string(),
            name: "测试合集".to_string(),
            members: vec!["a.vpk".to_string(), "b.vpk".to_string()],
            fp: "fp-1".to_string(),
        };
        let packs = [("a.vpk".to_string(), &a), ("b.vpk".to_string(), &b)];
        let reps = inspect_group(&packs, Some(scope.clone()), 1);
        assert_eq!(reps.len(), 2);
        let (ra, rb) = (&reps[0], &reps[1]);

        assert_eq!(rb.counts.redundant, 0, "{:?}", rb.graph.redundant);
        assert!(rb.graph.redundant.is_empty());
        let wav = rb
            .graph
            .files
            .iter()
            .find(|f| f.path == "sound/weapons/test_hit.wav")
            .expect("投影里要有 B 的音效");
        assert!(!wav.redundant);
        assert_eq!(wav.referenced, 1, "被 A 的脚本引用");
        // 入边保留并标明来自哪个分包
        let in_edge = rb
            .graph
            .edges
            .iter()
            .find(|e| e.to == "sound/weapons/test_hit.wav")
            .expect("B 要看到来自 A 的入边");
        assert!(in_edge.resolved);
        assert_eq!(in_edge.from_part.as_deref(), Some("a.vpk"));

        // A 的视图：出边指向 B 仍解析成功，不再算缺失
        let out_edge = ra
            .graph
            .edges
            .iter()
            .find(|e| e.from == "scripts/x_weapons.txt")
            .expect("A 的脚本要有出边");
        assert!(out_edge.resolved, "跨包命中不再是缺失");
        assert_eq!(out_edge.from_part.as_deref(), Some("a.vpk"));
        assert!(ra
            .graph
            .files
            .iter()
            .all(|f| f.path != "sound/weapons/test_hit.wav"));
        assert_eq!(ra.scope.as_ref().map(|s| s.fp.as_str()), Some("fp-1"));
        assert_eq!(rb.scope.as_ref().map(|s| s.group_id.as_str()), Some("g1"));

        // 投影的计数口径：冗余 / 被引用与整图一致
        assert_eq!(ra.counts.redundant, ra.graph.redundant.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_scopes_to_group_members_and_falls_back_to_single() {
        let dir = std::env::temp_dir().join("saferoom_qc_plan_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".saferoom")).unwrap();
        std::fs::write(dir.join("a.vpk"), b"not-a-vpk").unwrap();
        std::fs::write(dir.join("b.vpk"), b"not-a-vpk-b").unwrap();
        std::fs::write(dir.join("solo.vpk"), b"not-a-vpk-solo").unwrap();
        std::fs::write(
            dir.join(".saferoom/groups.json"),
            r#"{"version":1,"groups":[
                {"id":"g1","name":"合集甲","members":["a.vpk","b.vpk","missing.vpk"]}
            ]}"#,
        )
        .unwrap();

        // 合集成员：只收盘上真有的 vpk（missing.vpk 跳过），按成员顺序
        let p = plan(&dir, "a.vpk");
        assert!(p.is_group());
        assert_eq!(p.group_id.as_deref(), Some("g1"));
        assert_eq!(p.group_name, "合集甲");
        let files: Vec<&str> = p.members.iter().map(|m| m.file.as_str()).collect();
        assert_eq!(files, vec!["a.vpk", "b.vpk"]);
        assert!(!p.fp.is_empty());
        let scope = p.scope_of().expect("合集要有 scope");
        assert_eq!(scope.members, vec!["a.vpk".to_string(), "b.vpk".to_string()]);
        assert_eq!(scope.fp, p.fp);

        // 成员 b 查到的是同一份作用域（指纹一致，不随入口变）
        let pb = plan(&dir, "b.vpk");
        assert_eq!(pb.fp, p.fp);

        // 不在合集里：退化成单包，scope 为空
        let solo = plan(&dir, "solo.vpk");
        assert!(!solo.is_group());
        assert_eq!(solo.members.len(), 1);
        assert!(solo.scope_of().is_none());

        // 成员文件变了 → 指纹跟着变（缓存作废）
        std::fs::write(dir.join("b.vpk"), b"changed-content").unwrap();
        let p2 = plan(&dir, "a.vpk");
        assert_ne!(p2.fp, p.fp);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
