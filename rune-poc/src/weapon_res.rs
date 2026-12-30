//! 工具箱「物品档案」：浏览官方全部物品脚本（枪械 / 近战 / 医疗 / 投掷物 / 可搬运物品 / 感染者攻击）
//! 的脚本参数与关联声音，并提供试听。
//!
//! 与质检弹窗「武器」页签的区别：那边看的是一个 MOD 相对原版改了什么；这里只看官方原版，
//! 面向所有 `scripts/weapon_*.txt` 与 `scripts/melee/*.txt`，不比对差异，只把脚本字段、
//! 关联音效事件（事件表覆盖全部 `scripts/game_sounds*.txt`，不只武器那三份）与试听排程
//! （射速 / 挥击间隔 / 单发装填动作音，复用 `weapons` 的模型动画事件解析）摊开给人看。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::vpk::{self, Vpk as VpkArchive, VpkEntry};
use crate::vanilla;
use crate::weapons::{self, FireCycle, SoundEvent, WeaponScript, WeaponSound};

/// 单个脚本读取上限（武器脚本一般 3~8 KB）。
const MAX_SCRIPT: usize = 2 * 1024 * 1024;

/* ------------------------------------------------------------------ */
/* 输出结构                                                            */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ItemCatalog {
    /// 配置的游戏目录（读不到就是 null，目录为空）
    pub game_dir: Option<String>,
    pub total: usize,
    pub categories: Vec<ItemCategory>,
    pub items: Vec<ItemSummary>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ItemCategory {
    pub key: String,
    pub label: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ItemSummary {
    /// `weapon_rifle` / `melee/crowbar`
    pub key: String,
    /// 中文名（常见物品内置对照，没有的退回 printname）
    pub name: String,
    /// 脚本里的 printname / DisplayName，原始英文名
    pub print_name: String,
    /// 包内脚本路径
    pub script: String,
    /// gun / melee / heal / throw / prop / claw / other
    pub category: String,
    pub category_label: String,
    /// 列表里的小标签：伤害、弹匣、间隔等
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ItemField {
    /// 脚本里的原始字段名（保留大小写）
    pub key: String,
    pub label: String,
    pub value: String,
    /// 关键字段的说明（鼠标悬停 / 行内灰字）
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ItemFieldGroup {
    pub key: String,
    pub label: String,
    pub fields: Vec<ItemField>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ItemSourceFile {
    /// 官方包内相对路径，如 scripts/weapon_jockey_claw.txt
    pub path: String,
    /// 所在原版 VPK 绝对路径；散装覆盖文件为 None
    pub vpk: Option<String>,
    /// VPK 内条目路径（一般等于 path；散装文件为 None）
    pub entry: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetail {
    pub key: String,
    pub name: String,
    pub print_name: String,
    pub script: String,
    /// 实际涉及的官方原版文件：物品脚本 + 关联声音事件所在的 game_sounds*.txt
    pub source_files: Vec<ItemSourceFile>,
    pub category: String,
    pub category_label: String,
    pub tags: Vec<String>,
    pub groups: Vec<ItemFieldGroup>,
    pub sounds: Vec<WeaponSound>,
    /// 射击循环：单发装填的真实间隔 + 每发后要跟播的动作音（近战 / 物品为 None）
    pub fire_cycle: Option<FireCycle>,
    /// 试听用的间隔（秒）：枪械 = max(CycleTime, 装填/开火动画时长)；近战 = refire_delay
    pub cycle_sec: Option<f32>,
    /// gun = 开火连发；melee = 连续挥击；item = 单次使用；other = 仅逐条试听
    pub cycle_kind: String,
    /// 给界面的补充说明
    pub notes: Vec<String>,
}

/* ------------------------------------------------------------------ */
/* 内部数据                                                            */
/* ------------------------------------------------------------------ */

#[derive(Debug, Default)]
struct Lib {
    game_dir: Option<String>,
    items: Vec<LibItem>,
    /// 全部官方音效脚本合并后的生效事件表（事件小写名 → 事件）
    events: HashMap<String, SoundEvent>,
    /// 事件小写名 → 定义它的 game_sounds*.txt 路径
    event_file: HashMap<String, String>,
    /// 官方脚本路径 → 所在原版 VPK 绝对路径（散装覆盖文件为 None）
    file_source: HashMap<String, Option<String>>,
    /// 事件里出现过的全部 wave 路径
    waves: HashSet<String>,
}

#[derive(Debug)]
struct LibItem {
    ws: WeaponScript,
    key: String,
    category: &'static str,
    name: String,
    print_name: String,
    tags: Vec<String>,
}

static LIB: OnceLock<Lib> = OnceLock::new();

fn lib() -> &'static Lib {
    LIB.get_or_init(load_lib)
}

const CATEGORIES: &[(&str, &str)] = &[
    ("gun", "枪械"),
    ("melee", "近战武器"),
    ("heal", "医疗与辅助"),
    ("throw", "投掷物与爆炸物"),
    ("prop", "可搬运物品"),
    ("claw", "感染者攻击"),
    ("other", "其它"),
];

fn category_label(key: &str) -> &'static str {
    CATEGORIES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, l)| *l)
        .unwrap_or("其它")
}

fn category_rank(key: &str) -> usize {
    CATEGORIES.iter().position(|(k, _)| *k == key).unwrap_or(99)
}

/// 列表里的推荐顺序（同分类内按这个排，没列到的排后面按名字）。
const ITEM_ORDER: &[&str] = &[
    // 枪械
    "weapon_smg",
    "weapon_smg_silenced",
    "weapon_smg_mp5",
    "weapon_pumpshotgun",
    "weapon_shotgun_chrome",
    "weapon_autoshotgun",
    "weapon_shotgun_spas",
    "weapon_rifle",
    "weapon_rifle_ak47",
    "weapon_rifle_desert",
    "weapon_rifle_sg552",
    "weapon_rifle_m60",
    "weapon_hunting_rifle",
    "weapon_sniper_military",
    "weapon_sniper_scout",
    "weapon_sniper_awp",
    "weapon_pistol",
    "weapon_pistol_magnum",
    "weapon_grenade_launcher",
    // 近战
    "weapon_chainsaw",
    "melee/crowbar",
    "melee/baseball_bat",
    "melee/cricket_bat",
    "melee/frying_pan",
    "melee/electric_guitar",
    "melee/fireaxe",
    "melee/golfclub",
    "melee/katana",
    "melee/machete",
    "melee/knife",
    "melee/tonfa",
    "weapon_melee",
    // 医疗与辅助
    "weapon_first_aid_kit",
    "weapon_pain_pills",
    "weapon_adrenaline",
    "weapon_defibrillator",
    "weapon_ammo_pack",
    "weapon_upgradepack_incendiary",
    "weapon_upgradepack_explosive",
    // 投掷与爆炸物
    "weapon_molotov",
    "weapon_pipe_bomb",
    "weapon_vomitjar",
    "weapon_fireworkcrate",
    "weapon_gascan",
    "weapon_oxygentank",
    "weapon_propanetank",
    // 可搬运物品
    "weapon_cola_bottles",
    "weapon_gnome",
    // 感染者攻击
    "weapon_smoker_claw",
    "weapon_boomer_claw",
    "weapon_hunter_claw",
    "weapon_spitter_claw",
    "weapon_jockey_claw",
    "weapon_charger_claw",
    "weapon_tank_claw",
];

fn item_order(key: &str) -> usize {
    ITEM_ORDER
        .iter()
        .position(|k| *k == key)
        .unwrap_or(ITEM_ORDER.len())
}

/// WEAPON_NAMES 没覆盖到的物品（近战脚本按 `melee/<名>` 作 key，另有部分搬运物 / 感染者）。
const EXTRA_NAMES: &[(&str, &str)] = &[
    ("melee/baseball_bat", "棒球棍"),
    ("melee/cricket_bat", "板球棒"),
    ("melee/crowbar", "撬棍"),
    ("melee/electric_guitar", "电吉他"),
    ("melee/fireaxe", "消防斧"),
    ("melee/frying_pan", "平底锅"),
    ("melee/golfclub", "高尔夫球杆"),
    ("melee/katana", "武士刀"),
    ("melee/knife", "小刀"),
    ("melee/machete", "砍刀"),
    ("melee/tonfa", "警棍"),
    ("melee/pitchfork", "草叉"),
    ("melee/shovel", "铁铲"),
    ("weapon_gascan", "汽油桶"),
    ("weapon_oxygentank", "氧气罐"),
    ("weapon_propanetank", "丙烷罐"),
    ("weapon_fireworkcrate", "烟花箱"),
    ("weapon_boomer_claw", "呕吐者爪击"),
    ("weapon_charger_claw", "冲锋者爪击"),
    ("weapon_hunter_claw", "猎手爪击"),
    ("weapon_jockey_claw", "骑师爪击"),
    ("weapon_smoker_claw", "烟鬼爪击"),
    ("weapon_spitter_claw", "酸液者爪击"),
    ("weapon_tank_claw", "坦克重拳"),
    ("weapon_melee", "近战武器（通用）"),
];

fn display_name(key: &str, ws: &WeaponScript) -> String {
    if let Some((_, n)) = EXTRA_NAMES.iter().find(|(k, _)| *k == key) {
        return (*n).to_string();
    }
    if let Some((_, n)) = weapons::WEAPON_NAMES.iter().find(|(k, _)| *k == key) {
        return (*n).to_string();
    }
    let pn = ws.print_name();
    if !pn.is_empty() {
        return pn;
    }
    key.to_string()
}

fn clean_print_name(ws: &WeaponScript) -> String {
    let raw = ws
        .field("printname")
        .or_else(|| ws.field("displayname"))
        .unwrap_or("")
        .trim()
        .trim_matches('_')
        .trim()
        .to_string();
    raw
}

/// 感染者攻击脚本的 printname 都是 "Claws"，列表与详情里改显示特感原始英文名
/// （weapon_jockey_claw → Jockey、weapon_tank_claw → Tank）。
fn claw_en_name(key: &str) -> String {
    let Some(rest) = key
        .strip_prefix("weapon_")
        .and_then(|s| s.strip_suffix("_claw"))
    else {
        return String::new();
    };
    let mut chars = rest.chars();
    match chars.next() {
        Some(c) => c.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

fn category_of(ws: &WeaponScript, path: &str) -> &'static str {
    if path.starts_with("scripts/melee/") {
        return "melee";
    }
    match ws.field("weapontype").unwrap_or("").to_ascii_lowercase().as_str() {
        "rifle" | "smg" | "shotgun" | "sniper_rifle" | "pistol" | "grenade_launcher" => "gun",
        "chainsaw" | "melee" => "melee",
        "healing" | "upgradepack" => "heal",
        "grenade" => "throw",
        "carried_prop" => "prop",
        "claw" => "claw",
        _ => "other",
    }
}

fn num_field(ws: &WeaponScript, key: &str) -> Option<f32> {
    ws.field(key)
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
}

fn fmt_num(v: f32) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if (r - r.round()).abs() < 0.0005 {
        format!("{}", r.round() as i64)
    } else {
        format!("{r}")
    }
}

fn summary_tags(ws: &WeaponScript, cat: &str) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    match cat {
        "gun" | "melee" => {
            if let Some(d) = num_field(ws, "damage") {
                if d > 0.0 {
                    tags.push(format!("伤害 {}", fmt_num(d)));
                }
            }
        }
        "heal" | "throw" => {
            tags.push("单次使用".to_string());
        }
        _ => return tags,
    }
    match cat {
        "gun" => {
            if let Some(clip) = num_field(ws, "clip_size") {
                if clip > 0.0 {
                    tags.push(format!("弹匣 {}", fmt_num(clip)));
                }
            }
            if let Some(ct) = num_field(ws, "cycletime") {
                if ct > 0.0 {
                    tags.push(format!("{}s/发", fmt_num(ct)));
                }
            }
        }
        "melee" => {
            if let Some(rd) = num_field(ws, "refire_delay") {
                if rd > 0.0 {
                    tags.push(format!("{}s/挥", fmt_num(rd)));
                }
            }
        }
        _ => {}
    }
    tags
}

/* ------------------------------------------------------------------ */
/* 载入官方脚本与事件表                                                */
/* ------------------------------------------------------------------ */

fn is_item_script(path: &str, stem: &str) -> bool {
    (path.starts_with("scripts/weapon_") && path.ends_with(".txt") && stem != "weapon_manifest")
        || (path.starts_with("scripts/melee/") && path.ends_with(".txt") && stem != "melee_manifest")
}

fn is_sound_script(path: &str) -> bool {
    path.starts_with("scripts/game_sounds") && path.ends_with(".txt") && path != "scripts/game_sounds_manifest.txt"
}

fn item_key_of(path: &str) -> Option<String> {
    let rest = path.strip_prefix("scripts/")?;
    let rest = rest.strip_suffix(".txt")?;
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

fn apply_sound_text(
    events: &mut HashMap<String, SoundEvent>,
    file_events: &mut HashMap<String, Vec<String>>,
    event_file: &mut HashMap<String, String>,
    fname: &str,
    text: &str,
) {
    let parsed = weapons::parse_sound_events(text);
    if parsed.is_empty() {
        return;
    }
    if let Some(old) = file_events.get(fname) {
        for name in old {
            events.remove(name);
            event_file.remove(name);
        }
    }
    let mut names = Vec::with_capacity(parsed.len());
    for ev in parsed {
        let key = ev.name.to_ascii_lowercase();
        names.push(key.clone());
        events.insert(key.clone(), ev);
        event_file.insert(key, fname.to_string());
    }
    file_events.insert(fname.to_string(), names);
}

fn loose_bases(root: &Path, root_name: &str) -> Vec<PathBuf> {
    let base = root.join(root_name);
    let mut v = vec![base.clone()];
    if root_name != "left4dead2" {
        v.push(base.join("left4dead2"));
    }
    v
}

fn collect_vpk(
    vpk: &VpkArchive,
    vpk_path: &Path,
    items: &mut HashMap<String, WeaponScript>,
    events: &mut HashMap<String, SoundEvent>,
    file_events: &mut HashMap<String, Vec<String>>,
    event_file: &mut HashMap<String, String>,
    file_source: &mut HashMap<String, Option<String>>,
) {
    for e in &vpk.entries {
        let p = crate::qc::normalize(&e.path);
        let is_item = (p.starts_with("scripts/weapon_") || p.starts_with("scripts/melee/")) && p.ends_with(".txt");
        let is_snd = is_sound_script(&p);
        if !is_item && !is_snd {
            continue;
        }
        if e.preload.len() + e.length as usize > MAX_SCRIPT {
            continue;
        }
        let Ok(data) = vpk.read_entry(e) else { continue };
        let text = vpk::decode_text(&data);
        if is_item {
            if let Some(ws) = weapons::parse_weapon_script(&p, &text) {
                if is_item_script(&p, &ws.stem) {
                    if let Some(key) = item_key_of(&p) {
                        items.insert(key, ws);
                        file_source.insert(p.clone(), Some(vpk_path.to_string_lossy().to_string()));
                    }
                }
            }
        } else {
            apply_sound_text(events, file_events, event_file, &p, &text);
            file_source.insert(p.clone(), Some(vpk_path.to_string_lossy().to_string()));
        }
    }
}

fn collect_loose_dir(
    dir: &Path,
    prefix: &str,
    items: &mut HashMap<String, WeaponScript>,
    events: &mut HashMap<String, SoundEvent>,
    file_events: &mut HashMap<String, Vec<String>>,
    event_file: &mut HashMap<String, String>,
    file_source: &mut HashMap<String, Option<String>>,
) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for ent in read.flatten() {
        let Ok(kind) = ent.file_type() else { continue };
        if !kind.is_file() {
            continue;
        }
        let fname = ent.file_name().to_string_lossy().to_ascii_lowercase();
        let p = format!("{prefix}{fname}");
        let is_item = (p.starts_with("scripts/weapon_") || p.starts_with("scripts/melee/")) && p.ends_with(".txt");
        let is_snd = is_sound_script(&p);
        if !is_item && !is_snd {
            continue;
        }
        let Ok(bytes) = std::fs::read(ent.path()) else { continue };
        if bytes.len() > MAX_SCRIPT {
            continue;
        }
        let text = vpk::decode_text(&bytes);
        if is_item {
            if let Some(ws) = weapons::parse_weapon_script(&p, &text) {
                if is_item_script(&p, &ws.stem) {
                    if let Some(key) = item_key_of(&p) {
                        items.insert(key, ws);
                        // 散装文件优先级高于 VPK，来源标成 None（不在 VPK 内）
                        file_source.insert(p.clone(), None);
                    }
                }
            }
        } else {
            apply_sound_text(events, file_events, event_file, &p, &text);
            file_source.insert(p.clone(), None);
        }
    }
}

fn load_lib() -> Lib {
    let mut out = Lib::default();
    let dir = vanilla::get().game_dir.clone();
    if dir.is_empty() {
        return out;
    }
    out.game_dir = Some(dir.clone());
    let root = PathBuf::from(&dir);

    let mut items: HashMap<String, WeaponScript> = HashMap::new();
    let mut events: HashMap<String, SoundEvent> = HashMap::new();
    let mut file_events: HashMap<String, Vec<String>> = HashMap::new();
    let mut event_file: HashMap<String, String> = HashMap::new();
    let mut file_source: HashMap<String, Option<String>> = HashMap::new();

    for name in vanilla::PAKS {
        let pak = root.join(name).join("pak01_dir.vpk");
        if let Ok(vpk) = VpkArchive::open(&pak) {
            collect_vpk(
                &vpk,
                &pak,
                &mut items,
                &mut events,
                &mut file_events,
                &mut event_file,
                &mut file_source,
            );
        }
        for base in loose_bases(&root, name) {
            let scripts = base.join("scripts");
            collect_loose_dir(
                &scripts,
                "scripts/",
                &mut items,
                &mut events,
                &mut file_events,
                &mut event_file,
                &mut file_source,
            );
            collect_loose_dir(
                &scripts.join("melee"),
                "scripts/melee/",
                &mut items,
                &mut events,
                &mut file_events,
                &mut event_file,
                &mut file_source,
            );
        }
    }

    let mut list: Vec<LibItem> = items
        .into_iter()
        .map(|(key, ws)| {
            let category = category_of(&ws, &ws.path);
            let name = display_name(&key, &ws);
            let print_name = if category == "claw" {
                claw_en_name(&key)
            } else {
                clean_print_name(&ws)
            };
            let tags = summary_tags(&ws, category);
            LibItem {
                ws,
                key,
                category,
                name,
                print_name,
                tags,
            }
        })
        .collect();
    list.sort_by(|a, b| {
        category_rank(a.category)
            .cmp(&category_rank(b.category))
            .then_with(|| item_order(&a.key).cmp(&item_order(&b.key)))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.key.cmp(&b.key))
    });

    out.items = list;
    out.events = events;
    out.event_file = event_file;
    out.file_source = file_source;
    out.waves = out
        .events
        .values()
        .flat_map(|ev| ev.waves.iter().cloned())
        .collect();
    out
}

