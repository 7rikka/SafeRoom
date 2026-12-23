//! 按 vpk 内的文件结构给 MOD 打「内容标签」。
//!
//! 和工坊标签是两条线：工坊标签是**作者自己勾的**（Campaigns / Versus / Weapons…），
//! 覆盖不全、还常被拿去当广告位（有人把整个简介塞进 tag）；这里只看包里到底装了什么，
//! 「这玩意是地图还是音效包」一验便知。两套都留着，界面上按设置里选的来源显示。
//!
//! 判定分两步：
//! 1. 每个文件按**最具体的目录**归一类（`models/survivors/` 优先于 `models/`）；
//! 2. 按各类**占的字节数**排序取前几个。用体积而不是条数，是因为音效包/地图包里
//!    常常夹着几百个小 xml、txt 配置，按条数排会把「配置」顶到第一位。

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// 算法版本：规则表或排序口径动了就加一。
///
/// 标签现在存在每个 MOD 的 `meta.json` 里（跟着文件夹走），改规则时没法靠
/// 「扫描缓存版本」整体作废，只能带上版本号——对不上的那份下次扫描重算。
pub const VERSION: u32 = 9;
// 2：`maps/` 不再整片算「地图」。只有真正的地图本体（.bsp/.nav/.lmp/.ain）才算；
//    `*_commentary.txt`（实体注入）、`*_entities*.txt`、`*_level_sounds.txt` 等
//    引擎按固定名加载的关卡 txt 不是地图，3603551558 只覆盖一份 commentary 就被
//    误标成「地图」，这里改掉。
// 3：上面那些关卡 txt 虽不是地图本体，但确实是引擎加载的「脚本化配置」，
//    归到「玩法脚本」（和 vscripts 同类），不再空着——3603551558 显示「玩法脚本」。
// 4：主体不再拼成「人物 · 教练、尼克」这种并列标签，改为每个达标主体各出一条
//    单人标签（`人物 · 教练`、`人物 · 尼克`），让筛选浮层里每个角色都是独立一项。
// 5：新增一级标签「SourceMod插件」：包里有 `addons/sourcemod/` 目录且带着 `.smx`
//    插件文件时强制加上（不走体积占比门槛）。
// 6：新增一级标签「SourceMod插件源码」：`addons/sourcemod/scripting/` 下存在 `.sp`
//    源码文件时强制加上（同样不走体积占比门槛）。
// 7：`tonfa` 的显示名从「旋棍」改为社区常用叫法「警棍」。
// 8：取消标签数量上限（原 MAX_TAGS = 3）。主体标签、SourceMod 标签占位后，
//    地图/音效等达标大类会被前三个挤掉（3342140111 有 .bsp 却不显示「地图」）。
// 9：武器 `.mdl` 模型文件存在时强制出对应「武器 · XX」标签（多武器整合包里单把枪
//    的份额往往不到 1%，不再被 15% 主体门槛挡住）；`maps/*_level_sounds.txt` 等
//    关卡脚本 txt 强制出「玩法脚本」；补齐 `huntingrifle` / `desert_eagle` /
//    `desert_rifle` / `dual_pistola` / `silenced_smg` / `snip_scout` 等文件名别名。

/// 一个文件归到哪个分类。返回 None 表示不参与分类（addoninfo、封面图之类）。
///
/// 顺序有讲究：**先具体后笼统**，第一个命中的就是结果。
const RULES: &[(&str, &str)] = &[
    // 战役脚本（`maps/` 不在本表里，由 is_map_body 单独判定，见 bucket_of）
    ("missions/", "战役脚本"),
    // 角色 / 武器 / 场景模型
    ("models/survivors/", "幸存者模型"),
    ("models/infected/", "感染者模型"),
    ("models/weapons/", "武器模型"),
    ("models/w_models/", "武器模型"),
    ("models/v_models/", "武器模型"),
    ("models/props", "场景模型"),
    ("models/", "模型"),
    // 模型贴图：分到角色/武器一级，玩家找皮肤时才知道这是谁的皮
    ("materials/models/survivors/", "幸存者贴图"),
    ("materials/models/infected/", "感染者贴图"),
    ("materials/models/weapons/", "武器贴图"),
    ("materials/models/", "模型贴图"),
    // 界面 / 喷漆 / 特效 / 通用材质
    // vgui/logos 是喷漆的规范目录，必须排在 vgui/ 前面，否则先被认成「界面 HUD」
    ("materials/vgui/logos/", "喷漆"),
    ("materials/vgui/", "界面 HUD"),
    // 老版本喷漆工具写的自有目录，留着别让老包掉分类
    ("materials/spray/", "喷漆"),
    ("materials/particle/", "粒子特效"),
    ("materials/", "材质贴图"),
    // 声音
    ("sound/music/", "音乐"),
    ("sound/", "音效"),
    ("particles/", "粒子特效"),
    // 逻辑与配置
    ("scripts/vscripts/", "玩法脚本"),
    ("scripts/", "数值调整"),
    ("resource/closecaption", "字幕文本"),
    ("resource/", "界面 HUD"),
    ("scenes/", "角色语音"),
    ("cfg/", "配置"),
    ("survivors/", "配置"),
];

