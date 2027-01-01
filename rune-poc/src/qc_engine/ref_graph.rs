//! 引用图：读 VPK 里会「指向别的文件」的那几类文件内容，建一张 from → to 的表，
//! 用来回答两个质检窗口要显示的问题：
//!
//! 1. 点开某个文件，它到底引用了谁、又被谁引用；
//! 2. 包里哪些文件「既不是入口、又没人引用」——冗余文件。
//!
//! 四类引用关系（来自原版 pak01 全包扫描）：
//! - VMT 的 `$basetexture` / `$bumpmap` / `$detail` … → VTF；
//! - MDL 的贴图目录 + 贴图名 → VMT（复用 `model_refs`）；
//! - 脚本 / 地图实体表 txt 里写的完整路径 → MDL / wav / txt；
//! - RES 布局的 `image` 字段 → 图片名（引擎按名字去 resource/ 找，不带扩展名）。
//!
//! 另外把「配套文件」单列：MDL 与同名的 VVD / DX90.VTX / PHY / ANI 是一套，
//! 引擎按文件名隐式配对，内容里不写路径。这类不算冗余，也不算「被引用」——
//! 标记出来给界面显眼展示。
//!
//! **只读需要的那几类文件**，且单个文件有 [`MAX_ENTRY_READ`] 上限；
//! 读失败就跳过那条边，不让一张坏图把整个质检拖垮。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::qc_engine::vpk::{VpkArchive, VpkEntry, MAX_ENTRY_READ};

/// 质检确认的「原版备份」：MOD 里某个文件与原版 VPK 里的文件 CRC32 一致。
///
/// 只记 VPK 对 VPK 的比对结果（散装原版没有目录 CRC，不参与），
/// 用于文件列表上显示「备份」标签并说明它备份的是哪个原版文件。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupInfo {
    /// 原版文件路径（规范化后）
    pub path: String,
    /// 命中的原版来源标签，例如 `pak01 · update`
    pub source: String,
    /// 双方一致的 CRC32
    pub crc: u32,
}

/// 一条引用边。`from` / `to` 都是包内路径（小写、`/`、无 `./`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefEdge {
    /// 引用方
    pub from: String,
    /// 被引用方（包里实际存在的那条路径）
    pub to: String,
    /// 引用类型
    pub kind: RefKind,
    /// 目标是否真的在包里（`false` = 引用了不存在的文件）
    pub resolved: bool,
    /// 目标不在包里、但原版自带时记下来源标签（`pak01 · update` 等）。
    ///
    /// 引擎会去官方 pak 里找这些文件，属于正常引用，前端不能标成「缺失」。
    #[serde(default)]
    pub vanilla_in: Option<String>,
    /// 目标内嵌在某个 BSP 的 pakfile（lump 40 的 zip）里，例如 `maps/jap2.bsp`。
    ///
    /// 这类文件不在 VPK 目录树里，但引擎加载地图时会自动挂载，不是缺失。
    #[serde(default)]
    pub embedded_in: Option<String>,
    /// 这条边是从哪个分包的文件里解析出来的（合集联合建图时才填；单包 / 原版来源为 `None`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_part: Option<String>,
}

/// 引用类型。前端按它决定标签和颜色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RefKind {
    /// VMT 的贴图参数 → VTF
    VmtTexture,
    /// MDL 的贴图名 → VMT
    MdlTexture,
    /// 脚本 / 实体表里的完整路径 → mdl / wav / txt
    ScriptPath,
    /// RES 的 image 字段 → 图片名
    ResImage,
    /// MDL → 同名 VVD / VTX / PHY / ANI（按文件名配对，内容里不写）
    Companion,
    /// BSP 的 texdata 字符串表 → VMT（地图贴的材质）
    BspTexture,
    /// BSP 的 `color_correction` 实体 `filename` → 颜色校正查找表
    ColorCorrection,
    /// BSP 的 `worldspawn.skyname` → `materials/skybox/<名字>{bk,dn,ft,lf,rt,up}.vmt`
    BspSkybox,
    /// BSP 实体直接点名的音频文件（`ambient_generic.message` / `func_tracktrain` 的
    /// StartSound / StopSound / MoveSound）→ `sound/...` 下的 wav / mp3
    BspSound,
    /// BSP 实体点名的模型（`prop_*` 等实体的 `model` 键）→ `models/...mdl`
    BspModel,
    /// BSP 实体挂载的 VScript（`logic_script` 的 `vscripts` 键）→ `scripts/vscripts/*.nut`
    BspScript,
    /// BSP 实体播放的场景脚本（`logic_choreographed_scene` 的 `SceneFile`）→ `scenes/*.vcd`
    BspScene,
    /// 粒子文件（.pcf）里 `material` 字段点名的材质 → `materials/...vmt`
    PcfMaterial,
    /// MDL 内嵌的模型组 / 包含模型路径 → `models/...mdl`
    MdlModel,
}

impl RefKind {
    pub fn label(self) -> &'static str {
        match self {
            RefKind::VmtTexture => "材质贴图",
            RefKind::MdlTexture => "模型贴图",
            RefKind::ScriptPath => "脚本引用",
            RefKind::ResImage => "界面图片",
            RefKind::Companion => "配套文件",
            RefKind::BspTexture => "地图贴图",
            RefKind::ColorCorrection => "颜色校正引用",
            RefKind::BspSkybox => "天空盒",
            RefKind::BspSound => "地图音效引用",
            RefKind::BspModel => "地图模型引用",
            RefKind::BspScript => "地图脚本引用",
            RefKind::BspScene => "地图场景引用",
            RefKind::PcfMaterial => "粒子材质引用",
            RefKind::MdlModel => "模型引用",
        }
    }
}

/// 目录树上的一个文件节点。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefFile {
    /// 包内路径（原样，保留大小写，用来显示）
    pub path: String,
    /// 小写规范路径（内部索引 / 比对用）
    pub key: String,
    /// 解包后字节数
    pub bytes: u64,
    /// 质检分类：`live` / `typo` / `foreign` / …
    pub category: String,
    /// 是不是配套文件（VVD / VTX / PHY / ANI 且同名 MDL 在包里）
    pub companion: bool,
    /// 冗余：属于「必须被引用才会加载」的资源，且没有任何**活着的**引用方
    /// （引用它的文件自己也死了，算传递性冗余）
    pub redundant: bool,
    /// 覆盖了原版同名路径（装了会顶掉官方文件）
    pub overrides: bool,
    /// 覆盖来源，例如 `pak01 · update` / `散装 · sound`；没覆盖就是 `None`
    pub overrides_in: Option<String>,
    /// 被多少个**活着**的包内文件引用（入边数，含原版脚本点名的那些）。
    /// 引用方自己死了就不算——否则一张只被死 VMT 指着的贴图会显示「被引用 1」
    pub referenced: usize,
    /// 文件内容与原版 VPK 里的某份相同（CRC32 命中），界面上标「备份」
    #[serde(default)]
    pub backup_of: Option<BackupInfo>,
    /// 引擎按固定名自动加载的 VScript 入口（无需任何文件引用，见 [`is_script_entry`]）
    #[serde(default)]
    pub entry: bool,
    /// 普通 VScript（`scripts/vscripts/` 下的 `.nut`，但非入口）/ 战役脚本：
    /// 靠入口或战役配置加载，见 [`is_script_file`]
    #[serde(default)]
    pub script: bool,
    /// 地图本体或配套导航网格（`maps/*.bsp` / `.nav` / `.ain` / `.lmp`），
    /// 引擎按地图名直接加载，见 [`is_map_file`]
    #[serde(default)]
    pub map: bool,
    /// 颜色校正文件：颜色校正表（`.vcc`）或色阶源数据（`colorcorrection.raw`），
    /// 见 [`is_color_correction`]
    #[serde(default)]
    pub color_correction: bool,
    /// 这个文件属于哪个分包（合集联合建图时才填；单包报告里为 `None`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
}

/// 引擎在地图/模式启动时按固定文件名**自动执行**的 VScript 入口。
///
/// 这三个名字（`.nut` 原版 + `_addon.nut` 附加版）不需要任何 `IncludeScript` 或
/// `vscripts=` 引用，引擎直接去 `scripts/vscripts/` 下找来跑。多个 MOD 的同名
/// 入口都会执行（不是文件级覆盖），但共享 Squirrel 根表——所以同名全局函数会
/// 互相覆盖，是冲突分析里最该被看见的一类文件。质检树上单独标「入口」。
///
/// 传进来的 `key` 是 [`crate::qc_engine::qc::normalize`] 的结果（小写、正斜杠、无 `./`）。
pub fn is_script_entry(key: &str) -> bool {
    matches!(
        key,
        "scripts/vscripts/mapspawn.nut"
            | "scripts/vscripts/mapspawn_addon.nut"
            | "scripts/vscripts/director_base.nut"
            | "scripts/vscripts/director_base_addon.nut"
            | "scripts/vscripts/scriptedmode.nut"
            | "scripts/vscripts/scriptedmode_addon.nut"
    )
}

/// 普通脚本文件：引擎会加载、但不需要引用方点名的那类，质检树上标「脚本」。
///
/// 两类：
/// - `scripts/vscripts/*.nut`（非入口）：由入口或其它脚本用 `IncludeScript` 加载
///   （如 3783841852 里 `unlimited_throwables.nut` 被两个入口 `IncludeScript`）；
/// - `missions/*.txt`：战役脚本，引擎按地图/模式名加载（如 `journeypparish.txt`）。
///
/// 和「入口」区分开：入口是引擎按固定名找的，脚本是要靠别人（或战役配置）点名的。
pub fn is_script_file(key: &str) -> bool {
    let vscript = key.starts_with("scripts/vscripts/") && key.ends_with(".nut") && !is_script_entry(key);
    let mission = key.starts_with("missions/") && key.ends_with(".txt");
    vscript || mission
}

/// 地图本体与配套导航网格：`maps/` 下的 `.bsp` / `.nav` / `.ain` / `.lmp`。
///
/// 引擎按地图名直接找这些文件（不需要任何引用），质检树上标「地图」。
pub fn is_map_file(key: &str) -> bool {
    if !key.starts_with("maps/") {
        return false;
    }
    let name = key.rsplit('/').next().unwrap_or("");
    [".bsp", ".nav", ".ain", ".lmp"].iter().any(|ext| name.ends_with(ext))
}

/// 颜色校正文件：`.vcc` 是颜色校正表（Color Correction），`colorcorrection.raw` /
/// `.pwl.raw` 是它对应的色阶查找表源数据。
///
/// 地图用 `env_color_correction` 之类的实体按名字加载 `materials/colorcorrection.vcc`，
/// 文件本身不需要被别的资源引用。常见错误是多套一层目录（`materials/materials/…`），
/// 那样引擎找不到——质检分类仍按路径判 `typo`，这个标记只负责在树上标「颜色校正」。
pub fn is_color_correction(key: &str) -> bool {
    let name = key.rsplit('/').next().unwrap_or(key);
    if name.ends_with(".vcc") {
        return true;
    }
    // L4D2 原版标准位置：materials/correction/<名字>.raw / <名字>.pwl.raw
    if key.starts_with("materials/correction/") && name.ends_with(".raw") {
        return true;
    }
    name.starts_with("colorcorrection.") && name.ends_with(".raw")
}

/// 完整引用图，写进 `QcReport.graph`，跟着质检记录存到 `meta.json`。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RefGraph {
    pub files: Vec<RefFile>,
    /// 全部引用边，按 from 排序
    pub edges: Vec<RefEdge>,
    /// 冗余文件列表（包内路径，原样）
    pub redundant: Vec<String>,
    /// 覆盖了原版路径的文件数（界面上的「覆盖」标签）
    pub overrides: usize,
    /// 实际解包读了多少个文件（预算截断时小于目标数）
    pub scanned: usize,
    /// 因为体积上限 / 预算用尽而没读成的文件数
    ///
    /// 这批文件里的引用边全都不在图里，所以它们的「目标」可能被少算成冗余。
    /// 有值就说明冗余清单是**下限**，不是权威结论。
    #[serde(default)]
    pub skipped: usize,
    /// 引用图是否不完整（`skipped > 0`）：冗余列表可能偏多
    pub truncated: bool,
}

/// 单个文件的读取上限（和 VPK 预览一致），防止一个几十 MB 的地图把质检卡住。
const PER_FILE_CAP: usize = MAX_ENTRY_READ;
/// 整张图的读取预算：单条质检读 64 MB 封顶，批量质检也不至于拖垮。
const TOTAL_BUDGET: usize = 64 * 1024 * 1024;

/// MDL 的同名配套后缀——按文件名隐式配对，模型自己的内容里不写这些路径。
///
/// `.vtx` 有三种顶点格式，同一份索引数据的三个副本：`dx90`（DX9，游戏实际加载的）、
/// `dx80`（DX8 兼容）、`sw`（软件顶点处理，老显卡 / `-dxlevel` 低档）。
/// 只认 `dx90` 会让另外两种在界面上没有「配套」标，看着像两坨没人要的散文件——
/// 它们既不会被删（`.vtx` 本来就不在冗余候选表里），删了也不影响，但该成套显示。
///
/// 长后缀在前：`stem` 拼 `dx90.vtx` 与拼 `vtx` 是两条独立判断，顺序不影响结果，
/// 但按长度排能让人一眼看出这些是并列的变体，不是包含关系。
const MODEL_COMPANION_SUFFIXES: &[&str] = &[
    ".dx90.vtx",
    ".dx80.vtx",
    ".sw.vtx",
    ".vvd",
    ".vtx",
    ".phy",
    ".ani",
];

/// 地图本体的同名配套后缀：`maps/x.bsp` → `maps/x.nav` / `.ain` / `.lmp`，
/// 以及引擎按 `<地图名>_xxx.txt` 固定名加载的关卡脚本：
/// `_level_sounds.txt`（关卡音效清单）、`_particles.txt`（每图粒子清单）、
/// `_commentary.txt`（旁白 / 实体注入块）。各模式的实体表 `_entities*.txt`
/// 后缀不固定（`_entities_versus` / `_entities_holdout` …），在下面按前缀单独认。
///
/// 和模型一样，这些文件的内容里不写地图路径，引擎按同名去 `maps/` 下找，
/// 所以引用图里单独补 `Companion` 边，质检树上也据此显示「配套」并归进同一套。
const MAP_COMPANION_SUFFIXES: &[&str] = &[
    ".nav",
    ".ain",
    ".lmp",
    "_level_sounds.txt",
    "_particles.txt",
    "_commentary.txt",
];

/// 内容里真的写着别的文件路径的扩展名。
///
/// VVD / VTX / ANI 不在这里：它们和 MDL 是靠文件名隐式配对的，文件内容里
/// 一个路径都没有，读进来只会白吃 [`TOTAL_BUDGET`]。PHY 要读：可破坏模型在
/// 物理文件里用 `break { "model" "props_junk\plate_001_gib_01.mdl" }` 点名
/// 碎块模型，不解析它那些 gib 模型永远是 0 引用、全被打成冗余。
///
/// 模型配套关系由下面单独补 `Companion` 边，不需要为 VVD/VTX 解包。
fn ref_ext(ext: &str) -> bool {
    matches!(ext, "vmt" | "mdl" | "txt" | "res" | "pcf" | "nut" | "nuc" | "phy")
}

/// 只有「被引用才会被加载」的资源才可能是冗余。
/// `addoninfo` / 说明 / 工程文件 / 地图本身都不算。
///
/// `.mdl` 也在候选里：零引用、不覆盖原版、也不是配套文件的独立模型（例如
/// `anim_*_animloader.mdl`）没有脚本 / 地图 / 其它模型点名，装了也不会被加载。
/// MDL 内部模型组引用、脚本点名与配套边已经在建图时补齐，不会被误伤。
///
/// **不按目录整片豁免**。早先这里对 `maps/`、`missions/`、`modes/` 开头的一切直接
/// 放行，本意是照顾那些「引擎按固定名字找」的入口（`maps/*.bsp`、`*_level_sounds.txt`、
/// 各模式实体表）——可这些扩展名根本不在下面的候选表里，豁免本来就多余；副作用却是
/// 把错放进 `maps/` 的 `.vmt/.vtf/.wav` 也一起放过了（300 包复核里就有作者把贴图
/// 丢进 `maps/c10m1_caves/concrete/`，引擎永远读不到，质检一声不响）。
fn redundancy_candidate(key: &str, ext: &str) -> bool {
    if !matches!(
        ext,
        "vtf" | "vmt" | "wav" | "mp3" | "ogg" | "pcf" | "res" | "mdl"
    ) {
        return false;
    }
    !key.contains("addoninfo") && !key.contains("addonimage")
}

/// 类型上「必须被引用才会加载」的资源：贴图 / 材质 / 音效 / 粒子 / 界面布局。
///
/// 配套文件与覆盖原版的路径都不参与：前者由 MDL 按文件名隐式配对，后者引用它的
/// VMT / 模型留在官方 pak01 里（我们只扫官方包的目录树，不解材质），「包内没人引用」
/// 并不等于没人要——少了这条前提，只换贴图的皮肤会同时显示「覆盖原版」和「冗余」。
fn could_be_redundant(key: &str, ext: &str, companion: bool, overrides: bool) -> bool {
    !companion && !overrides && redundancy_candidate(key, ext)
}

