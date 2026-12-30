//! 武器 MOD 解析：质检弹窗「武器」页签的数据来源。
//!
//! 一个武器 MOD 可能做两类事：
//! - 改 `scripts/weapon_*.txt`：伤害、射速、弹匣、散布等字段，和官方同名脚本逐项对比；
//! - 改声音：`SoundData` 指向的事件、`scripts/game_sounds_weapons*.txt` 里的事件定义、
//!   或直接换掉 `sound/weapons/...` 下的 `.wav`。
//!
//! 官方数据从游戏目录的 5 个 `pak01_dir.vpk` + 散装 `scripts/` 里读；MOD 里改过的字段
//! / 事件覆盖官方。射速（`CycleTime`）等关键数值要求「MOD 改了用 MOD 的，没改用原版的」，
//! 统一输出成 [`StatVal`]（带 `source` 标明取自哪边）。
//!
//! 试听的音频字节由 [`sound_data_url`] 按需读：MOD 里替换了同名文件就用 MOD 的，
//! 否则去官方 pak / 散装目录找原版。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::qc::resolve_inside;
use crate::kv::{self as keyvalues, KvObject, KvValue};
use crate::vpk::{self, Vpk as VpkArchive, VpkEntry};
use crate::vanilla;

/// 官方音效预览单文件上限：枪声 wav 一般几十 KB，留足余量。
const MAX_WAV: usize = 24 * 1024 * 1024;
/// 官方脚本读取上限（game_sounds_weapons.txt 约 65 KB）。
const MAX_SCRIPT: usize = 2 * 1024 * 1024;

/// 武器音效脚本（按官方 manifest 里 preload 的三个文件名）。
const SOUND_FILES: &[&str] = &[
    "scripts/game_sounds_weapons.txt",
    "scripts/game_sounds_weapons_dlc1.txt",
    "scripts/game_sounds_weapons_dlc2.txt",
];