/* ---------------- 精细主体：这到底是谁 / 哪把枪 / 哪个道具 ---------------- */

/// 名字表：`(key, 类别, 显示名)`。
///
/// key 会被切成词再和路径 token 比对，所以 `w_eq_defibrillator` 能中 `defibrillator`、
/// `rifle_ak47` 能中 `rifle_ak47`，而 `propanetank` 不会误中 `tank`。
///
/// **顺序即优先级**：多段 key 必须排在单段前面（`pistol_magnum` 先于 `pistol`），
/// 否则所有马格南都会变成「手枪」。
///
/// 不按目录分域：L4D2 的物品模型就摆在 `w_models/weapons/` 下
/// （`w_eq_defibrillator` / `w_eq_medkit`），按目录猜类别必错，认名字就行。
const SUBJECTS: &[(&str, &str, &str)] = &[
    // ---- 两段以上：先具体后笼统 ----
    ("pistol_magnum", "武器", "马格南手枪"),
    ("shotgun_chrome", "武器", "铬管霰弹枪"),
    ("shotgun_spas", "武器", "SPAS 霰弹枪"),
    ("sniper_military", "武器", "军用狙击枪"),
    ("sniper_scout", "武器", "侦察狙击枪"),
    ("grenade_launcher", "武器", "榴弹发射器"),
    ("hunting_rifle", "武器", "猎枪"),
    ("rifle_desert", "武器", "沙漠步枪"),
    // 武器模型文件名常把词倒过来写（v_desert_rifle / v_silenced_smg），补别名
    ("desert_rifle", "武器", "沙漠步枪"),
    ("rifle_ak47", "武器", "AK-47"),
    ("smg_silenced", "武器", "消音冲锋枪"),
    ("silenced_smg", "武器", "消音冲锋枪"),
    ("snip_scout", "武器", "侦察狙击枪"),
    ("desert_eagle", "武器", "沙鹰"),
    ("pumpshotgun", "武器", "木制霰弹枪"),
    ("autoshotgun", "武器", "战斗霰弹枪"),
    ("baseball_bat", "武器", "棒球棍"),
    ("cricket_bat", "武器", "板球棍"),
    ("frying_pan", "武器", "平底锅"),
    ("firework_crate", "物品", "烟花箱"),
    ("upgradepack", "物品", "弹药升级包"),
    ("cola_bottles", "物品", "可乐瓶"),
    ("pain_pills", "物品", "止痛药"),
    ("pipe_bomb", "物品", "土制炸弹"),
    // ---- 单段：具体道具 ----
    ("defibrillator", "物品", "除颤器"),
    ("propanetank", "物品", "瓦斯罐"),
    ("oxygentank", "物品", "氧气罐"),
    ("adrenaline", "物品", "肾上腺素"),
    ("vomitjar", "物品", "呕吐罐"),
    ("medkit", "物品", "医疗包"),
    ("molotov", "物品", "燃烧瓶"),
    ("gascan", "物品", "油桶"),
    ("ammo", "物品", "弹药"),
    // ---- 人物 ----
    ("adawong", "人物", "艾达·王"),
    ("rochelle", "人物", "罗谢尔"),
    ("francis", "人物", "弗朗西斯"),
    ("louis", "人物", "路易斯"),
    ("ellis", "人物", "埃利斯"),
    ("coach", "人物", "教练"),
    ("zoey", "人物", "佐伊"),
    ("nick", "人物", "尼克"),
    ("bill", "人物", "比尔"),
    // ---- 特感：名字保留英文，中文社区平时就这么叫 ----
    ("smoker", "特感", "Smoker"),
    ("boomer", "特感", "Boomer"),
    ("hunter", "特感", "Hunter"),
    ("witch", "特感", "Witch"),
    ("charger", "特感", "Charger"),
    ("jockey", "特感", "Jockey"),
    ("spitter", "特感", "Spitter"),
    ("tank", "特感", "Tank"),
    // ---- 单段武器 ----
    ("chainsaw", "武器", "电锯"),
    ("crowbar", "武器", "撬棍"),
    ("golfclub", "武器", "高尔夫球杆"),
    ("nightstick", "武器", "警棍"),
    ("pitchfork", "武器", "草叉"),
    ("katana", "武器", "武士刀"),
    ("machete", "武器", "砍刀"),
    ("shovel", "武器", "铁锹"),
    ("pistol", "武器", "手枪"),
    // `v_pistola` / `v_dual_pistola` 用的是 pistola 这个拼法
    ("pistola", "武器", "手枪"),
    ("huntingrifle", "武器", "猎枪"),
    ("fireaxe", "武器", "斧头"),
    ("rifle", "武器", "M16 步枪"),
    ("smg", "武器", "冲锋枪"),
    ("shotgun", "武器", "霰弹枪"),
    ("ak47", "武器", "AK-47"),
    ("deagle", "武器", "沙鹰"),
    ("guitar", "武器", "吉他"),
    ("tonfa", "武器", "警棍"),
    ("knife", "武器", "小刀"),
    ("m60", "武器", "M60"),
    ("m16", "武器", "M16"),
    ("mp5", "武器", "MP5"),
    ("sg552", "武器", "SG552"),
    ("awp", "武器", "AWP"),
    ("axe", "武器", "斧头"),
];