/* ------------------------------------------------------------------ */
/* 对外：目录                                                          */
/* ------------------------------------------------------------------ */

pub fn catalog() -> ItemCatalog {
    let l = lib();
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for it in &l.items {
        *counts.entry(it.category).or_insert(0) += 1;
    }
    let categories = CATEGORIES
        .iter()
        .map(|(key, label)| ItemCategory {
            key: (*key).to_string(),
            label: (*label).to_string(),
            count: counts.get(key).copied().unwrap_or(0),
        })
        .filter(|c| c.count > 0)
        .collect();
    let items = l
        .items
        .iter()
        .map(|it| ItemSummary {
            key: it.key.clone(),
            name: it.name.clone(),
            print_name: it.print_name.clone(),
            script: it.ws.path.clone(),
            category: it.category.to_string(),
            category_label: category_label(it.category).to_string(),
            tags: it.tags.clone(),
        })
        .collect::<Vec<_>>();
    ItemCatalog {
        game_dir: l.game_dir.clone(),
        total: l.items.len(),
        categories,
        items,
    }
}

/* ------------------------------------------------------------------ */
/* 字段分组与说明                                                      */
/* ------------------------------------------------------------------ */

const FIELD_GROUPS: &[(&str, &str)] = &[
    ("combat", "核心数值"),
    ("ammo", "弹匣与弹药"),
    ("placement", "类型与槽位"),
    ("model", "模型与动画"),
    ("other", "其它参数"),
];

