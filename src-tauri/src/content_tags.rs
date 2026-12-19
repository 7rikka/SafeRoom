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

use std::collections::HashMap;
use std::sync::OnceLock;

/// 算法版本：规则表或排序口径动了就加一。
///
/// 标签现在存在每个 MOD 的 `meta.json` 里（跟着文件夹走），改规则时没法靠
/// 「扫描缓存版本」整体作废，只能带上版本号——对不上的那份下次扫描重算。
pub const VERSION: u32 = 3;
// 2：`maps/` 不再整片算「地图」。只有真正的地图本体（.bsp/.nav/.lmp/.ain）才算；
//    `*_commentary.txt`（实体注入）、`*_entities*.txt`、`*_level_sounds.txt` 等
//    引擎按固定名加载的关卡 txt 不是地图，3603551558 只覆盖一份 commentary 就被
//    误标成「地图」，这里改掉。
// 3：上面那些关卡 txt 虽不是地图本体，但确实是引擎加载的「脚本化配置」，
//    归到「玩法脚本」（和 vscripts 同类），不再空着——3603551558 显示「玩法脚本」。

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
    ("rifle_ak47", "武器", "AK-47"),
    ("smg_silenced", "武器", "消音冲锋枪"),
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
    ("rifle", "武器", "M16 步枪"),
    ("smg", "武器", "冲锋枪"),
    ("shotgun", "武器", "霰弹枪"),
    ("ak47", "武器", "AK-47"),
    ("deagle", "武器", "沙鹰"),
    ("guitar", "武器", "吉他"),
    ("tonfa", "武器", "旋棍"),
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
/// 最多给几个标签。标签列放不下更多，排序已经保证留下的是主体内容。
const MAX_TAGS: usize = 3;

/// ASCII 前缀匹配，不分大小写，不分配内存（包里动辄上万条路径）。
fn starts(path: &str, prefix: &str) -> bool {
    path.len() >= prefix.len() && path.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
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
    for (path, bytes) in entries {
        total = total.saturating_add(bytes);
        if let Some(tag) = bucket_of(path) {
            let slot = acc.entry(tag).or_insert((0, 0));
            slot.0 += 1;
            slot.1 = slot.1.saturating_add(bytes);
        }
        if let Some(key) = subject_of(path) {
            let slot = subjects.entry(key).or_insert((0, 0));
            slot.0 += 1;
            slot.1 = slot.1.saturating_add(bytes);
        }
    }

    let mut out: Vec<String> = Vec::new();
    if let Some(label) = subject_label(&subjects, total) {
        out.push(label);
    }

    let mut ranked: Vec<(&'static str, usize, u64)> =
        acc.into_iter().map(|(tag, (files, bytes))| (tag, files, bytes)).collect();
    // 体积优先，文件数其次，最后按名字，保证同样输入得到同样输出
    ranked.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)).then(a.0.cmp(b.0)));

    for (tag, files, bytes) in ranked {
        if out.len() >= MAX_TAGS {
            break;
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

/// 把主体统计压成一个标签：`人物 · 教练` / `人物 · 教练、尼克`。
///
/// 只认「占到总字节 SUBJECT_SHARE 以上」的主体：一个音效包里夹带几个模型文件，
/// 不该让标签变成「人物 · 教练」。同域最多并列两个名字，再多就只留最大的那个。
fn subject_label(
    subjects: &std::collections::HashMap<(&'static str, &'static str), (usize, u64)>,
    total: u64,
) -> Option<String> {
    if total == 0 || subjects.is_empty() {
        return None;
    }
    let mut ranked: Vec<(&'static str, &'static str, usize, u64)> = subjects
        .iter()
        .map(|((kind, name), (files, bytes))| (*kind, *name, *files, *bytes))
        .collect();
    ranked.sort_by(|a, b| b.3.cmp(&a.3).then(b.2.cmp(&a.2)).then(a.1.cmp(b.1)));

    let (kind, _, _, bytes) = ranked[0];
    let share = bytes as f64 / total as f64;
    if share < SUBJECT_SHARE {
        return None;
    }
    let mut names = vec![ranked[0].1];
    if let Some(second) = ranked.get(1) {
        // 第二名同域、份额也够，才一起列；跨域并列（既改枪又改人物）不塞进同一行
        if second.0 == kind && (second.3 as f64 / total as f64) >= SUBJECT_SHARE_SECOND {
            names.push(second.1);
        }
    }
    Some(format!("{kind} · {}", names.join("、")))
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