/// 名字只可能出现在这几棵树里。先做这道便宜的前缀筛，
/// 地图包、音效包、脚本包的上万个文件就不用切词了。
///
/// `models/props*` 也排掉：场景道具几万个，名字表里没有它们要的东西。
fn may_name(path: &str) -> bool {
    if starts(path, "models/props") {
        return false;
    }
    starts(path, "models/") || starts(path, "materials/models/") || starts(path, "sound/player/")
}

/// 一条命中结果：(类别, 显示名)。
type TagInfo = (&'static str, &'static str);

/// 单段 key 的索引：词 → (类别, 名字)。
///
/// 用哈希而不是「遍历表 + 窗口比较」：一个包里几千个文件，每个文件跟七十多条规则
/// 做窗口比对，全库首扫能多花二十多秒（实测 10s → 34s）。
fn word_index() -> &'static HashMap<&'static str, TagInfo> {
    static IDX: OnceLock<HashMap<&'static str, TagInfo>> = OnceLock::new();
    IDX.get_or_init(|| {
        SUBJECTS
            .iter()
            .filter(|(key, _, _)| !key.contains('_'))
            .map(|(key, kind, name)| (*key, (*kind, *name)))
            .collect()
    })
}

/// 两段 key 的索引值：(次词, 条目)。
type PairEntry = (&'static str, TagInfo);

/// 两段 key 的索引：首词 → [(次词, (类别, 名字))]。
fn pair_index() -> &'static HashMap<&'static str, Vec<PairEntry>> {
    static IDX: OnceLock<HashMap<&'static str, Vec<PairEntry>>> = OnceLock::new();
    IDX.get_or_init(|| {
        let mut map: HashMap<&'static str, Vec<PairEntry>> = HashMap::new();
        for (key, kind, name) in SUBJECTS {
            // 目前最长两段（`rifle_ak47`）；真出现三段 key 就退化成单段匹配，不会错得太离谱
            let Some((first, rest)) = key.split_once('_') else {
                continue;
            };
            map.entry(first).or_default().push((rest, (*kind, *name)));
        }
        map
    })
}

/// 取路径**最后 4 段**切词：名字只会出现在目录名和文件名里，
/// 更浅的层级（`materials/models/`）对判定没有帮助，切进来只是白白多几次查表。
fn tail_tokens(lower: &str) -> Vec<&str> {
    let segs = lower.split('/');
    let total = segs.count();
    let skip = total.saturating_sub(4);
    lower
        .split('/')
        .skip(skip)
        .flat_map(|seg| seg.split(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|s| !s.is_empty())
        .collect()
}

/// 单条路径 → `(类别, 名字)`。认不出具体对象就返回 None，只留大类标签。
fn subject_of(path: &str) -> Option<(&'static str, &'static str)> {
    if !may_name(path) {
        return None;
    }
    // 绝大多数包内路径本来就是小写：先零分配判一遍，省掉整串拷贝
    let lowered;
    let lower = if path.bytes().any(|b| b.is_ascii_uppercase()) {
        lowered = path.to_ascii_lowercase();
        lowered.as_str()
    } else {
        path
    };
    let toks = tail_tokens(lower);

    // 两段 key 先查：`w_rifle_ak47` 不能被单段的 `rifle` 抢走
    for (i, tok) in toks.iter().enumerate() {
        let Some(cands) = pair_index().get(tok) else {
            continue;
        };
        let Some(next) = toks.get(i + 1) else {
            continue;
        };
        if let Some((_, hit)) = cands.iter().find(|(second, _)| second == next) {
            return Some(*hit);
        }
    }
    // 再查单段
    toks.iter().find_map(|tok| word_index().get(tok).copied())
}

/// 至少占多少字节份额才值得写进标签（2%）。
/// 低于这个量级的目录通常是「顺手捎带的附属文件」，标出来只会让标签列变长。
const MIN_SHARE: f64 = 0.02;
/// 文件条数够多时放宽到 0.5%：几十个音效加起来份额不大，但确实是内容。
const MIN_SHARE_MANY: f64 = 0.005;
const MANY_FILES: usize = 8;
/// 主体（具体人物 / 武器 / 道具）要占到总字节这么多，才配写进标签。
/// 定得比大类高：一个音效包里夹带几个模型文件，不该变成「人物 · 教练」。
const SUBJECT_SHARE: f64 = 0.15;
/// 第二个同域主体（同时改了两个人的皮肤）门槛更高，避免并列出一长串。
const SUBJECT_SHARE_SECOND: f64 = 0.10;
// 标签不再设数量上限：所有达到份额门槛的类别都保留，由界面自行换行/折叠。

/// ASCII 前缀匹配，不分大小写，不分配内存（包里动辄上万条路径）。
fn starts(path: &str, prefix: &str) -> bool {
    path.len() >= prefix.len() && path.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// ASCII 后缀匹配，不分大小写，不分配内存（包里动辄上万条路径）。
fn ends_with(path: &str, suffix: &str) -> bool {
    path.len() >= suffix.len()
        && path.as_bytes()[path.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

/// `maps/` 下哪些是真地图本体，配打「地图」标签。
///
/// 引擎按固定名加载的关卡 txt（`*_commentary.txt` / `*_entities*.txt` /
/// `*_level_sounds.txt` / `*_particles.txt`）是在原版地图上注入实体/音效/粒子，
/// 并不是地图本身——3603551558 只覆盖一份 commentary 就被标成「地图」就是这么来的。
/// 只有地图本体和它的配套资源才算：`.bsp`、导航 `.nav` / `.ain`、光照 `.lmp`。
fn is_map_body(path: &str) -> bool {
    if !starts(path, "maps/") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or("");
    [".bsp", ".nav", ".ain", ".lmp"].iter().any(|ext| name.ends_with(ext))
}

/// `maps/` 下被引擎按固定名加载的关卡 txt —— 它们是地图的「脚本化配置」
/// （实体注入 / 音效清单 / 粒子清单），和 `scripts/vscripts/` 一样是玩法逻辑，
/// 归到「玩法脚本」标签。口径和 `qc.rs::engine_txt` 一致；作者备份的
/// `*_commentary_original.txt` 不算（它带后缀，不会命中）。
fn is_level_script_txt(path: &str) -> bool {
    if !starts(path, "maps/") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or("");
    name.ends_with("_commentary.txt")
        || name.ends_with("_particles.txt")
        || name.ends_with("_level_sounds.txt")
        || name.contains("_entities")
}

/// 单条路径 → 分类。
fn bucket_of(path: &str) -> Option<&'static str> {
    if starts(path, "maps/") {
        if is_map_body(path) {
            return Some("地图");
        }
        if is_level_script_txt(path) {
            return Some("玩法脚本");
        }
        return None;
    }
    RULES
        .iter()
        .find(|(prefix, _)| starts(path, prefix))
        .map(|(_, tag)| *tag)
}

/// 给一个包算内容标签。
///
/// `entries` 是 `(包内路径, 解包后字节数)`；顺序无所谓，内部按分类汇总。
/// 空包 / 全是元数据的包返回空列表——不硬凑一个「其他」出来。
///
/// 第一个标签是**精细主体**（`人物 · 教练` / `武器 · AK-47`）：用户看到「幸存者模型」
/// 只能知道「这是皮肤」，看到「教练」才知道要不要下。主体认不出来（自定义角色、
/// 整合包）时退回纯大类，不硬编一个假名字。
pub fn classify<'a, I>(entries: I) -> Vec<String>
where
    I: IntoIterator<Item = (&'a str, u64)>,
{
    use std::collections::BTreeMap;

    let mut acc: BTreeMap<&'static str, (usize, u64)> = BTreeMap::new();
    // (域, 名字) → (文件数, 字节数)
    let mut subjects: HashMap<(&'static str, &'static str), (usize, u64)> = HashMap::new();
    let mut total: u64 = 0;
    let mut has_sourcemod_dir = false;
    let mut has_sourcemod_smx = false;
    let mut has_sourcemod_sp = false;
    let mut has_level_script = false;
    // 包里有对应武器的 `.mdl` 模型文件 → 这把武器一定被覆盖了
    let mut weapon_models: HashSet<(&'static str, &'static str)> = HashSet::new();
    for (path, bytes) in entries {
        total = total.saturating_add(bytes);
        if starts(path, "addons/sourcemod/") {
            has_sourcemod_dir = true;
            if ends_with(path, ".smx") {
                has_sourcemod_smx = true;
            }
            if starts(path, "addons/sourcemod/scripting/") && ends_with(path, ".sp") {
                has_sourcemod_sp = true;
            }
        }
        if starts(path, "maps/") && is_level_script_txt(path) {
            has_level_script = true;
        }
        if let Some(tag) = bucket_of(path) {
            let slot = acc.entry(tag).or_insert((0, 0));
            slot.0 += 1;
            slot.1 = slot.1.saturating_add(bytes);
        }
        if let Some(key) = subject_of(path) {
            if key.0 == "武器" && starts(path, "models/") && ends_with(path, ".mdl") {
                weapon_models.insert(key);
            }
            let slot = subjects.entry(key).or_insert((0, 0));
            slot.0 += 1;
            slot.1 = slot.1.saturating_add(bytes);
        }
    }

    let mut out: Vec<String> = Vec::new();
    out.extend(subject_labels(&subjects, total));
    // 多武器整合包：单把枪的体积份额往往远不到 15%，但带了它的 `.mdl` 模型
    // 就说明覆盖了这把武器，强制出对应主体标签（不看份额门槛，按体积排序）。
    let mut forced_weapons: Vec<(&'static str, &'static str, u64)> = weapon_models
        .iter()
        .map(|&(kind, name)| {
            let bytes = subjects.get(&(kind, name)).map_or(0, |(_, b)| *b);
            (kind, name, bytes)
        })
        .collect();
    forced_weapons.sort_by(|a, b| b.2.cmp(&a.2).then(a.1.cmp(b.1)));
    for (kind, name, _) in forced_weapons {
        let label = format!("{kind} · {name}");
        if !out.contains(&label) {
            out.push(label);
        }
    }
    // SourceMod 插件包：一级标签，带 `addons/sourcemod/` 目录且有 `.smx` 才算。
    // 不走体积占比门槛——插件本身很小，但标签必须出现。
    let sourcemod = has_sourcemod_dir && has_sourcemod_smx;
    if sourcemod {
        out.push("SourceMod插件".to_string());
    }
    // SourceMod 插件源码：`addons/sourcemod/scripting/` 下有 `.sp` 源码。
    // 和上面同理，不走体积占比门槛。
    if has_sourcemod_sp {
        out.push("SourceMod插件源码".to_string());
    }
    // maps/ 下引擎按固定名加载的关卡 txt（`*_level_sounds.txt` 等）通常只有几十 KB，
    // 按字节份额会被 0.5% 门槛滤掉；它们确实改了玩法配置，强制保留「玩法脚本」。
    if has_level_script && !out.iter().any(|t| t == "玩法脚本") {
        out.push("玩法脚本".to_string());
    }

    let mut ranked: Vec<(&'static str, usize, u64)> =
        acc.into_iter().map(|(tag, (files, bytes))| (tag, files, bytes)).collect();
    // 体积优先，文件数其次，最后按名字，保证同样输入得到同样输出
    ranked.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)).then(a.0.cmp(b.0)));

    for (tag, files, bytes) in ranked {
        if out.iter().any(|t| t.as_str() == tag) {
            continue;
        }
        let share = if total > 0 {
            bytes as f64 / total as f64
        } else {
            0.0
        };
        let enough = share >= MIN_SHARE || (files >= MANY_FILES && share >= MIN_SHARE_MANY);
        // 第一个大类永远留下：包再小也总得有一样东西是主体
        if enough || out.is_empty() {
            out.push(tag.to_string());
        }
    }
    out
}

/// 把主体统计拆成一组单人标签：`人物 · 教练`、`人物 · 尼克`（不再拼成「人物 · 教练、尼克」）。
///
/// 第一个主体要占到总字节 SUBJECT_SHARE 以上才会出标签：一个音效包里夹带几个模型文件，
/// 不该让标签变成「人物 · 教练」。其余同域主体达到 SUBJECT_SHARE_SECOND 的，各出一条
/// 独立的单人标签；跨域主体（既改枪又改人物）不跟着出。标签数量不设上限。
fn subject_labels(
    subjects: &std::collections::HashMap<(&'static str, &'static str), (usize, u64)>,
    total: u64,
) -> Vec<String> {
    if total == 0 || subjects.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<(&'static str, &'static str, usize, u64)> = subjects
        .iter()
        .map(|((kind, name), (files, bytes))| (*kind, *name, *files, *bytes))
        .collect();
    ranked.sort_by(|a, b| b.3.cmp(&a.3).then(b.2.cmp(&a.2)).then(a.1.cmp(b.1)));

    let (kind, _, _, bytes) = ranked[0];
    if (bytes as f64 / total as f64) < SUBJECT_SHARE {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (k, name, _, b) in ranked {
        // 只跟主主体同域的；第一名刚过 SUBJECT_SHARE，其余要过 SUBJECT_SHARE_SECOND
        let need = if out.is_empty() { SUBJECT_SHARE } else { SUBJECT_SHARE_SECOND };
        if k == kind && b as f64 / total as f64 >= need {
            out.push(format!("{k} · {name}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(rows: &[(&'static str, u64)]) -> Vec<(&'static str, u64)> {
        rows.to_vec()
    }

    #[test]
    fn map_pack_is_recognized() {
        let tags = classify(pairs(&[
            ("maps/c1m1_hotel.bsp", 120_000_000),
            ("maps/c1m1_hotel.nav", 2_000_000),
            ("materials/maps/c1m1_hotel/c1m1_hotel_world_0.vtf", 1_000_000),
            ("addoninfo.txt", 200),
        ]));
        assert_eq!(tags, vec!["地图"]);
    }

    #[test]
    fn commentary_only_pack_is_not_a_map() {
        // 3603551558：只覆盖 maps/c7m3_port_commentary.txt（实体注入）外加一份
        // 备份，没有 .bsp/.nav。关卡 txt 不是地图本体，但它是引擎按固定名加载的
        // 脚本化配置，归「玩法脚本」——既不误标「地图」，也不空着。
        let tags = classify(pairs(&[
            ("maps/c7m3_port_commentary.txt", 33_358),
            ("maps/c7m3_port_commentary_original.txt", 1_190),
            ("addoninfo.txt", 2_544),
            ("addonimage.jpg", 32_164),
        ]));
        assert!(!tags.contains(&"地图".to_string()), "{:?}", tags);
        assert_eq!(tags, vec!["玩法脚本"], "{:?}", tags);
    }

    #[test]
    fn real_map_body_still_tagged_as_map() {
        let tags = classify(pairs(&[
            ("maps/c7m3_port.bsp", 120_000_000),
            ("maps/c7m3_port.nav", 2_000_000),
        ]));
        assert_eq!(tags, vec!["地图"]);
    }

    #[test]
    fn map_tag_is_not_crowded_out_by_other_categories() {
        // 3342140111：地图本体只有 12MB，大头是 witch 模型贴图和音效，前面还压着
        // 主体标签和 SourceMod 插件标签；取消数量上限后「地图」不该再被挤掉。
        let tags = classify(pairs(&[
            ("materials/models/custom/witch_headcrab/a.vtf", 200_000_000),
            ("sound/music/witch/a.wav", 90_000_000),
            ("materials/vgui/poster.vtf", 14_000_000),
            ("maps/dontfall_gascanhell.bsp", 12_000_000),
            ("maps/dontfall_gascanhell.nav", 10_000),
            ("addons/sourcemod/plugins/tankthrowjunk.smx", 6_000),
        ]));
        assert!(tags.contains(&"特感 · Witch".to_string()), "{tags:?}");
        assert!(tags.contains(&"SourceMod插件".to_string()), "{tags:?}");
        assert!(tags.contains(&"地图".to_string()), "{tags:?}");
    }

    #[test]
    fn survivor_skin_beats_generic_model() {
        let tags = classify(pairs(&[
            ("models/survivors/zoey.mdl", 8_000_000),
            ("materials/models/survivors/zoey/zoey_body.vtf", 20_000_000),
            ("models/props/crate.mdl", 100_000),
        ]));
        // 幸存者模型 + 幸存者贴图 都该出现；generic 的场景模型份额太小被丢掉
        assert!(tags.contains(&"幸存者模型".to_string()));
        assert!(tags.contains(&"幸存者贴图".to_string()));
        assert!(!tags.contains(&"场景模型".to_string()));
    }

    #[test]
    fn sound_pack_does_not_lead_with_scripts() {
        let mut rows: Vec<(&'static str, u64)> = Vec::new();
        // 几个顺带的配置：份额不到 1%、条数也少，不该出现在标签里
        for _ in 0..5 {
            rows.push(("scripts/npc_sounds.txt", 1_000));
        }
        for _ in 0..40 {
            rows.push(("sound/weapons/gunshot.wav", 400_000));
        }
        let tags = classify(rows);
        assert_eq!(tags.first().map(String::as_str), Some("音效"));
        assert!(!tags.contains(&"数值调整".to_string()));
    }

    #[test]
    fn ui_and_spray_split() {
        let tags = classify(pairs(&[
            ("materials/vgui/hud/health.vmt", 40_000),
            ("materials/spray/logo.vtf", 80_000),
        ]));
        // 两个都过 2% 阈值时按体积排：喷漆 80k > HUD 40k
        assert_eq!(tags, vec!["喷漆", "界面 HUD"]);
    }

    #[test]
    fn empty_pack_has_no_tags() {
        assert!(classify(std::iter::empty::<(&str, u64)>()).is_empty());
    }

    #[test]
    fn charger_mod_names_the_special() {
        let tags = classify(pairs(&[
            ("models/infected/charger.mdl", 6_000_000),
            ("materials/models/infected/charger/charger_body.vtf", 14_000_000),
        ]));
        assert_eq!(tags.first().map(String::as_str), Some("特感 · Charger"));
        assert!(tags.contains(&"感染者贴图".to_string()));
    }

    #[test]
    fn weapon_mod_picks_the_longest_key() {
        // `rifle_ak47` 必须赢过 `rifle`，否则所有步枪都会变成「M16 步枪」
        let tags = classify(pairs(&[
            ("models/w_models/weapons/w_rifle_ak47.mdl", 3_000_000),
            ("materials/models/weapons/v_models/rifle_ak47/ak47_slide.vtf", 9_000_000),
        ]));
        assert_eq!(tags.first().map(String::as_str), Some("武器 · AK-47"));
    }

    #[test]
    fn weapon_model_aliases_cover_l4d2_file_names() {
        assert_eq!(
            subject_of("models/v_models/v_desert_eagle.mdl"),
            Some(("武器", "沙鹰"))
        );
        assert_eq!(
            subject_of("models/v_models/v_desert_rifle.mdl"),
            Some(("武器", "沙漠步枪"))
        );
        assert_eq!(
            subject_of("models/v_models/v_dual_pistola.mdl"),
            Some(("武器", "手枪"))
        );
        assert_eq!(
            subject_of("models/v_models/v_huntingrifle.mdl"),
            Some(("武器", "猎枪"))
        );
        assert_eq!(
            subject_of("models/v_models/v_silenced_smg.mdl"),
            Some(("武器", "消音冲锋枪"))
        );
        assert_eq!(
            subject_of("models/v_models/v_snip_scout.mdl"),
            Some(("武器", "侦察狙击枪"))
        );
    }

    #[test]
    fn multi_weapon_pack_tags_each_replaced_weapon() {
        // 2479504815 这类多武器整合包：总包近 1GB，单把枪只占零点几个百分点，
        // 但包里有对应的 v_models/*.mdl，就该出各自的武器标签（不再被 15% 门槛挡住）。
        let mut rows: Vec<(&'static str, u64)> = Vec::new();
        rows.push(("materials/models/weapons/v_models/vss/vss_n.vtf", 600_000_000));
        rows.push(("sound/weapons/rifle/shot.wav", 100_000_000));
        for mdl in [
            "models/v_models/v_autoshotgun.mdl",
            "models/v_models/v_desert_eagle.mdl",
            "models/v_models/v_desert_rifle.mdl",
            "models/v_models/v_dual_pistola.mdl",
            "models/v_models/v_grenade_launcher.mdl",
            "models/v_models/v_huntingrifle.mdl",
        ] {
            rows.push((mdl, 150_000));
        }
        let tags = classify(rows);
        for want in [
            "武器 · 战斗霰弹枪",
            "武器 · 沙鹰",
            "武器 · 沙漠步枪",
            "武器 · 手枪",
            "武器 · 榴弹发射器",
            "武器 · 猎枪",
        ] {
            assert!(tags.contains(&want.to_string()), "缺 {want}: {tags:?}");
        }
    }

    #[test]
    fn level_script_txt_gets_gameplay_script_tag() {
        // maps/ 下的 *_level_sounds.txt 只有几十 KB，体积份额远低于 0.5%，
        // 但确实改了关卡脚本配置，应保留「玩法脚本」标签。
        let mut rows: Vec<(&'static str, u64)> = Vec::new();
        rows.push(("materials/models/weapons/big.vtf", 900_000_000));
        for path in [
            "maps/c10m1_caves_level_sounds.txt",
            "maps/c10m2_drainage_level_sounds.txt",
            "maps/c11m1_greenhouse_level_sounds.txt",
        ] {
            rows.push((path, 1_012));
        }
        let tags = classify(rows);
        assert!(tags.contains(&"玩法脚本".to_string()), "{tags:?}");
        assert!(!tags.contains(&"地图".to_string()), "{tags:?}");
    }

    #[test]
    fn item_mod_is_recognized() {
        let tags = classify(pairs(&[
            ("models/items/medkit/medkit.mdl", 2_000_000),
            ("materials/models/items/medkit/medkit.vtf", 5_000_000),
        ]));
        assert_eq!(tags.first().map(String::as_str), Some("物品 · 医疗包"));
    }

    #[test]
    fn survivor_skin_names_the_survivor() {
        let tags = classify(pairs(&[
            ("models/survivors/coach.mdl", 8_000_000),
            ("materials/models/survivors/coach/coach_body.vtf", 20_000_000),
            ("sound/player/survivor/voice/coach/attack.wav", 1_000_000),
        ]));
        assert_eq!(tags.first().map(String::as_str), Some("人物 · 教练"));
    }

    #[test]
    fn multi_survivor_pack_emits_one_tag_each() {
        // 同时改了教练和尼克的皮肤：各出一条单人标签，不再拼成「人物 · 教练、尼克」
        let tags = classify(pairs(&[
            ("models/survivors/coach.mdl", 8_000_000),
            ("materials/models/survivors/coach/coach_body.vtf", 20_000_000),
            ("models/survivors/nick.mdl", 6_000_000),
            ("materials/models/survivors/nick/nick_body.vtf", 12_000_000),
        ]));
        assert!(tags.contains(&"人物 · 教练".to_string()), "{:?}", tags);
        assert!(tags.contains(&"人物 · 尼克".to_string()), "{:?}", tags);
        assert!(!tags.iter().any(|t| t.contains('、')), "{:?}", tags);
    }

    #[test]
    fn small_side_models_do_not_hijack_the_label() {
        // 主体只占 5%，这是个音效包，不该标成「人物 · 教练」
        let mut rows: Vec<(&'static str, u64)> = Vec::new();
        for _ in 0..60 {
            rows.push(("sound/music/song.wav", 1_000_000));
        }
        rows.push(("models/survivors/coach.mdl", 3_000_000));
        let tags = classify(rows);
        assert_eq!(tags.first().map(String::as_str), Some("音乐"));
        assert!(!tags.iter().any(|t| t.starts_with("人物")));
    }

    #[test]
    fn propanetank_is_not_tank() {
        // `propanetank` 是一个词，不该被 `tank` 命中
        assert_eq!(subject_of("models/items/propanetank.mdl"), Some(("物品", "瓦斯罐")));
        assert_eq!(subject_of("models/infected/tank.mdl"), Some(("特感", "Tank")));
    }

    #[test]
    fn item_model_under_weapons_folder_is_an_item() {
        // L4D2 的 eq_ 系列物品就摆在 w_models/weapons 下，按目录猜会猜成武器
        assert_eq!(
            subject_of("models/w_models/weapons/w_eq_defibrillator.mdl"),
            Some(("物品", "除颤器"))
        );
    }

    #[test]
    fn sourcemod_plugin_pack_is_tagged() {
        // 3507411218 这类服务器插件：addons/sourcemod/plugins/*.smx + cfg/sourcemod/*.cfg
        let tags = classify(pairs(&[
            ("addons/sourcemod/plugins/l4d_lasertag.smx", 6_818),
            ("cfg/sourcemod/l4d_lasertag.cfg", 2_366),
        ]));
        assert_eq!(
            tags.first().map(String::as_str),
            Some("SourceMod插件"),
            "{:?}",
            tags
        );
    }

    #[test]
    fn sourcemod_tag_requires_folder_and_smx() {
        // 只有 sourcemod 目录，没有 .smx
        let tags = classify(pairs(&[
            ("addons/sourcemod/configs/x.cfg", 4_000),
            ("addons/sourcemod/plugins/readme.txt", 100),
        ]));
        assert!(!tags.contains(&"SourceMod插件".to_string()), "{:?}", tags);
        // 有 .smx，但不在 addons/sourcemod 下
        let tags = classify(pairs(&[
            ("plugins/foo.smx", 6_818),
            ("cfg/sourcemod/x.cfg", 2_366),
        ]));
        assert!(!tags.contains(&"SourceMod插件".to_string()), "{:?}", tags);
        // 目录与扩展名都不区分大小写
        let tags = classify(pairs(&[("Addons/SourceMod/Plugins/Foo.SMX", 6_818)]));
        assert_eq!(tags, vec!["SourceMod插件"], "{:?}", tags);
    }

    #[test]
    fn sourcemod_source_pack_is_tagged() {
        // scripting 目录下的 .sp 源码：带 .smx 的完整包两个标签都给
        let tags = classify(pairs(&[
            ("addons/sourcemod/plugins/l4d_sprint.smx", 6_818),
            ("addons/sourcemod/scripting/l4d_sprint.sp", 12_000),
        ]));
        assert!(tags.contains(&"SourceMod插件".to_string()), "{:?}", tags);
        assert!(tags.contains(&"SourceMod插件源码".to_string()), "{:?}", tags);
        // 只有源码没有 .smx：仍出「SourceMod插件源码」，不出「SourceMod插件」
        let tags = classify(pairs(&[("addons/sourcemod/scripting/l4d_sprint.sp", 12_000)]));
        assert_eq!(tags, vec!["SourceMod插件源码"], "{:?}", tags);
        // 路径不在 scripting 下 / 不是 .sp 都不算
        let tags = classify(pairs(&[
            ("addons/sourcemod/plugins/foo.sp", 12_000),
            ("addons/sourcemod/scripting/include/foo.inc", 12_000),
        ]));
        assert!(!tags.contains(&"SourceMod插件源码".to_string()), "{:?}", tags);
        // 大小写不敏感
        let tags = classify(pairs(&[("Addons/SourceMod/Scripting/Foo.SP", 12_000)]));
        assert_eq!(tags, vec!["SourceMod插件源码"], "{:?}", tags);
    }

    #[test]
    fn stock_skin_names_the_target() {
        // 皮肤 MOD 的贴图在自己起的目录里（materials/models/sion/），
        // 但模型还叫 charger.mdl —— 就靠这一条认出「这是 Charger 的皮」
        let tags = classify(pairs(&[
            ("materials/models/sion/sion_base_tx_cm.vtf", 4_000_000),
            ("models/infected/charger.mdl", 700_000),
            ("models/infected/charger.vvd", 600_000),
            ("models/infected/charger.vtx", 400_000),
        ]));
        assert_eq!(tags.first().map(String::as_str), Some("特感 · Charger"));
    }
}