const GROUP_ORDER: &[&str] = &[
    "damage",
    "cycletime",
    "refire_delay",
    "reloadduration",
    "deployduration",
    "dualdeployduration",
    "bullets",
    "clip_size",
    "default_clip",
    "range",
    "rangemodifier",
    "penetration",
    "penetrationnumlayers",
    "penetrationpower",
    "penetrationmaxdistance",
    "characterpenetrationmaxdistance",
    "spreadpershot",
    "maxspread",
    "spreaddecay",
    "minduckingspread",
    "minstandingspread",
    "mininairspread",
    "maxmovementspread",
    "verticalpunch",
    "maxplayerspeed",
    "weaponarmorratio",
    "damage_flags",
    "weapon_idle_time",
    "rumble_effect",
    "tier",
    "weaponprice",
    "weight",
    "weapontype",
    "primary_ammo",
    "secondary_ammo",
    "bucket",
    "bucket_position",
    "loadoutslots",
    "item_flags",
    "item_flag_noammopickups",
    "team",
    "responserulesname",
    "printname",
    "displayname",
    "displaynameallcaps",
    "viewmodel",
    "playermodel",
    "worldmodel",
    "addonmodel",
    "anim_prefix",
    "playeranimationextension",
    "activity_idle",
    "activity_attackprimary",
    "activity_attacksecondary",
];