/// 算冗余：没人引用 → 死；引用它的文件全死了 → 跟着死。
///
/// 第二半是后补的（传递性）。以前只数直接入边，于是作者改名留下的
/// `yuki_body.vmt` 被报成冗余，而只被它指着的 `yuki_body.vtf` 挂着「引用 1」，
/// 看着像还活着——实际两张一起白带 5.6 MB。
///
/// 三条保守线：
/// - 来自原版脚本的边（`from` 不在包里，见 [`crate::qc_engine::vanilla::script_refs`]）是真引用，
///   一律当活，否则原版点名的音效 / 贴图会被冤枉成冗余；
/// - 环形引用互相担保（`a.vmt ↔ b.vmt`）时全部当活：按引擎语义它们其实也加载不到，
///   但拆环要算强连通分量，宁可漏报；
/// - 覆盖原版 / 配套文件是锚点，不往回传。
///
/// 返回（冗余集合，每个目标还剩几个**活**引用方——界面的「被引用 N」用它）。
fn redundancy(
    edges: &[RefEdge],
    keys: &HashSet<String>,
    companions: &HashSet<String>,
    overrides: &HashSet<String>,
) -> (HashSet<String>, BTreeMap<String, usize>) {
    let is_candidate = |key: &str| {
        could_be_redundant(key, ext_of(key), companions.contains(key), overrides.contains(key))
    };

    // 包内引用关系（目标 → 引用方）。`from` 不在包里的那些是原版脚本，单独记，
    // 它们指向的目标永远算活。
    let mut from_pkg: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut from_vanilla: HashSet<&str> = HashSet::new();
    for edge in edges {
        if !edge.resolved {
            continue;
        }
        if keys.contains(&edge.from) && edge.from != edge.to {
            from_pkg.entry(&edge.to).or_default().push(&edge.from);
        } else {
            from_vanilla.insert(&edge.to);
        }
    }
    let mut targets_of: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (to, srcs) in &from_pkg {
        for src in srcs {
            targets_of.entry(src).or_default().push(to);
        }
    }

    // 起点：没有任何引用方，也没被原版脚本点名
    let mut dead: HashSet<String> = keys
        .iter()
        .filter(|k| is_candidate(k) && !from_vanilla.contains(k.as_str()))
        .filter(|k| from_pkg.get(k.as_str()).map_or(true, |v| v.is_empty()))
        .cloned()
        .collect();
    // 每个候选还有几个包内引用方。初始按**全部**引用方算，死的那些由下面的队列
    // 一个个减掉——先过滤掉已成死文件的会在起点就减成 0，队列反而永远不会碰它。
    let mut live: BTreeMap<&str, usize> = from_pkg.iter().map(|(k, v)| (*k, v.len())).collect();
    let mut queue: Vec<String> = dead.iter().cloned().collect();
    while let Some(gone) = queue.pop() {
        for target in targets_of.get(gone.as_str()).into_iter().flatten() {
            if dead.contains(*target) || from_vanilla.contains(*target) || !is_candidate(target) {
                continue;
            }
            if let Some(n) = live.get_mut(*target) {
                if *n > 0 {
                    *n -= 1;
                    if *n == 0 {
                        dead.insert((*target).to_string());
                        queue.push((*target).to_string());
                    }
                }
            }
        }
    }

    // 界面上「被引用 N 次」只数活引用方：死掉的 vmt 指着的那张 vtf 不该还写「被引用 1」。
    let mut referred: BTreeMap<String, usize> = BTreeMap::new();
    for edge in edges {
        if !edge.resolved || dead.contains(&edge.from) {
            continue;
        }
        *referred.entry(edge.to.clone()).or_default() += 1;
    }
    (dead, referred)
}

fn ext_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => "",
    }
}

/// 没读成的原因。区分「体积限制」和「读坏了」：前者说明图不完整，要告诉用户；
/// 后者是包本身有坏条目，引用图里那条边本来也不存在。
enum Skip {
    /// 超过单文件读取上限
    Oversize,
    /// 本次质检的整体预算已经不够
    Budget,
    /// 读盘 / 解包失败
    Failed,
}

fn read_limited(vpk: &VpkArchive, e: &VpkEntry, budget: &mut usize) -> Result<Vec<u8>, Skip> {
    let size = e.preload.len() + e.length as usize;
    if size > PER_FILE_CAP {
        return Err(Skip::Oversize);
    }
    if size > *budget {
        return Err(Skip::Budget);
    }
    let Ok(data) = vpk.read_entry(e) else {
        return Err(Skip::Failed);
    };
    *budget -= size;
    Ok(data)
}

/// VMT 里「值就是一张贴图」的参数名（小写）。
///
/// 早先这里只有 16 个键，L4D2 模型 / 皮肤常用的 `$iris`、`$fleshinteriortexture`、
/// `$rimmask`、`$corneamap` 全漏在外面——那些 VTF 就被算成「没人引用」。现在按
/// Source 引擎的材质参数补全；自定义 shader 没法穷举，靠 [`vmt_textures`] 里的
/// 「值带路径分隔符就当贴图」兜底。
const VMT_TEXTURE_KEYS: &[&str] = &[
    "$basetexture",
    "$basetexture2",
    "$basetexture3",
    "$basetexture4",
    "$bumpmap",
    "$bumpmap2",
    "$bumpmap3",
    "$detail",
    "$detail2",
    "$envmap",
    "$envmapmask",
    "$envmapmask2",
    "$normalmap",
    "$normalmap2",
    "$selfillummask",
    "$phongexponenttexture",
    "$lightwarptexture",
    "$lightwarptexture2",
    "$lightmap",
    "$blendmodulatetexture",
    "$hdrcompressedtexture",
    "$hdrbasetexture",
    "$hdrbumpmap",
    "$hdrdetail",
    "$texture1",
    "$texture2",
    "$texture3",
    "$texture4",
    "$iris",
    "$eyeball",
    "$corneamap",
    "$corneatexture",
    "$fleshinteriortexture",
    "$fleshbordertexture",
    "$fleshbordertexture1",
    "$bloodcolortexture",
    "$rimmask",
    "$flowmap",
    "$abovewateroverlay",
    "$underwateroverlay",
    "$tintmasktexture",
    "$refracttinttexture",
    "$refracttexture",
    "$snowtexture",
    "$snowbumpmap",
    "$emissiveblendbasetexture",
    "$emissiveblendflowtexture",
    "$emissivemask",
    "$decaltexture",
    "$cloaktexture",
];

/// 值指向另一个 `.vmt` 材质（不是 `.vtf` 贴图）的参数名。
///
/// `$bottommaterial`（水面下方的材质）、`$crackmaterial`（玻璃碎裂纹理）在引擎里
/// 都是再加载一份材质，补 `.vtf` 会造出 `xxx.vtf` 缺失的假报。
///
/// `$fallbackmaterial` 是低画质 / 旧 API 的回退材质（VMT 里常写在
/// `<dx90 { $fallbackmaterial "nature/x_dx8" }` 或 `Refract_DX60 { ... }` 这类
/// 条件块里），值同样是**材质名**而不是贴图名——L4D2 地图的作者把贴图材质拆成
/// dx90 / dx8 两套（如 `blendrockdirt_tunnel03a.vmt` 回退到
/// `blendrockdirt_tunnel03a_dx8.vmt`），少了这条边，整套 `_dx8` / `_dx60` 材质
/// 连着它们的贴图都会被判成没人引用。
///
/// `include` 是 VMT 补丁（patch）引用基础材质的键：地图 overlay 生成的
/// `materials/maps/<图>/<材质>_x_y_z.vmt` 就靠它指回原材质。
const VMT_MATERIAL_KEYS: &[&str] = &[
    "$bottommaterial",
    "$crackmaterial",
    "$fallbackmaterial",
    "include",
];

/// VMT 的 token 流：引号里的整段算一个 token（去引号），`{` `}` 和空白当分隔符，
/// `//` 到行尾是注释。
///
/// `"$basetexture" "models/x"` 和 `$basetexture models/x` 两种写法切出来一样。
fn vmt_tokens(text: &str) -> Vec<(&str, bool)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'"' {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && bytes[j] != b'"' {
                j += 1;
            }
            if j > start {
                out.push((&text[start..j], true));
            }
            i = j + 1;
            continue;
        }
        if c.is_ascii_whitespace() || c == b'{' || c == b'}' {
            i += 1;
            continue;
        }
        if c == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'"'
            && bytes[i] != b'{'
            && bytes[i] != b'}'
        {
            i += 1;
        }
        out.push((&text[start..i], false));
    }
    out
}

/// 从 VMT 里抠出贴图路径。`$basetexture "foo\bar"` → `foo/bar`。
///
/// 判定条件：键在 [`VMT_TEXTURE_KEYS`] 里，或者值里带 `/` / `\`（自定义 shader 的
/// 贴图参数只能这么认）。多出来的边如果目标不在包里，`resolved` 是 false，
/// 不参与入度统计，不会污染冗余结论。
pub(crate) fn vmt_textures(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let toks = vmt_tokens(&text);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 1 < toks.len() {
        let (key, _) = toks[i];
        let lower_key = key.to_ascii_lowercase();
        // 代理块里的变量值也会被引号包着：`animatedTextureVar "$basetexture"`
        // 里的 `"$basetexture"` 是值不是键；不跳过它就会把后面紧跟的
        // `animatedTextureFrameNumVar` 当成贴图名，拼出假缺失。
        if i > 0
            && matches!(
                toks[i - 1].0.to_ascii_lowercase().as_str(),
                "animatedtexturevar"
                    | "animatedtextureframenumvar"
                    | "resultvar"
                    | "texturevar"
                    | "basetexturevar"
                    | "detailtexturevar"
            )
        {
            i += 1;
            continue;
        }
        // VGUI 图集是另一种格式：没有 `$` 键，只有一层 `"file"` 指向真正的贴图
        //   "TextureData" { "icon_x" { "file" "vgui/hud/icon_x" … } }
        // 近战 HUD 图标（`scripts/melee/*.txt` 的 sprite_active）就靠它落到 .vtf。
        let is_tex_key = lower_key == "file" || VMT_TEXTURE_KEYS.contains(&lower_key.as_str());
        let is_material_key = VMT_MATERIAL_KEYS.contains(&lower_key.as_str());
        if !key.starts_with('$') && lower_key != "file" && !is_material_key {
            i += 1;
            continue;
        }
        let (val, val_quoted) = toks[i + 1];
        let looks_like_path = val.contains('/') || val.contains('\\');
        // 值不是路径、键也不在白名单：**只前进一格**。
        //
        // 早先这里 `i += 2`，把紧跟其后的真键当成值吃掉了：`"resultVar" "$frame"`
        // 后面那条 `$lightwarptexture "…/lightwarp"` 就是这么丢的（值为 `$` 开头
        // 的键）——对应 VTF 被算成没人引用。宁可让下一个 token 当一次键试一遍。
        if !looks_like_path && !is_tex_key && !is_material_key {
            i += 1;
            continue;
        }
        // 代理块里会把变量名当值：`animatedTextureVar $basetexture animatedTextureFrameNumVar`。
        // 未加引号、又不带路径分隔符的 token 不是贴图名（否则会拼出
        // `materials/animatedtextureframenumvar.vtf`）。
        if !looks_like_path && !val_quoted {
            i += 1;
            continue;
        }
        // 反斜杠、大小写、连续 `/` 都按全局规范走（`/foo/bar` 与 `foo//bar` 都是
        // 作者写出来的真实写法，不折叠就跟目录树对不上）
        let val = crate::qc_engine::qc::normalize(val.trim());
        // env_cubemap 是引擎内置立方图，不是包内文件；`-` 是占位符；`$`/`#` 是
        // VMT 自己的变量与本地化键，都不是路径。纯数字（`$rimmask "0"` 之类
        // 开关值）也不可能是材质名。
        if !val.is_empty()
            && !val.starts_with('-')
            && !val.starts_with('$')
            && !val.starts_with('#')
            && val != "env_cubemap"
            && val.chars().any(|c| c.is_ascii_alphabetic())
        {
            // 有的作者在贴图名后误写了扩展名（`$basetexture "Lights/x.vmt"`），
            // 引擎补的是 `.vtf`；`$bottommaterial` / `$crackmaterial` 则本来就是材质。
            let stem = val
                .strip_suffix(".vmt")
                .or_else(|| val.strip_suffix(".vtf"))
                .unwrap_or(&val);
            if is_material_key {
                out.push(format!("{stem}.vmt"));
            } else {
                out.push(stem.to_string());
            }
            i += 2;
            continue;
        }
        // 值是变量 / 占位符：同样只前进一格，别把后面的真键吞了
        i += 1;
    }
    out
}

/// 从脚本文本里抠出完整路径。
///
/// 根目录按引擎的搜索路径列：少了 `particles/` 时，`maps/*_particles.txt` 里点名的
/// 粒子文件就全成了「没人引用」。
fn script_paths(data: &[u8]) -> Vec<String> {
    // 先统一分隔符：作者导出的清单常是 `materials\nmrih_mall\x.vmt` 这种 Windows 写法，
    // 只找 `materials/` 会整份漏掉（材质清单 temp.txt 就是这么写的）。
    let text = String::from_utf8_lossy(data).replace('\\', "/");
    let lower = text.to_ascii_lowercase();
    const ROOTS: &[&str] = &[
        "models/",
        "materials/",
        "sound/",
        "scripts/",
        "resource/",
        "particles/",
        "scenes/",
        "media/",
    ];
    const EXTS: &[&str] = &[".mdl", ".vmt", ".vtf", ".wav", ".mp3", ".ogg", ".txt", ".res", ".pcf", ".ani"];
    let mut out = Vec::new();
    for root in ROOTS {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(root) {
            let start = from + pos;
            // 往前一点，确认不是更长路径的一部分
            if start > 0 {
                let prev = lower.as_bytes()[start - 1];
                if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'/' || prev == b'\\' {
                    from = start + root.len();
                    continue;
                }
            }
            let rest = &text[start..];
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | ',' | '{' | '}' | ')' | '('))
                .unwrap_or(rest.len());
            let token = &rest[..end];
            let token = token.trim_end_matches(|c: char| matches!(c, '"' | '\'' | ';' | ',' | ')' | '('));
            if EXTS.iter().any(|ext| token.to_ascii_lowercase().ends_with(ext)) {
                out.push(token.replace('\\', "/").to_ascii_lowercase());
            }
            from = start + root.len();
        }
    }
    out
}

/// VScript（`.nut` / `.nuc`）里相对 `sound/` 写的声音路径。
///
/// `PrecacheSound("cloaker/cloaker_attack.wav")` / `EmitAmbientSoundOn(settings.ATTACK_SOUND, …)`
/// 这类 API 的路径不带 `sound/` 前缀，引擎自己去 `sound/` 下找。`script_paths`
/// 只认带根目录（`sound/`、`models/`…）的完整路径，漏了这种写法，脚本自己用的
/// 音效就会被判成没人引用。
fn script_audio_paths(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data).replace('\\', "/");
    let lower = text.to_ascii_lowercase();
    const AUDIO_EXTS: &[&str] = &[".wav", ".mp3", ".ogg"];
    const OTHER_ROOTS: &[&str] = &[
        "sound/",
        "models/",
        "materials/",
        "scripts/",
        "resource/",
        "particles/",
        "scenes/",
        "media/",
    ];
    let mut out = Vec::new();
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        if !(c.is_ascii_alphanumeric() || c == b'_' || c == b'/' || c == b'.') {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'/' | b'.' | b'-'))
        {
            i += 1;
        }
        let token = &lower[start..i];
        if !AUDIO_EXTS.iter().any(|ext| token.ends_with(ext)) {
            continue;
        }
        if token.len() < 6 || token.starts_with("http") || token.starts_with('.') {
            continue;
        }
        if OTHER_ROOTS.iter().any(|root| token.starts_with(root)) {
            continue;
        }
        // 至少得像个路径（`foo.wav` 也行，引擎同样去 sound/ 根下找）
        if token.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '.' | '-')) {
            out.push(format!("sound/{token}"));
        }
    }
    out
}

/// 脚本 / 界面布局里「只写名字、不写扩展名」的图片键。
///
/// 引擎按名字去 `materials/vgui/` 找材质，写全路径的少见。`posterImage` 是 L4D2
/// 近战武器选择界面那张海报（`scripts/melee/*.txt`），漏了它海报贴图就成了冗余。
///
/// `OuttroImage` 是战役清单（`missions/*.txt`）里写结局字幕图的那个键——L4D2 原文
/// 就是三个 t。整包只有它会引用 `materials/vgui/outrotitle_*`，漏一个键就是一整屏
/// 结局图被判冗余（300 包复核里 27 条）。
const SCRIPT_IMAGE_KEYS: &[&str] = &[
    "image",
    "outtroimage",
    "outroimage",
    "chapterimage",
    "posterimage",
    // 战役清单的加载海报分普通 / 宽屏两张：`posterImage` 与 `posterImage_widescreen`
    // 各管一张，漏了后者宽屏海报就被判冗余。
    "posterimage_widescreen",
    "spritename",
    "hudimage",
    "icon",
];