/* ------------------------------------------------------------------ */
/* 输出结构（给前端 / 质检弹窗「武器」页签）                            */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WeaponReport {
    /// 这个 MOD 是不是武器 MOD（含武器脚本 / 武器音效脚本 / sound/weapons 下的音效）
    pub is_weapon: bool,
    /// 是否读到了官方游戏目录（读不到就只能列出 MOD 自己的脚本，没法对比）
    pub has_vanilla: bool,
    pub note: Option<String>,
    pub weapons: Vec<WeaponInfo>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WeaponInfo {
    /// `weapon_rifle`（文件名去掉 `.txt`，小写）
    pub key: String,
    /// 包内脚本路径，如 `scripts/weapon_rifle.txt`
    pub script: String,
    /// 中文武器名（常见官方武器内置对照，未知的退回 printname / key）
    pub name: String,
    /// 脚本里的 printname / DisplayName，原始英文名
    pub print_name: String,
    /// MOD 新增了官方没有的武器脚本
    pub custom: bool,
    /// 脚本有字段改动（含 SoundData 差异）
    pub script_changed: bool,
    /// 只替换了声音，没有改武器脚本
    pub sound_only: bool,
    pub changes: Vec<WeaponChange>,
    pub stats: WeaponStats,
    pub sounds: Vec<WeaponSound>,
    /// 射击循环（每发开火后要跟播的拉栓 / 装填音效、单发装填的真实间隔）；
    /// 从第一人称模型的动画事件里读，没有模型或模型没写这类事件时为 None
    pub fire_cycle: Option<FireCycle>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WeaponChange {
    /// 字段名（保留脚本里的原始大小写）
    pub key: String,
    /// 中文标签（没有映射就是原字段名）
    pub label: String,
    pub vanilla: Option<String>,
    pub current: Option<String>,
}

/// 关键数值 + 来源：`source` 为 `mod`（MOD 脚本改过，用 MOD 的值）或 `vanilla`
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StatVal {
    pub value: String,
    pub source: String,
    pub vanilla: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WeaponStats {
    pub damage: Option<StatVal>,
    pub cycle_time: Option<StatVal>,
    pub clip_size: Option<StatVal>,
    pub reload_duration: Option<StatVal>,
    pub bullets: Option<StatVal>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SoundWave {
    /// 规范化后的包内路径：`sound/weapons/...wav`
    pub path: String,
    /// `mod`（MOD 里替换了同名文件）/ `vanilla`（原版自带）/ `missing`（两边都没有）
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WeaponSound {
    pub event: String,
    /// SoundData 里的键名（如 `single_shot`）；由事件前缀补出来的换弹/切枪等事件为空
    pub key: String,
    pub label: String,
    /// `fire` / `reload` / `deploy` / `zoom` / `other`
    pub role: String,
    /// 换弹类事件内的先后顺序（数字越小越先）
    pub order: u8,
    /// `mod`（事件被改过或含 MOD 替换的音效）/ `vanilla` / `missing`（事件表里找不到）
    pub source: String,
    /// 事件在生效事件表里找不到对应定义
    pub missing: bool,
    pub waves: Vec<SoundWave>,
}

/// 一次射击的完整循环：开火后还要跟着播的动作音效（拉栓、推栓、泵动，或单发装填的整套装填）
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FireCycle {
    /// 每发开火后要跟播的动作音效（`at` 相对本发开火起点，秒）
    pub actions: Vec<FireAction>,
    /// 单发装填武器的实际两发间隔（秒，取装填动画时长）；None = 用脚本 `CycleTime`
    pub interval: Option<f32>,
    /// 是否每发后都自动装填（弹匣 1 发，如榴弹发射器）：此时 `actions` 是整段装填音序
    pub auto_reload: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FireAction {
    /// 声音事件名（与 `sounds` 里的 `event` 对齐）
    pub event: String,
    /// 相对本发开火起点的秒数
    pub at: f32,
}

/// 脚本比对窗口要的两边原文：官方同路径脚本 vs MOD 包里的脚本。
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScriptPair {
    /// 规范化后的包内脚本路径
    pub script: String,
    /// 脚本中文名（按 MOD 脚本解析，取不到退回英文名 / 文件名）
    pub name: String,
    /// 脚本里的 printname / DisplayName
    pub print_name: String,
    /// 原版脚本原文；官方没有这个脚本 / 读不到时为 None
    pub vanilla: Option<String>,
    /// MOD 包里的脚本原文；包里没有这个文件时为 None
    pub current: Option<String>,
    /// MOD 新增的官方没有的脚本
    pub custom: bool,
}

/* ------------------------------------------------------------------ */
/* 内部：武器脚本                                                      */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Default)]
pub(crate) struct WeaponScript {
    /// 文件名去掉 `.txt` 小写
    pub(crate) stem: String,
    /// 包内路径（小写）
    pub(crate) path: String,
    /// 顶层标量字段：key 小写 → trim 后的值
    pub(crate) fields: BTreeMap<String, String>,
    /// key 小写 → 脚本里的原始大小写
    pub(crate) keys: HashMap<String, String>,
    /// SoundData 块：键名小写 → 事件名
    pub(crate) sound_data: Vec<(String, String)>,
}

impl WeaponScript {
    pub(crate) fn field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }

    pub(crate) fn print_name(&self) -> String {
        for k in ["printname", "displayname"] {
            if let Some(v) = self.field(k) {
                let v = v.trim().trim_start_matches('#');
                if !v.is_empty() {
                    return v.to_string();
                }
            }
        }
        String::new()
    }
}

/// 解析一份武器脚本（WeaponData { ... }）。顶层标量进字段表，SoundData 子块单独收。
pub(crate) fn parse_weapon_script(path: &str, text: &str) -> Option<WeaponScript> {
    let root = keyvalues::parse(text).ok()?;
    let obj: &KvObject = if root.iter().any(|(_, v)| matches!(v, KvValue::Obj(_))) {
        root.iter().find_map(|(_, v)| match v {
            KvValue::Obj(o) => Some(o),
            _ => None,
        })?
    } else {
        &root
    };
    let mut ws = WeaponScript {
        stem: stem_of(path),
        path: path.to_string(),
        ..Default::default()
    };
    for (k, v) in obj {
        let kl = k.to_ascii_lowercase();
        match v {
            KvValue::Str(s) => {
                ws.fields.insert(kl.clone(), s.trim().to_string());
                ws.keys.insert(kl, k.clone());
            }
            KvValue::Obj(inner) if kl == "sounddata" => {
                for (sk, sv) in inner {
                    if let Some(s) = sv.as_str() {
                        let s = s.trim();
                        if !s.is_empty() {
                            ws.sound_data.push((sk.to_ascii_lowercase(), s.to_string()));
                        }
                    }
                }
            }
            KvValue::Obj(_) => {}
        }
    }
    if ws.fields.is_empty() && ws.sound_data.is_empty() {
        return None;
    }
    Some(ws)
}

fn stem_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.to_ascii_lowercase();
    name.strip_suffix(".txt").unwrap_or(&name).to_string()
}

/// 武器脚本：`scripts/weapon_*.txt`，排除清单文件。
fn is_weapon_script_path(lower: &str) -> bool {
    lower.starts_with("scripts/weapon_")
        && lower.ends_with(".txt")
        && lower != "scripts/weapon_manifest.txt"
}

/* ------------------------------------------------------------------ */
/* 内部：声音事件表                                                    */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SoundEvent {
    /// 事件名（事件表里原样）
    pub(crate) name: String,
    /// 规范化后的 wave 路径（可能多条，rndwave）
    pub(crate) waves: Vec<String>,
}

/// 事件名的「后缀」：`Rifle.ClipIn` → `clipin`。
fn event_suffix(event: &str) -> String {
    event
        .rsplit('.')
        .next()
        .unwrap_or(event)
        .to_ascii_lowercase()
}

/// 事件（或 SoundData 键）对应的展示分类。
/// 返回 `(role, 换弹顺序, 中文标签)`；标签为空串时由调用方退回原名。
fn classify(role_key: &str) -> (&'static str, u8, &'static str) {
    match role_key {
        "single_shot" | "fire" | "single" => ("fire", 0, "开火"),
        "shoot_incendiary" | "fireincendiary" => ("fire", 0, "燃烧弹开火"),
        "double_shot" | "dualfire" => ("fire", 0, "双枪开火"),
        "special3" | "zoom" => ("zoom", 0, "开镜"),
        "idle" => ("other", 5, "待机循环"),
        "melee_miss" => ("miss", 0, "挥空"),
        "melee_hit" => ("hit", 0, "命中血肉"),
        "melee_hit_world" => ("hit", 1, "命中场景"),
        "clipout" => ("reload", 1, "拔出弹匣"),
        "clipin" => ("reload", 2, "插入弹匣"),
        "cliplocked" => ("reload", 3, "弹匣锁紧"),
        "slideback" | "bolt" | "boltback" | "boltpullback" => ("reload", 4, "拉栓"),
        "slideforward" | "boltforward" | "boltpullforward" => ("reload", 5, "上膛"),
        "loadshell" => ("reload", 6, "装填霰弹"),
        "pump" => ("reload", 7, "泵动上膛"),
        "reload" => ("reload", 8, "装填（世界视角）"),
        "reload_pump" => ("reload", 9, "装填后泵动（世界视角）"),
        // 榴弹发射器换弹：开闩 → 退壳 → 装榴弹 → 合闩
        "latchopen" => ("reload", 1, "打开闭锁"),
        "shellout" => ("reload", 2, "退出弹壳"),
        "shellin" => ("reload", 3, "装填榴弹"),
        "actionclosed" => ("reload", 5, "合上闭锁"),
        "deploy" | "ready" => ("deploy", 0, "切枪"),
        "fullautobutton" => ("other", 0, "全自动开关"),
        "helpinghandextend" | "helpinghandretract" | "itempickupextend"
        | "itempickupretract" | "pushbutton" => ("other", 0, "拾取/交互"),
        "explode" | "sound" => ("other", 0, "爆炸"),
        "miss" => ("other", 0, "挥空"),
        "hit" => ("other", 0, "命中"),
        "impactflesh" | "hitbody" => ("other", 0, "命中身体"),
        "hithead" => ("other", 0, "命中头部"),
        "hitlimb" => ("other", 0, "命中四肢"),
        "impactworld" | "hitworld" | "hitwall" => ("other", 0, "命中场景"),
        "impacthard" => ("other", 15, "掉落碰撞（硬物）"),
        "impactsoft" => ("other", 16, "掉落碰撞（软物）"),
        "slash" => ("other", 0, "挥砍"),
        "stab" => ("other", 0, "刺击"),
        "stabhunter" => ("other", 0, "刺击猎手"),
        "breaktongue" => ("other", 0, "割断舌头"),
        "break" => ("other", 0, "破坏"),
        "bounce" => ("other", 0, "弹跳"),
        "ricochet" => ("other", 0, "跳弹"),
        "start" => ("other", 0, "启动"),
        "stop" => ("other", 0, "停止"),
        "die" => ("other", 0, "熄火"),
        "idleloop" => ("other", 5, "待机循环"),
        "loop" => ("other", 5, "循环播放"),
        "fadeout" => ("other", 0, "渐弱"),
        "fullthrottle" => ("other", 0, "全速锯切"),
        "gore" => ("other", 0, "锯切血肉"),
        "spinup" => ("other", 0, "加速旋转"),
        "spindown" => ("other", 0, "减速旋转"),
        "ignite" => ("other", 0, "点燃"),
        "startsweeten" => ("other", 0, "点燃起势"),
        "throw" => ("other", 0, "投掷"),
        "timerbeep" => ("other", 0, "定时器滴答"),
        "drydebris" => ("other", 17, "爆炸尘土碎屑"),
        "wetdebris" => ("other", 18, "爆炸血肉碎屑"),
        "use" => ("other", 0, "使用"),
        "usestart" => ("other", 0, "开始使用（充电）"),
        "capoff" | "needleopen" => ("other", 0, "拔掉针帽"),
        "needlein" => ("other", 0, "注射"),
        "weapondrop" => ("other", 0, "掉落"),
        "weaponmaterialize" => ("other", 0, "武器出现"),
        "clipempty_pistol" => ("other", 0, "空弹匣提示（手枪）"),
        "clipempty_rifle" => ("other", 0, "空弹匣提示（步枪）"),
        "defaultnearmiss" => ("other", 0, "子弹擦身而过"),
        _ => ("other", 0, ""),
    }
}

fn role_rank(role: &str) -> u8 {
    match role {
        "fire" => 0,
        "reload" => 1,
        "deploy" => 2,
        "zoom" => 3,
        _ => 4,
    }
}

/// 事件名的 `X` 前缀（`Rifle.Fire` → `Rifle`）。
fn event_prefix(event: &str) -> Option<&str> {
    event.rsplit_once('.').map(|(p, _)| p).filter(|p| !p.is_empty())
}

/// 从 soundscript 文本里解析出全部事件。解析不了返回空表。
pub(crate) fn parse_sound_events(text: &str) -> Vec<SoundEvent> {
    let Ok(root) = keyvalues::parse(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, val) in &root {
        let KvValue::Obj(obj) = val else { continue };
        let waves = collect_event_waves(obj);
        if waves.is_empty() {
            continue;
        }
        out.push(SoundEvent {
            name: name.clone(),
            waves,
        });
    }
    out
}

fn collect_event_waves(obj: &KvObject) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in obj {
        let kl = k.to_ascii_lowercase();
        match v {
            KvValue::Str(s) if kl == "wave" => {
                if let Some(p) = wave_path(s) {
                    out.push(p);
                }
            }
            KvValue::Obj(inner) if kl == "rndwave" => {
                out.extend(collect_event_waves(inner));
            }
            _ => {}
        }
    }
    out
}

/// soundscript 的 `"wave"` 值 → 规范化包内路径。
///
/// 相对 `sound/` 写，前面可能带 `)` `>` `^` `(` `@#` 等控制前缀，反斜杠也不统一。
pub(crate) fn wave_path(raw: &str) -> Option<String> {
    let t = raw.trim();
    let t = t.trim_start_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '/'));
    let value = crate::qc::normalize(t);
    if !(value.ends_with(".wav") || value.ends_with(".mp3") || value.ends_with(".ogg")) {
        return None;
    }
    if value.starts_with("sound/") {
        Some(value)
    } else {
        Some(format!("sound/{value}"))
    }
}

/* ------------------------------------------------------------------ */
/* 内部：官方数据缓存                                                  */
/* ------------------------------------------------------------------ */

#[derive(Debug, Default)]
struct VanillaData {
    weapons: HashMap<String, WeaponScript>,
    /// 事件小写名 → 事件
    events: HashMap<String, SoundEvent>,
    /// 各音效脚本文件（小写名）定义的事件（小写名），MOD 整文件覆盖时要知道先删哪些
    file_events: HashMap<String, Vec<String>>,
    /// 官方全部事件里出现过的 wave 路径
    waves: HashSet<String>,
    /// 每个事件名（小写）→ 前缀分类用的事件名表（排序后便于稳定输出）
    event_names: Vec<String>,
}

static VANILLA_DATA: OnceLock<VanillaData> = OnceLock::new();

fn vanilla_data() -> &'static VanillaData {
    VANILLA_DATA.get_or_init(load_vanilla_data)
}