fn key_order(key: &str) -> usize {
    GROUP_ORDER
        .iter()
        .position(|k| *k == key)
        .unwrap_or(GROUP_ORDER.len())
}

fn field_group(key: &str) -> &'static str {
    if key.starts_with("activity_") || key.contains("model") || key.starts_with("addon_") || key.starts_with("anim") {
        return "model";
    }
    if matches!(key, "clip_size" | "default_clip" | "primary_ammo" | "secondary_ammo" | "loadoutslots") {
        return "ammo";
    }
    if matches!(
        key,
        "weapontype"
            | "tier"
            | "bucket"
            | "bucket_position"
            | "weaponprice"
            | "weight"
            | "item_flags"
            | "item_flag_noammopickups"
            | "team"
            | "responserulesname"
            | "printname"
            | "displayname"
            | "displaynameallcaps"
            | "anim_prefix"
            | "playeranimationextension"
            | "canequipwithshield"
            | "builtrighthanded"
            | "crosshairmindistance"
            | "crosshairdeltadistance"
            | "muzzleflashscale"
            | "muzzleflasheffect_1stperson"
            | "muzzleflasheffect_3rdperson"
            | "ejectbrasseffect"
            | "rumble"
            | "musicdynamicspeed"
            | "newinl4d2"
            | "csweapon"
            | "weapon_idle_time"
            | "player_anim_event"
    ) {
        return "placement";
    }
    if matches!(
        key,
        "damage"
            | "cycletime"
            | "refire_delay"
            | "reloadduration"
            | "deployduration"
            | "dualdeployduration"
            | "bullets"
            | "range"
            | "rangemodifier"
            | "penetration"
            | "penetrationnumlayers"
            | "penetrationpower"
            | "penetrationmaxdistance"
            | "characterpenetrationmaxdistance"
            | "spreadpershot"
            | "maxspread"
            | "spreaddecay"
            | "minduckingspread"
            | "minstandingspread"
            | "mininairspread"
            | "maxmovementspread"
            | "verticalpunch"
            | "maxplayerspeed"
            | "weaponarmorratio"
            | "damage_flags"
            | "rumble_effect"
            | "gainrange"
            | "pelletscatterpitch"
            | "pelletscatteryaw"
            | "maxautoaimdeflection1"
            | "maxautoaimdeflection2"
            | "maxautoaimrange1"
            | "maxautoaimrange2"
            | "weaponautoaimscale"
    ) {
        return "combat";
    }
    "other"
}

const EXTRA_FIELD_LABELS: &[(&str, &str)] = &[
    ("refire_delay", "挥击间隔（秒）"),
    ("damage_flags", "伤害类型标记"),
    ("rumble_effect", "震动效果编号"),
    ("weapon_idle_time", "多久进入闲置（秒）"),
    ("player_anim_event", "触发玩家动画事件"),
    ("addonmodel", "附加模型"),
    ("addon_offset", "附加偏移"),
    ("addon_angles", "附加角度"),
    ("item_flag_noammopickups", "不可弹药补给"),
    ("newinl4d2", "L4D2 新增"),
    ("csweapon", "CS 武器标记"),
    ("weaponautoaimscale", "自动瞄准缩放"),
    ("muzzleflashstyle", "枪口火光样式"),
    ("penetration", "穿透"),
    ("melee_miss", "挥空音效事件"),
    ("melee_hit", "命中血肉音效事件"),
    ("melee_hit_world", "命中场景音效事件"),
    ("primaryattacks", "攻击连段"),
    ("secondaryattacks", "重击连段"),
    ("hull_min", "碰撞盒最小"),
    ("hull_max", "碰撞盒最大"),
];

fn field_label(key_lower: &str) -> String {
    if let Some((_, l)) = EXTRA_FIELD_LABELS.iter().find(|(k, _)| *k == key_lower) {
        return (*l).to_string();
    }
    if let Some(rest) = key_lower.strip_prefix("activity_") {
        return format!("动画：{rest}");
    }
    let l = weapons::field_label(key_lower);
    if l == key_lower {
        key_lower.to_string()
    } else {
        l
    }
}

const FIELD_HINTS: &[(&str, &str)] = &[
    ("cycletime", "两发之间的最短间隔（秒），射速 = 60 ÷ 该值；脚本删掉此行时由开火动画时长决定射速"),
    ("refire_delay", "近战武器两次挥击之间的间隔（秒）"),
    ("reloadduration", "霰弹枪 / 榴弹逐发装填一发的耗时（秒）；-1 表示无此机制"),
    ("clip_size", "弹匣容量；-1 表示不是弹匣装填的消耗品（急救包、投掷物等）"),
    ("bullets", "每次开火打出的弹丸数（霰弹枪 > 1）"),
    ("damage", "单发基础伤害，实际伤害还受距离衰减、命中部位、穿透影响"),
    ("range", "最大有效射程（游戏单位，约 1 单位 = 1 英寸）"),
    ("rangemodifier", "距离衰减系数，越小随距离衰减越快"),
    ("tier", "武器等级：0 = 初始物资，1 = 一阶，2 = 二阶"),
    ("damage_flags", "伤害类型位标记：4 切割、8 燃烧、128 钝击……"),
    ("primary_ammo", "主弹药类型，决定吃哪种弹药补给"),
    ("responserulesname", "角色语音响应规则前缀（捡到 / 看到 / 换弹时的台词）"),
    ("viewmodel", "第一人称视角模型"),
    ("playermodel", "地面模型（掉落物、队友手持）"),
    ("maxplayerspeed", "手持该物品时的移动速度上限"),
    ("weapontype", "武器类型，决定引擎走哪套射击 / 使用逻辑"),
];

fn field_hint(key_lower: &str) -> Option<String> {
    FIELD_HINTS
        .iter()
        .find(|(k, _)| *k == key_lower)
        .map(|(_, h)| (*h).to_string())
}