/// 粒子文件（`.pcf`，DMX 二进制）里 `material` 字段点名的材质路径。
///
/// PCF 的字符串表里直接写着 `nanningcity\effects\smokefog3.vmt`（反斜杠、带 `.vmt`）。
/// 粒子效果由 `maps/*_particles.txt` 的清单加载，PCF 里点名的材质只有它能引用到；
/// 不解析 PCF，这些材质全会被当成「没人引用」判冗余。
fn pcf_materials(data: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut Vec<String>| {
        if !run.is_empty() {
            let low = run.to_ascii_lowercase();
            if let Some(stem) = low.strip_suffix(".vmt") {
                // 只认路径字符，挡住二进制里偶然拼出的 `.vmt` 片段
                let ok = stem.chars().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '\\' | '.')
                }) && stem.chars().any(|c| c.is_ascii_alphabetic());
                if ok {
                    let norm = crate::qc_engine::qc::normalize(stem);
                    let target = if norm.starts_with("materials/") {
                        format!("{norm}.vmt")
                    } else {
                        format!("materials/{norm}.vmt")
                    };
                    if !out.contains(&target) {
                        out.push(target);
                    }
                }
            }
            run.clear();
        }
    };
    for &b in data {
        if (0x20..=0x7e).contains(&b) {
            run.push(b as char);
        } else {
            flush(&mut run, &mut out);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// MDL 内嵌的模型组路径：动画模型会在二进制字符串表里点名它包含 / 加载的其它模型，
/// 例如 `anim_biker.mdl` 里的 `models/survivors/xnim_biker.mdl` 与
/// `models/xdreanims/francis_slot_001.mdl`。
///
/// 这些被点名的模型是独立文件，不解析 MDL→MDL 的话它们在引用图里永远 0 引用，
/// 树上一枚标签都没有。只扫描 NUL 分隔的可打印字符串，并只认 `models/` 开头的
/// `.mdl` 路径，避免把二进制里偶然拼出的片段当模型。
fn mdl_model_refs(data: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut Vec<String>| {
        if !run.is_empty() {
            let low = run.to_ascii_lowercase().replace('\\', "/");
            if low.starts_with("models/") && low.ends_with(".mdl") && low.len() <= 260 {
                let ok = low.chars().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.')
                }) && low.chars().any(|c| c.is_ascii_alphabetic());
                if ok && !out.contains(&low) {
                    out.push(low);
                }
            }
            run.clear();
        }
    };
    for &b in data {
        if (0x20..=0x7e).contains(&b) {
            run.push(b as char);
        } else {
            flush(&mut run, &mut out);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// `.phy`（模型物理）里 `break` 块点名的碎块模型。
///
/// L4D2 的可破坏道具把子模型写在物理文件的 `break` 块里，例如
/// `break { "model" "props_junk\plate_001_gib_01.mdl" "fadetime" "30" }`；
/// 有的写的是没 `.mdl` 后缀的短名（`props_watertreatment\glassware_003_gib_01`）。
/// 碎块模型只有被这条边点着才会被加载，否则整组 gib 模型会被误判成冗余。
fn phy_break_models(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data).replace('\\', "/");
    let lower = text.to_ascii_lowercase();
    let mut out: Vec<String> = Vec::new();
    let mut from = 0usize;
    while let Some(pos) = lower[from..].find("\"model\"") {
        let after = from + pos + "\"model\"".len();
        let Some(q1) = text[after..].find('"') else { break };
        let start = after + q1 + 1;
        let Some(q2) = text[start..].find('"') else { break };
        let raw = crate::qc_engine::qc::normalize(&text[start..start + q2]);
        from = start + q2 + 1;
        if raw.is_empty() || raw.contains(' ') || raw.len() > 260 {
            continue;
        }
        let ok = raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.'));
        if !ok {
            continue;
        }
        let mut target = if raw.starts_with("models/") {
            raw
        } else {
            format!("models/{raw}")
        };
        if !target.ends_with(".mdl") {
            target.push_str(".mdl");
        }
        if !out.contains(&target) {
            out.push(target);
        }
    }
    out
}

/// 从脚本文本里抠出「图片名」。返回的是原名（可能带 `vgui/hud/` 这种相对目录），
/// 真正的落点由 [`image_candidates`] 展开——引擎的搜索路径不止一条。
fn script_images(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let toks = vmt_tokens(&text);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 1 < toks.len() {
        let key = toks[i].0.to_ascii_lowercase();
        if !SCRIPT_IMAGE_KEYS.contains(&key.as_str()) {
            i += 1;
            continue;
        }
        // 用全局规范化：清单里常写成 `vgui\\OutroTitle_X`（两个反斜杠），只做
        // `replace('\\', "/")` 会留下 `vgui//outrotitle_x`，候选路径就全对不上了
        let val = crate::qc_engine::qc::normalize(toks[i + 1].0.trim());
        if !val.is_empty()
            && !val.starts_with('-')
            && !val.starts_with('$')
            && !val.starts_with('#')
            && !val.contains(' ')
        {
            out.push(val);
            i += 2;
            continue;
        }
        // 值是变量 / 空值：只前进一格，否则下一个真键会被当成值吃掉（同 `vmt_textures`）
        i += 1;
    }
    out
}

/// 喷漆包清单 `scripts/sprays_manifest.txt` 里的贴图文件名（只写 `Foot_01.vtf`，
/// 不带目录）。它们实际落在 `materials/vgui/logos/` 下，游戏靠这份清单把贴图登记进
/// 喷漆菜单——清单就是它们的入口，不能被当成「没人引用的冗余文件」。
fn spray_manifest_files(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let mut out = Vec::new();
    for (tok, quoted) in vmt_tokens(&text) {
        if !quoted {
            continue;
        }
        let v = crate::qc_engine::qc::normalize(tok.trim());
        if v.ends_with(".vtf") || v.ends_with(".vmt") {
            out.push(v);
        }
    }
    out
}

/// 喷漆清单里的文件名 → `materials/vgui/logos/` 下的 vmt/vtf 候选（优先 vmt，
/// 这样 vmt 自己指向 vtf 的边也能让贴图跟着活过来；没 vmt 时直接落到 vtf）。
fn spray_manifest_candidates(name: &str) -> Vec<String> {
    let base = if name.starts_with("materials/") {
        name.to_string()
    } else if name.starts_with("vgui/") {
        format!("materials/{name}")
    } else {
        format!("materials/vgui/logos/{name}")
    };
    let stem = base
        .strip_suffix(".vmt")
        .or_else(|| base.strip_suffix(".vtf"))
        .unwrap_or(&base);
    vec![format!("{stem}.vmt"), format!("{stem}.vtf")]
}

/// 从武器脚本里抠出 `TextureData` 块的 `"file"` 贴图名（HUD 图标图集）。
///
/// 结构：`"TextureData" { "weapon" { "file" "vgui/hud/icon" "x" "0" … } }`，
/// 值相对 `materials/` 写，引擎去 `materials/vgui/...` 找配套的 vmt/vtf。
/// 规则 33 只解析了近战脚本（`sprite_*` 键），普通武器脚本（`scripts/weapon_*.txt`）
/// 漏了 → 武器 HUD 图标的 vmt/vtf 被算成「没人引用」。
///
/// 与 [`vmt_textures`] 对 .vmt 里 `"file"` 的既有口径一致：**不按大括号定位块**
/// （vmt_tokens 本来就不产出大括号 token），txt 里叫 `"file"` 的键一律当图集贴图；
/// 猜错的候选由 push_best 的「存在才建边」兜底，不会污染缺失清单。
fn texturedata_files(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let toks = vmt_tokens(&text);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 1 < toks.len() {
        let (key, _) = toks[i];
        if key.eq_ignore_ascii_case("file") {
            let (val, _) = toks[i + 1];
            let val = crate::qc_engine::qc::normalize(val.trim());
            // 材质名里一定有字母；纯数字 / 纯符号是解错方向的信号
            if !val.is_empty()
                && !val.starts_with('$')
                && !val.starts_with('-')
                && val.chars().any(|c| c.is_ascii_alphabetic())
            {
                out.push(val);
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    out
}

/// 从 RES 布局里抠出 `"resourcefile"` / `"#base"` 引用的其它 res 文件。
///
/// 自定义主菜单（`resource/ui/l4d360ui/mainmenu.res`）就是靠 `resourcefile`
/// 把每个按钮的弹窗 res 串起来的，`#base` 是 res 的继承指令；漏了这一类，
/// 整批自定义菜单 res 都会被算成「没人引用」。
fn res_resource_refs(data: &[u8]) -> Vec<String> {
    const KEYS: &[&str] = &["\"resourcefile\"", "\"#base\""];
    let text = String::from_utf8_lossy(data).replace('\\', "/");
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    for key in KEYS {
        let mut from = 0usize;
        while let Some(pos) = lower[from..].find(key) {
            let after = from + pos + key.len();
            // 键的右引号之后找值的左引号，再截到右引号
            let Some(q1) = text[after..].find('"') else { break };
            let start = after + q1 + 1;
            let Some(q2) = text[start..].find('"') else { break };
            from = start + q2 + 1;
            let val = crate::qc_engine::qc::normalize(text[start..start + q2].trim());
            if !val.is_empty()
                && !val.starts_with('$')
                && val.chars().any(|c| c.is_ascii_alphabetic())
            {
                out.push(val);
            }
        }
    }
    out
}

/// 一个图片名可能落在哪些路径上（按优先级）。引擎先在 `materials/vgui/` 找，
/// `hud/xxx` 这种再套一层 `hud/`。
fn image_candidates(name: &str) -> Vec<String> {
    let stem = name
        .strip_suffix(".vmt")
        .or_else(|| name.strip_suffix(".vtf"))
        .unwrap_or(name);
    let vmt = format!("{stem}.vmt");
    let vtf = format!("{stem}.vtf");
    // 已经写了 materials/ 的，别再套一层（`materials/materials/` 就是 typo）
    if stem.starts_with("materials/") {
        return vec![vmt, vtf];
    }
    // `OuttroImage "vgui\\OutroTitle_LB2012"`：作者已经把 `materials/vgui` 省成
    // `vgui/` 写在值里了，再套一层就成了 `materials/vgui/vgui/…`
    if let Some(rest) = stem.strip_prefix("vgui/") {
        return vec![
            format!("materials/vgui/{rest}.vmt"),
            format!("materials/vgui/{rest}.vtf"),
            vmt,
        ];
    }
    vec![
        format!("materials/vgui/{vmt}"),
        format!("materials/vgui/hud/{vmt}"),
        format!("materials/{vmt}"),
        vmt,
        format!("materials/vgui/{vtf}"),
    ]
}

/// 从 RES 布局里抠出 `image` 字段的图片名（不带扩展名）。
fn res_images(data: &[u8]) -> Vec<String> {
    // 同 script_paths：老作者的 .res 里有反斜杠路径
    let text = String::from_utf8_lossy(data).replace('\\', "/");
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(pos) = lower[from..].find("image") {
        let at = from + pos + 5;
        // 只认 "image" 或 image 后面是引号 / 空白 / "="
        match lower.as_bytes().get(at) {
            Some(b'"') | Some(b' ') | Some(b'\t') | Some(b'=') | None => {}
            _ => {
                from = at;
                continue;
            }
        }
        let rest = text[at..].trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
        // rest 以键的右引号开头：`" "foo"`，先去掉它再取值
        let val = if let Some(r) = rest.strip_prefix('"') {
            let r = r.trim_start();
            // 值本身是 `"foo"`，去掉左引号后截到下一个引号
            if let Some(v) = r.strip_prefix('"') {
                v.split('"').next().unwrap_or("")
            } else {
                r.split(|c: char| c.is_whitespace()).next().unwrap_or("")
            }
        } else {
            ""
        };
        let val = val.trim().replace('\\', "/");
        if !val.is_empty() && !val.starts_with('$') {
            out.push(val.to_ascii_lowercase());
        }
        from = at;
    }
    out
}

/// 从 BSP 的 texdata 字符串表取出材质名。
///
/// L4D2 用 VBSP：头部 `int ident; int version; lump_t lumps[64];`，每个 lump 16 字节，
/// 但**字段顺序按版本变**：
/// - v20 及以前（橙盒前的老地图）：`fileofs / filelen / version / fourCC`；
/// - v21 起（L4D2 原生地图）：`version / fileofs / filelen / fourCC`。
///
/// 只按一种顺序读，另一种地图的 lump 表全是垃圾——移植来的老战役（jap5、
/// dworld 那种）就一张贴图都认不出来。所以按版本先试对应的顺序，解不出名字再试另一种。
///
/// 两个 lump 的分工：43 = 字符串池（NUL 结尾字符串），44 = 偏移表（i32 数组）。
/// 早先把这对编号写反了，现在两个方向都解一遍、取合法名多的那个（见
/// [`decode_texstrings`]）。
///
/// 只读这两个 lump（几十 KB 到几百 KB），不碰几十 MB 的几何数据。
fn bsp_materials(vpk: &VpkArchive, e: &VpkEntry) -> Vec<String> {
    let Ok(head) = vpk.read_entry_range(e, 0, 8 + 64 * 16) else {
        return Vec::new();
    };
    if head.len() < 8 + 64 * 16 {
        return Vec::new();
    }
    let version = u32::from_le_bytes(head[4..8].try_into().unwrap());
    // 先按版本该有的顺序来，不行再换
    let layouts: [bool; 2] = if version <= 20 { [true, false] } else { [false, true] };
    for offsets_first in layouts {
        let names = bsp_materials_with(vpk, e, &head, offsets_first);
        if !names.is_empty() {
            return names;
        }
    }
    Vec::new()
}

/// 读 BSP 头里第 `i` 个 lump 的 `(fileofs, filelen)`。
///
/// `offsets_first`：lump 里 `fileofs` 是否排在 `version` 前面（v20 及以前）。
fn bsp_lump_range(head: &[u8], offsets_first: bool, i: usize) -> Option<(u32, u32)> {
    let at = 8 + i * 16;
    let (off_at, len_at) = if offsets_first { (at, at + 4) } else { (at + 4, at + 8) };
    if len_at + 4 > head.len() {
        return None;
    }
    let off = u32::from_le_bytes(head[off_at..off_at + 4].try_into().ok()?);
    let len = u32::from_le_bytes(head[len_at..len_at + 4].try_into().ok()?);
    Some((off, len))
}

/// 读 BSP 的实体表文本（lump 0）。读不到或解出来不像实体表时返回 None。
fn bsp_entity_text(vpk: &VpkArchive, e: &VpkEntry) -> Option<String> {
    let head = vpk.read_entry_range(e, 0, 8 + 64 * 16).ok()?;
    if head.len() < 8 + 64 * 16 {
        return None;
    }
    let version = u32::from_le_bytes(head[4..8].try_into().unwrap());
    let layouts: [bool; 2] = if version <= 20 { [true, false] } else { [false, true] };
    for offsets_first in layouts {
        let Some((off, len)) = bsp_lump_range(&head, offsets_first, 0) else {
            continue;
        };
        // 实体表一般几百 KB；超过 32 MB 的一定不是
        if len == 0 || len as usize > 32 * 1024 * 1024 {
            continue;
        }
        let Ok(data) = vpk.read_entry_range(e, off as u64, len as usize) else {
            continue;
        };
        let text = String::from_utf8_lossy(&data).into_owned();
        // 解出来不像实体表（lump 排布试错时读到别的数据）就换另一种再试
        if !text.contains('{') || !text.contains("classname") {
            continue;
        }
        return Some(text);
    }
    None
}

/// BSP 实体里解析出来的全部引用（按目标类型分组）。
#[derive(Default)]
struct BspEntityRefs {
    color_corrections: Vec<String>,
    sounds: Vec<String>,
    materials: Vec<String>,
    skyboxes: Vec<String>,
    models: Vec<String>,
    scripts: Vec<String>,
    scenes: Vec<String>,
}

/// 从 BSP 实体表（lump 0）解析出所有引用。
fn bsp_entity_refs(vpk: &VpkArchive, e: &VpkEntry) -> BspEntityRefs {
    bsp_entity_text(vpk, e)
        .map(|text| parse_bsp_entity_refs(&text))
        .unwrap_or_default()
}

/// 解析 `prps` 块里的 `staticpropdict_t`：`u32 count` + `count × 128` 字节
/// NUL 结尾的模型路径（如 `models/props_lighting/corner_light_180.mdl`）。
fn parse_staticpropdict(dict: &[u8]) -> Option<Vec<String>> {
    if dict.len() < 4 {
        return None;
    }
    let n = u32::from_le_bytes(dict[0..4].try_into().unwrap()) as usize;
    // 每条固定 128 字节；长度对不上说明不是我们认识的 prps
    if n == 0 || n > 100_000 || 4 + n * 128 > dict.len() {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    for j in 0..n {
        let at = 4 + j * 128;
        let raw = &dict[at..at + 128];
        let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
        let name = String::from_utf8_lossy(&raw[..end]);
        let key = crate::qc_engine::qc::normalize(name.trim());
        if key.ends_with(".mdl")
            && key.chars().any(|c| c.is_ascii_alphabetic())
            && !out.contains(&key)
        {
            out.push(key);
        }
    }
    Some(out)
}

/// 读 BSP 的静态道具字典（lump 35 game lump 里的 `prps`），返回模型路径列表。
///
/// 地图里绝大多数 `prop_static` 并不出现在实体表（lump 0）里：编译器把道具名
/// 合并成 `staticpropdict_t` 放进 game lump 的 `prps` 块，实例数据放 `prpd`。
/// 以前只读实体表的 `model` 键，导致 3115675033 这种大包里的静态道具模型全部
/// 「零引用」——按 `prps` 字典补上后，它们才不会被当成冗余。
///
/// game lump 布局（L4D2 BSP v21）：
/// - lump 35 开头 `u32 num_game_lumps`，随后 `num × 16` 字节条目：
///   `gid(i32, 4 字节 ASCII tag)` `flags(u16)` `version(u16)`
///   `fileofs(u32, 相对整个 BSP 文件)` `filelen(u32)`；`gid == 0` 结束；
/// - `prps`（tag `0x73707270`）内容是 `staticpropdict_t`。
fn bsp_static_models(vpk: &VpkArchive, e: &VpkEntry) -> Vec<String> {
    let Ok(head) = vpk.read_entry_range(e, 0, 8 + 64 * 16) else {
        return Vec::new();
    };
    if head.len() < 8 + 64 * 16 {
        return Vec::new();
    }
    let version = u32::from_le_bytes(head[4..8].try_into().unwrap());
    let layouts: [bool; 2] = if version <= 20 { [true, false] } else { [false, true] };
    let prps_tag = u32::from_le_bytes(*b"prps");
    for offsets_first in layouts {
        let Some((off, len)) = bsp_lump_range(&head, offsets_first, 35) else {
            continue;
        };
        if len < 4 || len as usize > 16 * 1024 * 1024 {
            continue;
        }
        let Ok(data) = vpk.read_entry_range(e, off as u64, len as usize) else {
            continue;
        };
        let count = u32::from_le_bytes(data[0..4].try_into().unwrap()) as usize;
        if count == 0 || 4 + count * 16 > data.len() {
            continue;
        }
        let mut out: Vec<String> = Vec::new();
        for i in 0..count {
            let at = 4 + i * 16;
            let gid = u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
            if gid == 0 {
                break;
            }
            if gid != prps_tag {
                continue;
            }
            let gofs = u32::from_le_bytes(data[at + 8..at + 12].try_into().unwrap());
            let glen = u32::from_le_bytes(data[at + 12..at + 16].try_into().unwrap());
            if glen < 4 || glen as usize > 8 * 1024 * 1024 {
                continue;
            }
            let Ok(dict) = vpk.read_entry_range(e, gofs as u64, glen as usize) else {
                continue;
            };
            let Some(names) = parse_staticpropdict(&dict) else {
                continue;
            };
            for name in names {
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

/// 从 cubemap 区块（lump 42）的原始字节推贴图路径。
///
/// 每条 16 字节：三个 i32 原点 + 4 字节填充（`dcubemap_t`）。引擎按
/// `materials/maps/<图名>/c<x>_<y>_<z>.vtf` 去读，HDR 模式再读同名
/// `.hdr.vtf`——这些名字不写进 texdata / 实体表，只能从这里推。
fn parse_cubemap_origins(stem: &str, data: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for chunk in data.chunks_exact(16) {
        let x = i32::from_le_bytes(chunk[0..4].try_into().unwrap());
        let y = i32::from_le_bytes(chunk[4..8].try_into().unwrap());
        let z = i32::from_le_bytes(chunk[8..12].try_into().unwrap());
        for suffix in [".vtf", ".hdr.vtf"] {
            let name = format!("materials/maps/{stem}/c{x}_{y}_{z}{suffix}");
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// 读 BSP 的 cubemap 区块（lump 42），返回引擎会按原点拼名加载的贴图路径。
fn bsp_cubemaps(vpk: &VpkArchive, e: &VpkEntry) -> Vec<String> {
    let Ok(head) = vpk.read_entry_range(e, 0, 8 + 64 * 16) else {
        return Vec::new();
    };
    if head.len() < 8 + 64 * 16 {
        return Vec::new();
    }
    let version = u32::from_le_bytes(head[4..8].try_into().unwrap());
    let layouts: [bool; 2] = if version <= 20 { [true, false] } else { [false, true] };
    let stem = e
        .path
        .rsplit('/')
        .next()
        .unwrap_or(&e.path)
        .trim_end_matches(".bsp")
        .to_ascii_lowercase();
    for offsets_first in layouts {
        let Some((off, len)) = bsp_lump_range(&head, offsets_first, 42) else {
            continue;
        };
        if len < 16 || len as usize > 16 * 1024 * 1024 || len % 16 != 0 {
            continue;
        }
        let Ok(data) = vpk.read_entry_range(e, off as u64, len as usize) else {
            continue;
        };
        let names = parse_cubemap_origins(&stem, &data);
        if !names.is_empty() {
            return names;
        }
    }
    Vec::new()
}

/// 从 `materials/maps/<图>/` 之后的相对路径里取水体深度补丁的基材质名：
/// `nature/water_x_depth_12.vmt` → `Some("nature/water_x")`。
fn water_depth_base(rest: &str) -> Option<&str> {
    let base = rest.strip_suffix(".vmt")?;
    let (mat, depth) = base.rsplit_once("_depth_")?;
    if depth.is_empty() || !depth.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(mat)
}

/// 音频路径 → 包内路径（`sound/` 下的相对路径；已带 `sound/` 的原样保留）。
fn audio_target(raw: &str) -> Option<String> {
    let v = raw.trim().replace('\\', "/").to_ascii_lowercase();
    if v.is_empty() {
        return None;
    }
    let target = if v.starts_with("sound/") {
        v
    } else {
        format!("sound/{}", v.trim_start_matches('/'))
    };
    let target = crate::qc_engine::qc::normalize(&target);
    if target.is_empty() {
        None
    } else {
        Some(target)
    }
}

/// 材质名 → 包内材质路径（统一落到 `materials/<名字>.vmt`）。
///
/// 实体里的写法五花八门：贴花 `decals/x` 不带扩展名、绳子 `cable/cable.vmt`、
/// 精灵 `sprites/glow01.spr`（引擎实际读同名 `.vmt`）、也有直接写
/// `materials/Sprites/light_glow03.vmt` 的。扩展名先剥掉再补 `.vmt`。
fn material_target(raw: &str) -> Option<String> {
    let v = crate::qc_engine::qc::normalize(raw.trim());
    if v.is_empty()
        || v.starts_with('*')
        || v.starts_with('-')
        || v.starts_with('$')
        || v.starts_with('#')
        || v.contains(' ')
    {
        return None;
    }
    let stem = v
        .strip_suffix(".vmt")
        .or_else(|| v.strip_suffix(".vtf"))
        .or_else(|| v.strip_suffix(".spr"))
        .unwrap_or(&v);
    // 材质名里一定有字母：`func_breakable.material` 这类数字枚举（0/1/2）
    // 不是贴图路径，别拼成 materials/0.vmt 报缺失
    if stem.is_empty() || !stem.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let target = if stem.starts_with("materials/") {
        format!("{stem}.vmt")
    } else {
        format!("materials/{stem}.vmt")
    };
    Some(target)
}

/// 投影灯 cookie 贴图名 → `materials/<名字>.vtf`。
///
/// `light_spot` / `env_projectedtexture` 的 `texturename` 是光照投影用的 cookie，
/// 引擎直接读 `.vtf`（不经过 `.vmt`）：原版 `materials/effects/flashlight001.vtf`
/// 就是只有 vtf 没有同名 vmt。之前按材质补 `.vmt`，把原版 cookie 误报成缺失。
fn texture_target(raw: &str) -> Option<String> {
    let v = crate::qc_engine::qc::normalize(raw.trim());
    if v.is_empty()
        || v.starts_with('*')
        || v.starts_with('-')
        || v.starts_with('$')
        || v.starts_with('#')
        || v.contains(' ')
    {
        return None;
    }
    let stem = v
        .strip_suffix(".vmt")
        .or_else(|| v.strip_suffix(".vtf"))
        .unwrap_or(&v);
    if stem.is_empty() || !stem.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let target = if stem.starts_with("materials/") {
        format!("{stem}.vtf")
    } else {
        format!("materials/{stem}.vtf")
    };
    Some(target)
}

/// worldspawn 的 `skyname` → 六面天空盒材质。
///
/// 引擎按 `materials/skybox/<skyname>{bk,dn,ft,lf,rt,up}.vmt` 去加载；天空盒
/// 不在 texdata 里（天空画的是 `tools/toolsblack`），以前整个 skybox 目录的
/// 材质都因为「没人引用」被标成冗余（141632373 的 sky_ep01_02）。
fn skybox_materials(raw: &str) -> Vec<String> {
    let v = crate::qc_engine::qc::normalize(raw.trim());
    let name = v
        .strip_prefix("materials/skybox/")
        .unwrap_or(&v)
        .trim_end_matches(".vmt");
    if name.is_empty() || name.contains(' ') {
        return Vec::new();
    }
    ["bk", "dn", "ft", "lf", "rt", "up"]
        .iter()
        .map(|s| format!("materials/skybox/{name}{s}.vmt"))
        .collect()
}

/// 把 BSP 实体表里所有会指向资源的字段解析出来。
///
/// 覆盖的类型：
/// - `color_correction.filename` → 颜色校正查找表；
/// - 任何以 `.wav/.mp3/.ogg` 结尾的字段值 → 相对 `sound/` 的音频（`ambient_generic`
///   的 `message`、`func_tracktrain` / `func_door` / `func_elevator` 的声音键等）；
/// - `model`（`.mdl`）→ 模型；`env_sprite` 等的 `model` 是精灵材质，走材质分支；
/// - `worldspawn.skyname` → 六面天空盒；`infodecal.texture`、`RopeMaterial`、
///   `material` / `overlaymaterial` / `env_screenoverlay.OverlayNameN` /
///   `texturename` / `fireballsprite` / `detailmaterial` → `materials/...vmt`；
/// - `vscripts` → `scripts/vscripts/*.nut`；`SceneFile` → `scenes/*.vcd`。
///
/// 粒子（`info_particle_system.effect_name`）没做：L4D2 的粒子效果是 PCF 里的
/// 具名条目（如 `fire_barrel_big` 在 `particles/fire.pcf` 里），效果名和文件名
/// 不是一对一，硬拼 `particles/<effect_name>.pcf` 只会造出一堆假的「缺失」。
fn parse_bsp_entity_refs(text: &str) -> BspEntityRefs {
    let mut out = BspEntityRefs::default();
    for ent in parse_bsp_entities(text) {
        let cls = ent.classname.to_ascii_lowercase();
        for (k, v) in &ent.fields {
            let raw = v.trim();
            if raw.is_empty() {
                continue;
            }
            let lower = raw.to_ascii_lowercase().replace('\\', "/");
            if cls == "color_correction" && k == "filename" {
                out.color_corrections.push(raw.to_string());
                continue;
            }
            // 音频：带音频扩展名的值一定是文件路径；事件名（Car.Alarm）没有扩展名
            if lower.ends_with(".wav") || lower.ends_with(".mp3") || lower.ends_with(".ogg") {
                if let Some(t) = audio_target(&lower) {
                    out.sounds.push(t);
                }
                continue;
            }
            if k == "model" && lower.ends_with(".mdl") {
                out.models.push(crate::qc_engine::qc::normalize(raw));
                continue;
            }
            // 投影灯 cookie：`light_spot` / `env_projectedtexture` 的 `texturename`
            // 直接读 .vtf，不是 .vmt 材质
            if k == "texturename"
                && matches!(cls.as_str(), "light_spot" | "env_projectedtexture" | "light_projected")
            {
                if let Some(t) = texture_target(raw) {
                    out.materials.push(t);
                }
                continue;
            }
            if cls == "worldspawn" && k == "skyname" {
                out.skyboxes.extend(skybox_materials(raw));
                continue;
            }
            // `func_breakable.material` 是材质类型枚举（0/1/2…），不是材质名
            // `env_screenoverlay` 的 `OverlayName0..N` 是屏幕叠加材质（`bts/screen_vaccine1`）：
            // 不是标准 `material` 键名，按前缀认；值是材质名（不带扩展名也算）
            let is_overlay_name = k.starts_with("overlayname");
            let is_material_key = (matches!(
                k.as_str(),
                "material"
                    | "overlaymaterial"
                    | "texturename"
                    | "ropematerial"
                    | "fireballsprite"
                    | "detailmaterial"
            ) && !(k == "material" && cls.starts_with("func_breakable")))
                || is_overlay_name
                || (k == "texture"
                && matches!(
                    cls.as_str(),
                    "infodecal" | "env_beam" | "env_laser" | "env_lightglow"
                ))
                || (k == "model"
                    && matches!(
                        cls.as_str(),
                        "env_sprite" | "env_sprite_clientside" | "env_explosion"
                    ));
            if is_material_key {
                if let Some(m) = material_target(raw) {
                    out.materials.push(m);
                }
                continue;
            }
            if k == "vscripts" {
                for tok in raw.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
                    let t = tok.trim().replace('\\', "/");
                    if !t.is_empty() {
                        out.scripts.push(t);
                    }
                }
                continue;
            }
            if k == "scenefile" && lower.ends_with(".vcd") {
                let p = if lower.starts_with("scenes/") {
                    lower.clone()
                } else {
                    format!("scenes/{lower}")
                };
                out.scenes.push(crate::qc_engine::qc::normalize(&p));
                continue;
            }
        }
    }
    out
}

/// 实体表里的一个实体：classname + 全部键值对（键转小写）。
struct BspEntity {
    classname: String,
    fields: Vec<(String, String)>,
}

/// 把实体表文本拆成实体块并读出键值对。
///
/// 实体表是一串 `{ "key" "value" ... }`；按引号状态跳过字符串里的花括号，
/// 避免用正则时被值里的特殊字符带偏。
fn parse_bsp_entities(text: &str) -> Vec<BspEntity> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        if b[i] != b'{' {
            i += 1;
            continue;
        }
        i += 1;
        let start = i;
        let mut depth = 1usize;
        let mut in_str = false;
        while i < b.len() && depth > 0 {
            match b[i] {
                b'"' => in_str = !in_str,
                b'{' if !in_str => depth += 1,
                b'}' if !in_str => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        let block = &text[start..i.min(text.len())];
        if i < b.len() {
            i += 1;
        }
        let mut classname = String::new();
        let mut fields = Vec::new();
        let mut p = 0usize;
        let bb = block.as_bytes();
        while p < bb.len() {
            while p < bb.len() && bb[p] != b'"' {
                p += 1;
            }
            if p >= bb.len() {
                break;
            }
            p += 1;
            let ks = p;
            while p < bb.len() && bb[p] != b'"' {
                p += 1;
            }
            let key = &block[ks..p.min(block.len())];
            if p < bb.len() {
                p += 1;
            }
            while p < bb.len() && bb[p].is_ascii_whitespace() {
                p += 1;
            }
            if p >= bb.len() || bb[p] != b'"' {
                break;
            }
            p += 1;
            let vs = p;
            while p < bb.len() && bb[p] != b'"' {
                p += 1;
            }
            let val = &block[vs..p.min(block.len())];
            if p < bb.len() {
                p += 1;
            }
            let key = key.to_ascii_lowercase();
            if key == "classname" {
                classname = val.to_string();
            }
            fields.push((key, val.to_string()));
        }
        out.push(BspEntity { classname, fields });
    }
    out
}

/// 从 BSP 的内嵌 pakfile（lump 40 的 zip）列出里面的文件路径。
///
/// L4D2 地图可以把自定义材质 / 贴图直接打进 BSP，引擎加载地图时自动挂载；
/// 这些文件不在 VPK 目录树里，但并不是缺失。
/// BSP 内嵌 pakfile（lump 40）里读出来的东西：文件路径集合 + 其中 VMT 的正文。
///
/// 地图 overlay 会被 VBSP 烘焙成 `materials/maps/<图>/<材质>_x_y_z.vmt` 补丁，
/// 里面用 `"include" "materials/<原材质>.vmt"` 引用原材质；wvt_patch 还会直接写
/// `$basetexture`。不解析这些内嵌 VMT，被 overlay 贴到墙上的基础材质就会被当成
/// 没人引用判冗余。
#[derive(Default)]
struct BspEmbedded {
    names: HashSet<String>,
    vmts: Vec<Vec<u8>>,
}

fn bsp_embedded(vpk: &VpkArchive, e: &VpkEntry) -> BspEmbedded {
    let Ok(head) = vpk.read_entry_range(e, 0, 8 + 64 * 16) else {
        return BspEmbedded::default();
    };
    if head.len() < 8 + 64 * 16 {
        return BspEmbedded::default();
    }
    let version = u32::from_le_bytes(head[4..8].try_into().unwrap());
    let layouts: [bool; 2] = if version <= 20 { [true, false] } else { [false, true] };
    for offsets_first in layouts {
        let Some((off, len)) = bsp_lump_range(&head, offsets_first, 40) else {
            continue;
        };
        if len < 4 || len as usize > 64 * 1024 * 1024 {
            continue;
        }
        let Ok(data) = vpk.read_entry_range(e, off as u64, len as usize) else {
            continue;
        };
        if data.get(0..2) != Some(b"PK") {
            continue;
        }
        let mut out = BspEmbedded::default();
        let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(&data)) else {
            continue;
        };
        for i in 0..zip.len() {
            let Ok(mut file) = zip.by_index(i) else {
                continue;
            };
            let Ok(name) = file.name() else {
                continue;
            };
            let name = name.replace('\\', "/");
            if name.ends_with('/') {
                continue;
            }
            let norm = crate::qc_engine::qc::normalize(&name);
            if norm.ends_with(".vmt") && file.size() <= 256 * 1024 {
                let mut buf = Vec::new();
                if std::io::Read::read_to_end(&mut file, &mut buf).is_ok() {
                    out.vmts.push(buf);
                }
            }
            out.names.insert(norm);
        }
        if !out.names.is_empty() {
            return out;
        }
    }
    BspEmbedded::default()
}

/// 读出 zip 里的文件路径（规范成小写、正斜杠）。解不开就返回空集。
#[cfg(test)]
fn zip_entry_names(data: &[u8]) -> HashSet<String> {
    let mut out = HashSet::new();
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(data)) else {
        return out;
    };
    for i in 0..zip.len() {
        let Ok(file) = zip.by_index(i) else {
            continue;
        };
        let Ok(name) = file.name() else {
            continue;
        };
        let name = name.replace('\\', "/");
        if !name.ends_with('/') {
            out.insert(crate::qc_engine::qc::normalize(&name));
        }
    }
    out
}

/// 把 `color_correction.filename` 解析成包内实际路径。
///
/// 原版写法是 `materials/correction/xxx.raw`；有的地图写成短名或省了目录 / 扩展名。
/// 依次试常见落点，命中包内文件就用它；都不命中就返回原值（界面上标缺失）。
fn color_correction_target(raw: &str, path_map: &HashMap<String, String>) -> String {
    let v = crate::qc_engine::qc::normalize(raw.trim().trim_matches('"'));
    if v.is_empty() {
        return v;
    }
    let has_ext = v.ends_with(".raw") || v.ends_with(".vcc");
    let mut cands: Vec<String> = Vec::new();
    if v.starts_with("materials/") {
        cands.push(v.clone());
        if !has_ext {
            cands.push(format!("{v}.raw"));
            cands.push(format!("{v}.vcc"));
        }
    } else if has_ext {
        cands.push(format!("materials/{v}"));
        cands.push(format!("materials/correction/{v}"));
        cands.push(v.clone());
    } else {
        let base = v.rsplit('/').next().unwrap_or(&v);
        for stem in [v.as_str(), base] {
            for ext in [".raw", ".vcc"] {
                cands.push(format!("materials/correction/{stem}{ext}"));
                cands.push(format!("materials/{stem}{ext}"));
            }
        }
        cands.push(v.clone());
    }
    cands
        .into_iter()
        .find(|c| path_map.contains_key(&crate::qc_engine::qc::normalize(c)))
        .map(|c| crate::qc_engine::qc::normalize(&c))
        .unwrap_or(v)
}

/// `offsets_first`：lump 里 `fileofs` 是否排在 `version` 前面（v20 及以前）。
fn bsp_materials_with(
    vpk: &VpkArchive,
    e: &VpkEntry,
    head: &[u8],
    offsets_first: bool,
) -> Vec<String> {
    let lump = |i: usize| -> Option<(u32, u32)> { bsp_lump_range(head, offsets_first, i) };
    let read_lump = |off: u32, len: u32| -> Option<Vec<u8>> {
        // 偏移表正常几十 KB，字符串池几百 KB；超过 16 MB 的一定不是我们要的表
        if len == 0 || len as usize > 16 * 1024 * 1024 {
            return None;
        }
        vpk.read_entry_range(e, off as u64, len as usize).ok()
    };
    let (Some((s_off, s_len)), Some((t_off, t_len))) = (lump(43), lump(44)) else {
        return Vec::new();
    };
    let (Some(strings), Some(table)) = (read_lump(s_off, s_len), read_lump(t_off, t_len)) else {
        return Vec::new();
    };

    // 标准（44=表、43=池）；对调的魔改地图两个方向都试，取解出名字多的那个
    let (standard, score_standard) = decode_texstrings(&table, &strings);
    let (flipped, score_flipped) = decode_texstrings(&strings, &table);
    if score_flipped > score_standard {
        flipped
    } else {
        standard
    }
}

/// 把「i32 偏移数组 + 字符串池」解成材质名。返回 (名字, 合法项数)。
///
/// 合法项数是用来给两个方向打分的：真正的偏移表几乎条条都指到一段可打印的
/// 材质名，而拿字符串池当偏移表会解出一堆越界偏移，得 0 分。
fn decode_texstrings(tbl: &[u8], data: &[u8]) -> (Vec<String>, usize) {
    let mut out = Vec::new();
    if tbl.is_empty() || tbl.len() % 4 != 0 || data.is_empty() {
        return (out, 0);
    }
    let mut score = 0usize;
    for chunk in tbl.chunks_exact(4) {
        let off = u32::from_le_bytes(chunk.try_into().unwrap()) as usize;
        if off >= data.len() {
            continue;
        }
        let rest = &data[off..];
        let Some(n) = rest.iter().position(|b| *b == 0) else {
            continue;
        };
        let raw = &rest[..n];
        // 材质名是纯 ASCII 可打印字符，长度不会太离谱
        if raw.is_empty() || raw.len() > 256 || !raw.iter().all(|b| (0x20..=0x7e).contains(b)) {
            continue;
        }
        let name = String::from_utf8_lossy(raw)
            .trim()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if name.is_empty() || name.starts_with('/') {
            continue;
        }
        // `**` 是「无材质」的合法条目：算有效项（打分用），但不产生引用
        if name == "**" {
            score += 1;
            continue;
        }
        // 材质名里一定有字母；纯数字 / 纯符号是解错方向的信号
        if !name.chars().any(|c| c.is_ascii_alphabetic()) {
            continue;
        }
        score += 1;
        out.push(name);
    }
    (out, score)
}

/// 记一条边。`to` 规范化成包内可比的形式；指向自己、空路径的直接丢。
///
/// `resolved` 只在这里判：目标真的是包里的一条路径才算。所以上层可以放心地
/// 「宁可多猜几个候选路径」——猜错的那几条不成边，也不参与入度。
fn push_edge(
    edges: &mut Vec<RefEdge>,
    from: &str,
    raw_to: &str,
    kind: RefKind,
    map: &HashMap<String, String>,
) {
    push_edge_embedded(edges, from, raw_to, kind, map, None);
}

/// 同 [`push_edge`]，但额外知道引用方是 BSP 时，可把「内嵌在该 BSP pakfile 里」
/// 的目标也判为 resolved（并记下 `embedded_in`），不标成缺失。
fn push_edge_embedded(
    edges: &mut Vec<RefEdge>,
    from: &str,
    raw_to: &str,
    kind: RefKind,
    map: &HashMap<String, String>,
    embedded: Option<(&HashSet<String>, &str)>,
) {
    let to = crate::qc_engine::qc::normalize(raw_to);
    if to.is_empty() || to == crate::qc_engine::qc::normalize(from) {
        return;
    }
    let in_pack = map.contains_key(&to);
    let embedded_in = match embedded {
        Some((set, host)) if !in_pack && set.contains(&to) => Some(host.to_string()),
        _ => None,
    };
    let resolved = in_pack || embedded_in.is_some();
    // 包里没有 ≠ 缺失：原版 pak 里有的（模型、音效、地图实体引用的资产等）
    // 装了游戏本来就有，界面上要标「原版」；只有原版也没有才算真缺失。
    let vanilla_in = if resolved {
        None
    } else {
        crate::qc_engine::vanilla::source_of(&to).map(str::to_string)
    };
    edges.push(RefEdge {
        from: from.to_string(),
        to,
        kind,
        resolved,
        vanilla_in,
        embedded_in,
        from_part: None,
    });
}

/// 实体 `vscripts` 里的脚本名 → `scripts/vscripts/<名字>.nut`（原版也有 `.nuc`）。
///
/// 包内有 `.nut` / `.nuc` 就指包内那份；包里没有再看原版，都没有按 `.nut` 记缺失。
fn push_script_ref(
    edges: &mut Vec<RefEdge>,
    from: &str,
    raw: &str,
    map: &HashMap<String, String>,
    embedded: Option<(&HashSet<String>, &str)>,
) {
    let v = crate::qc_engine::qc::normalize(raw.trim());
    let name = v.strip_prefix("scripts/vscripts/").unwrap_or(&v);
    let name = name
        .strip_suffix(".nut")
        .or_else(|| name.strip_suffix(".nuc"))
        .unwrap_or(name);
    if name.is_empty() {
        return;
    }
    let base = format!("scripts/vscripts/{name}");
    let cands = [format!("{base}.nut"), format!("{base}.nuc")];
    let pick = cands
        .iter()
        .find(|c| map.contains_key(&crate::qc_engine::qc::normalize(c)))
        .or_else(|| {
            cands
                .iter()
                .find(|c| crate::qc_engine::vanilla::source_of(&crate::qc_engine::qc::normalize(c)).is_some())
        })
        .unwrap_or(&cands[0]);
    push_edge_embedded(edges, from, pick, RefKind::BspScript, map, embedded);
}

/// 只在「候选里真有包里存在的路径」时才建边。RES / 脚本里的图片名都要试几条
/// 落点，猜不中就当没引用，别在引用面板里铺一堆不存在的路径。
fn push_best(
    edges: &mut Vec<RefEdge>,
    from: &str,
    cands: &[String],
    kind: RefKind,
    map: &HashMap<String, String>,
) {
    if let Some(best) = cands
        .iter()
        .find(|c| map.contains_key(&crate::qc_engine::qc::normalize(c)))
    {
        push_edge(edges, from, best, kind, map);
    }
}

/// 合集联合建图的结果：一张跨分包大图 + 每个分包的读取统计与路径表。
///
/// `stats` / `keys` 与传入的 `packs` 同序：投影单包视图（[`RefGraph::project`]）时
/// 按分包下标取回各自的 `scanned` / `skipped` 与「本包有哪些文件」。
pub struct Built {
    pub graph: RefGraph,
    /// 每个分包实际解析了 / 没读成的文件数
    pub stats: Vec<(usize, usize)>,
    /// 每个分包的规范路径表
    pub keys: Vec<HashSet<String>>,
}

/// 建一张引用图。纯函数（只读 VPK），可以直接拿测试包跑。
pub fn build(vpk: &VpkArchive) -> RefGraph {
    build_packs(&[(String::new(), vpk)]).graph
}

/// 多包联合建图：把合集里所有分包的路径表并成一份，引用可以跨分包命中；
/// 冗余、被引用数在整张图上算一次（「引用方自己死了，子文件跟着死」也跨包）。
///
/// 单包调用（[`build`]）走的就是这里传一个 `packs.len() == 1` 的数组——成员名为空，
/// 输出不带任何 `part` / `from_part` 标记，与老的单包代码路径完全一致。
pub fn build_packs(packs: &[(String, &VpkArchive)]) -> Built {
    // 成员名：空串表示「不是合集分包」（单包调用），不写 part / fromPart
    let part_names: Vec<Option<String>> = packs
        .iter()
        .map(|(name, _)| (!name.is_empty()).then(|| name.clone()))
        .collect();

    // 所有分包的规范路径 → 原样路径（同名路径先出现的为准）；
    // 同时记下每条路径来自哪个分包，以及每个分包自己的路径表
    let mut path_map: HashMap<String, String> = HashMap::new();
    let mut owner: HashMap<String, Option<String>> = HashMap::new();
    let mut pack_keys: Vec<HashSet<String>> = Vec::with_capacity(packs.len());
    for (pi, (_, vpk)) in packs.iter().enumerate() {
        let mut keys = HashSet::new();
        for e in &vpk.entries {
            let key = crate::qc_engine::qc::normalize(&e.path);
            keys.insert(key.clone());
            if !path_map.contains_key(&key) {
                path_map.insert(key.clone(), e.path.clone());
                owner.insert(key, part_names[pi].clone());
            }
        }
        pack_keys.push(keys);
    }

    let mut edges: Vec<RefEdge> = Vec::new();
    // 预算按分包数放大：每个包单算时各有一份 64 MB 额度，联合算不该更少
    let mut budget = TOTAL_BUDGET.saturating_mul(packs.len().max(1));
    let mut stats: Vec<(usize, usize)> = Vec::with_capacity(packs.len());

    for (pi, (_, vpk)) in packs.iter().enumerate() {
        let mut scanned = 0usize;
        let mut skipped = 0usize;
        let edge_start = edges.len();

        for e in &vpk.entries {
            let key = crate::qc_engine::qc::normalize(&e.path);
            let ext = ext_of(&key);

            // BSP 单独处理：整张地图可能几十 MB，只读 texdata / 实体表 / pakfile 几个小 lump。
            if ext == "bsp" {
                let emb = bsp_embedded(vpk, e);
                let embedded = emb.names;
                let mats = bsp_materials(vpk, e);
                // texdata 材质名（小写、去 `materials/` 前缀与 `.vmt` 后缀），水体深度补丁按它匹配
                let tex_mats: HashSet<&str> = mats
                    .iter()
                    .map(|m| {
                        let m = m.strip_prefix("materials/").unwrap_or(m);
                        m.strip_suffix(".vmt").unwrap_or(m)
                    })
                    .collect();
                for name in &mats {
                    let target = if name.starts_with("materials/") {
                        name.clone()
                    } else {
                        format!("materials/{name}")
                    };
                    let target = if target.ends_with(".vmt") { target } else { format!("{target}.vmt") };
                    push_edge_embedded(
                        &mut edges,
                        &key,
                        &target,
                        RefKind::BspTexture,
                        &path_map,
                        Some((&embedded, key.as_str())),
                    );
                }
                let map_stem = e
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&e.path)
                    .trim_end_matches(".bsp")
                    .to_ascii_lowercase();
                let embed = Some((&embedded, key.as_str()));
                // 水体深度补丁：引擎渲染水面时按 `maps/<图>/<texdata 材质名>_depth_<深度>.vmt`
                // 找 VBSP 生成的 `$waterdepth` 补丁（原版 c2m1_highway 的 `liquids/water_c2m1`
                // → `materials/maps/c2m1_highway/liquids/water_c2m1_depth_96.vmt`；移植地图的
                // texdata 材质名本身带 `maps/<图>/` 前缀时路径会出现两段图名，也是合法查找路径）。
                // 这些名字不在 texdata / 实体表里，以前全被当成没人引用判冗余。
                let map_prefix = format!("materials/maps/{map_stem}/");
                for p in path_map.keys() {
                    let Some(rest) = p.strip_prefix(map_prefix.as_str()) else {
                        continue;
                    };
                    let Some(mat) = water_depth_base(rest) else {
                        continue;
                    };
                    if tex_mats.contains(mat) {
                        push_edge_embedded(&mut edges, &key, p, RefKind::BspTexture, &path_map, embed);
                    }
                }
                // cubemap 贴图：引擎按 cubemap 区块（lump 42）里的原点拼
                // `materials/maps/<图>/c<x>_<y>_<z>.vtf`（HDR 再读 `.hdr.vtf`）加载，
                // 文件名不写进 texdata / 实体表，只能从这张表推。只连真的存在（包内或
                // 内嵌 pakfile）的，没烘焙 cubemap 的自制地图不报缺失。
                for target in bsp_cubemaps(vpk, e) {
                    if path_map.contains_key(&target) || embedded.contains(&target) {
                        push_edge_embedded(&mut edges, &key, &target, RefKind::BspTexture, &path_map, embed);
                    }
                }
                for suffix in ["", ".hdr"] {
                    let def = format!("materials/maps/{map_stem}/cubemapdefault{suffix}.vtf");
                    if path_map.contains_key(&def) || embedded.contains(&def) {
                        push_edge_embedded(&mut edges, &key, &def, RefKind::BspTexture, &path_map, embed);
                    }
                }
                let refs = bsp_entity_refs(vpk, e);
                // 地图里的 color_correction 实体：filename 指向颜色校正查找表
                for raw in refs.color_corrections {
                    let target = color_correction_target(&raw, &path_map);
                    if !target.is_empty() {
                        push_edge_embedded(
                            &mut edges,
                            &key,
                            &target,
                            RefKind::ColorCorrection,
                            &path_map,
                            embed,
                        );
                    }
                }
                // 地图实体直接挂的音频（ambient_generic.message / 各种声音键）
                for target in refs.sounds {
                    push_edge_embedded(&mut edges, &key, &target, RefKind::BspSound, &path_map, embed);
                }
                // 地图的天空盒：worldspawn.skyname 对应的六面材质，单独标「天空盒」
                for target in refs.skyboxes {
                    push_edge_embedded(&mut edges, &key, &target, RefKind::BspSkybox, &path_map, embed);
                }
                // 地图实体引用的材质：贴花 / 绳子 / 精灵 / 太阳 / 烟雾等
                for target in refs.materials {
                    push_edge_embedded(&mut edges, &key, &target, RefKind::BspTexture, &path_map, embed);
                }
                // 地图实体摆放的模型（prop_static / prop_dynamic / prop_physics …）
                for target in refs.models {
                    push_edge_embedded(&mut edges, &key, &target, RefKind::BspModel, &path_map, embed);
                }
                // 静态道具字典（game lump prps）：prop_static 的模型名不在实体表里
                for target in bsp_static_models(vpk, e) {
                    push_edge_embedded(&mut edges, &key, &target, RefKind::BspModel, &path_map, embed);
                }
                // 地图挂的 VScript（logic_script 的 vscripts 键）
                for raw in refs.scripts {
                    push_script_ref(&mut edges, &key, &raw, &path_map, embed);
                }
                // 地图播放的场景（logic_choreographed_scene 的 SceneFile）
                for target in refs.scenes {
                    push_edge_embedded(&mut edges, &key, &target, RefKind::BspScene, &path_map, embed);
                }
                // 内嵌 pakfile 里的 VMT 补丁：`include` 指回基础材质，wvt_patch 直接写贴图名
                for vmt in &emb.vmts {
                    for tex in vmt_textures(vmt) {
                        let target = if tex.starts_with("materials/") {
                            tex.clone()
                        } else {
                            format!("materials/{tex}")
                        };
                        let target = if target.ends_with(".vtf") || target.ends_with(".vmt") {
                            target
                        } else {
                            format!("{target}.vtf")
                        };
                        push_edge_embedded(&mut edges, &key, &target, RefKind::BspTexture, &path_map, embed);
                    }
                }
                continue;
            }

            // 内嵌 VPK（包里再塞一个 `pak01_dir.vpk`）不建边：引擎不会递归挂载 VPK 里的 VPK，
            // 那只是普通文件条目，里面的脚本永远不会被读到。

            if !ref_ext(ext) {
                continue;
            }
            let data = match read_limited(vpk, e, &mut budget) {
                Ok(d) => d,
                // 读坏了：这条边本来也不存在，不算「图不完整」
                Err(Skip::Failed) => continue,
                // 体积超限 / 预算没了：包里有东西我们没看，冗余清单只能算下限
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            scanned += 1;

            match ext {
                "vmt" => {
                    for tex in vmt_textures(&data) {
                        let target = if tex.starts_with("materials/") {
                            tex.clone()
                        } else {
                            format!("materials/{tex}")
                        };
                        // `$bottommaterial` 等材质键已经带 `.vmt`，别补成 `.vmt.vtf`
                        let target = if target.ends_with(".vtf") || target.ends_with(".vmt") {
                            target
                        } else {
                            format!("{target}.vtf")
                        };
                        push_edge(&mut edges, &key, &target, RefKind::VmtTexture, &path_map);
                    }
                }
                "mdl" => {
                    if let Some(groups) = crate::qc_engine::model_refs::mdl_material_groups(&data) {
                        // 同一个贴图名在每个 cdtexture 目录下都有候选，引擎命中一个就停：
                        // 只给命中的那个建边（优先包内，其次原版），一个都没命中才按第一个
                        // 候选报缺失，避免多目录模型成倍放大假缺失。
                        for cands in groups {
                            let pick = cands
                                .iter()
                                .find(|c| path_map.contains_key(&crate::qc_engine::qc::normalize(c)))
                                .or_else(|| {
                                    cands
                                        .iter()
                                        .find(|c| crate::qc_engine::vanilla::source_of(c).is_some())
                                })
                                .unwrap_or(&cands[0]);
                            push_edge(&mut edges, &key, pick, RefKind::MdlTexture, &path_map);
                        }
                    }
                    // MDL 里点名的其它模型（模型组 / 包含模型）。只连包内或原版真的有的
                    // 目标：缺失的模型组不往「目标缺失」里灌水，但存在的 xnim / xdreanims
                    // 模型会因此拿到「引用」标。
                    for target in mdl_model_refs(&data) {
                        if target == key {
                            continue;
                        }
                        if path_map.contains_key(&target)
                            || crate::qc_engine::vanilla::source_of(&target).is_some()
                        {
                            push_edge(&mut edges, &key, &target, RefKind::MdlModel, &path_map);
                        }
                    }
                }
                "txt" => {
                    for raw in script_paths(&data) {
                        push_edge(&mut edges, &key, &raw, RefKind::ScriptPath, &path_map);
                    }
                    // soundscript 的 `"wave" "weapons/x.wav"` 相对 `sound/` 写，
                    // 近战脚本的 `"sprite_active" "icon_katana"` 只有名字：
                    // 这两种都是引擎会读、脚本里却没有完整路径的引用。
                    for raw in crate::qc_engine::vanilla::soundscript_waves(&data) {
                        push_edge(&mut edges, &key, &raw, RefKind::ScriptPath, &path_map);
                    }
                    for raw in crate::qc_engine::vanilla::melee_sprites(&data) {
                        push_edge(&mut edges, &key, &raw, RefKind::ScriptPath, &path_map);
                    }
                    for name in script_images(&data) {
                        push_best(&mut edges, &key, &image_candidates(&name), RefKind::ScriptPath, &path_map);
                    }
                    if key == "scripts/sprays_manifest.txt" {
                        for name in spray_manifest_files(&data) {
                            push_best(
                                &mut edges,
                                &key,
                                &spray_manifest_candidates(&name),
                                RefKind::ScriptPath,
                                &path_map,
                            );
                        }
                    }
                    // 普通武器脚本的 HUD 图标图集：`"TextureData" { "weapon" { "file" "vgui/hud/icon" … } }`。
                    // 规则 33 只解析了近战脚本的 sprite 键，普通武器脚本漏了 →
                    // 图标 vmt/vtf 被算成「没人引用」（如 Volk/EMC 这类武器 HUD 包）。
                    for name in texturedata_files(&data) {
                        push_best(&mut edges, &key, &image_candidates(&name), RefKind::ScriptPath, &path_map);
                    }
                }
                "pcf" => {
                    for mat in pcf_materials(&data) {
                        push_edge(&mut edges, &key, &mat, RefKind::PcfMaterial, &path_map);
                    }
                }
                "nut" | "nuc" => {
                    for raw in script_paths(&data) {
                        push_edge(&mut edges, &key, &raw, RefKind::ScriptPath, &path_map);
                    }
                    for raw in script_audio_paths(&data) {
                        push_edge(&mut edges, &key, &raw, RefKind::ScriptPath, &path_map);
                    }
                }
                "res" => {
                    for name in res_images(&data) {
                        // 引擎按名字去 resource/ 找；作者也常写成相对 materials/ 的
                        // 完整材质路径（`"image" "r2l/vgui/menu_mode_arena"`），
                        // 少这一条候选，那一整批菜单图就会被算成没人引用。
                        let candidates = [
                            format!("resource/{name}.vtf"),
                            format!("resource/{name}.vmt"),
                            format!("resource/ui/{name}.vtf"),
                            format!("materials/{name}.vmt"),
                            format!("materials/{name}.vtf"),
                            format!("materials/vgui/{name}.vmt"),
                            format!("materials/vgui/{name}.vtf"),
                            name.clone(),
                        ];
                        push_best(&mut edges, &key, &candidates[..], RefKind::ResImage, &path_map);
                    }
                    // 主菜单靠 `"resourcefile"` 把每个按钮的弹窗 res 串起来（`#base` 继承同理）。
                    // res→res 引用漏了，自定义菜单的整批 res 都会被算成「没人引用」。
                    for raw in res_resource_refs(&data) {
                        push_edge(&mut edges, &key, &raw, RefKind::ScriptPath, &path_map);
                    }
                }
                "phy" => {
                    // 可破坏模型的碎块：物理文件 `break` 块里点名 gib 模型
                    for target in phy_break_models(&data) {
                        if path_map.contains_key(&target)
                            || crate::qc_engine::vanilla::source_of(&target).is_some()
                        {
                            push_edge(&mut edges, &key, &target, RefKind::MdlModel, &path_map);
                        }
                    }
                }
                _ => {}
            }
        }

        // 这个包解析出来的边统一打上来源分包标签；单包时 part_names 为 None，不动
        if let Some(part) = &part_names[pi] {
            for edge in &mut edges[edge_start..] {
                edge.from_part = Some(part.clone());
            }
        }
        stats.push((scanned, skipped));
    }

    // 配套文件：MDL → 同名 VVD / VTX（三种格式）/ PHY / ANI。
    // 这是按文件名隐式配对的，内容里不写路径，所以要单独补边。
    let mdl_keys: HashSet<String> = path_map
        .keys()
        .filter(|k| k.ends_with(".mdl"))
        .cloned()
        .collect();
    for mdl in &mdl_keys {
        let stem = &mdl[..mdl.len() - 4];
        for suffix in MODEL_COMPANION_SUFFIXES {
            let companion = format!("{stem}{suffix}");
            if path_map.contains_key(&companion) {
                push_edge(&mut edges, mdl, &companion, RefKind::Companion, &path_map);
            }
        }
    }

    // 地图本体 → 同名导航网格：`maps/x.bsp` 配 `maps/x.nav`（另有 `.ain`）。
    // 和 MDL 的 VVD/VTX 一样是引擎按文件名隐式配对，内容里不写路径，所以要单独补边。
    let bsp_keys: HashSet<String> = path_map
        .keys()
        .filter(|k| k.starts_with("maps/") && k.ends_with(".bsp"))
        .cloned()
        .collect();
    for bsp in &bsp_keys {
        let stem = &bsp[..bsp.len() - 4];
        for suffix in MAP_COMPANION_SUFFIXES {
            let companion = format!("{stem}{suffix}");
            if path_map.contains_key(&companion) {
                push_edge(&mut edges, bsp, &companion, RefKind::Companion, &path_map);
            }
        }
        // 各模式实体表：`maps/<地图>_entities.txt`、`_entities_versus.txt`、
        // `_entities_holdout.txt` … 新变异会加新后缀，按 `_entities` 前缀认
        let ent_prefix = format!("{stem}_entities");
        for key in path_map.keys() {
            if key.starts_with(&ent_prefix)
                && key.ends_with(".txt")
                && !key[ent_prefix.len()..].contains('/')
            {
                push_edge(&mut edges, bsp, key, RefKind::Companion, &path_map);
            }
        }
    }

    // 原版 pak01 也会点名这些文件：MOD 只是换了同名文件，引用方还在原版脚本里。
    // 典型是 sound/weapons/katana/*.wav —— scripts/game_sounds_weapons.txt 明确写了它们，
    // 只看 MOD 包内就会把 5 个正在响的音效误判成冗余。
    for (target, script) in crate::qc_engine::vanilla::script_refs() {
        if path_map.contains_key(target) {
            push_edge(&mut edges, script, target, RefKind::ScriptPath, &path_map);
        }
    }

    // 原版 VMT 也会点名贴图 / 材质：MOD 有时只是给原版材质补一张原版缺失的贴图
    // （原版 destruct_stonetiles1_spi.vmt 的 $bumpmap 指向的 _norm_spi.vtf 原版包里
    // 没有，MOD 补上了）。引用方在原版 pak 里，只看包内会把这张贴图误判成冗余。
    for (target, vmt) in crate::qc_engine::vanilla::vmt_refs() {
        if path_map.contains_key(target) {
            push_edge(&mut edges, vmt, target, RefKind::VmtTexture, &path_map);
        }
    }

    // 后补的边（同名配套 / 原版脚本点名）按「引用方归属哪个分包」补标签；
    // 原版脚本的 `from` 不在任何包里，保持 None（与从文件内容解析出的边口径一致）
    for edge in &mut edges {
        if edge.from_part.is_none() {
            edge.from_part = owner.get(&edge.from).cloned().flatten();
        }
    }

    edges.sort_by(|a, b| a.from.cmp(&b.from).then(a.to.cmp(&b.to)).then(a.kind.label().cmp(b.kind.label())));
    edges.dedup();

    // 配套文件按定义就是配套的，不算冗余
    let companions: HashSet<String> = edges
        .iter()
        .filter(|e| e.kind == RefKind::Companion && e.resolved)
        .map(|e| e.to.clone())
        .collect();
    // 覆盖原版路径的也算活：引用方在原版 pak01 里，见 `could_be_redundant` 的注释
    let override_keys: HashSet<String> = packs
        .iter()
        .flat_map(|(_, vpk)| vpk.entries.iter())
        .filter(|e| crate::qc_engine::vanilla::source_of(&e.path).is_some())
        .map(|e| crate::qc_engine::qc::normalize(&e.path))
        .collect();
    let keys: HashSet<String> = path_map.into_keys().collect();
    let (dead, referred) = redundancy(&edges, &keys, &companions, &override_keys);

    let mut files = Vec::with_capacity(packs.iter().map(|(_, v)| v.entries.len()).sum());
    let mut redundant = Vec::new();
    let mut overrides = 0usize;
    for (pi, (_, vpk)) in packs.iter().enumerate() {
        for e in &vpk.entries {
            let key = crate::qc_engine::qc::normalize(&e.path);
            let is_companion = companions.contains(&key);
            // 覆盖：这条路径原版就有。来源标签给界面解释「顶掉的是哪个包里的文件」
            let overrides_in = crate::qc_engine::vanilla::source_of(&e.path).map(str::to_string);
            if overrides_in.is_some() {
                overrides += 1;
            }
            let is_redundant = dead.contains(&key);
            if is_redundant {
                redundant.push(e.path.clone());
            }
            files.push(RefFile {
                path: e.path.clone(),
                key: key.clone(),
                bytes: e.preload.len() as u64 + e.length as u64,
                category: crate::qc_engine::qc::category_of(&e.path).to_string(),
                companion: is_companion,
                redundant: is_redundant,
                overrides: overrides_in.is_some(),
                overrides_in,
                referenced: referred.get(&key).copied().unwrap_or(0),
                backup_of: None,
                entry: is_script_entry(&key),
                script: is_script_file(&key),
                map: is_map_file(&key),
                color_correction: is_color_correction(&key),
                part: part_names[pi].clone(),
            });
        }
    }
    redundant.sort();

    let scanned_total: usize = stats.iter().map(|(s, _)| *s).sum();
    let skipped_total: usize = stats.iter().map(|(_, k)| *k).sum();
    Built {
        graph: RefGraph {
            files,
            edges,
            redundant,
            overrides,
            scanned: scanned_total,
            skipped: skipped_total,
            // 只要有一个文件没读到，图就是残的：它可能正是某个 VTF 的引用方
            truncated: skipped_total > 0,
        },
        stats,
        keys: pack_keys,
    }
}

impl RefGraph {
    /// 从联合大图里切出某个分包自己的视图（合集质检投影回单包时用）。
    ///
    /// - 文件只留 `part == part` 的（连同立过滤，来自整图的冗余 / 被引用数）；
    /// - 边留三类：本包发出的（`fromPart == part`）、指向本包的（含其它分包与
    ///   原版脚本发来的入边，界面要显示「谁引用了它」）、`to` 在本包路径表里的；
    /// - `redundant` / `overrides` 按投影后的文件重算，`scanned` / `skipped` 用该分包
    ///   自己的读取统计——这些必须与 `files` 口径一致，否则界面上数字对不上。
    pub fn project(
        &self,
        part: &str,
        keys: &HashSet<String>,
        scanned: usize,
        skipped: usize,
    ) -> RefGraph {
        let files: Vec<RefFile> = self
            .files
            .iter()
            .filter(|f| f.part.as_deref() == Some(part))
            .cloned()
            .collect();
        let edges: Vec<RefEdge> = self
            .edges
            .iter()
            .filter(|e| e.from_part.as_deref() == Some(part) || keys.contains(&e.to))
            .cloned()
            .collect();
        let mut redundant: Vec<String> = files
            .iter()
            .filter(|f| f.redundant)
            .map(|f| f.path.clone())
            .collect();
        redundant.sort();
        let overrides = files.iter().filter(|f| f.overrides).count();
        RefGraph {
            files,
            edges,
            redundant,
            overrides,
            scanned,
            skipped,
            truncated: skipped > 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_entry_points_are_recognized() {
        // 引擎自动加载的六个固定名字都算入口（原版 + _addon）
        for p in [
            "scripts/vscripts/mapspawn.nut",
            "scripts/vscripts/mapspawn_addon.nut",
            "scripts/vscripts/director_base.nut",
            "scripts/vscripts/director_base_addon.nut",
            "scripts/vscripts/scriptedmode.nut",
            "scripts/vscripts/scriptedmode_addon.nut",
        ] {
            assert!(is_script_entry(p), "{p} 应识别为入口");
        }
        // 普通脚本、乱放的同类名字不算——引擎只认这几个固定路径
        assert!(!is_script_entry("scripts/vscripts/my_custom.nut"));
        assert!(!is_script_entry("scripts/vscripts/foo/mapspawn.nut"));
        assert!(!is_script_entry("scripts/mapspawn.nut"));
        assert!(!is_script_entry("maps/c7m3_port_commentary.txt"));
    }

    #[test]
    fn ordinary_scripts_are_recognized_but_not_entries() {
        // 被 IncludeScript 加载的普通脚本：算「脚本」，不算「入口」
        assert!(is_script_file("scripts/vscripts/unlimited_throwables.nut"));
        assert!(is_script_file("scripts/vscripts/my_custom.nut"));
        assert!(!is_script_entry("scripts/vscripts/unlimited_throwables.nut"));
        // 入口不算普通脚本（两个标签互斥）
        assert!(!is_script_file("scripts/vscripts/mapspawn_addon.nut"));
        assert!(!is_script_file("scripts/vscripts/director_base.nut"));
        // 不是 .nut、不在这个目录下都不算
        assert!(!is_script_file("scripts/vscripts/readme.txt"));
        assert!(!is_script_file("scripts/custom/foo.nut"));
        assert!(!is_script_file("models/foo.nut"));
        // 战役脚本（missions/*.txt）也算脚本
        assert!(is_script_file("missions/journeypparish.txt"));
        assert!(is_script_file("missions/lb2012.txt"));
        assert!(!is_script_file("missions/readme.txt.bak"));
    }

    #[test]
    fn map_bodies_and_nav_meshes_are_recognized() {
        // 地图本体与引擎按同名加载的配套网格都算「地图」
        for p in [
            "maps/c1m1_hotel.bsp",
            "maps/c1m1_hotel.nav",
            "maps/c1m1_hotel.ain",
            "maps/c1m1_hotel.lmp",
            "maps/jap1.bsp",
        ] {
            assert!(is_map_file(p), "{p} 应识别为地图");
        }
        // 地图目录下的配置 / 错放的资源不算地图本体
        assert!(!is_map_file("maps/c1m1_hotel_level_sounds.txt"));
        assert!(!is_map_file("maps/c1m1_hotel_commentary.txt"));
        assert!(!is_map_file("maps/c10m1_caves/concrete/urban_sidewalk_01a.vmt"));
        // maps/ 以外的同名文件也不算
        assert!(!is_map_file("materials/c1m1_hotel.bsp"));
        assert!(!is_map_file("c1m1_hotel.bsp"));
    }

    #[test]
    fn map_companion_suffixes_cover_nav_meshes_and_level_scripts() {
        // 导航网格 + 引擎按固定名加载的关卡脚本（音效 / 粒子 / 旁白）
        assert_eq!(
            MAP_COMPANION_SUFFIXES,
            &[
                ".nav",
                ".ain",
                ".lmp",
                "_level_sounds.txt",
                "_particles.txt",
                "_commentary.txt"
            ]
        );
    }

    #[test]
    fn color_correction_files_are_recognized() {
        // 颜色校正表与同名色阶源数据
        assert!(is_color_correction("materials/colorcorrection.vcc"));
        assert!(is_color_correction("materials/colorcorrection.raw"));
        assert!(is_color_correction("materials/colorcorrection.pwl.raw"));
        // 路径多套了一层（3772580303 的实际情况）也要认出来
        assert!(is_color_correction("materials/materials/colorcorrection.vcc"));
        assert!(is_color_correction("materials/materials/colorcorrection.raw"));
        // L4D2 原版标准位置：materials/correction/*.raw / *.pwl.raw
        assert!(is_color_correction("materials/correction/cc_c1_main.raw"));
        assert!(is_color_correction("materials/correction/cc_c1_main.pwl.raw"));
        // 别处的 .raw 不都算颜色校正
        assert!(!is_color_correction("materials/other.raw"));
        assert!(!is_color_correction("materials/correction/readme.txt"));
        assert!(!is_color_correction("materials/colorcorrection.vmt"));
    }

    #[test]
    fn bsp_entity_parser_reads_color_correction_filename() {
        let s = r#"
{ "origin" "0 0 0" "classname" "info_player_start" }
{ "filename" "materials/correction/cc_c1_main.raw" "maxweight" "1.0" "classname" "color_correction" }
{ "classname" "color_correction" "filename" "colorcorrection/colorcorrection" }
{ "ColorCorrectionName" "cc_smoke" "classname" "fog_volume" }
"#;
        let got = parse_bsp_entity_refs(s).color_corrections;
        assert_eq!(
            got,
            vec![
                "materials/correction/cc_c1_main.raw".to_string(),
                "colorcorrection/colorcorrection".to_string()
            ]
        );
    }

    #[test]
    fn bsp_entity_parser_reads_material_model_script_and_scene_refs() {
        // City 17 地图实体：天空盒、贴花、绳子、精灵、模型、VScript、场景、粒子
        let s = r#"
{ "classname" "worldspawn" "skyname" "sky_ep01_02" "detailmaterial" "detail/detailsprites" }
{ "classname" "infodecal" "texture" "decals/bigrig_skidmarks" }
{ "classname" "move_rope" "RopeMaterial" "cable/cable.vmt" }
{ "classname" "env_sprite" "model" "sprites/glow01.spr" }
{ "classname" "env_explosion" "fireballsprite" "sprites/zerogxplode.spr" }
{ "classname" "env_sun" "material" "sprites/light_glow02_add_noz" }
{ "classname" "prop_physics" "model" "models/props/cs_office/Cardboard_box01.mdl" }
{ "classname" "filter_activator_model" "model" "models/survivors/survivor_coach.mdl" }
{ "classname" "logic_script" "vscripts" "jukebox_main" }
{ "classname" "logic_choreographed_scene" "SceneFile" "scenes/coach/cough08.vcd" }
{ "classname" "ambient_generic" "message" "ambient/fire/fire_small_loop2.wav" }
{ "classname" "light_spot" "texturename" "nanningcity/effects/flashlight001" "_light" "255 255 255 65" }
{ "classname" "func_breakable" "material" "0" "targetname" "finale_temp_breakable" }
{ "classname" "func_breakable" "material" "2" }
"#;
        let r = parse_bsp_entity_refs(s);
        assert_eq!(
            r.skyboxes,
            vec![
                "materials/skybox/sky_ep01_02bk.vmt".to_string(),
                "materials/skybox/sky_ep01_02dn.vmt".to_string(),
                "materials/skybox/sky_ep01_02ft.vmt".to_string(),
                "materials/skybox/sky_ep01_02lf.vmt".to_string(),
                "materials/skybox/sky_ep01_02rt.vmt".to_string(),
                "materials/skybox/sky_ep01_02up.vmt".to_string(),
            ]
        );
        assert_eq!(
            r.materials,
            vec![
                "materials/detail/detailsprites.vmt".to_string(),
                "materials/decals/bigrig_skidmarks.vmt".to_string(),
                "materials/cable/cable.vmt".to_string(),
                "materials/sprites/glow01.vmt".to_string(),
                "materials/sprites/zerogxplode.vmt".to_string(),
                "materials/sprites/light_glow02_add_noz.vmt".to_string(),
                // 投影灯 cookie 直接读 .vtf，不是 .vmt 材质
                "materials/nanningcity/effects/flashlight001.vtf".to_string(),
            ]
        );
        assert_eq!(
            r.models,
            vec![
                "models/props/cs_office/cardboard_box01.mdl".to_string(),
                "models/survivors/survivor_coach.mdl".to_string(),
            ]
        );
        assert_eq!(r.scripts, vec!["jukebox_main".to_string()]);
        assert_eq!(r.scenes, vec!["scenes/coach/cough08.vcd".to_string()]);
        assert_eq!(r.sounds, vec!["sound/ambient/fire/fire_small_loop2.wav".to_string()]);
        // func_breakable 的 material 是枚举数字，不能拼成 materials/0.vmt 报缺失
        assert!(r.materials.iter().all(|m| !m.contains("/0.vmt") && !m.contains("/2.vmt")));
    }

    #[test]
    fn bsp_entity_parser_reads_screen_overlay_materials() {
        // env_screenoverlay 的 OverlayName1..N 是材质名（不带扩展名），不是标准 material 键
        let s = r#"
{ "classname" "env_screenoverlay" "targetname" "scrovl_c1" "OverlayName1" "bts/100_alpha" "OverlayName2" "bts/screen_vaccine1" "OverlayAlpha" "0.7" }
"#;
        let r = parse_bsp_entity_refs(s);
        assert_eq!(
            r.materials,
            vec![
                "materials/bts/100_alpha.vmt".to_string(),
                "materials/bts/screen_vaccine1.vmt".to_string(),
            ]
        );
    }

    #[test]
    fn entity_sound_parser_reads_ambient_and_tracktrain_paths() {
        // City 17 那种包：音乐只写在地图实体的 message / StartSound 里，
        // 脚本里一个字都没有。事件名（Car.Alarm / explode_1）不是路径，要跳过。
        let s = r#"
{ "targetname" "song" "message" "music/vlvx_song8first.mp3" "classname" "ambient_generic" }
{ "message" "Car.Alarm.Chirp2" "classname" "ambient_generic" }
{ "message" "Trainyard.train_horn" "classname" "ambient_generic" }
{ "message" "Jukebox.Ridin1" "classname" "ambient_music" }
{ "StartSound" "music/c17/train_idle.mp3" "StopSound" "music/c17/train_idle.mp3" "MoveSound" "music/c17/razor_train_wheels_loop2.mp3" "classname" "func_tracktrain" }
{ "message" "ambient/fire/fire_small_loop2.wav" "classname" "ambient_generic" }
{ "message" "sound/music/already_prefixed.ogg" "classname" "ambient_generic" }
{ "soundscape" "hospital_02.pillarsroom" "classname" "env_soundscape" }
"#;
        let got = parse_bsp_entity_refs(s).sounds;
        assert_eq!(
            got,
            vec![
                "sound/music/vlvx_song8first.mp3".to_string(),
                "sound/music/c17/train_idle.mp3".to_string(),
                "sound/music/c17/train_idle.mp3".to_string(),
                "sound/music/c17/razor_train_wheels_loop2.mp3".to_string(),
                "sound/ambient/fire/fire_small_loop2.wav".to_string(),
                "sound/music/already_prefixed.ogg".to_string(),
            ]
        );
    }

    #[test]
    fn zip_entry_names_lists_embedded_bsp_files() {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            w.start_file("materials/maps/jap2_d/brick/foo.vmt", opts).unwrap();
            w.write_all(b"x").unwrap();
            w.start_file("materials/maps/jap2_d/brick/foo.vtf", opts).unwrap();
            w.write_all(b"y").unwrap();
            w.finish().unwrap();
        }
        let names = zip_entry_names(buf.get_ref());
        assert!(names.contains("materials/maps/jap2_d/brick/foo.vmt"));
        assert!(names.contains("materials/maps/jap2_d/brick/foo.vtf"));
        assert_eq!(names.len(), 2);
    }

    #[test]
    fn color_correction_target_resolves_standard_and_short_paths() {
        let mut map: HashMap<String, String> = HashMap::new();
        map.insert("materials/correction/cc_c1_main.raw".to_string(), "materials/correction/cc_c1_main.raw".to_string());
        // 原版完整路径直接命中
        assert_eq!(
            color_correction_target("materials/correction/cc_c1_main.raw", &map),
            "materials/correction/cc_c1_main.raw"
        );
        // 短名/省目录写法尝试补全到标准落点
        map.insert("materials/correction/colorcorrection.raw".to_string(), "materials/correction/colorcorrection.raw".to_string());
        assert_eq!(
            color_correction_target("colorcorrection/colorcorrection", &map),
            "materials/correction/colorcorrection.raw"
        );
        // 包里找不到就保留原值，界面上显示缺失
        assert_eq!(
            color_correction_target("materials/correction/missing.raw", &map),
            "materials/correction/missing.raw"
        );
    }

    #[test]
    fn vmt_extracts_texture_params() {
        let s = b"LightmappedGeneric\r\n{\r\n$basetexture \"ads/burger\"\r\n$bumpmap \"ads\\subway_nor\"\r\n$envmap env_cubemap\r\n}\r\n";
        let out = vmt_textures(s);
        assert!(out.contains(&"ads/burger".to_string()), "{out:?}");
        assert!(out.contains(&"ads/subway_nor".to_string()), "{out:?}");
        assert!(!out.iter().any(|x| x.contains("env_cubemap")), "{out:?}");
    }

    #[test]
    fn vmt_quoted_keys_are_parsed() {
        // 真实 VMT（Valve 自己产出的、VMT 编辑器产出的）键都带引号；
        // 只认不带引号的写法会让整包贴图全变成「没人引用」
        let s = b"\"VertexLitGeneric\"\r\n{\r\n    \"$basetexture\" \"models/sjz/x_d\"\r\n    \"$bumpmap\" \"models/sjz/x_n\"\r\n    $lightwarptexture \"models/sjz/x_lw\"\r\n}\r\n";
        let out = vmt_textures(s);
        assert!(out.contains(&"models/sjz/x_d".to_string()), "{out:?}");
        assert!(out.contains(&"models/sjz/x_n".to_string()), "{out:?}");
        assert!(out.contains(&"models/sjz/x_lw".to_string()), "{out:?}");
    }

    #[test]
    fn script_extracts_full_paths() {
        let s = b"{\n\"model\" \"models/weapons/v_rifle.mdl\"\n\"sound\" \"sound/weapons/ak47.wav\"\n}\n";
        let out = script_paths(s);
        assert!(out.contains(&"models/weapons/v_rifle.mdl".to_string()), "{out:?}");
        assert!(out.contains(&"sound/weapons/ak47.wav".to_string()), "{out:?}");
    }

    #[test]
    fn script_extracts_particle_paths() {
        // `maps/c1m1_hotel_particles.txt` 里点名的是这种完整路径。
        // 少了 `particles/` 根，整包自制粒子就都成「没人引用」了。
        let s = b"{\n\"particle\" \"particles/tt_boom.pcf\"\n}\n";
        let out = script_paths(s);
        assert!(out.contains(&"particles/tt_boom.pcf".to_string()), "{out:?}");
    }

    #[test]
    fn vscript_audio_paths_resolve_under_sound_root() {
        let s = br#"
        local ATTACK_SOUND = "cloaker/cloaker_attack.wav";
        PrecacheSound(settings.ATTACK_SOUND);
        EmitAmbientSoundOn("cloaker\\cloaker_attack.wav", 1.0, 150, 100, player);
        EmitSoundOn("sound/weapons/katana/katana_swing_miss1.wav", player);
        IncludeScript("models/infected/cloaker.mdl");
        "#;
        let out = script_audio_paths(s);
        assert!(out.contains(&"sound/cloaker/cloaker_attack.wav".to_string()), "{out:?}");
        // 已经带 sound/ 的不重复加前缀；models/ 这类别的根目录不当成声音
        assert!(!out.iter().any(|x| x.starts_with("sound/sound/")), "{out:?}");
        assert!(!out.iter().any(|x| x.contains("models/")), "{out:?}");
    }

    #[test]
    fn script_images_map_to_vgui() {
        // `scripts/melee/katana.txt`：海报只写名字，不带扩展名
        let s = br#"
        MeleeWeaponData
        {
            "posterImage"  "hud/icon_katana"
            "Image"        "materials/vgui/tt_poster"
        }
        "#;
        let got = script_images(s);
        assert!(got.contains(&"hud/icon_katana".to_string()), "{got:?}");
        assert!(got.contains(&"materials/vgui/tt_poster".to_string()), "{got:?}");
        let cands = image_candidates("hud/icon_katana");
        assert_eq!(cands[0], "materials/vgui/hud/icon_katana.vmt");
        // 已经带 materials/ 的，别再套一层
        assert_eq!(
            image_candidates("materials/vgui/tt_poster")[0],
            "materials/vgui/tt_poster.vmt"
        );
    }

    #[test]
    fn vmt_accepts_l4d2_params_and_unknown_texture_keys() {
        // `$iris` / `$fleshinteriortexture` 这种 L4D2 模型常用键，旧白名单里没有；
        // 自定义 shader 的键名没法穷举，靠「值带路径」兜底。
        let s = br#"
        VertexLitGeneric
        {
            "$iris"               "models/eyes/blue"
            "$fleshinteriortexture" "models/flesh/f_int"
            "$mycustomtex"        "models/tt/x"
            "$surfaceprop"        "metal"
            "$color2"             "1 1 1"
            "$detailscale"        "2"
        }
        "#;
        let out = vmt_textures(s);
        assert!(out.contains(&"models/eyes/blue".to_string()), "{out:?}");
        assert!(out.contains(&"models/flesh/f_int".to_string()), "{out:?}");
        assert!(out.contains(&"models/tt/x".to_string()), "{out:?}");
        assert!(!out.iter().any(|x| x == "metal"), "{out:?}");
        assert!(!out.iter().any(|x| x == "2"), "{out:?}");
    }

    #[test]
    fn vvd_is_not_read_for_edges() {
        // 配套文件靠文件名配对，内容里没有路径；读它们只会白吃预算。
        // 例外是 phy：`break` 块点名碎块模型，必须读。
        assert!(!ref_ext("vvd"));
        assert!(!ref_ext("vtx"));
        assert!(ref_ext("phy"));
        assert!(!ref_ext("ani"));
        assert!(ref_ext("vmt"));
        assert!(ref_ext("mdl"));
        assert!(ref_ext("txt"));
        assert!(ref_ext("res"));
    }

    /// 造一对 (偏移表, 字符串池)：偏移表是 4 字节 i32 数组，字符串池是 NUL 分隔
    fn texstrings(names: &[&str]) -> (Vec<u8>, Vec<u8>) {
        let mut data = Vec::new();
        let mut tbl = Vec::new();
        for name in names {
            tbl.extend_from_slice(&(data.len() as u32).to_le_bytes());
            data.extend_from_slice(name.as_bytes());
            data.push(0);
        }
        // 真实字符串池经常正好 4 字节对齐，所以「长度取模」判不出哪段是偏移表
        while data.len() % 4 != 0 {
            data.push(0);
        }
        (tbl, data)
    }

    #[test]
    fn bsp_texstrings_decode_both_orders() {
        let (tbl, strings) = texstrings(&["materials/tt/wall", "materials/tt/floor"]);
        // 标准顺序
        let (a, score_a) = decode_texstrings(&tbl, &strings);
        assert_eq!(a, vec!["materials/tt/wall", "materials/tt/floor"]);
        assert_eq!(score_a, 2);
        // 反着传（把字符串池当偏移表）：解不出几个真名字，分数低，所以自证方向有效
        let (b, score_b) = decode_texstrings(&strings, &tbl);
        assert!(score_b < score_a, "{b:?} {score_b}");
    }

    #[test]
    fn bsp_texstrings_skip_junk() {
        // 偏移越界 / 纯符号都跳过，但 `**` 仍计入分数（它是合法的「无材质」项）
        let mut tbl = Vec::new();
        for off in [0u32, 99, 3, 6] {
            tbl.extend_from_slice(&off.to_le_bytes());
        }
        // 字符串池：0=ok、3=**、6=777（纯数字，不算名字）
        let mut strings = b"ok\0**\0".to_vec();
        strings.extend_from_slice(b"777\0");
        let (names, score) = decode_texstrings(&tbl, &strings);
        assert_eq!(names, vec!["ok"], "`**` 和纯数字都不该成为引用");
        assert_eq!(score, 2, "`ok` 和 `**` 是合法项，越界与纯数字不是");
    }

    #[test]
    fn bsp_staticpropdict_reads_fixed_width_names() {
        // prps：u32 count + count × 128 字节 NUL 结尾模型名
        let names = [
            "models/props_lighting/corner_light_180.mdl",
            "models\\somerville\\TV.mdl",
            "models/props/woodbox.vvd",
        ];
        let mut dict = Vec::new();
        dict.extend_from_slice(&(names.len() as u32).to_le_bytes());
        for n in names {
            let mut slot = [0u8; 128];
            let b = n.as_bytes();
            slot[..b.len()].copy_from_slice(b);
            dict.extend_from_slice(&slot);
        }
        let out = parse_staticpropdict(&dict).unwrap();
        assert_eq!(
            out,
            vec!["models/props_lighting/corner_light_180.mdl", "models/somerville/tv.mdl"]
        );
        // 长度对不上（不是 prps）就别硬解
        assert!(parse_staticpropdict(&dict[..dict.len() - 1]).is_none());
        assert!(parse_staticpropdict(&[0u8; 4]).is_none());
    }

    #[test]
    fn cubemap_origins_become_vtf_paths() {
        let mut data = Vec::new();
        for (x, y, z) in [(-1024i32, 2752i32, 576i32), (3151, 3630, 2376)] {
            data.extend_from_slice(&x.to_le_bytes());
            data.extend_from_slice(&y.to_le_bytes());
            data.extend_from_slice(&z.to_le_bytes());
            data.extend_from_slice(&[0u8; 4]);
        }
        let out = parse_cubemap_origins("pt2_m1", &data);
        assert_eq!(
            out,
            vec![
                "materials/maps/pt2_m1/c-1024_2752_576.vtf",
                "materials/maps/pt2_m1/c-1024_2752_576.hdr.vtf",
                "materials/maps/pt2_m1/c3151_3630_2376.vtf",
                "materials/maps/pt2_m1/c3151_3630_2376.hdr.vtf",
            ]
        );
    }

    #[test]
    fn water_depth_patch_base_material() {
        // 原版：liquids/water_c2m1 + _depth_96 → 基材质 liquids/water_c2m1
        assert_eq!(
            water_depth_base("liquids/water_c2m1_depth_96.vmt"),
            Some("liquids/water_c2m1")
        );
        // 移植地图：texdata 材质名自带 maps/<图>/ 前缀，补丁路径里会出现两段图名
        assert_eq!(
            water_depth_base("maps/pt2_m1/nature/water_pt2water_-1408_3200_576_depth_12.vmt"),
            Some("maps/pt2_m1/nature/water_pt2water_-1408_3200_576")
        );
        assert_eq!(water_depth_base("nature/water_x_depth_.vmt"), None);
        assert_eq!(water_depth_base("nature/water_x_depth_abc.vmt"), None);
        assert_eq!(water_depth_base("nature/water_x.vmt"), None);
    }

    #[test]
    fn res_extracts_image_names() {
        let s = b"resource/ui/x.res\x00\"image\" \"common/l4d_spinner\"\x00";
        let out = res_images(s);
        assert!(out.contains(&"common/l4d_spinner".to_string()), "{out:?}");
    }

    #[test]
    fn mdl_companions_cover_all_vtx_flavours() {
        // 一套枪模会带三种顶点格式：dx90（游戏实际加载）、dx80（DX8 兼容）、
        // sw（软件顶点处理）。只认 dx90 时另两种在界面上没有「配套」标。
        let have: HashSet<&str> = [
            "models/v_models/x.vvd",
            "models/v_models/x.dx90.vtx",
            "models/v_models/x.dx80.vtx",
            "models/v_models/x.sw.vtx",
            "models/v_models/x.vtx",
            "models/v_models/x.phy",
            "models/v_models/x.ani",
        ]
        .into_iter()
        .collect();
        let mdl = "models/v_models/x.mdl";
        let stem = &mdl[..mdl.len() - 4];
        let got: Vec<String> = MODEL_COMPANION_SUFFIXES
            .iter()
            .map(|s| format!("{stem}{s}"))
            .filter(|p| have.contains(p.as_str()))
            .collect();
        assert_eq!(
            got.len(),
            7,
            "三种 vtx + vvd + 基础 vtx + phy + ani 都要配上：{got:?}"
        );
    }

    #[test]
    fn redundancy_skips_entries_and_companions() {
        assert!(redundancy_candidate("materials/foo.vtf", "vtf"));
        assert!(redundancy_candidate("materials/materials/tt/foo.vmt", "vmt"));
        assert!(redundancy_candidate("models/survivors/anim_biker_animloader.mdl", "mdl"));
        assert!(!redundancy_candidate("maps/c1m1.bsp", "bsp"));
        assert!(!redundancy_candidate("scripts/weapon_rifle.txt", "txt"));
        assert!(!redundancy_candidate("addoninfo.txt", "txt"));
    }

    #[test]
    fn redundancy_catches_resources_dropped_in_maps_dir() {
        // 300 包复核：作者把贴图错放进 `maps/c10m1_caves/concrete/`，引擎永远读不到。
        // 旧版对 `maps/` 整片豁免，这类错放一个都查不出来。
        assert!(redundancy_candidate("maps/c10m1_caves/concrete/urban_sidewalk_01a.vmt", "vmt"));
        assert!(redundancy_candidate("maps/c10m1_caves/concrete/urban_sidewalk_01a.vtf", "vtf"));
        // 按名字加载的入口照旧不算（扩展名本来就不在候选表里）
        assert!(!redundancy_candidate("maps/c10m1_caves.bsp", "bsp"));
        assert!(!redundancy_candidate("maps/c10m1_caves_level_sounds.txt", "txt"));
        assert!(!redundancy_candidate("missions/lb2012.txt", "txt"));
        assert!(!redundancy_candidate("modes/survival.txt", "txt"));
    }

    #[test]
    fn vmt_dollar_value_does_not_swallow_next_key() {
        // `pv-medicalgun.vmt`：`"resultVar" "$frame"` 后面紧跟 $lightwarptexture。
        // 旧版「值不合法也 i += 2」把真键当值吃掉，lightwarp.vtf 被判没人引用。
        let s = br#"
        VertexLitGeneric
        {
            "$basetexture"      "models/medicalshot/cf/pv-medicalgun"
            "resultVar"         "$frame"
            $lightwarptexture   "models\medicalshot\cf/lightwarp"
        }
        "#;
        let out = vmt_textures(s);
        assert!(out.contains(&"models/medicalshot/cf/lightwarp".to_string()), "{out:?}");
        assert!(!out.iter().any(|x| x == "$frame"), "{out:?}");
    }

    #[test]
    fn vmt_texturedata_file_key_is_a_texture() {
        // 近战 HUD 图标：`materials/vgui/hud/icon_army_bomb.vmt` 是 VGUI 图集
        // （TextureData），真正的贴图写在 `"file"` 里，而且键不带 `$`。
        let s = br#"
        "TextureData"
        {
            "icon_army_bomb"
            {
                "file"      "vgui/hud/icon_army_bomb"
                "x"         "0"
                "width"     "128"
                "height"    "64"
            }
        }
        "#;
        let out = vmt_textures(s);
        assert!(out.contains(&"vgui/hud/icon_army_bomb".to_string()), "{out:?}");
        assert!(!out.iter().any(|x| x == "128"), "{out:?}");
    }

    #[test]
    fn vmt_handles_material_refs_extensions_and_proxy_vars() {
        // `$bottommaterial` / `$crackmaterial` 指向 .vmt；贴图名误写 `.vmt` 要剥掉；
        // 纯数字开关值（`$rimmask 0`）和代理变量（`animatedTextureFrameNumVar`）不是贴图。
        let s = br#"
        Water
        {
            $bottommaterial "liquids/water_c5m1_flow_beneath"
            $normalmap "liquids/water_river_normal_sharp"
        }
        "VertexLitGeneric"
        {
            "$basetexture" "Lights/fluorescentcool003a.vmt"
            "$rimmask" "0"
        }
        VertexLitGeneric
        {
            $baseTexture "models\props_vehicles/police_car_lit"
            $envmapmask "models\props_vehicles\police_car3_ref"
            Proxies
            {
                AnimatedTexture
                {
                    animatedTextureVar $basetexture
                    animatedTextureFrameNumVar $frame
                    animatedTextureFrameRate 2
                }
            }
        }
        VertexLitGeneric
        {
            $crackmaterial "glass\offwndwb_break"
        }
        "Refract"
        {
            Refract_DX60
            {
                $fallbackmaterial "bts/shader_glass/tank_glass001_dx60"
            }
            $basetexture "bts/shader_glass/water"
        }
        "#;
        let out = vmt_textures(s);
        assert!(out.contains(&"liquids/water_c5m1_flow_beneath.vmt".to_string()), "{out:?}");
        assert!(out.contains(&"liquids/water_river_normal_sharp".to_string()), "{out:?}");
        assert!(out.contains(&"lights/fluorescentcool003a".to_string()), "{out:?}");
        assert!(out.contains(&"glass/offwndwb_break.vmt".to_string()), "{out:?}");
        // `$fallbackmaterial` 是回退材质（.vmt），不是贴图；补成 .vtf 会造出假缺失
        assert!(out.contains(&"bts/shader_glass/tank_glass001_dx60.vmt".to_string()), "{out:?}");
        assert!(!out.iter().any(|x| x == "bts/shader_glass/tank_glass001_dx60"), "{out:?}");
        assert!(out.contains(&"models/props_vehicles/police_car_lit".to_string()), "{out:?}");
        assert!(out.contains(&"models/props_vehicles/police_car3_ref".to_string()), "{out:?}");
        assert!(!out.iter().any(|x| x == "0"), "{out:?}");
        assert!(!out.iter().any(|x| x.contains("animated")), "{out:?}");
        assert!(!out.iter().any(|x| x.ends_with(".vmt.vtf")), "{out:?}");
    }

    #[test]
    fn vmt_proxy_quoted_var_values_are_not_texture_names() {
        // 引号包着的代理变量值：`animatedTextureVar "$basetexture"`，
        // 后面的 `animatedTextureFrameNumVar` 是键名不是贴图名。
        let s = br#"
        "UnlitGeneric"
        {
            "$basetexture" "vgui/common/death_screen"
            "Proxies"
            {
                "AnimatedTexture"
                {
                    "animatedtexturevar" "$basetexture"
                    "animatedtextureframenumvar" "$frame"
                    "animatedtextureframerate" "14"
                }
            }
        }
        "#;
        let out = vmt_textures(s);
        assert_eq!(out, vec!["vgui/common/death_screen".to_string()]);
    }

    #[test]
    fn vmt_patch_include_points_to_base_material() {
        // 地图 overlay 生成的补丁：`"include" "materials/<基础材质>.vmt"`
        let s = br#"
        "patch"
        {
            "include" "materials/BRICK/WALLPARKINGD.vmt"
            "insert"
            {
                "$envmap" "maps/nanningcity_bridge_m6/c-1419_5073_-384"
            }
        }
        "#;
        let out = vmt_textures(s);
        assert!(out.contains(&"materials/brick/wallparkingd.vmt".to_string()), "{out:?}");
        assert!(out.contains(&"maps/nanningcity_bridge_m6/c-1419_5073_-384".to_string()), "{out:?}");
    }

    #[test]
    fn pcf_materials_reads_backslash_vmt_paths() {
        // PCF 字符串表：`material` 后面跟 `nanningcity\effects\smokefog3.vmt`
        let mut d: Vec<u8> = Vec::new();
        d.extend_from_slice(b"\x00material\x00nanningcity\\effects\\smokefog3.vmt\x00max_particles\x00");
        d.extend_from_slice(b"\x00material\x00materials/particle/smoke1.vmt\x00");
        // 带空格、纯数字的片段不是材质路径
        d.extend_from_slice(b"\x00not a path.vmt\x00\x01\x00 123.vmt\x00\xff\xfe");
        let out = pcf_materials(&d);
        assert_eq!(
            out,
            vec![
                "materials/nanningcity/effects/smokefog3.vmt".to_string(),
                "materials/particle/smoke1.vmt".to_string(),
            ]
        );
    }

    #[test]
    fn mdl_model_refs_find_embedded_model_groups() {
        // 动画模型字符串表里点名的模型组：xnim 主模型 + xdreanims 槽位模型
        let mut d: Vec<u8> = Vec::new();
        d.extend_from_slice(b"\x00survivors/anim_biker.mdl\x00models/survivors/xnim_biker.mdl\x00");
        d.extend_from_slice(b"\x00models\\xdreanims\\francis_slot_001.mdl\x00models/survivors/anim_Biker/\x00");
        // 不带 models/ 前缀的片段、非 mdl 路径、带空格的乱码都不算
        d.extend_from_slice(b"\x00survivors/xnim_Biker.mdl\x00not a model.mdl\x00models/foo.vmt\x00");
        let out = mdl_model_refs(&d);
        assert_eq!(
            out,
            vec![
                "models/survivors/xnim_biker.mdl".to_string(),
                "models/xdreanims/francis_slot_001.mdl".to_string(),
            ]
        );
    }

    #[test]
    fn phy_break_models_reads_gib_models() {
        // 真实 L4D2 物理文件里的两种写法：带 `.mdl` 的反斜杠路径，以及不带后缀的短名
        let s = br#"
        prop_data { "base" "Pottery.Base" }
        break { "model" "props_junk\plate_001_gib_01.mdl" "fadetime" "30" }
        break { "model" "props_watertreatment/glassware_003_gib_01" "fadetime" "30" }
        "#;
        assert_eq!(
            phy_break_models(s),
            vec![
                "models/props_junk/plate_001_gib_01.mdl".to_string(),
                "models/props_watertreatment/glassware_003_gib_01.mdl".to_string(),
            ]
        );
    }

    #[test]
    fn script_images_reads_outtro_image() {
        // `missions/lb2012.txt` 的结局字幕图，L4D2 原文就是 `OuttroImage`（三个 t）
        let s = br#"
        "lb2012"
        {
            "Image"         "vgui/campaigns/lb2012"
            "OuttroImage"   "vgui\\OutroTitle_LB2012"
        }
        "#;
        let got = script_images(s);
        assert!(got.contains(&"vgui/outrotitle_lb2012".to_string()), "{got:?}");
        // 值里已经写了 `vgui/`，落点不该再套一层
        assert_eq!(
            image_candidates("vgui/outrotitle_lb2012")[0],
            "materials/vgui/outrotitle_lb2012.vmt"
        );
    }

    #[test]
    fn script_images_does_not_swallow_next_key() {
        let s = br#"{"Image" "$basetexture" "posterImage" "hud/icon_katana"}"#;
        let got = script_images(s);
        assert!(got.contains(&"hud/icon_katana".to_string()), "{got:?}");
    }

    fn edge(from: &str, to: &str, kind: RefKind) -> RefEdge {
        RefEdge {
            from: from.to_string(),
            to: to.to_string(),
            kind,
            resolved: true,
            vanilla_in: None,
            embedded_in: None,
            from_part: None,
        }
    }

    fn set(list: &[&str]) -> HashSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn redundancy_skips_overridden_paths() {
        // 只换贴图的皮肤：贴图顶掉原版同名文件，包内没人引用它，但原版 VMT 会读它。
        let all = set(&[
            "materials/models/l4d2_survivors/mechanic/mechanic_bd_color.vtf",
            "materials/models/xxx/unused.vtf",
            "models/xxx/x.mdl",
            "models/xxx/x.vvd",
        ]);
        let overrides = set(&["materials/models/l4d2_survivors/mechanic/mechanic_bd_color.vtf"]);
        let companions = set(&["models/xxx/x.vvd"]);
        let edges = [edge("models/xxx/x.mdl", "models/xxx/x.vvd", RefKind::Companion)];
        let (dead, _) = redundancy(&edges, &all, &companions, &overrides);
        assert!(!dead.contains("materials/models/l4d2_survivors/mechanic/mechanic_bd_color.vtf"));
        assert!(!dead.contains("models/xxx/x.vvd"));
        // 反例：同类型、包内没人引用、也不顶原版 —— 这才是真的装进去没人读
        assert!(dead.contains("materials/models/xxx/unused.vtf"));
    }

    #[test]
    fn redundancy_follows_dead_parents() {
        // yuki 那个包：`yuki_body.vmt` 没人要，只被它指着的 `yuki_body.vtf` 一起白带。
        // 以前只数直接入边，这张 vtf 会显示「被引用 1」，看着像还活着。
        const BODY_VMT: &str = "materials/models/survivors/producer/yuki_body.vmt";
        const BODY_VTF: &str = "materials/models/survivors/producer/yuki_body.vtf";
        const BASE_VTF: &str = "materials/models/survivors/producer/yuki_basecolor.vtf";
        const WAV: &str = "sound/weapons/katana/guitar.wav";
        let all = set(&[
            BODY_VMT,
            BODY_VTF,
            "materials/models/survivors/producer/yuki_basecolor.vmt",
            BASE_VTF,
            "models/survivors/producer.mdl",
            "maps/x.bsp",
            WAV,
        ]);
        let edges = [
            edge(BODY_VMT, BODY_VTF, RefKind::VmtTexture),
            edge(
                "materials/models/survivors/producer/yuki_basecolor.vmt",
                BASE_VTF,
                RefKind::VmtTexture,
            ),
            // 地图里摆着的模型是活的（.mdl 本身也在冗余候选里，得有入边才不算死）
            edge("maps/x.bsp", "models/survivors/producer.mdl", RefKind::BspModel),
            edge(
                "models/survivors/producer.mdl",
                "materials/models/survivors/producer/yuki_basecolor.vmt",
                RefKind::MdlTexture,
            ),
            // 原版脚本点名的音效：包内没有引用方，但它照样会被读
            edge("scripts/game_sounds_weapons.txt", WAV, RefKind::ScriptPath),
        ];
        let (dead, referred) = redundancy(&edges, &all, &HashSet::new(), &HashSet::new());
        assert!(dead.contains(BODY_VMT));
        assert!(dead.contains(BODY_VTF), "父文件死了，子文件要跟着死：{dead:?}");
        assert!(!dead.contains(BASE_VTF));
        assert!(!dead.contains(WAV), "原版脚本的引用是真引用");
        assert_eq!(referred.get(BODY_VTF).copied().unwrap_or(0), 0, "死引用不该算进「被引用」");
        assert_eq!(referred.get(WAV).copied().unwrap_or(0), 1);
    }

    #[test]
    fn redundancy_keeps_reference_cycles_alive() {
        // 两个 vmt 互相指着、外面没人要：按引擎语义都加载不到，但拆环要算强连通分量。
        // 这里刻意保守 —— 宁可漏报，也不把「还有人在用」的文件标成冗余。
        let a = "materials/models/x/a.vmt";
        let b = "materials/models/x/b.vmt";
        let all = set(&[a, b]);
        let edges = [edge(a, b, RefKind::VmtTexture), edge(b, a, RefKind::VmtTexture)];
        let (dead, _) = redundancy(&edges, &all, &HashSet::new(), &HashSet::new());
        assert!(dead.is_empty(), "{dead:?}");
    }

    #[test]
    fn group_packs_resolve_cross_pack_refs_and_project() {
        use crate::qc_engine::vpk::fixtures::build_vpk;

        let dir = std::env::temp_dir().join("saferoom_refgraph_group_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // a.vpk 的音效脚本点名 b.vpk 里的音效（分包合集的常见形态）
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
        let a = VpkArchive::open(&a_path).unwrap();
        let b = VpkArchive::open(&b_path).unwrap();

        // 单包：B 的音效本包内没人引用 → 冗余；输出不带任何 part 标记
        let alone = build(&b);
        assert!(alone.redundant.iter().any(|p| p.ends_with("test_hit.wav")), "{:?}", alone.redundant);
        assert!(alone.files.iter().all(|f| f.part.is_none()));
        assert!(alone.edges.iter().all(|e| e.from_part.is_none()));

        // 联合建图：跨包命中，投影回各包后口径一致
        let built = build_packs(&[("a.vpk".to_string(), &a), ("b.vpk".to_string(), &b)]);
        assert_eq!(built.keys.len(), 2);
        let ga = built.graph.project("a.vpk", &built.keys[0], built.stats[0].0, built.stats[0].1);
        let gb = built.graph.project("b.vpk", &built.keys[1], built.stats[1].0, built.stats[1].1);

        assert!(ga.redundant.is_empty(), "A 的脚本不是冗余候选：{:?}", ga.redundant);
        assert!(gb.redundant.is_empty(), "B 的音效被 A 的脚本引用，不算冗余：{:?}", gb.redundant);
        let wav = gb.files.iter().find(|f| f.key == "sound/weapons/test_hit.wav").unwrap();
        assert_eq!(wav.referenced, 1);
        assert!(!wav.redundant);
        assert_eq!(wav.part.as_deref(), Some("b.vpk"));

        // B 的投影里保留来自 A 的入边，并标出源分包；A 的投影里出边已解析
        let in_edge = gb
            .edges
            .iter()
            .find(|e| e.to == "sound/weapons/test_hit.wav")
            .expect("B 要看到入边");
        assert!(in_edge.resolved);
        assert_eq!(in_edge.from_part.as_deref(), Some("a.vpk"));
        let out_edge = ga
            .edges
            .iter()
            .find(|e| e.from == "scripts/x_weapons.txt")
            .expect("A 要看到出边");
        assert!(out_edge.resolved);
        assert_eq!(out_edge.from_part.as_deref(), Some("a.vpk"));
        // 投影只留本包文件
        assert!(ga.files.iter().all(|f| f.part.as_deref() == Some("a.vpk")));
        assert!(!ga.files.iter().any(|f| f.key == "sound/weapons/test_hit.wav"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spray_manifest_marks_vgui_logos_live() {
        use crate::qc_engine::vpk::fixtures::build_vpk;

        let manifest = b"sprays_manifest\n{\n        \"Foot_01\"    \"Foot_01.vtf\"\n        \"Foot_02\"    \"Foot_02.vtf\"\n}\n";
        let vmt = b"\"UnlitGeneric\"\n{\n\t\"$basetexture\"\t\"vgui/logos/Foot_01\"\n}\n";
        let vmt2 = b"\"UnlitGeneric\"\n{\n\t\"$basetexture\"\t\"vgui/logos/Foot_02\"\n}\n";
        let data = build_vpk(&[
            ("txt", "scripts", "sprays_manifest", manifest.as_slice()),
            ("vmt", "materials/vgui/logos", "foot_01", vmt.as_slice()),
            ("vtf", "materials/vgui/logos", "foot_01", b"VTF\0".as_slice()),
            ("vmt", "materials/vgui/logos", "foot_02", vmt2.as_slice()),
            ("vtf", "materials/vgui/logos", "foot_02", b"VTF\0".as_slice()),
        ]);
        let dir = std::env::temp_dir().join("saferoom_refgraph_spray_manifest_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("spray.vpk");
        std::fs::write(&path, data).unwrap();
        let vpk = VpkArchive::open(&path).unwrap();
        let graph = build(&vpk);
        assert!(graph.redundant.is_empty(), "喷漆清单点名的材质不该算冗余：{:?}", graph.redundant);
        let vmt_file = graph.files.iter().find(|f| f.key == "materials/vgui/logos/foot_01.vmt").unwrap();
        assert_eq!(vmt_file.referenced, 1);
        assert!(!vmt_file.redundant);
        let vtf_file = graph.files.iter().find(|f| f.key == "materials/vgui/logos/foot_01.vtf").unwrap();
        assert_eq!(vtf_file.referenced, 1);
        assert!(!vtf_file.redundant);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn res_resource_refs_extracts_resourcefile() {
        let s = b"\"mainmenu\"\n{\n\"btn\"\n{\n\"resourcefile\" \"resource/ui/x.res\"\n}\n}\n";
        let out = res_resource_refs(s);
        assert_eq!(out, vec!["resource/ui/x.res".to_string()], "{out:?}");
    }

    #[test]
    fn texturedata_files_extracts_file_values() {
        let s = b"\"WeaponData\"\n{\n\"TextureData\"\n{\n\"weapon\"\n{\n\"file\" \"vgui/hud/icon\"\n\"x\" \"0\"\n}\n}\n}\n";
        let out = texturedata_files(s);
        assert_eq!(out, vec!["vgui/hud/icon".to_string()], "{out:?}");
    }

    #[test]
    fn weapon_texturedata_marks_hud_icons_live() {
        // 普通武器脚本的 HUD 图标：`TextureData` 块的 `"file" "vgui/..."` 是真引用，
        // 规则 33 只覆盖了近战脚本，普通武器脚本漏了 → 图标 vmt/vtf 被误判冗余。
        use crate::qc_engine::vpk::fixtures::build_vpk;

        let script = b"\nWeaponData\n{\n\t\"TextureData\"\n\t{\n\t\t\"weapon\"\n\t\t{\n\t\t\t\"file\"\t\t\"vgui/volk_iw_icon\"\n\t\t\t\"x\"\t\t\"0\"\n\t\t\t\"y\"\t\t\"0\"\n\t\t\t\"width\"\t\t\"192\"\n\t\t\t\"height\"\t\"96\"\n\t\t}\n\t}\n}\n";
        let data = build_vpk(&[
            ("txt", "scripts", "weapon_rifle_ak47", script.as_slice()),
            ("vmt", "materials/vgui", "volk_iw_icon", b"\"UnlitGeneric\"\n{\n\t\"$basetexture\"\t\"vgui/volk_iw_icon\"\n}\n".as_slice()),
            ("vtf", "materials/vgui", "volk_iw_icon", b"VTF\0".as_slice()),
        ]);
        let dir = std::env::temp_dir().join("saferoom_refgraph_weapon_tex_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hud.vpk");
        std::fs::write(&path, data).unwrap();
        let vpk = VpkArchive::open(&path).unwrap();
        let graph = build(&vpk);
        assert!(
            graph.redundant.is_empty(),
            "武器脚本 TextureData 点名的图标不该算冗余：{:?}",
            graph.redundant
        );
        let vtf = graph.files.iter().find(|f| f.key == "materials/vgui/volk_iw_icon.vtf").unwrap();
        assert_eq!(vtf.referenced, 1);
        assert!(!vtf.redundant);
        let vmt = graph.files.iter().find(|f| f.key == "materials/vgui/volk_iw_icon.vmt").unwrap();
        assert!(!vmt.redundant);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn res_resourcefile_marks_referenced_res_live() {
        // 自定义主菜单靠 `"resourcefile"` 引用按钮弹窗 res：res→res 引用漏了，
        // 整批菜单 res 都会被算成「没人引用」。
        use crate::qc_engine::vpk::fixtures::build_vpk;

        let mainmenu = b"\n\"mainmenu\"\n{\n\t\"btn_mutation\"\n\t{\n\t\t\"ControlName\"\t\"L4DOverflowButton\"\n\t\t\"resourcefile\"\t\"resource/ui/l4d360ui/zslflyout.res\"\n\t}\n\t\"btn_mutation2\"\n\t{\n\t\t\"ControlName\"\t\"L4DOverflowButton\"\n\t\t\"resourcefile\"\t\"resource/ui/l4d360ui/zslweeklyflyout.res\"\n\t}\n}\n";
        let flyout = b"\n\"zslflyout\"\n{\n\t\"title\"\t\"ZSL\"\n\t\"image\"\t\"common/l4d_spinner\"\n}\n";
        let hook = b"// menu framework entry: auto-executed by engine, refs the main menu res\nlocal includes = [\n\t\"resource/ui/l4d360ui/mainmenu.res\"\n];\n";
        let data = build_vpk(&[
            ("nut", "scripts/vscripts", "director_base_addon", hook.as_slice()),
            ("res", "resource/ui/l4d360ui", "mainmenu", mainmenu.as_slice()),
            ("res", "resource/ui/l4d360ui", "zslflyout", flyout.as_slice()),
            ("res", "resource/ui/l4d360ui", "zslweeklyflyout", flyout.as_slice()),
        ]);
        let dir = std::env::temp_dir().join("saferoom_refgraph_resfile_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("menu.vpk");
        std::fs::write(&path, data).unwrap();
        let vpk = VpkArchive::open(&path).unwrap();
        let graph = build(&vpk);
        assert!(
            graph.redundant.is_empty(),
            "resourcefile 引用的 res 不该算冗余：{:?}",
            graph.redundant
        );
        let fly = graph.files.iter().find(|f| f.key == "resource/ui/l4d360ui/zslflyout.res").unwrap();
        assert_eq!(fly.referenced, 1);
        assert!(!fly.redundant);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