fn load_vanilla_data() -> VanillaData {
    let mut out = VanillaData::default();
    let dir = vanilla::get().game_dir.clone();
    if dir.is_empty() {
        return out;
    }
    let root = PathBuf::from(dir);
    let mut paks: Vec<(&'static str, VpkArchive)> = Vec::new();
    for name in vanilla::PAKS {
        let pak = root.join(name).join("pak01_dir.vpk");
        if let Ok(vpk) = VpkArchive::open(&pak) {
            paks.push((*name, vpk));
        }
    }

    for (name, vpk) in &paks {
        // ① 该内容根的 pak 里的武器脚本
        for e in &vpk.entries {
            let p = crate::qc::normalize(&e.path);
            if !is_weapon_script_path(&p) {
                continue;
            }
            if e.preload.len() + e.length as usize > MAX_SCRIPT {
                continue;
            }
            if let Ok(data) = vpk.read_entry(e) {
                if let Some(ws) = parse_weapon_script(&p, &vpk::decode_text(&data)) {
                    out.weapons.insert(ws.stem.clone(), ws);
                }
            }
        }
        // ② 该内容根的 pak 里的武器音效脚本（同名文件整份替换）
        for fname in SOUND_FILES {
            if let Some(e) = vpk
                .entries
                .iter()
                .find(|e| crate::qc::normalize(&e.path) == *fname)
            {
                apply_sound_file(&mut out, fname, e, &vpk);
            }
        }
        // ③ 散装文件：同一内容根里散装优先于 pak
        for base in loose_bases(&root, name) {
            apply_loose_scripts(&mut out, &base.join("scripts"));
        }
    }

    out.event_names = out.events.keys().cloned().collect();
    out.event_names.sort();
    out.waves = out
        .events
        .values()
        .flat_map(|ev| ev.waves.iter().cloned())
        .collect();
    out
}

/// 一个内容根下散装 `scripts/` 可能的位置（主目录 + 兼容 `left4dead2/` 子目录）。
fn loose_bases(root: &Path, root_name: &str) -> Vec<PathBuf> {
    let base = root.join(root_name);
    let mut v = vec![base.clone()];
    if root_name != "left4dead2" {
        v.push(base.join("left4dead2"));
    }
    v
}

fn apply_sound_file(out: &mut VanillaData, fname: &str, e: &VpkEntry, vpk: &VpkArchive) {
    if e.preload.len() + e.length as usize > MAX_SCRIPT {
        return;
    }
    let Ok(data) = vpk.read_entry(e) else { return };
    apply_sound_text(out, fname, &vpk::decode_text(&data));
}

fn apply_sound_text(out: &mut VanillaData, fname: &str, text: &str) {
    let parsed = parse_sound_events(text);
    if parsed.is_empty() {
        return;
    }
    if let Some(old) = out.file_events.get(fname) {
        for name in old {
            out.events.remove(name);
        }
    }
    let mut names = Vec::with_capacity(parsed.len());
    for ev in parsed {
        let key = ev.name.to_ascii_lowercase();
        names.push(key.clone());
        out.events.insert(key, ev);
    }
    out.file_events.insert(fname.to_string(), names);
}

fn apply_loose_scripts(out: &mut VanillaData, scripts_dir: &Path) {
    let Ok(read) = std::fs::read_dir(scripts_dir) else {
        return;
    };
    for ent in read.flatten() {
        let Ok(kind) = ent.file_type() else { continue };
        if !kind.is_file() {
            continue;
        }
        let fname = ent.file_name().to_string_lossy().to_ascii_lowercase();
        if is_weapon_script_path(&format!("scripts/{fname}")) {
            if let Ok(bytes) = std::fs::read(ent.path()) {
                if bytes.len() <= MAX_SCRIPT {
                    let text = vpk::decode_text(&bytes);
                    if let Some(ws) = parse_weapon_script(&format!("scripts/{fname}"), &text) {
                        out.weapons.insert(ws.stem.clone(), ws);
                    }
                }
            }
        } else if SOUND_FILES.contains(&format!("scripts/{fname}").as_str()) {
            if let Ok(bytes) = std::fs::read(ent.path()) {
                if bytes.len() <= MAX_SCRIPT {
                    let text = vpk::decode_text(&bytes);
                    apply_sound_text(out, &format!("scripts/{fname}"), &text);
                }
            }
        }
    }
}

/* ------------------------------------------------------------------ */
/* 内部：字段对比                                                      */
/* ------------------------------------------------------------------ */

/// 常见字段的中文标签（key 小写）。没有映射的字段直接显示原键名。
const FIELD_LABELS: &[(&str, &str)] = &[
    ("damage", "伤害"),
    ("range", "射程"),
    ("rangemodifier", "距离衰减"),
    ("bullets", "每次射击弹丸数"),
    ("cycletime", "射击间隔（射速）"),
    ("clip_size", "弹匣容量"),
    ("default_clip", "默认弹匣"),
    ("reloadduration", "单发装填时间"),
    ("deployduration", "切枪时间"),
    ("dualdeployduration", "双枪切枪时间"),
    ("verticalpunch", "垂直后坐力"),
    ("spreadpershot", "每发散布增量"),
    ("maxspread", "最大散布"),
    ("spreaddecay", "散布恢复速度"),
    ("minduckingspread", "下蹲最小散布"),
    ("minstandingspread", "站立最小散布"),
    ("mininairspread", "空中最小散布"),
    ("maxmovementspread", "移动最大散布"),
    ("penetrationnumlayers", "穿透层数"),
    ("penetrationpower", "穿透力"),
    ("penetrationmaxdistance", "穿透最大距离"),
    ("maxplayerspeed", "持枪移速"),
    ("weaponprice", "价格"),
    ("tier", "等级"),
    ("muzzleflashscale", "枪口火光大小"),
    ("muzzleflasheffect_1stperson", "第一人称枪口火光"),
    ("muzzleflasheffect_3rdperson", "第三人称枪口火光"),
    ("ejectbrasseffect", "抛壳特效"),
    ("weapontype", "武器类型"),
    ("weaponarmorratio", "穿甲系数"),
    ("crosshairmindistance", "准星最小距离"),
    ("crosshairdeltadistance", "准星扩散距离"),
    ("timetoidle", "多久进入闲置"),
    ("idleinterval", "闲置检查间隔"),
    ("gainrange", "伤害衰减起点"),
    ("rumble", "震动"),
    ("musicdynamicspeed", "音乐动态速度"),
    ("responserulesname", "响应规则名"),
    ("addonattachment", "挂点"),
    ("team", "阵营"),
    ("canequipwithshield", "可配盾"),
    ("builtrighthanded", "右手模型"),
    ("playeranimationextension", "动画后缀"),
    ("primary_ammo", "主弹药类型"),
    ("secondary_ammo", "副弹药类型"),
    ("weight", "重量"),
    ("item_flags", "物品标记"),
    ("loadoutslots", "装备槽"),
    ("anim_prefix", "动画前缀"),
    ("printname", "显示名（英文）"),
    ("displayname", "本地化名"),
    ("playermodel", "地面模型"),
    ("worldmodel", "世界模型"),
    ("viewmodel", "第一人称模型"),
    ("playermodel_dual", "双持地面模型"),
    ("viewmodel_dual", "双持第一人称模型"),
];

pub(crate) fn field_label(key: &str) -> String {
    let kl = key.to_ascii_lowercase();
    FIELD_LABELS
        .iter()
        .find(|(k, _)| *k == kl)
        .map(|(_, l)| (*l).to_string())
        .unwrap_or_else(|| key.to_string())
}

/// 改动字段展示顺序：先核心数值，再其它按字母序。
fn change_priority(key_lower: &str) -> (u8, &str) {
    let rank = match key_lower {
        "cycletime" => 0,
        "damage" => 1,
        "clip_size" => 2,
        "reloadduration" => 3,
        "bullets" => 4,
        "range" => 5,
        "rangemodifier" => 6,
        "verticalpunch" => 7,
        "spreadpershot" => 8,
        "maxspread" => 9,
        "penetrationnumlayers" => 10,
        "penetrationpower" => 11,
        "penetrationmaxdistance" => 12,
        "maxplayerspeed" => 13,
        "weaponprice" => 14,
        "tier" => 15,
        _ => 50,
    };
    (rank, key_lower)
}

fn value_equal(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if a == b {
        return true;
    }
    if let (Ok(x), Ok(y)) = (a.parse::<f64>(), b.parse::<f64>()) {
        return (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0);
    }
    a.eq_ignore_ascii_case(b)
}

fn sound_data_summary(ws: &WeaponScript) -> String {
    ws.sound_data
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn diff_scripts(base: &WeaponScript, cur: &WeaponScript) -> Vec<WeaponChange> {
    let mut out: Vec<(u8, String, WeaponChange)> = Vec::new();
    let mut keys: HashSet<String> = HashSet::new();
    for (k, cv) in &cur.fields {
        keys.insert(k.clone());
        let orig = cur.keys.get(k).cloned().unwrap_or_else(|| k.clone());
        match base.fields.get(k) {
            Some(bv) => {
                if !value_equal(bv, cv) {
                    out.push((
                        change_priority(k).0,
                        k.clone(),
                        WeaponChange {
                            key: orig.clone(),
                            label: field_label(&orig),
                            vanilla: Some(bv.clone()),
                            current: Some(cv.clone()),
                        },
                    ));
                }
            }
            None => out.push((
                change_priority(k).0,
                k.clone(),
                WeaponChange {
                    key: orig.clone(),
                    label: field_label(&orig),
                    vanilla: None,
                    current: Some(cv.clone()),
                },
            )),
        }
    }
    for (k, bv) in &base.fields {
        if keys.contains(k) {
            continue;
        }
        let orig = base.keys.get(k).cloned().unwrap_or_else(|| k.clone());
        out.push((
            change_priority(k).0,
            k.clone(),
            WeaponChange {
                key: orig.clone(),
                label: field_label(&orig),
                vanilla: Some(bv.clone()),
                current: None,
            },
        ));
    }
    if sound_data_summary(base) != sound_data_summary(cur) {
        out.push((
            20,
            "sounddata".to_string(),
            WeaponChange {
                key: "SoundData".to_string(),
                label: "声音事件（SoundData）".to_string(),
                vanilla: Some(sound_data_summary(base)),
                current: Some(sound_data_summary(cur)),
            },
        ));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    out.into_iter().map(|(_, _, c)| c).collect()
}

/* ------------------------------------------------------------------ */
/* 内部：声音收集                                                      */
/* ------------------------------------------------------------------ */

fn stat_of(
    base: Option<&WeaponScript>,
    cur: Option<&WeaponScript>,
    key: &str,
) -> Option<StatVal> {
    let bv = base.and_then(|w| w.field(key)).map(str::to_string);
    if let Some(cw) = cur {
        match cw.field(key) {
            Some(v) => {
                let changed = match &bv {
                    Some(b) => !value_equal(b, v),
                    None => true,
                };
                Some(StatVal {
                    value: v.to_string(),
                    source: if changed { "mod" } else { "vanilla" }.to_string(),
                    vanilla: bv,
                })
            }
            // MOD 脚本里删掉了这个字段：不再回退到原版值
            None => None,
        }
    } else {
        bv.map(|v| StatVal {
            value: v,
            source: "vanilla".to_string(),
            vanilla: None,
        })
        .map(|mut s| {
            s.vanilla = s.value.clone().into();
            s
        })
    }
}

fn build_stats(base: Option<&WeaponScript>, cur: Option<&WeaponScript>) -> WeaponStats {
    WeaponStats {
        damage: stat_of(base, cur, "damage"),
        cycle_time: stat_of(base, cur, "cycletime"),
        clip_size: stat_of(base, cur, "clip_size"),
        reload_duration: stat_of(base, cur, "reloadduration"),
        bullets: stat_of(base, cur, "bullets"),
    }
}

/// 一把武器在生效事件表里会用到的事件名（大写的原始事件名，按 SoundData 顺序），
/// 以及从前缀补出来的事件族。
fn weapon_event_names(
    ws: &WeaponScript,
    events: &HashMap<String, SoundEvent>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (_, ev) in &ws.sound_data {
        let low = ev.to_ascii_lowercase();
        if seen.insert(low.clone()) {
            if let Some(e) = events.get(&low) {
                out.push(e.name.clone());
            } else {
                out.push(ev.clone());
            }
        }
    }
    if let Some(prefix) = fire_prefix(ws) {
        let needle = format!("{}.", prefix.to_ascii_lowercase());
        let mut family: Vec<&SoundEvent> = events
            .iter()
            .filter(|(k, _)| k.starts_with(&needle))
            .map(|(_, v)| v)
            .collect();
        family.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        for ev in family {
            let low = ev.name.to_ascii_lowercase();
            if seen.insert(low) {
                out.push(ev.name.clone());
            }
        }
    }
    out
}

/// 从 SoundData 的开火事件取事件前缀（`Rifle.Fire` → `Rifle`）。
fn fire_prefix(ws: &WeaponScript) -> Option<String> {
    let is_fire_key = |k: &str| {
        matches!(k, "single_shot" | "shoot_incendiary" | "double_shot")
    };
    for (k, ev) in &ws.sound_data {
        if is_fire_key(k) {
            if let Some(p) = event_prefix(ev) {
                return Some(p.to_string());
            }
        }
    }
    ws.sound_data
        .iter()
        .find_map(|(_, ev)| event_prefix(ev).map(str::to_string))
}

fn wave_source(
    path: &str,
    mod_sounds: &HashSet<String>,
    base_waves: &HashSet<String>,
) -> &'static str {
    if mod_sounds.contains(path) {
        "mod"
    } else if base_waves.contains(path) {
        "vanilla"
    } else {
        "missing"
    }
}

fn push_sound(
    out: &mut Vec<WeaponSound>,
    seen: &mut HashSet<String>,
    event: &str,
    key: &str,
    label: &str,
    role: &str,
    order: u8,
    events: &HashMap<String, SoundEvent>,
    mod_event_names: &HashSet<String>,
    mod_sounds: &HashSet<String>,
    base_waves: &HashSet<String>,
) {
    let low = event.to_ascii_lowercase();
    if !seen.insert(low.clone()) {
        return;
    }
    match events.get(&low) {
        Some(ev) => {
            let waves: Vec<SoundWave> = ev
                .waves
                .iter()
                .map(|p| SoundWave {
                    path: p.clone(),
                    source: wave_source(p, mod_sounds, base_waves).to_string(),
                })
                .collect();
            let has_mod_wave = waves.iter().any(|w| w.source == "mod");
            let source = if mod_event_names.contains(&low) || has_mod_wave {
                "mod"
            } else {
                "vanilla"
            };
            out.push(WeaponSound {
                event: ev.name.clone(),
                key: key.to_string(),
                label: label.to_string(),
                role: role.to_string(),
                order,
                source: source.to_string(),
                missing: false,
                waves,
            });
        }
        None => {
            out.push(WeaponSound {
                event: event.to_string(),
                key: key.to_string(),
                label: label.to_string(),
                role: role.to_string(),
                order,
                source: "missing".to_string(),
                missing: true,
                waves: Vec::new(),
            });
        }
    }
}

pub(crate) fn build_sounds(
    ws: &WeaponScript,
    events: &HashMap<String, SoundEvent>,
    mod_event_names: &HashSet<String>,
    mod_sounds: &HashSet<String>,
    base_waves: &HashSet<String>,
) -> Vec<WeaponSound> {
    let mut out: Vec<WeaponSound> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // ① SoundData 里直接写明的事件
    for (k, ev) in &ws.sound_data {
        let (role, order, label) = classify(k);
        let label = if label.is_empty() { k.clone() } else { label.to_string() };
        push_sound(
            &mut out,
            &mut seen,
            ev,
            k,
            &label,
            role,
            order,
            events,
            mod_event_names,
            mod_sounds,
            base_waves,
        );
    }

    // ② 同前缀的事件族：换弹、切枪、开镜等游戏里按固定事件名播的声音
    if let Some(prefix) = fire_prefix(ws) {
        let needle = format!("{}.", prefix.to_ascii_lowercase());
        let mut family: Vec<&SoundEvent> = events
            .iter()
            .filter(|(k, _)| k.starts_with(&needle))
            .map(|(_, v)| v)
            .collect();
        family.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        for ev in family {
            let suffix = event_suffix(&ev.name);
            let (role, order, label) = classify(&suffix);
            let label = if label.is_empty() {
                suffix.clone()
            } else {
                label.to_string()
            };
            push_sound(
                &mut out,
                &mut seen,
                &ev.name,
                "",
                &label,
                role,
                order,
                events,
                mod_event_names,
                mod_sounds,
                base_waves,
            );
        }
    }

    out.sort_by(|a, b| {
        role_rank(&a.role)
            .cmp(&role_rank(&b.role))
            .then_with(|| a.order.cmp(&b.order))
            .then_with(|| a.event.to_ascii_lowercase().cmp(&b.event.to_ascii_lowercase()))
    });
    out
}

/* ------------------------------------------------------------------ */
/* 内部：射击循环（模型动画事件）                                      */
/* ------------------------------------------------------------------ */

/// 模型文件读取上限（第一人称武器模型一般几十 KB ~ 几百 KB）。
const MAX_MODEL: usize = 16 * 1024 * 1024;

/// 一个模型动画序列里我们关心的部分。
struct MdlSeq {
    name: String,
    activity: String,
    /// 动画时长（秒）；读不到为 0
    duration: f32,
    /// 内嵌声音事件：`(动画进度 0..1, 事件表里的事件名)`
    sounds: Vec<(f32, String)>,
}

/// 脚本里 `viewmodel` 字段 → 规范化包内路径（小写、`/`、`models/` 开头、`.mdl` 结尾）。
fn normalize_model_path(raw: &str) -> Option<String> {
    let mut p = crate::qc::normalize(raw.trim());
    if p.is_empty() || p.contains("..") {
        return None;
    }
    if !p.starts_with("models/") {
        p = format!("models/{p}");
    }
    if !p.ends_with(".mdl") {
        p.push_str(".mdl");
    }
    Some(p)
}

/// 读模型字节：MOD 里替换了同名模型优先，否则取原版的。
fn read_model_bytes(
    want: &str,
    mod_entries: &HashMap<String, &VpkEntry>,
    mod_vpk: Option<&VpkArchive>,
) -> Option<Vec<u8>> {
    if let (Some(e), Some(vpk)) = (mod_entries.get(want), mod_vpk) {
        if let Ok(bytes) = vpk.read_entry_max(e, MAX_MODEL) {
            return Some(bytes);
        }
    }
    read_official_bytes(want, MAX_MODEL)
}

fn mdl_i32(d: &[u8], off: usize) -> Option<i32> {
    let b = d.get(off..off + 4)?;
    Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn mdl_i16(d: &[u8], off: usize) -> Option<i16> {
    let b = d.get(off..off + 2)?;
    Some(i16::from_le_bytes([b[0], b[1]]))
}

fn mdl_f32(d: &[u8], off: usize) -> Option<f32> {
    let b = d.get(off..off + 4)?;
    Some(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn mdl_cstr(d: &[u8], off: usize) -> Option<String> {
    if off == 0 || off >= d.len() {
        return None;
    }
    let end = d[off..].iter().position(|&b| b == 0).map(|n| off + n).unwrap_or(d.len());
    Some(String::from_utf8_lossy(&d[off..end]).into_owned())
}

/// 解析 Source 模型（StudioMDL v49，L4D2 武器都是 49）的动画序列：
/// 取序列名 / activity / 动画时长 / 内嵌声音事件（选项字符串恰好是生效事件表里的事件名）。
/// 结构不认得或越界就返回空表，调用方退回「无射击循环」。
fn parse_mdl_seqs(d: &[u8], events: &HashMap<String, SoundEvent>) -> Vec<MdlSeq> {
    if d.len() < 200 || &d[0..4] != b"IDST" || mdl_i32(d, 4) != Some(49) {
        return Vec::new();
    }
    let Some(localanimidx) = mdl_i32(d, 184).filter(|v| *v > 0).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(numseq) = mdl_i32(d, 188).filter(|v| *v > 0 && *v < 256).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(seqbase) = mdl_i32(d, 192).filter(|v| *v > 0).map(|v| v as usize) else {
        return Vec::new();
    };
    const SEQ_SIZE: usize = 212;
    const ANIM_SIZE: usize = 100;
    const EVENT_SIZE: usize = 80;
    let mut out = Vec::with_capacity(numseq);
    for i in 0..numseq {
        let base = seqbase + i * SEQ_SIZE;
        if base + SEQ_SIZE > d.len() {
            break;
        }
        let name = mdl_i32(d, base + 4)
            .filter(|v| *v > 0)
            .and_then(|rel| mdl_cstr(d, base + rel as usize))
            .unwrap_or_default();
        let activity = mdl_i32(d, base + 8)
            .filter(|v| *v > 0)
            .and_then(|rel| mdl_cstr(d, base + rel as usize))
            .unwrap_or_default();

        // 动画时长：第一个 blend 的 animdesc 里读 fps / 帧数
        let mut duration = 0.0f32;
        let numblends = mdl_i32(d, base + 56).unwrap_or(0);
        let animrel = mdl_i32(d, base + 60).unwrap_or(0);
        if numblends > 0 && animrel > 0 {
            for b in 0..numblends.clamp(1, 6) as usize {
                let Some(idx) = mdl_i16(d, base + animrel as usize + b * 2).filter(|v| *v > 0) else {
                    continue;
                };
                let ao = localanimidx + idx as usize * ANIM_SIZE;
                let fps = mdl_f32(d, ao + 8).unwrap_or(0.0);
                let frames = mdl_i32(d, ao + 16).unwrap_or(0);
                if (1.0..=240.0).contains(&fps) && frames > 0 {
                    duration = frames as f32 / fps;
                    break;
                }
            }
        }

        // 内嵌事件：只保留选项字符串能对上事件表的声音事件（`#1`、抛壳之类会被滤掉）
        let mut sounds = Vec::new();
        let numevents = mdl_i32(d, base + 24).unwrap_or(0);
        let evrel = mdl_i32(d, base + 28).unwrap_or(0);
        if numevents > 0 && numevents < 64 && evrel > 0 {
            let ev0 = base + evrel as usize;
            for j in 0..numevents as usize {
                let eb = ev0 + j * EVENT_SIZE;
                if eb + EVENT_SIZE > d.len() {
                    break;
                }
                let Some(cycle) = mdl_f32(d, eb) else { continue };
                let opt_end = (eb + 12 + 64).min(d.len());
                let opt_start = eb + 12;
                if opt_start >= opt_end {
                    continue;
                }
                let Some(nul) = d[opt_start..opt_end].iter().position(|&b| b == 0) else {
                    continue;
                };
                let opt = String::from_utf8_lossy(&d[opt_start..opt_start + nul]);
                if let Some(ev) = events.get(&opt.to_ascii_lowercase()) {
                    if cycle.is_finite() {
                        sounds.push((cycle.clamp(0.0, 1.0), ev.name.clone()));
                    }
                }
            }
        }
        out.push(MdlSeq {
            name,
            activity,
            duration,
            sounds,
        });
    }
    out
}

/// 开火动画层（`ACT_VM_PRIMARYATTACK_LAYER`）：AWP 的 Bolt / BoltForward、泵动霰弹的 Pump 都在这里。
fn find_fire_seq(seqs: &[MdlSeq]) -> Option<&MdlSeq> {
    let has_sound = |s: &&MdlSeq| !s.sounds.is_empty() && s.duration > 0.05;
    if let Some(s) = seqs.iter().find(|s| has_sound(s) && s.activity.to_ascii_lowercase().contains("primaryattack_layer")) {
        return Some(s);
    }
    if let Some(s) = seqs.iter().find(|s| {
        has_sound(s) && {
            let n = s.name.to_ascii_lowercase();
            n.ends_with("_layer") && (n.contains("fire") || n.contains("shoot"))
        }
    }) {
        return Some(s);
    }
    if let Some(s) = seqs.iter().find(|s| has_sound(s) && s.activity.to_ascii_lowercase().contains("primaryattack")) {
        return Some(s);
    }
    seqs.iter().find(|s| {
        has_sound(s) && {
            let n = s.name.to_ascii_lowercase();
            n == "fire" || n == "shoot" || n.starts_with("fire_") || n.starts_with("shoot_")
        }
    })
}

/// 换弹动画层（`ACT_VM_RELOAD_LAYER` / `reload_layer`）：榴弹单发装填的整段音序在这里。
fn find_reload_seq(seqs: &[MdlSeq]) -> Option<&MdlSeq> {
    let has_sound = |s: &&MdlSeq| !s.sounds.is_empty() && s.duration > 0.05;
    if let Some(s) = seqs.iter().find(|s| has_sound(s) && s.activity.eq_ignore_ascii_case("ACT_VM_RELOAD_LAYER")) {
        return Some(s);
    }
    if let Some(s) = seqs.iter().find(|s| has_sound(s) && s.name.eq_ignore_ascii_case("reload_layer")) {
        return Some(s);
    }
    seqs.iter().find(|s| {
        has_sound(s) && {
            let n = s.name.to_ascii_lowercase();
            n == "reload" || s.activity.eq_ignore_ascii_case("ACT_VM_RELOAD")
        }
    })
}

/// 一把武器的射击循环：开火后要跟播哪些动作声、每发真实间隔是多少。
fn build_fire_cycle(
    ws: &WeaponScript,
    events: &HashMap<String, SoundEvent>,
    mod_entries: &HashMap<String, &VpkEntry>,
    mod_vpk: Option<&VpkArchive>,
) -> Option<FireCycle> {
    let clip_one = ws
        .field("clip_size")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .map(|n| (n - 1.0).abs() < 0.01)
        .unwrap_or(false);
    let model_path = normalize_model_path(ws.field("viewmodel")?)?;
    let bytes = read_model_bytes(&model_path, mod_entries, mod_vpk)?;
    let seqs = parse_mdl_seqs(&bytes, events);
    if seqs.is_empty() {
        return None;
    }
    let round3 = |v: f32| (v * 1000.0).round() / 1000.0;
    let mut actions: Vec<FireAction> = Vec::new();
    let mut interval: Option<f32> = None;
    let mut auto_reload = false;

    // 弹匣 1 发（榴弹发射器）：每发后自动装填，整套装填音序按装填动画时间轴排
    if clip_one {
        if let Some(rs) = find_reload_seq(&seqs) {
            auto_reload = true;
            interval = Some(round3(rs.duration));
            for (cycle, event) in &rs.sounds {
                actions.push(FireAction {
                    event: event.clone(),
                    at: round3(cycle * rs.duration),
                });
            }
        }
    }

    // 每发后的上膛动作（拉栓 / 推栓 / 泵动）：按开火动画的时间轴排，周期一般仍用脚本 CycleTime；
    // 脚本把 CycleTime 删掉 / 写 0 时（如「5 Round Pump Shotgun」）射速由开火动画本身决定，取开火动画时长
    if !auto_reload {
        if let Some(fs) = find_fire_seq(&seqs) {
            let ct = ws
                .field("cycletime")
                .and_then(|s| s.trim().parse::<f32>().ok())
                .unwrap_or(0.0);
            if ct <= 0.0 && fs.duration > 0.05 {
                interval = Some(round3(fs.duration));
            }
            for (cycle, event) in &fs.sounds {
                actions.push(FireAction {
                    event: event.clone(),
                    at: round3(cycle * fs.duration),
                });
            }
        }
    }

    if actions.is_empty() && interval.is_none() {
        return None;
    }
    actions.sort_by(|a, b| a.at.partial_cmp(&b.at).unwrap_or(std::cmp::Ordering::Equal));
    Some(FireCycle {
        actions,
        interval,
        auto_reload,
    })
}

/// 计算射击循环，并把循环里用到、但武器事件族里还没列出的声音事件补进 `sounds`
/// （例如镀铬霰弹枪的模型事件是 `Shotgun.Pump`，不在 `Shotgun_Chrome.*` 族里）。
pub(crate) fn attach_fire_cycle(
    ws: &WeaponScript,
    events: &HashMap<String, SoundEvent>,
    mod_entries: &HashMap<String, &VpkEntry>,
    mod_vpk: Option<&VpkArchive>,
    mod_event_names: &HashSet<String>,
    mod_sounds: &HashSet<String>,
    base_waves: &HashSet<String>,
    mut sounds: Vec<WeaponSound>,
) -> (Vec<WeaponSound>, Option<FireCycle>) {
    let Some(fc) = build_fire_cycle(ws, events, mod_entries, mod_vpk) else {
        return (sounds, None);
    };
    let mut seen: HashSet<String> = sounds.iter().map(|s| s.event.to_ascii_lowercase()).collect();
    for a in &fc.actions {
        let low = a.event.to_ascii_lowercase();
        if seen.contains(&low) {
            continue;
        }
        let suffix = event_suffix(&a.event);
        let (role, order, label) = classify(&suffix);
        let label = if label.is_empty() { suffix } else { label.to_string() };
        push_sound(
            &mut sounds,
            &mut seen,
            &a.event,
            "",
            &label,
            role,
            order,
            events,
            mod_event_names,
            mod_sounds,
            base_waves,
        );
    }
    sounds.sort_by(|a, b| {
        role_rank(&a.role)
            .cmp(&role_rank(&b.role))
            .then_with(|| a.order.cmp(&b.order))
            .then_with(|| a.event.to_ascii_lowercase().cmp(&b.event.to_ascii_lowercase()))
    });
    (sounds, Some(fc))
}

/* ------------------------------------------------------------------ */
/* 内部：武器中文名                                                    */
/* ------------------------------------------------------------------ */

pub(crate) const WEAPON_NAMES: &[(&str, &str)] = &[
    ("weapon_rifle", "M16 突击步枪"),
    ("weapon_rifle_ak47", "AK-47"),
    ("weapon_rifle_desert", "三连发突击步枪"),
    ("weapon_rifle_sg552", "SG552 突击步枪"),
    ("weapon_rifle_m60", "M60 机枪"),
    ("weapon_smg", "冲锋枪"),
    ("weapon_smg_silenced", "消音冲锋枪"),
    ("weapon_smg_mp5", "MP5 冲锋枪"),
    ("weapon_pumpshotgun", "泵动霰弹枪"),
    ("weapon_shotgun_chrome", "镀铬霰弹枪"),
    ("weapon_shotgun_spas", "SPAS 战术霰弹枪"),
    ("weapon_autoshotgun", "战术霰弹枪"),
    ("weapon_sniper_military", "军用狙击步枪"),
    ("weapon_hunting_rifle", "猎枪"),
    ("weapon_sniper_awp", "AWP 狙击步枪"),
    ("weapon_sniper_scout", "Scout 狙击步枪"),
    ("weapon_pistol", "手枪"),
    ("weapon_pistol_magnum", "马格南手枪"),
    ("weapon_grenade_launcher", "榴弹发射器"),
    ("weapon_melee", "近战武器"),
    ("weapon_chainsaw", "电锯"),
    ("weapon_molotov", "燃烧瓶"),
    ("weapon_pipe_bomb", "土制炸弹"),
    ("weapon_vomitjar", "胆汁炸弹"),
    ("weapon_first_aid_kit", "急救包"),
    ("weapon_defibrillator", "电击器"),
    ("weapon_pain_pills", "止痛药"),
    ("weapon_adrenaline", "肾上腺素"),
    ("weapon_ammo_pack", "弹药包"),
    ("weapon_upgradepack_explosive", "爆炸弹药包"),
    ("weapon_upgradepack_incendiary", "燃烧弹药包"),
    ("weapon_cola_bottles", "可乐瓶"),
    ("weapon_gnome", "花园地精"),
];

pub(crate) fn weapon_display_name(ws: &WeaponScript) -> String {
    if let Some((_, name)) = WEAPON_NAMES.iter().find(|(k, _)| *k == ws.stem) {
        return (*name).to_string();
    }
    let pn = ws.print_name();
    if !pn.is_empty() {
        return pn;
    }
    ws.stem.clone()
}

/* ------------------------------------------------------------------ */
/* 对外：读取原版 / MOD 的脚本原文（脚本比对窗口用）                     */
/* ------------------------------------------------------------------ */

/// 读同一个武器脚本在原版和 MOD 里的原文。
///
/// 只读原文、不改写：保留原样的换行与缩进，交给前端按行比对，
/// 这样差异高亮能直接对应用户看到的文本。
pub fn script_pair(mods_dir: &Path, file_name: &str, script: &str) -> AppResult<ScriptPair> {
    let want = crate::qc::normalize(script.trim());
    if want.is_empty() || want.contains("..") || !is_weapon_script_path(&want) {
        return Err(AppError::InvalidPath(script.to_string()));
    }

    let mod_path = resolve_inside(mods_dir, file_name)?;
    let vpk = VpkArchive::open(&mod_path)?;
    let current = vpk
        .entries
        .iter()
        .find(|e| crate::qc::normalize(&e.path) == want)
        .and_then(|e| {
            if e.preload.len() + e.length as usize > MAX_SCRIPT {
                return None;
            }
            vpk.read_entry_max(e, MAX_SCRIPT)
                .ok()
                .map(|d| vpk::decode_text(&d))
        });

    let base = vanilla_data();
    let stem = stem_of(&want);
    let vanilla = read_official_bytes(&want, MAX_SCRIPT).map(|d| vpk::decode_text(&d));
    // 官方索引里有这个脚本、或者包里确实读到了原文，都不算自定义脚本
    let custom = !base.weapons.contains_key(&stem) && vanilla.is_none();

    // 展示名：优先按 MOD 脚本解析，MOD 里没有就退回原版脚本
    let meta = current
        .as_deref()
        .and_then(|t| parse_weapon_script(&want, t))
        .or_else(|| {
            vanilla
                .as_deref()
                .and_then(|t| parse_weapon_script(&want, t))
        });
    let (name, print_name) = match meta {
        Some(ws) => (weapon_display_name(&ws), ws.print_name()),
        None => (stem.clone(), String::new()),
    };

    Ok(ScriptPair {
        script: want,
        name,
        print_name,
        vanilla,
        current,
        custom,
    })
}

/* ------------------------------------------------------------------ */
/* 对外：生成武器报告                                                  */
/* ------------------------------------------------------------------ */

pub fn report(mods_dir: &Path, file_name: &str) -> AppResult<WeaponReport> {
    let mod_path = resolve_inside(mods_dir, file_name)?;
    let vpk = VpkArchive::open(&mod_path)?;
    let base = vanilla_data();
    let has_vanilla = !base.weapons.is_empty() || !base.events.is_empty();

    // MOD 条目按规范化路径索引
    let mut mod_entries: HashMap<String, &VpkEntry> = HashMap::new();
    for e in &vpk.entries {
        mod_entries
            .entry(crate::qc::normalize(&e.path))
            .or_insert(e);
    }

    // ① MOD 里的武器脚本
    let mut mod_scripts: BTreeMap<String, WeaponScript> = BTreeMap::new();
    for (key, e) in &mod_entries {
        if !is_weapon_script_path(key) {
            continue;
        }
        if e.preload.len() + e.length as usize > MAX_SCRIPT {
            continue;
        }
        if let Ok(data) = vpk.read_entry(e) {
            if let Some(ws) = parse_weapon_script(key, &vpk::decode_text(&data)) {
                mod_scripts.insert(ws.stem.clone(), ws);
            }
        }
    }

    // ② MOD 里的音效文件（试听与来源判定用）
    let mut mod_sounds: HashSet<String> = HashSet::new();
    let mut has_mod_weapon_sound = false;
    for key in mod_entries.keys() {
        if !(key.ends_with(".wav") || key.ends_with(".mp3") || key.ends_with(".ogg")) {
            continue;
        }
        if key.starts_with("sound/weapons/") {
            has_mod_weapon_sound = true;
        }
        if key.starts_with("sound/") {
            mod_sounds.insert(key.clone());
        }
    }

    // ③ 生效事件表 = 官方事件表，再按同名文件被 MOD 整份替换
    let mut events: HashMap<String, SoundEvent> = base.events.clone();
    let mut file_events: HashMap<String, Vec<String>> = base.file_events.clone();
    let mut has_mod_sound_script = false;
    for fname in SOUND_FILES {
        let Some(e) = mod_entries.get(*fname) else { continue };
        if e.preload.len() + e.length as usize > MAX_SCRIPT {
            continue;
        }
        let Ok(data) = vpk.read_entry(e) else { continue };
        let parsed = parse_sound_events(&vpk::decode_text(&data));
        if parsed.is_empty() {
            continue;
        }
        has_mod_sound_script = true;
        if let Some(old) = file_events.get(*fname) {
            for name in old {
                events.remove(name);
            }
        }
        let mut names = Vec::with_capacity(parsed.len());
        for ev in parsed {
            let key = ev.name.to_ascii_lowercase();
            names.push(key.clone());
            events.insert(key, ev);
        }
        file_events.insert((*fname).to_string(), names);
    }

    // 被 MOD 改过 / 新增 / 删除的事件
    let mut mod_event_names: HashSet<String> = HashSet::new();
    for (k, ev) in &events {
        if base.events.get(k) != Some(ev) {
            mod_event_names.insert(k.clone());
        }
    }
    for k in base.events.keys() {
        if !events.contains_key(k) {
            mod_event_names.insert(k.clone());
        }
    }
    let base_waves: HashSet<String> = base
        .events
        .values()
        .flat_map(|ev| ev.waves.iter().cloned())
        .collect();

    let is_weapon = !mod_scripts.is_empty() || has_mod_weapon_sound || has_mod_sound_script;
    if !is_weapon {
        return Ok(WeaponReport {
            is_weapon: false,
            has_vanilla,
            note: None,
            weapons: Vec::new(),
        });
    }

    let mut weapons: Vec<WeaponInfo> = Vec::new();
    let mut seen_stems: HashSet<String> = HashSet::new();

    // ④ MOD 里的武器脚本逐个输出
    for (stem, mws) in &mod_scripts {
        let base_ws = base.weapons.get(stem);
        let sounds = build_sounds(
            mws,
            &events,
            &mod_event_names,
            &mod_sounds,
            &base_waves,
        );
        let (sounds, fire_cycle) = attach_fire_cycle(
            mws,
            &events,
            &mod_entries,
            Some(&vpk),
            &mod_event_names,
            &mod_sounds,
            &base_waves,
            sounds,
        );
        let changes = match base_ws {
            Some(b) => diff_scripts(b, mws),
            None => Vec::new(),
        };
        let custom = base_ws.is_none();
        let script_changed = custom || !changes.is_empty();
        weapons.push(WeaponInfo {
            key: stem.clone(),
            script: mws.path.clone(),
            name: weapon_display_name(mws),
            print_name: mws.print_name(),
            custom,
            script_changed,
            sound_only: false,
            changes,
            stats: build_stats(base_ws, Some(mws)),
            sounds,
            fire_cycle,
        });
        seen_stems.insert(stem.clone());
    }

    // ⑤ 没改脚本、但音效被改的官方武器
    let mut official_stems: Vec<&String> = base.weapons.keys().collect();
    official_stems.sort();
    for stem in official_stems {
        if seen_stems.contains(stem) {
            continue;
        }
        let Some(bws) = base.weapons.get(stem) else { continue };
        let names = weapon_event_names(bws, &events);
        let mut hit = false;
        for name in &names {
            let low = name.to_ascii_lowercase();
            if mod_event_names.contains(&low) {
                hit = true;
                break;
            }
            if let Some(ev) = events.get(&low) {
                if ev.waves.iter().any(|w| mod_sounds.contains(w)) {
                    hit = true;
                    break;
                }
            }
            if let Some(bev) = base.events.get(&low) {
                if bev.waves.iter().any(|w| mod_sounds.contains(w)) {
                    hit = true;
                    break;
                }
            }
        }
        if !hit {
            continue;
        }
        let sounds = build_sounds(
            bws,
            &events,
            &mod_event_names,
            &mod_sounds,
            &base_waves,
        );
        let (sounds, fire_cycle) = attach_fire_cycle(
            bws,
            &events,
            &mod_entries,
            Some(&vpk),
            &mod_event_names,
            &mod_sounds,
            &base_waves,
            sounds,
        );
        weapons.push(WeaponInfo {
            key: stem.clone(),
            script: bws.path.clone(),
            name: weapon_display_name(bws),
            print_name: bws.print_name(),
            custom: false,
            script_changed: false,
            sound_only: true,
            changes: Vec::new(),
            stats: build_stats(Some(bws), None),
            sounds,
            fire_cycle,
        });
    }

    let note = if !has_vanilla {
        Some("没找到官方游戏目录，无法和原版对比；只列出 MOD 里的武器脚本与事件。".to_string())
    } else if weapons.is_empty() {
        Some("包里改动了武器音效相关文件，但没匹配到官方武器的事件，可能是自定义事件。".to_string())
    } else {
        None
    };

    Ok(WeaponReport {
        is_weapon: true,
        has_vanilla,
        note,
        weapons,
    })
}

/* ------------------------------------------------------------------ */
/* 对外：读取试听音频（data URL）                                       */
/* ------------------------------------------------------------------ */

/// 按需读取某个音效的音频数据（data URL）。MOD 里同名文件优先，否则取原版的。
#[allow(dead_code)]
pub fn sound_data_url(mods_dir: &Path, file_name: &str, path: &str) -> AppResult<String> {
    Ok(data_url(&sound_bytes(mods_dir, file_name, path)?))
}

/// 按需读取某个音效的原始音频字节：MOD 里同名文件优先，否则取原版的。
pub fn sound_bytes(mods_dir: &Path, file_name: &str, path: &str) -> AppResult<Vec<u8>> {
    let want = crate::qc::normalize(path.trim());
    if !want.starts_with("sound/")
        || want.contains("..")
        || !(want.ends_with(".wav") || want.ends_with(".mp3") || want.ends_with(".ogg"))
    {
        return Err(AppError::InvalidPath(path.to_string()));
    }

    // MOD 里替换了同名文件
    if let Ok(vpk_path) = resolve_inside(mods_dir, file_name) {
        if let Ok(vpk) = VpkArchive::open(&vpk_path) {
            if let Some(e) = vpk
                .entries
                .iter()
                .find(|e| crate::qc::normalize(&e.path) == want)
            {
                return vpk.read_entry_max(e, MAX_WAV).map_err(AppError::from);
            }
        }
    }

    // 官方：优先按原版索引的生效来源读（散装 > pak，update 优先）
    if let Some(bytes) = read_official_wav(&want) {
        return Ok(bytes);
    }
    Err(AppError::other(format!(
        "找不到音效 {want}（MOD 和原版包里都没有）"
    )))
}

pub(crate) fn read_official_wav(want: &str) -> Option<Vec<u8>> {
    read_official_bytes(want, MAX_WAV)
}

/// 读官方包 / 散装里的任意文件（音效按 MAX_WAV、模型按 MAX_MODEL 传上限）。
pub(crate) fn read_official_bytes(want: &str, cap: usize) -> Option<Vec<u8>> {
    let v = vanilla::get();
    if let Some(ent) = v.entry_of(want) {
        if let Some(src) = ent.sources.iter().find(|s| s.effective) {
            if src.kind == "loose" {
                if let Ok(bytes) = std::fs::read(&src.path) {
                    return Some(bytes);
                }
            } else if let Ok(vpk) = VpkArchive::open(&src.path) {
                if let Some(e) = vpk
                    .entries
                    .iter()
                    .find(|e| crate::qc::normalize(&e.path) == want)
                {
                    if let Ok(bytes) = vpk.read_entry_max(e, cap) {
                        return Some(bytes);
                    }
                }
            }
        }
    }
    // 兜底：原版索引没命中（未初始化 / 非索引路径）时直接扫官方 pak
    let dir = v.game_dir.as_str();
    if dir.is_empty() {
        return None;
    }
    let root = Path::new(dir);
    for name in vanilla::PAKS.iter().rev() {
        let pak = root.join(name).join("pak01_dir.vpk");
        let Ok(vpk) = VpkArchive::open(&pak) else { continue };
        if let Some(e) = vpk
            .entries
            .iter()
            .find(|e| crate::qc::normalize(&e.path) == want)
        {
            if let Ok(bytes) = vpk.read_entry_max(e, cap) {
                return Some(bytes);
            }
        }
    }
    None
}

#[allow(dead_code)]
pub(crate) fn data_url(bytes: &[u8]) -> String {
    use base64::Engine;
    let mime = if bytes.len() >= 4 && bytes.starts_with(b"OggS") {
        "audio/ogg"
    } else if bytes.len() >= 3 && (bytes.starts_with(b"ID3") || (bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)) {
        "audio/mpeg"
    } else {
        "audio/wav"
    };
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/* ------------------------------------------------------------------ */
/* 单测                                                                */
/* ------------------------------------------------------------------ */

#[cfg(test)]
mod tests {
    use super::*;

    const RIFLE: &str = r#"
WeaponData
{
    // 注释
    "Damage"        "33"
    "CycleTime"     "0.0875"
    "clip_size"     "50"
    "Range"         "3000"
    "printname"     "Assault Rifle"
    "CharacterViewmodelAddon"
    {
        "Coach" "models/weapons/arms/v_arms_coach_new.mdl"
    }
    SoundData
    {
        "single_shot" "Rifle.Fire"
        "shoot_incendiary" "Rifle.FireIncendiary"
    }
}
"#;

    #[test]
    fn parses_weapon_fields_and_sound_data() {
        let ws = parse_weapon_script("scripts/weapon_rifle.txt", RIFLE).unwrap();
        assert_eq!(ws.stem, "weapon_rifle");
        assert_eq!(ws.field("cycletime"), Some("0.0875"));
        assert_eq!(ws.field("clip_size"), Some("50"));
        assert_eq!(ws.print_name(), "Assault Rifle");
        assert_eq!(
            ws.sound_data,
            vec![
                ("single_shot".to_string(), "Rifle.Fire".to_string()),
                ("shoot_incendiary".to_string(), "Rifle.FireIncendiary".to_string()),
            ]
        );
        // 子块不能混进顶层字段
        assert!(ws.field("coach").is_none());
    }

    #[test]
    fn diff_ignores_formatting_and_finds_real_changes() {
        let base = parse_weapon_script("scripts/weapon_rifle.txt", RIFLE).unwrap();
        let modded_text = RIFLE
            .replace("\"33\"", "\"45\"")
            .replace("\"0.0875\"", "\"0.08750\"") // 数值相同，不算改
            .replace("\"50\"", "\"60\""); // 弹匣改了
        let cur = parse_weapon_script("scripts/weapon_rifle.txt", &modded_text).unwrap();
        let changes = diff_scripts(&base, &cur);
        let keys: Vec<&str> = changes.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, vec!["Damage", "clip_size"], "{changes:?}");
        assert_eq!(changes[0].label, "伤害");
        assert_eq!(changes[0].vanilla.as_deref(), Some("33"));
        assert_eq!(changes[0].current.as_deref(), Some("45"));
        assert_eq!(changes[1].label, "弹匣容量");
    }

    #[test]
    fn diff_reports_sound_data_change() {
        let base = parse_weapon_script("scripts/weapon_rifle.txt", RIFLE).unwrap();
        let mut cur = base.clone();
        cur.sound_data[0].1 = "Rifle.Fire2".to_string();
        let changes = diff_scripts(&base, &cur);
        assert!(changes.iter().any(|c| c.key == "SoundData"), "{changes:?}");
    }

    #[test]
    fn stats_use_mod_value_only_when_changed() {
        let base = parse_weapon_script("scripts/weapon_rifle.txt", RIFLE).unwrap();
        let mut cur = base.clone();
        cur.fields.insert("cycletime".into(), "0.05".into());
        let st = build_stats(Some(&base), Some(&cur));
        let ct = st.cycle_time.unwrap();
        assert_eq!(ct.value, "0.05");
        assert_eq!(ct.source, "mod");
        assert_eq!(ct.vanilla.as_deref(), Some("0.0875"));
        // 没改的字段仍标 vanilla
        let dmg = st.damage.unwrap();
        assert_eq!(dmg.value, "33");
        assert_eq!(dmg.source, "vanilla");
    }

    #[test]
    fn sound_events_parse_waves_and_rndwave() {
        let text = r#"
"Rifle.Fire"
{
    "pitch" "97,103"
    "wave" ")weapons/rifle/gunfire/rifle_fire_1.wav"
}
"SMG.Fire"
{
    "rndwave"
    {
        "wave" ">weapons/smg/gunfire/smg_fire_1.wav"
        "wave" "weapons\smg\gunfire\smg_fire_2.wav"
    }
}
"EmptyEvent"
{
    "channel" "CHAN_WEAPON"
}
"#;
        let evs = parse_sound_events(text);
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0].name, "Rifle.Fire");
        assert_eq!(evs[0].waves, vec!["sound/weapons/rifle/gunfire/rifle_fire_1.wav"]);
        assert_eq!(
            evs[1].waves,
            vec![
                "sound/weapons/smg/gunfire/smg_fire_1.wav",
                "sound/weapons/smg/gunfire/smg_fire_2.wav"
            ]
        );
    }

    #[test]
    fn classifies_fire_and_reload_events() {
        assert_eq!(classify("single_shot").0, "fire");
        assert_eq!(classify("clipin"), ("reload", 2, "插入弹匣"));
        assert_eq!(classify("cliplocked"), ("reload", 3, "弹匣锁紧"));
        assert_eq!(classify("loadshell"), ("reload", 6, "装填霰弹"));
        assert_eq!(classify("pump"), ("reload", 7, "泵动上膛"));
        assert_eq!(classify("deploy").0, "deploy");
        assert_eq!(classify("zoom").0, "zoom");
        // 榴弹发射器换弹事件要能拼成一套中文序列，别露出英文后缀
        assert_eq!(classify("latchopen"), ("reload", 1, "打开闭锁"));
        assert_eq!(classify("shellout"), ("reload", 2, "退出弹壳"));
        assert_eq!(classify("shellin"), ("reload", 3, "装填榴弹"));
        assert_eq!(classify("actionclosed"), ("reload", 5, "合上闭锁"));
        assert_eq!(classify("explode"), ("other", 0, "爆炸"));
        assert_eq!(classify("whatever").0, "other");
    }

    #[test]
    fn builds_sounds_with_family_and_sources() {
        let base_events_text = r#"
"Rifle.Fire"
{
    "wave" "weapons/rifle/gunfire/rifle_fire_1.wav"
}
"Rifle.ClipIn"
{
    "wave" "weapons/rifle/gunother/rifle_clip_in_1.wav"
}
"Rifle.ClipOut"
{
    "wave" "weapons/rifle/gunother/rifle_clip_out_1.wav"
}
"Pistol.Fire"
{
    "wave" "weapons/pistol/gunfire/pistol_fire.wav"
}
"#;
        let mut events = HashMap::new();
        for ev in parse_sound_events(base_events_text) {
            events.insert(ev.name.to_ascii_lowercase(), ev);
        }
        let ws = parse_weapon_script("scripts/weapon_rifle.txt", RIFLE).unwrap();
        let base_waves: HashSet<String> = events
            .values()
            .flat_map(|e| e.waves.iter().cloned())
            .collect();
        let mut mod_sounds = HashSet::new();
        mod_sounds.insert("sound/weapons/rifle/gunfire/rifle_fire_1.wav".to_string());
        let mod_event_names: HashSet<String> = HashSet::new();
        let sounds = build_sounds(&ws, &events, &mod_event_names, &mod_sounds, &base_waves);
        // 开火（SoundData）+ 家族里的换弹事件；Pistol 的不混进来
        let events_out: Vec<&str> = sounds.iter().map(|s| s.event.as_str()).collect();
        assert!(events_out.contains(&"Rifle.Fire"), "{events_out:?}");
        assert!(events_out.contains(&"Rifle.ClipIn"), "{events_out:?}");
        assert!(events_out.contains(&"Rifle.ClipOut"), "{events_out:?}");
        assert!(!events_out.contains(&"Pistol.Fire"), "{events_out:?}");
        let fire = sounds.iter().find(|s| s.event == "Rifle.Fire").unwrap();
        assert_eq!(fire.role, "fire");
        assert_eq!(fire.key, "single_shot");
        assert_eq!(fire.source, "mod");
        assert_eq!(fire.waves[0].source, "mod");
        let clip = sounds.iter().find(|s| s.event == "Rifle.ClipIn").unwrap();
        assert_eq!(clip.role, "reload");
        assert_eq!(clip.order, 2);
        assert_eq!(clip.key, "");
        // shoot_incendiary 在事件表里没有 → missing
        let inc = sounds.iter().find(|s| s.key == "shoot_incendiary").unwrap();
        assert!(inc.missing);
    }

    #[test]
    fn weapon_name_and_change_labels() {
        let ws = parse_weapon_script("scripts/weapon_rifle.txt", RIFLE).unwrap();
        assert_eq!(weapon_display_name(&ws), "M16 突击步枪");
        assert_eq!(field_label("CycleTime"), "射击间隔（射速）");
        assert_eq!(field_label("SomeUnknownKey"), "SomeUnknownKey");
    }

    #[test]
    fn wave_path_strips_control_prefixes() {
        assert_eq!(
            wave_path(">weapons/foo/bar.wav").as_deref(),
            Some("sound/weapons/foo/bar.wav")
        );
        assert_eq!(
            wave_path("@#(weapons\\foo\\b.wav").as_deref(),
            Some("sound/weapons/foo/b.wav")
        );
        assert_eq!(wave_path("weapons/foo/readme.txt"), None);
    }



}