fn build_groups(ws: &WeaponScript) -> Vec<ItemFieldGroup> {
    let mut buckets: HashMap<&'static str, Vec<(usize, String, ItemField)>> = HashMap::new();
    for (kl, value) in &ws.fields {
        let g = field_group(kl);
        let orig = ws.keys.get(kl).cloned().unwrap_or_else(|| kl.clone());
        let field = ItemField {
            key: orig.clone(),
            label: field_label(kl),
            value: value.clone(),
            hint: field_hint(kl),
        };
        buckets
            .entry(g)
            .or_default()
            .push((key_order(kl), orig.to_ascii_lowercase(), field));
    }
    let mut out = Vec::new();
    for (gkey, glabel) in FIELD_GROUPS {
        if let Some(mut list) = buckets.remove(gkey) {
            list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            out.push(ItemFieldGroup {
                key: (*gkey).to_string(),
                label: (*glabel).to_string(),
                fields: list.into_iter().map(|(_, _, f)| f).collect(),
            });
        }
    }
    out
}

/* ------------------------------------------------------------------ */
/* 关联声音                                                            */
/* ------------------------------------------------------------------ */

fn role_rank(role: &str) -> u8 {
    match role {
        "fire" => 0,
        "reload" => 1,
        "miss" => 2,
        "hit" => 3,
        "deploy" => 4,
        "zoom" => 5,
        _ => 6,
    }
}

/// 已知「脚本里的事件前缀」和音效事件前缀对不上的别名（事件族前缀 → 候选前缀）。
const PREFIX_ALIASES: &[(&str, &[&str])] = &[
    ("vomitjar", &["cedajar"]),
];

/// 等宽小写比较无关的「通用事件前缀」：这类前缀属于引擎全局事件表（几千条），
/// 不是某个物品自己的音效族，不能拿来补齐。
const GENERIC_PREFIXES: &[&str] = &[
    "player", "default", "ambient", "common", "ui", "physics", "weapon", "basecombatweapon", "basecombatcharacter",
    "npc", "infected", "world", "items", "doors", "door",
];

/// 额外的事件族前缀：响应规则名、脚本名去掉 `weapon_`、SoundData 事件前缀。
/// `build_sounds` 已经按「开火事件前缀」加过一族，这里补齐没有开火事件的物品 / 近战。
/// 感染者爪击（claw）脚本的 SoundData 只挂了共享占位事件 `Player.StopItem`，不补事件族。
fn extra_family_prefixes(ws: &WeaponScript) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if ws.field("weapontype").unwrap_or("").eq_ignore_ascii_case("claw") {
        return out;
    }
    let mut push = |raw: &str| {
        let s = raw.trim().trim_matches('_').to_ascii_lowercase();
        if s.len() >= 3 && !GENERIC_PREFIXES.contains(&s.as_str()) && !out.contains(&s) {
            out.push(s);
        }
    };
    if let Some(rr) = ws.field("responserulesname") {
        push(rr);
        for (alias, targets) in PREFIX_ALIASES {
            if rr.eq_ignore_ascii_case(alias) {
                for t in *targets {
                    push(t);
                }
            }
        }
    }
    if let Some(rest) = ws.stem.strip_prefix("weapon_") {
        push(rest);
    }
    // 近战脚本在 scripts/melee/<name>.txt，物理撞击事件按武器名命名（如 Fireaxe.ImpactHard）
    if ws.path.starts_with("scripts/melee/") {
        push(&ws.stem);
    }
    for (_, ev) in &ws.sound_data {
        if let Some((p, _)) = ev.rsplit_once('.') {
            push(p);
        }
    }
    out
}

fn add_extra_family(
    sounds: &mut Vec<WeaponSound>,
    ws: &WeaponScript,
    events: &HashMap<String, SoundEvent>,
    waves: &HashSet<String>,
) {
    let mut seen: HashSet<String> = sounds.iter().map(|s| s.event.to_ascii_lowercase()).collect();
    for prefix in extra_family_prefixes(ws) {
        let needle = format!("{prefix}.");
        let mut family: Vec<&SoundEvent> = events
            .iter()
            .filter(|(k, _)| k.starts_with(&needle))
            .map(|(_, v)| v)
            .collect();
        family.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        let mut added = 0usize;
        for ev in family {
            if added >= 40 {
                break;
            }
            let low = ev.name.to_ascii_lowercase();
            // 肾上腺素共用 PainPills.Use 占位使用音，但 PainPills.Deploy 是药瓶的切枪声，不属于肾上腺素
            if ws.stem == "weapon_adrenaline" && low == "painpills.deploy" {
                continue;
            }
            if !seen.insert(low.clone()) {
                continue;
            }
            let suffix = ev.name.rsplit('.').next().unwrap_or(&ev.name).to_ascii_lowercase();
            let (role, order, label) = classify_extra(&suffix);
            let label = if label.is_empty() { suffix.clone() } else { label.to_string() };
            let ws_list: Vec<weapons::SoundWave> = ev
                .waves
                .iter()
                .map(|p| weapons::SoundWave {
                    path: p.clone(),
                    source: if waves.contains(p) { "vanilla" } else { "missing" }.to_string(),
                })
                .collect();
            sounds.push(WeaponSound {
                event: ev.name.clone(),
                key: String::new(),
                label,
                role: role.to_string(),
                order,
                source: "vanilla".to_string(),
                missing: false,
                waves: ws_list,
            });
            added += 1;
        }
    }
}

/// 感染者爪击脚本的 SoundData 只挂了共享占位事件（Player.StopItem / Default.Reload，
/// 两者都指向 null.wav），真实爪击声由引擎按攻击结果直接播放。这里把对应的官方事件补进详情。
fn add_claw_sounds(
    item: &LibItem,
    events: &HashMap<String, SoundEvent>,
    waves: &HashSet<String>,
    sounds: &mut Vec<WeaponSound>,
) {
    // (事件名, 角色, 组内顺序, 中文标签)
    const COMMON: &[(&str, &str, u8, &str)] = &[
        ("PlayerZombie.AttackMiss", "miss", 0, "爪击挥空"),
        ("PlayerZombie.AttackHit", "hit", 0, "爪击命中"),
        ("Claw.Swing", "miss", 1, "挥空（通用）"),
        ("Claw.Hit", "hit", 1, "命中（抓挠）"),
        ("Claw.HitFlesh", "hit", 2, "命中血肉"),
    ];
    const TANK: &[(&str, &str, u8, &str)] = &[
        ("HulkZombie.Punch", "hit", 0, "重拳命中"),
        ("HulkZombie.PunchIncap", "hit", 1, "击倒重击"),
        ("HulkZombie.Attack", "other", 30, "攻击吼叫"),
    ];
    const SPECIAL: &[(&str, &[(&str, &str, u8, &str)])] = &[
        (
            "weapon_smoker_claw",
            &[
                ("SmokerZombie.TongueAttack", "other", 30, "舌击发射"),
                ("SmokerZombie.Attack", "other", 31, "攻击吼叫"),
            ],
        ),
        (
            "weapon_hunter_claw",
            &[
                ("HunterZombie.Lunge", "other", 30, "扑击"),
                ("HunterZombie.Pounce.Hit", "other", 31, "扑击命中"),
                ("HunterZombie.Pounce.shred", "other", 32, "扑击撕扯"),
            ],
        ),
        (
            "weapon_jockey_claw",
            &[("JockeyZombie.Ride", "other", 30, "骑乘撕咬")],
        ),
        (
            "weapon_spitter_claw",
            &[("SpitterZombie.Spit", "other", 30, "喷吐酸液")],
        ),
        (
            "weapon_charger_claw",
            &[
                ("ChargerZombie.Melee", "other", 30, "近战吼叫"),
                ("ChargerZombie.Smash", "other", 31, "重拳猛击"),
                ("ChargerZombie.HitPerson", "other", 32, "撞击命中"),
            ],
        ),
    ];

    let mut list: Vec<(&str, &str, u8, &str)> = Vec::new();
    if item.key == "weapon_tank_claw" {
        list.extend_from_slice(TANK);
    } else {
        list.extend_from_slice(COMMON);
        if let Some((_, extra)) = SPECIAL.iter().find(|(k, _)| *k == item.key) {
            list.extend_from_slice(extra);
        }
    }

    let mut seen: HashSet<String> = sounds.iter().map(|s| s.event.to_ascii_lowercase()).collect();
    for (name, role, order, label) in list {
        let low = name.to_ascii_lowercase();
        if !seen.insert(low.clone()) {
            continue;
        }
        let Some(ev) = events.get(&low) else { continue };
        let ws_list: Vec<weapons::SoundWave> = ev
            .waves
            .iter()
            .map(|p| weapons::SoundWave {
                path: p.clone(),
                source: if waves.contains(p) { "vanilla" } else { "missing" }.to_string(),
            })
            .collect();
        sounds.push(WeaponSound {
            event: ev.name.clone(),
            key: String::new(),
            label: label.to_string(),
            role: role.to_string(),
            order,
            source: "vanilla".to_string(),
            missing: false,
            waves: ws_list,
        });
    }
}

/// 急救包 / 弹药包 / 弹药升级包的脚本 SoundData 为空，也没有同名事件族；
/// 游戏里由引擎直接播放 Player.BandagingWounds / Player.AmmoPackUse / Player.AwardUpgrade。
/// 补出这些真实官方事件，既能试听，也能在「官方原版数据」里带出定义文件。
fn add_heal_sounds(
    item: &LibItem,
    events: &HashMap<String, SoundEvent>,
    waves: &HashSet<String>,
    sounds: &mut Vec<WeaponSound>,
) {
    const ITEM_EVENTS: &[(&str, &str, &str)] = &[
        ("weapon_first_aid_kit", "Player.BandagingWounds", "包扎伤口"),
        ("weapon_ammo_pack", "Player.AmmoPackUse", "补充弹药"),
        ("weapon_upgradepack_incendiary", "Player.AwardUpgrade", "弹药升级提示音"),
        ("weapon_upgradepack_explosive", "Player.AwardUpgrade", "弹药升级提示音"),
    ];
    let Some((_, name, label)) = ITEM_EVENTS.iter().find(|(k, _, _)| *k == item.key) else {
        return;
    };
    let low = name.to_ascii_lowercase();
    if sounds.iter().any(|s| s.event.to_ascii_lowercase() == low) {
        return;
    }
    let Some(ev) = events.get(&low) else { return };
    let ws_list: Vec<weapons::SoundWave> = ev
        .waves
        .iter()
        .map(|p| weapons::SoundWave {
            path: p.clone(),
            source: if waves.contains(p) { "vanilla" } else { "missing" }.to_string(),
        })
        .collect();
    sounds.push(WeaponSound {
        event: ev.name.clone(),
        key: String::new(),
        label: label.to_string(),
        role: "use".to_string(),
        order: 0,
        source: "vanilla".to_string(),
        missing: false,
        waves: ws_list,
    });
}

/// 与 weapons.rs 的 classify 同一张表，但只用于额外补齐的事件（按后缀认角色 / 标签）。
fn classify_extra(suffix: &str) -> (&'static str, u8, &'static str) {
    match suffix {
        "fire" | "single" | "single_shot" => ("fire", 0, "开火"),
        "impactflesh" | "hit" | "hitbody" => ("hit", 0, "命中血肉"),
        "impactworld" | "hitworld" | "hitwall" => ("hit", 1, "命中场景"),
        "hithead" => ("hit", 2, "命中头部"),
        "hitlimb" => ("hit", 3, "命中四肢"),
        "miss" => ("miss", 0, "挥空"),
        "deploy" | "ready" => ("deploy", 0, "切枪"),
        "use" => ("other", 0, "使用"),
        "usestart" => ("other", 1, "开始使用（充电）"),
        "idleloop" | "idle" | "loop" => ("other", 2, "循环 / 待机"),
        "throw" => ("fire", 3, "投掷"),
        "timerbeep" => ("other", 4, "定时器滴答"),
        "bounce" => ("other", 5, "弹跳"),
        "explode" => ("other", 6, "爆炸"),
        "start" => ("other", 7, "启动"),
        "stop" => ("other", 8, "停止"),
        "die" => ("other", 9, "熄火"),
        "fullthrottle" => ("other", 10, "全速锯切"),
        "gore" => ("other", 11, "锯切血肉"),
        "capoff" => ("other", 12, "拔掉针帽"),
        "needleopen" => ("other", 13, "拔出针头"),
        "needlein" => ("other", 14, "注射"),
        "helpinghandextend" | "helpinghandretract" | "itempickupextend" | "itempickupretract" => {
            ("other", 20, "拾取 / 递出")
        }
        "impacthard" => ("other", 15, "掉落碰撞（硬物）"),
        "impactsoft" => ("other", 16, "掉落碰撞（软物）"),
        "drydebris" => ("other", 17, "爆炸尘土碎屑"),
        "wetdebris" => ("other", 18, "爆炸血肉碎屑"),
        _ => ("other", 30, ""),
    }
}

/// 按物品类别修正动作措辞：非枪械不用「切枪」，医疗 / 投掷 / 可搬运物品的使用音独立成「使用」组。
fn apply_item_labels(item: &LibItem, sounds: &mut [WeaponSound]) {
    let cat = item.category;
    for s in sounds.iter_mut() {
        let low = s.event.to_ascii_lowercase();
        let suffix = low.rsplit('.').next().unwrap_or(&low);
        if s.role == "deploy" && cat != "gun" {
            s.label = if cat == "melee" { "拔出" } else { "取出" }.to_string();
        }
        if matches!(cat, "heal" | "throw" | "prop")
            && (suffix == "use" || suffix == "usestart" || suffix == "useend" || s.key == "single_shot")
        {
            s.role = "use".to_string();
            s.order = if suffix == "usestart" { 1 } else { 0 };
            s.label = match (item.key.as_str(), suffix) {
                ("weapon_defibrillator", "use") => "电击除颤",
                ("weapon_defibrillator", "usestart") => "开始充电",
                ("weapon_pain_pills", "use") => "服药",
                ("weapon_adrenaline", "use") => "注射",
                _ => "使用",
            }
            .to_string();
        }
        if item.key == "weapon_adrenaline" && suffix == "needlein" {
            s.label = "针头刺入".to_string();
        }
        if cat == "claw" {
            if s.key == "single_shot" {
                s.label = "共享占位事件".to_string();
                s.role = "other".to_string();
            } else if s.key == "reload" {
                s.label = "通用占位事件".to_string();
                s.role = "other".to_string();
            }
        }
    }
}

fn sort_sounds(sounds: &mut [WeaponSound]) {
    sounds.sort_by(|a, b| {
        role_rank(&a.role)
            .cmp(&role_rank(&b.role))
            .then_with(|| a.order.cmp(&b.order))
            .then_with(|| a.event.to_ascii_lowercase().cmp(&b.event.to_ascii_lowercase()))
    });
}

/* ------------------------------------------------------------------ */
/* 对外：详情                                                          */
/* ------------------------------------------------------------------ */

fn cycle_info(item: &LibItem, fire_cycle: &Option<FireCycle>, sounds: &[WeaponSound]) -> (Option<f32>, String) {
    let round3 = |v: f32| (v * 1000.0).round() / 1000.0;
    match item.category {
        "gun" => {
            let ct = num_field(&item.ws, "cycletime").filter(|v| *v > 0.0);
            let extra = fire_cycle.as_ref().and_then(|f| f.interval).filter(|v| *v > 0.0);
            let sec = match (ct, extra) {
                (Some(a), Some(b)) => a.max(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => 0.0,
            };
            if sec > 0.0 {
                return (Some(round3(sec.clamp(0.03, 30.0))), "gun".to_string());
            }
            (None, "gun".to_string())
        }
        // 近战按 refire_delay 连挥；没有该字段的（电锯：chainsaw，靠 CycleTime / 油量循环锯切）不按连挥处理
        "melee" => match num_field(&item.ws, "refire_delay").filter(|v| *v > 0.0) {
            Some(rd) => (Some(round3(rd)), "melee".to_string()),
            None => (None, "other".to_string()),
        },
        // 医疗 / 投掷物：脚本里的 CycleTime 不是射速（例如肾上腺素 1.533 是使用动画时长），只按单次使用试听
        "heal" | "throw" => {
            if sounds.iter().any(|s| (s.role == "fire" || s.role == "use") && !s.missing) {
                (None, "item".to_string())
            } else {
                (None, "other".to_string())
            }
        }
        _ => (None, "other".to_string()),
    }
}

pub fn detail(key: &str) -> AppResult<ItemDetail> {
    let l = lib();
    let item = l
        .items
        .iter()
        .find(|it| it.key == key)
        .ok_or_else(|| AppError::other(format!("没找到物品脚本 {key}（游戏目录未配置或脚本不存在）")))?;

    let empty: HashSet<String> = HashSet::new();
    let mut sounds = weapons::build_sounds(&item.ws, &l.events, &empty, &empty, &l.waves);
    if item.category == "claw" {
        // 爪击脚本的 single_shot = Player.StopItem 只是共享占位事件；build_sounds 会按 "Player"
        // 前缀把整个引擎 Player 事件族（几千条）都拉进来，这里只保留脚本 SoundData 本身写明的条目
        sounds.retain(|s| !s.key.is_empty());
        add_claw_sounds(item, &l.events, &l.waves, &mut sounds);
    } else {
        add_extra_family(&mut sounds, &item.ws, &l.events, &l.waves);
        if item.category == "heal" {
            add_heal_sounds(item, &l.events, &l.waves, &mut sounds);
        }
    }
    // 肾上腺素借用 PainPills.Use 作为使用音，但 PainPills.Deploy 是药瓶的切枪声，不属于肾上腺素
    if item.key == "weapon_adrenaline" {
        sounds.retain(|s| !s.event.eq_ignore_ascii_case("PainPills.Deploy"));
    }
    // 非枪械物品没有「开火」概念：SoundData 的 single_shot 改叫「使用」；
    // 投掷物的 * .Throw 事件（投掷动作音）改归「主声音」（fire）角色
    if matches!(item.category, "heal" | "throw" | "prop") {
        for s in sounds.iter_mut() {
            if s.role == "fire" && s.label == "开火" {
                s.label = "使用".to_string();
            }
        }
    }
    if item.category == "throw" {
        for s in sounds.iter_mut() {
            let is_throw = s
                .event
                .rsplit('.')
                .next()
                .map(|x| x.eq_ignore_ascii_case("throw"))
                .unwrap_or(false);
            if is_throw {
                s.role = "fire".to_string();
                s.label = "投掷".to_string();
                s.order = 1;
            }
        }
    }
    apply_item_labels(item, &mut sounds);
    sort_sounds(&mut sounds);

    // 只有枪械需要按第一人称模型的动画事件跟播拉栓 / 装填动作音（其他物品的 cycle 不是射速）
    let fire_cycle = if item.category == "gun" {
        let empty_entries: HashMap<String, &VpkEntry> = HashMap::new();
        let (next, fc) = weapons::attach_fire_cycle(
            &item.ws,
            &l.events,
            &empty_entries,
            None,
            &empty,
            &empty,
            &l.waves,
            sounds,
        );
        sounds = next;
        sort_sounds(&mut sounds);
        fc
    } else {
        None
    };

    let (cycle_sec, cycle_kind) = cycle_info(item, &fire_cycle, &sounds);

    // 官方原版数据不止一份物品脚本：关联声音事件实际定义在哪些 game_sounds*.txt 也要列出，
    // 并附上所在 VPK，供前端点开直接定位到对应条目。
    let mut source_paths: BTreeSet<String> = BTreeSet::new();
    source_paths.insert(item.ws.path.clone());
    for s in &sounds {
        if let Some(f) = l.event_file.get(&s.event.to_ascii_lowercase()) {
            source_paths.insert(f.clone());
        }
    }
    if let Some(fc) = &fire_cycle {
        for a in &fc.actions {
            if let Some(f) = l.event_file.get(&a.event.to_ascii_lowercase()) {
                source_paths.insert(f.clone());
            }
        }
    }
    let source_files: Vec<ItemSourceFile> = source_paths
        .into_iter()
        .map(|path| {
            let vpk = l.file_source.get(&path).cloned().flatten();
            let entry = vpk.as_ref().map(|_| path.clone());
            ItemSourceFile { path, vpk, entry }
        })
        .collect();

    let mut notes: Vec<String> = Vec::new();
    match item.category {
        "melee" => {
            if num_field(&item.ws, "refire_delay").filter(|v| *v > 0.0).is_some() {
                notes.push("近战武器：refire_delay 是两次挥击的间隔，试听按它连挥；命中音效分血肉与场景两套。".to_string());
            } else {
                notes.push("该近战武器脚本没有 refire_delay（如电锯按 CycleTime 与油量连续锯切），不按挥击连发试听；可在下方逐条试听启动 / 循环 / 锯切音效。".to_string());
            }
            if sounds.iter().any(|s| s.event.to_ascii_lowercase().ends_with(".impacthard")) {
                notes.push("「掉落碰撞」类事件来自 surfaceproperties 的 impacthard：是武器模型掉落或撞到场景时的物理撞击声，不是挥击 / 攻击音效。".to_string());
            }
        }
        "heal" => {
            notes.push("医疗 / 辅助物品：脚本 clip_size 为 -1，不使用弹匣，也不按 CycleTime 连发；使用、取出等音效来自 SoundData 或响应规则同名事件族。".to_string());
            match item.key.as_str() {
                "weapon_first_aid_kit" => notes.push("急救包的 SoundData 与 FirstAidKit 事件族均为空；游戏里包扎音效由引擎直接播放 Player.BandagingWounds（上方已列出其定义文件），生还者使用急救包的台词语音另收录在「人物资源」里。".to_string()),
                "weapon_ammo_pack" => notes.push("弹药包的 SoundData 为空，游戏里由引擎直接播放 Player.AmmoPackUse。".to_string()),
                "weapon_upgradepack_incendiary" | "weapon_upgradepack_explosive" => notes.push("弹药升级包的 SoundData 为空，游戏里由引擎直接播放 Player.AwardUpgrade（获得弹药升级的提示音）。".to_string()),
                _ => {}
            }
        }
        "throw" => notes.push("投掷物 / 爆炸物：脚本 clip_size 为 -1，单次使用；投掷、爆炸、计时滴答等音效来自响应规则同名事件族。".to_string()),
        "prop" => notes.push("可搬运物品：多数没有独立音效脚本，摔落 / 撞击声由物理材质与通用事件决定。".to_string()),
        "claw" => notes.push("感染者攻击脚本（非玩家武器）：SoundData 里的 Player.StopItem / Default.Reload 只是指向 null.wav 的共享占位事件；实际挥空与命中爪击声由引擎直接播放 PlayerZombie.AttackMiss / AttackHit（坦克为重拳 HulkZombie.Punch），下方已补出对应官方事件与角色攻击音供试听。真实音效事件定义在上方列出的 game_sounds*.txt 中，而不在物品脚本里。".to_string()),
        _ => {}
    }
    if item.key == "weapon_pipe_bomb" {
        notes.push("DryDebris / WetDebris 是土制炸弹爆炸后的余波碎屑声：引擎按爆炸是否波及血肉选择尘土（dirt）或血肉（fleshy）版本，各 2 条随机 wave、约 4 秒。".to_string());
    }
    if item.key == "weapon_defibrillator" {
        notes.push("电击器：UseStart 是充电音，Use 是电击除颤音；点「充电 + 电击除颤」可按顺序连播。".to_string());
    }
    if let Some(fc) = &fire_cycle {
        if fc.auto_reload {
            if let Some(iv) = fc.interval {
                let actions: Vec<String> = fc.actions.iter().map(|a| format!("{}+{}s", a.event, a.at)).collect();
                notes.push(format!(
                    "单发装填：每发后自动装填，实际两发间隔取装填动画时长 {iv} 秒；连发时按 {:.2}/{:.2}… 等时间点跟播动作音效（{}）。",
                    fc.actions.first().map(|a| a.at).unwrap_or(0.0),
                    fc.actions.get(1).map(|a| a.at).unwrap_or(0.0),
                    actions.join("、")
                ));
            }
        } else if !fc.actions.is_empty() {
            let names: Vec<String> = fc.actions.iter().map(|a| format!("{}+{}s", a.event, a.at)).collect();
            notes.push(format!("每发开火后模型动画会触发动作音效：{}（连发时按时间点跟播）。", names.join("、")));
        }
    }
    if sounds.is_empty() {
        notes.push("脚本 SoundData 为空，官方音效事件表里也没有匹配到它的事件族（游戏里可能由代码直接播放通用音效）。".to_string());
    } else if sounds.iter().all(|s| s.missing) {
        notes.push("脚本引用了声音事件，但在官方游戏音效脚本里都找不到定义（可能是 Steam 创意工坊或更新新增的事件）。".to_string());
    }

    Ok(ItemDetail {
        key: item.key.clone(),
        name: item.name.clone(),
        print_name: item.print_name.clone(),
        script: item.ws.path.clone(),
        source_files,
        category: item.category.to_string(),
        category_label: category_label(item.category).to_string(),
        tags: item.tags.clone(),
        groups: build_groups(&item.ws),
        sounds,
        fire_cycle,
        cycle_sec,
        cycle_kind,
        notes,
    })
}

/* ------------------------------------------------------------------ */
/* 对外：试听音频                                                      */
/* ------------------------------------------------------------------ */

/// 读取官方原版音效文件，返回 `data:audio/...;base64,...`。
#[allow(dead_code)]
pub fn sound_url(path: &str) -> AppResult<String> {
    Ok(weapons::data_url(&sound_bytes(path)?))
}

/// 读取官方原版音效的原始字节。
pub fn sound_bytes(path: &str) -> AppResult<Vec<u8>> {
    let want = crate::qc::normalize(path.trim());
    if !want.starts_with("sound/")
        || want.contains("..")
        || !(want.ends_with(".wav") || want.ends_with(".mp3") || want.ends_with(".ogg"))
    {
        return Err(AppError::InvalidPath(path.to_string()));
    }
    if let Some(bytes) = weapons::read_official_wav(&want) {
        return Ok(bytes);
    }
    Err(AppError::other(format!("找不到原版音效 {want}（游戏目录里没有这个文件）")))
}

/* ------------------------------------------------------------------ */
/* 单测                                                                */
/* ------------------------------------------------------------------ */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_and_labels() {
        let text = r#"
WeaponData
{
    "Damage"    "33"
    "CycleTime" "0.0875"
    "clip_size" "50"
    "viewmodel" "models/v_models/v_rifle.mdl"
    "SomeCustomKey" "1"
    SoundData
    {
        "single_shot" "Rifle.Fire"
    }
}
"#;
        let ws = weapons::parse_weapon_script("scripts/weapon_rifle.txt", text).unwrap();
        let groups = build_groups(&ws);
        let names: Vec<&str> = groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(names, vec!["核心数值", "弹匣与弹药", "模型与动画", "其它参数"]);
        let combat = &groups[0];
        assert_eq!(combat.fields[0].key, "Damage");
        assert_eq!(combat.fields[0].label, "伤害");
        assert!(combat.fields[0].hint.is_some());
        assert_eq!(combat.fields[1].key, "CycleTime");
    }

    #[test]
    fn extras_prefixes() {
        let text = r#"
MeleeWeaponData
{
    "refire_delay" "0.8"
    "damage" "50"
    SoundData
    {
        "melee_miss" "Crowbar.Miss"
        "melee_hit" "Crowbar.ImpactFlesh"
    }
}
"#;
        let ws = weapons::parse_weapon_script("scripts/melee/crowbar.txt", text).unwrap();
        let prefixes = extra_family_prefixes(&ws);
        assert!(prefixes.contains(&"crowbar".to_string()));
    }

    #[test]
    fn claw_original_names() {
        assert_eq!(claw_en_name("weapon_jockey_claw"), "Jockey");
        assert_eq!(claw_en_name("weapon_tank_claw"), "Tank");
        assert_eq!(claw_en_name("weapon_smoker_claw"), "Smoker");
        assert_eq!(claw_en_name("weapon_rifle"), "");
    }
}
