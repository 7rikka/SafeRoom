//! 试听排程：把主线 `QcDialog.vue` / `WeaponResourcesTool.vue` 的 Web Audio 时间轴逻辑搬到 Rune 版。
//!
//! - 枪械连发：每发开火声 + 模型动画里定义的动作声（拉栓 / 泵动 / 单发装填的整套装填），
//!   开火声在下一发起点掐断（同一武器声道），动作声跟播到有声终点；
//! - 换弹：按事件先后顺序逐条播，霰弹的「装填霰弹」按弹匣量重复（最多 12 发）；
//! - 电锯：启动 → 怠速（掐断）→ 全速锯切（掐断）+ 锯切血肉 → 熄火 的预设流程；
//! - 爪击：挥空 / 命中分开试听（坦克为重拳 / 击倒重击）；
//! - 电击器：先充电（UseStart）再电击除颤。
//!
//! 音频解码 / 混音 / 播放由 [`crate::audition`] 完成；这里只负责「排哪些声音、什么时候响」。

use crate::audition::{Audition, Clip, Timeline};
use crate::weapon_res::{self, ItemDetail};
use crate::weapons::{self, FireCycle, WeaponInfo, WeaponSound};
use crate::App;

/* ------------------------------------------------------------------ */
/* 通用小工具                                                          */
/* ------------------------------------------------------------------ */

pub fn playable(s: &WeaponSound) -> bool {
    !s.missing && s.waves.iter().any(|w| w.source != "missing")
}

pub fn wave_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// 射击循环里的动作事件 → 可播声音（优先同名，其次按事件后缀匹配）
pub fn action_sound<'a>(sounds: &'a [WeaponSound], event: &str) -> Option<&'a WeaponSound> {
    let low = event.to_lowercase();
    if let Some(s) = sounds.iter().find(|s| s.event.to_lowercase() == low && playable(s)) {
        return Some(s);
    }
    let suffix = low.rsplit('.').next().unwrap_or(&low).to_owned();
    let tail = format!(".{suffix}");
    sounds
        .iter()
        .find(|s| playable(s) && s.event.to_lowercase().ends_with(&tail))
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// 从一个事件的全部可播 wave 里随机挑一条（每次独立随机，可重复，和游戏 RandomInt 一致）
pub fn pick_clip(a: &Audition, snd: &WeaponSound) -> Option<Clip> {
    let pool: Vec<Clip> = snd
        .waves
        .iter()
        .filter(|w| w.source != "missing")
        .filter_map(|w| a.clip(&w.path).cloned())
        .collect();
    if pool.is_empty() {
        return None;
    }
    let i = (nanos() % pool.len() as u128) as usize;
    Some(pool[i].clone())
}

/* ------------------------------------------------------------------ */
/* 时间轴构建（纯函数，只读解码缓存）                                  */
/* ------------------------------------------------------------------ */

/// 连发时间轴：一次射击 = 开火声 + 模型动画里定义的动作声（拉栓、推栓、泵动，或单发装填的整套装填）。
/// - 开火声排在每发起点，到下一发开火时掐掉上一发（最后 6ms 淡出），最后一发放完整段尾音；
/// - 动作声不会被下一发顶掉，按模型动画时间点跟播、放完整；
/// - 两发间隔 `gap` 由调用方给（单发装填武器取装填动画时长，而不是脚本里的 CycleTime）。
pub fn fire_timeline(
    a: &Audition,
    sounds: &[WeaponSound],
    fire_cycle: Option<&FireCycle>,
    gap: f32,
    sound: &WeaponSound,
    count: usize,
) -> Option<Timeline> {
    let mut actions: Vec<(f32, Clip)> = Vec::new();
    if let Some(fc) = fire_cycle {
        for act in &fc.actions {
            if !(act.at >= 0.0) {
                continue;
            }
            let Some(snd) = action_sound(sounds, &act.event) else {
                continue;
            };
            if let Some(c) = pick_clip(a, snd) {
                actions.push((act.at, c));
            }
        }
    }
    let gap = gap.max(0.03);
    let count = count.max(1);
    let mut t = Timeline::new();
    let mut any = false;
    for i in 0..count {
        let at = i as f32 * gap;
        let Some(fb) = pick_clip(a, sound) else {
            break;
        };
        any = true;
        if i + 1 < count {
            t.push(fb, at, at + gap, true);
        } else {
            let end = at + fb.audible();
            t.push(fb, at, end, false);
        }
        // 每发后的动作声（最后一发之后照样拉栓 / 装填）；落在下一发之后的动作会被下一发打断，不排
        for (act_at, clip) in &actions {
            if i + 1 < count && *act_at >= gap - 0.005 {
                continue;
            }
            let aat = at + *act_at;
            let aend = aat + clip.audible();
            t.push(clip.clone(), aat, aend, false);
        }
    }
    if any && !t.is_empty() {
        Some(t)
    } else {
        None
    }
}

/// 等间隔铺开同一事件 count 次（近战连挥：每一下都放到有声终点，可能互相重叠）
pub fn spread_timeline(a: &Audition, sound: &WeaponSound, count: usize, gap: f32) -> Timeline {
    let gap = gap.max(0.03);
    let mut t = Timeline::new();
    for i in 0..count.max(1) {
        let at = i as f32 * gap;
        let Some(clip) = pick_clip(a, sound) else {
            break;
        };
        let end = at + clip.audible();
        t.push(clip, at, end, false);
    }
    t
}

/// 顺序时间轴：一条放完（有声部分）再放下一条；`reps` 用于霰弹「装填霰弹」按弹匣量重复。
/// `gap` 是两条之间的间隔（质检 0，物品档案 0.03）。
pub fn seq_timeline(
    a: &Audition,
    list: &[(&WeaponSound, usize)],
    start_at: f32,
    gap: f32,
) -> Timeline {
    let mut t = Timeline::new();
    let mut cursor = start_at;
    let mut last_end = start_at;
    for (sound, reps) in list {
        let reps = (*reps).max(1);
        for _ in 0..reps {
            let Some(clip) = pick_clip(a, sound) else {
                break;
            };
            let end = cursor + clip.audible();
            t.push(clip, cursor, end, false);
            last_end = end;
            cursor = end + gap;
        }
    }
    t.total = if t.is_empty() { start_at } else { last_end.max(start_at) };
    t
}

/// 霰弹「装填霰弹」事件按弹匣容量重复，最多 12 发（再长试听没意义）
pub fn shell_count(clip_size: Option<f32>) -> usize {
    match clip_size {
        Some(n) if n > 0.0 => (n.round() as usize).clamp(1, 12),
        _ => 6,
    }
}

/// 换弹计划：按事件先后（拔匣 → 插匣 → 锁紧 → 拉栓 / 上膛 …），霰弹的「装填霰弹」按弹匣量重复
pub fn reload_timeline(
    a: &Audition,
    sounds: &[WeaponSound],
    shell: usize,
    start_at: f32,
    gap: f32,
) -> Timeline {
    let list: Vec<(&WeaponSound, usize)> = sounds
        .iter()
        .filter(|s| s.role == "reload" && playable(s))
        .map(|s| {
            let reps = if s.event.to_lowercase().contains("loadshell") {
                shell.max(1)
            } else {
                1
            };
            (s, reps)
        })
        .collect();
    seq_timeline(a, &list, start_at, gap)
}

/// 开火 + 换弹的时间轴：连发之后再接整段换弹（单发装填武器不补换弹）
pub fn fire_reload_timeline(
    a: &Audition,
    sounds: &[WeaponSound],
    fire_cycle: Option<&FireCycle>,
    gap: f32,
    sound: &WeaponSound,
    count: usize,
    has_reload: bool,
    shell: usize,
    reload_gap: f32,
) -> Option<Timeline> {
    let mut t = fire_timeline(a, sounds, fire_cycle, gap, sound, count)?;
    if has_reload {
        let start = if t.is_empty() { 0.0 } else { t.total + 0.09 };
        let rel = reload_timeline(a, sounds, shell, start, reload_gap);
        if !rel.is_empty() {
            t.append(rel);
        }
    }
    Some(t)
}

/* ------------------------------------------------------------------ */
/* 质检「武器」页签                                                     */
/* ------------------------------------------------------------------ */

pub fn reload_sounds(sounds: &[WeaponSound]) -> Vec<&WeaponSound> {
    sounds.iter().filter(|s| s.role == "reload" && playable(s)).collect()
}

pub fn deploy_sounds(sounds: &[WeaponSound]) -> Vec<&WeaponSound> {
    sounds.iter().filter(|s| s.role == "deploy" && playable(s)).collect()
}

pub fn zoom_sounds(sounds: &[WeaponSound]) -> Vec<&WeaponSound> {
    sounds.iter().filter(|s| s.role == "zoom" && playable(s)).collect()
}

pub fn qc_fire_options(info: &WeaponInfo) -> Vec<&WeaponSound> {
    info.sounds
        .iter()
        .filter(|s| s.role == "fire" && playable(s))
        .collect()
}

/// 连发试听用的开火声：优先 SoundData 的 single_shot，其次第一个可播的开火声；用户手动挑过的优先
pub fn qc_fire_event<'a>(info: &'a WeaponInfo, pick: &str) -> Option<&'a WeaponSound> {
    let opts = qc_fire_options(info);
    if opts.is_empty() {
        return None;
    }
    if !pick.is_empty() {
        if let Some(hit) = opts.iter().find(|s| s.event == pick) {
            return Some(*hit);
        }
    }
    opts.iter()
        .find(|s| s.key == "single_shot")
        .copied()
        .or_else(|| opts.first().copied())
}

fn stat_f32(v: Option<&crate::weapons::StatVal>) -> Option<f32> {
    v.and_then(|s| s.value.trim().parse::<f32>().ok()).filter(|n| n.is_finite())
}

pub fn qc_clip_size(info: &WeaponInfo) -> Option<f32> {
    stat_f32(info.stats.clip_size.as_ref())
}

/// 实际两发间隔（秒）：单发装填武器取装填动画时长（如榴弹 3.37 秒），不能只看脚本 CycleTime(0.5)；
/// 脚本把 CycleTime 删掉 / 写 0 时（如泵动霰弹枪脚本）取后端算出的开火动画时长。
pub fn qc_fire_interval(info: &WeaponInfo) -> f32 {
    let ct = stat_f32(info.stats.cycle_time.as_ref()).filter(|v| *v > 0.0).unwrap_or(0.1);
    let extra = info.fire_cycle.as_ref().and_then(|c| c.interval).unwrap_or(0.0);
    ct.max(extra).clamp(0.03, 30.0)
}

/// 连发间隔文字（射速）
pub fn qc_cycle_rate(info: &WeaponInfo) -> String {
    let ct = stat_f32(info.stats.cycle_time.as_ref());
    let sec = qc_fire_interval(info);
    let has_ct = ct.map(|v| v > 0.0).unwrap_or(false);
    let has_extra = info.fire_cycle.as_ref().and_then(|c| c.interval).is_some();
    if !has_ct && !has_extra {
        return "未知".to_owned();
    }
    let rpm = (60.0 / sec).round() as i64;
    let auto = info.fire_cycle.as_ref().map(|c| c.auto_reload).unwrap_or(false);
    if auto {
        format!("单发装填 · 约 {rpm} 发/分（间隔 {sec} 秒）")
    } else {
        format!("{rpm} 发/分 · 间隔 {sec} 秒")
    }
}

pub fn qc_shot_presets(info: &WeaponInfo) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = [1usize, 3, 5, 10]
        .iter()
        .map(|n| (*n, format!("{n} 发")))
        .collect();
    let clip = qc_clip_size(info).map(|n| n.round() as i64).unwrap_or(0);
    if clip > 0 && clip <= 150 {
        let clip = clip as usize;
        if !out.iter().any(|p| p.0 == clip) {
            out.push((clip, format!("整匣 {clip} 发")));
        }
    }
    out
}

/// 质检武器页的声音分组：`(中文分组名, 声音下标)`，按 开火 / 换弹 / 切枪 / 开镜 / 其他 排
pub fn qc_sound_groups(info: &WeaponInfo) -> Vec<(String, Vec<usize>)> {
    let mut out: Vec<(String, Vec<usize>)> = Vec::new();
    for (role, label) in [
        ("fire", "开火"),
        ("reload", "换弹"),
        ("deploy", "切枪"),
        ("zoom", "开镜"),
        ("other", "其他"),
    ] {
        let idx: Vec<usize> = info
            .sounds
            .iter()
            .enumerate()
            .filter(|(_, s)| s.role == role)
            .map(|(i, _)| i)
            .collect();
        if !idx.is_empty() {
            out.push((label.to_owned(), idx));
        }
    }
    out
}

/// 文本输入框里的枪数 → 1..=150（非法 / 空按 5）
pub fn parse_shots(edit: &rune::TextEdit) -> usize {
    let raw = edit.text.trim();
    match raw.parse::<f32>() {
        Ok(n) if n.is_finite() => (n.round() as i64).clamp(1, 150) as usize,
        _ => 5,
    }
}

fn qc_info(s: &App, wi: usize) -> Option<WeaponInfo> {
    s.qc_weapon_report
        .as_ref()
        .and_then(|r| r.weapons.get(wi))
        .cloned()
}

/// 预载质检 MOD 里这些声音事件的 wave（没缓存的才读）
fn preload_qc(s: &mut App, sounds: &[&WeaponSound]) {
    let mut paths: Vec<String> = Vec::new();
    for snd in sounds {
        for w in &snd.waves {
            if w.source != "missing" && s.audition.clip(&w.path).is_none() && !paths.contains(&w.path) {
                paths.push(w.path.clone());
            }
        }
    }
    if paths.is_empty() {
        return;
    }
    let Some(idx) = s.selected else { return };
    let Some(m) = s.mods.get(idx) else { return };
    let file = m.key.clone();
    let root = s.active_lib_root();
    for p in &paths {
        if let Ok(bytes) = weapons::sound_bytes(&root, &file, p) {
            s.audition.cache_bytes(p, &bytes);
        }
    }
}

fn start_timeline(s: &mut App, key: &str, label: &str, t: Timeline) {
    match t.mix() {
        Ok(audio) => {
            if let Err(e) = s.audition.play_mixed(key, label, audio) {
                s.toast_err(e);
            }
        }
        Err(e) => s.toast_err(e),
    }
}

fn qc_fire_needs<'a>(info: &'a WeaponInfo, sound: &'a WeaponSound, with_reload: bool) -> Vec<&'a WeaponSound> {
    let mut need: Vec<&WeaponSound> = vec![sound];
    if let Some(fc) = &info.fire_cycle {
        for act in &fc.actions {
            if let Some(x) = action_sound(&info.sounds, &act.event) {
                need.push(x);
            }
        }
    }
    if with_reload {
        need.extend(reload_sounds(&info.sounds));
    }
    need
}

/// 连发试听：开火 × N（含模型动画里每发后的拉栓 / 装填动作声）
pub fn play_qc_fire(s: &mut App, wi: usize) {
    let Some(info) = qc_info(s, wi) else { return };
    let Some(sound) = qc_fire_event(&info, &s.qc_fire_pick) else { return };
    let count = parse_shots(&s.qc_shots);
    let gap = qc_fire_interval(&info);
    let need = qc_fire_needs(&info, sound, false);
    preload_qc(s, &need);
    let key = format!("qc:fire:{}", info.key);
    let label = format!("开火 × {count}");
    match fire_timeline(&s.audition, &info.sounds, info.fire_cycle.as_ref(), gap, sound, count) {
        Some(t) => start_timeline(s, &key, &label, t),
        None => s.toast_err("没读到可播放的开火音频文件（MOD 和原版里都没有）。".to_owned()),
    }
}

/// 开火 + 换弹（单发装填武器不补换弹，开火过程里每发后已装填过）
pub fn play_qc_fire_reload(s: &mut App, wi: usize) {
    let Some(info) = qc_info(s, wi) else { return };
    let Some(sound) = qc_fire_event(&info, &s.qc_fire_pick) else { return };
    let count = parse_shots(&s.qc_shots);
    let gap = qc_fire_interval(&info);
    let auto = info.fire_cycle.as_ref().map(|c| c.auto_reload).unwrap_or(false);
    let has_reload = !reload_sounds(&info.sounds).is_empty() && !auto;
    let shell = shell_count(qc_clip_size(&info));
    let need = qc_fire_needs(&info, sound, has_reload);
    preload_qc(s, &need);
    let key = format!("qc:fire_reload:{}", info.key);
    let label = if has_reload {
        format!("开火 × {count} → 换弹")
    } else {
        format!("开火 × {count}")
    };
    match fire_reload_timeline(
        &s.audition,
        &info.sounds,
        info.fire_cycle.as_ref(),
        gap,
        sound,
        count,
        has_reload,
        shell,
        0.0,
    ) {
        Some(t) => start_timeline(s, &key, &label, t),
        None => s.toast_err("没读到可播放的开火 / 换弹音频文件。".to_owned()),
    }
}

/// 换弹：按事件先后顺序逐条播，霰弹「装填霰弹」按弹匣量重复
pub fn play_qc_reload(s: &mut App, wi: usize) {
    let Some(info) = qc_info(s, wi) else { return };
    let rel = reload_sounds(&info.sounds);
    if rel.is_empty() {
        return;
    }
    preload_qc(s, &rel);
    let shell = shell_count(qc_clip_size(&info));
    let t = reload_timeline(&s.audition, &info.sounds, shell, 0.0, 0.0);
    if t.is_empty() {
        s.toast_err("没读到可播放的换弹音频文件。".to_owned());
        return;
    }
    let key = format!("qc:reload:{}", info.key);
    start_timeline(s, &key, "换弹", t);
}

/// 切枪 / 开镜：按顺序逐条播
pub fn play_qc_role(s: &mut App, wi: usize, kind: &str) {
    let Some(info) = qc_info(s, wi) else { return };
    let (list, label) = match kind {
        "deploy" => (deploy_sounds(&info.sounds), "切枪"),
        "zoom" => (zoom_sounds(&info.sounds), "开镜"),
        _ => return,
    };
    if list.is_empty() {
        return;
    }
    preload_qc(s, &list);
    let pairs: Vec<(&WeaponSound, usize)> = list.iter().map(|snd| (*snd, 1)).collect();
    let t = seq_timeline(&s.audition, &pairs, 0.0, 0.0);
    if t.is_empty() {
        s.toast_err(format!("没读到可播放的{label}音频文件。"));
        return;
    }
    let key = format!("qc:{kind}:{}", info.key);
    start_timeline(s, &key, label, t);
}

/// 单条声音事件试听（随机挑一条 wave 放完整段有声内容）
pub fn play_qc_single(s: &mut App, wi: usize, si: usize) {
    let Some(info) = qc_info(s, wi) else { return };
    let Some(snd) = info.sounds.get(si).cloned() else { return };
    if !playable(&snd) {
        return;
    }
    preload_qc(s, &[&snd]);
    let t = seq_timeline(&s.audition, &[(&snd, 1)], 0.0, 0.0);
    if t.is_empty() {
        s.toast_err(format!("「{}」的音频文件读不到。", snd.event));
        return;
    }
    let key = format!("qc:single:{}:{}", info.key, snd.event);
    let label = format!("试听「{}」", snd.label);
    start_timeline(s, &key, &label, t);
}

/* ------------------------------------------------------------------ */
/* 工具箱「物品档案」                                                  */
/* ------------------------------------------------------------------ */

/// 角色分组顺序（物品档案）
pub const ITEM_ROLE_ORDER: [&str; 8] = ["fire", "use", "reload", "miss", "hit", "deploy", "zoom", "other"];

/// 按物品类别改措辞：枪械以外不用「切枪」
pub fn item_role_label(cat: &str, role: &str) -> String {
    let s = match role {
        "fire" => match cat {
            "gun" => "开火",
            "throw" => "投掷",
            "heal" => "使用",
            _ => "开火 / 使用",
        },
        "use" => "使用",
        "reload" => "换弹 / 上膛",
        "miss" => "挥空",
        "hit" => "命中",
        "deploy" => match cat {
            "gun" => "切枪",
            "melee" => "拔出",
            _ => "取出",
        },
        "zoom" => "开镜",
        "other" => "其它",
        other => other,
    };
    s.to_owned()
}

/// 物品档案的声音分组：按角色排，措辞按物品类别调整
pub fn item_sound_groups(d: &ItemDetail) -> Vec<(String, Vec<usize>)> {
    let mut out = Vec::new();
    for role in ITEM_ROLE_ORDER {
        let idx: Vec<usize> = d
            .sounds
            .iter()
            .enumerate()
            .filter(|(_, s)| s.role == role)
            .map(|(i, _)| i)
            .collect();
        if !idx.is_empty() {
            out.push((item_role_label(&d.category, role), idx));
        }
    }
    out
}

pub fn item_role_sounds<'a>(d: &'a ItemDetail, role: &str) -> Vec<&'a WeaponSound> {
    d.sounds
        .iter()
        .filter(|s| s.role == role && playable(s))
        .collect()
}

/// 脚本字段里取数字（clip_size / refire_delay 等）
pub fn item_field_number(d: &ItemDetail, key_lower: &str) -> Option<f32> {
    for g in &d.groups {
        for f in &g.fields {
            if f.key.eq_ignore_ascii_case(key_lower) {
                if let Ok(n) = f.value.trim().parse::<f32>() {
                    if n.is_finite() {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

pub fn item_clip_size(d: &ItemDetail) -> usize {
    match item_field_number(d, "clip_size") {
        Some(n) if n > 0.0 => n.round() as usize,
        _ => 0,
    }
}

/// 可播的开火声事件（主声音候选）
pub fn item_fire_options(d: &ItemDetail) -> Vec<&WeaponSound> {
    item_role_sounds(d, "fire")
}

/// 枪械的主声音：优先 SoundData 的 single_shot，其次第一个可播的开火声；用户手动挑过的优先
pub fn item_fire_sound<'a>(d: &'a ItemDetail, pick: &str) -> Option<&'a WeaponSound> {
    let opts = item_fire_options(d);
    if opts.is_empty() {
        return None;
    }
    if !pick.is_empty() {
        if let Some(hit) = opts.iter().find(|s| s.event == pick) {
            return Some(*hit);
        }
    }
    opts.iter()
        .find(|s| s.key == "single_shot")
        .copied()
        .or_else(|| opts.first().copied())
}

/// 主试听按钮要播的声音：枪械 = 开火声，近战 = 挥空声，物品 = 使用声（开火角色）
pub fn item_primary_sound<'a>(d: &'a ItemDetail, pick: &str) -> Option<&'a WeaponSound> {
    match d.cycle_kind.as_str() {
        "gun" => item_fire_sound(d, pick),
        "melee" => {
            let list = item_role_sounds(d, "miss");
            list.iter()
                .find(|s| s.key == "melee_miss")
                .copied()
                .or_else(|| list.first().copied())
        }
        "item" => item_fire_sound(d, pick).or_else(|| {
            d.sounds
                .iter()
                .find(|s| s.role == "use" && playable(s))
        }),
        _ => None,
    }
}

/// 电击器的充电音，用于在「电击除颤」之前按顺序连播
pub fn item_use_start<'a>(d: &'a ItemDetail) -> Option<&'a WeaponSound> {
    item_role_sounds(d, "use")
        .into_iter()
        .find(|s| s.event.to_lowercase().ends_with(".usestart"))
}

/// 电锯：没有单次开火 / 挥击事件，改用「启动 → 怠速 → 全速锯切 → 熄火」预设流程
pub fn item_is_chainsaw(d: &ItemDetail) -> bool {
    d.key == "weapon_chainsaw" || d.key == "melee/chainsaw"
}

/// 爪击分开试听：挥空、命中各一个按钮（坦克为重拳、击倒重击）；返回 `(按钮文字, 声音下标)`
pub fn item_claw_buttons(d: &ItemDetail) -> Vec<(String, usize)> {
    if d.category != "claw" {
        return Vec::new();
    }
    let pairs: [(&str, &str); 2] = if d.key == "weapon_tank_claw" {
        [("重拳命中", "hulkzombie.punch"), ("击倒重击", "hulkzombie.punchincap")]
    } else {
        [("挥空", "playerzombie.attackmiss"), ("命中", "playerzombie.attackhit")]
    };
    pairs
        .iter()
        .filter_map(|(label, name)| {
            let i = d
                .sounds
                .iter()
                .position(|s| playable(s) && s.event.eq_ignore_ascii_case(name))?;
            Some(((*label).to_owned(), i))
        })
        .collect()
}

/// 射速 / 挥击间隔 / 单次使用文字
pub fn item_rate_text(d: &ItemDetail) -> String {
    let auto = d.fire_cycle.as_ref().map(|c| c.auto_reload).unwrap_or(false);
    if let Some(sec) = d.cycle_sec {
        if sec > 0.0 {
            if d.cycle_kind == "gun" {
                let rpm = (60.0 / sec).round() as i64;
                if auto {
                    return format!("单发装填 · 约 {rpm} 发/分（间隔 {sec} 秒）");
                }
                return format!("{rpm} 发/分 · 间隔 {sec} 秒");
            }
            if d.cycle_kind == "melee" {
                return format!("挥击间隔 {sec} 秒");
            }
        }
    }
    if d.cycle_kind == "item" {
        return "单次使用".to_owned();
    }
    String::new()
}

pub fn item_shot_presets(d: &ItemDetail) -> Vec<(usize, String)> {
    if d.cycle_kind == "melee" {
        return [1usize, 3, 5, 10]
            .iter()
            .map(|n| (*n, format!("{n} 次")))
            .collect();
    }
    let mut out: Vec<(usize, String)> = [1usize, 3, 5, 10]
        .iter()
        .map(|n| (*n, format!("{n} 发")))
        .collect();
    let clip = item_clip_size(d);
    if clip > 0 && clip <= 150 && !out.iter().any(|p| p.0 == clip) {
        out.push((clip, format!("整匣 {clip} 发")));
    }
    out
}

fn item_d(s: &App) -> Option<ItemDetail> {
    s.wr_detail.clone()
}

/// 预载物品档案里这些声音事件的 wave（没缓存的才读）
fn preload_item(s: &mut App, sounds: &[&WeaponSound]) {
    let mut paths: Vec<String> = Vec::new();
    for snd in sounds {
        for w in &snd.waves {
            if w.source != "missing" && s.audition.clip(&w.path).is_none() && !paths.contains(&w.path) {
                paths.push(w.path.clone());
            }
        }
    }
    for p in &paths {
        if let Ok(bytes) = weapon_res::sound_bytes(p) {
            s.audition.cache_bytes(p, &bytes);
        }
    }
}

/// 开火 / 连挥 / 使用（主试听按钮）：枪械按间隔连发 + 动作声；近战连续挥击；物品单次使用
pub fn play_item_primary(s: &mut App) {
    let Some(d) = item_d(s) else { return };
    let Some(sound) = item_primary_sound(&d, &s.wr_fire_pick) else { return };
    let count = if d.cycle_kind == "gun" || d.cycle_kind == "melee" {
        parse_shots(&s.wr_shots)
    } else {
        1
    };
    let label = match d.cycle_kind.as_str() {
        "gun" => format!("开火 × {count}"),
        "melee" => format!("连挥 × {count}"),
        _ => format!("试听「{}」", sound.label),
    };
    let mut need: Vec<&WeaponSound> = vec![sound];
    if d.cycle_kind == "gun" {
        if let Some(fc) = &d.fire_cycle {
            for act in &fc.actions {
                if let Some(x) = action_sound(&d.sounds, &act.event) {
                    need.push(x);
                }
            }
        }
    }
    preload_item(s, &need);
    let gap = d.cycle_sec.unwrap_or(0.5);
    let t = match d.cycle_kind.as_str() {
        "gun" => fire_timeline(&s.audition, &d.sounds, d.fire_cycle.as_ref(), gap, sound, count),
        "melee" => Some(spread_timeline(&s.audition, sound, count, gap)),
        _ => Some(seq_timeline(&s.audition, &[(sound, 1)], 0.0, 0.03)),
    };
    match t {
        Some(t) if !t.is_empty() => {
            let key = format!("item:primary:{}", d.key);
            start_timeline(s, &key, &label, t);
        }
        _ => s.toast_err("没读到可播放的音频文件。".to_owned()),
    }
}

/// 开火 + 换弹（枪械；单发装填武器不补换弹）
pub fn play_item_fire_reload(s: &mut App) {
    let Some(d) = item_d(s) else { return };
    let Some(sound) = item_primary_sound(&d, &s.wr_fire_pick) else { return };
    let count = parse_shots(&s.wr_shots);
    let auto = d.fire_cycle.as_ref().map(|c| c.auto_reload).unwrap_or(false);
    let has_reload = !item_role_sounds(&d, "reload").is_empty() && !auto;
    let mut need: Vec<&WeaponSound> = vec![sound];
    if let Some(fc) = &d.fire_cycle {
        for act in &fc.actions {
            if let Some(x) = action_sound(&d.sounds, &act.event) {
                need.push(x);
            }
        }
    }
    need.extend(item_role_sounds(&d, "reload"));
    preload_item(s, &need);
    let gap = d.cycle_sec.unwrap_or(0.5);
    let shell = shell_count(Some(item_clip_size(&d) as f32));
    let label = if has_reload {
        format!("开火 × {count} → 换弹")
    } else {
        format!("开火 × {count}")
    };
    match fire_reload_timeline(
        &s.audition,
        &d.sounds,
        d.fire_cycle.as_ref(),
        gap,
        sound,
        count,
        has_reload,
        shell,
        0.03,
    ) {
        Some(t) => {
            let key = format!("item:fire_reload:{}", d.key);
            start_timeline(s, &key, &label, t);
        }
        None => s.toast_err("没读到可播放的音频文件。".to_owned()),
    }
}

/// 先充电再使用（电击器：UseStart → Use）
pub fn play_item_use_with_start(s: &mut App) {
    let Some(d) = item_d(s) else { return };
    let Some(sound) = item_primary_sound(&d, &s.wr_fire_pick) else { return };
    let Some(start) = item_use_start(&d) else { return };
    let label = format!("充电 + {}", sound.label);
    preload_item(s, &[start, sound]);
    let t = seq_timeline(&s.audition, &[(start, 1), (sound, 1)], 0.0, 0.03);
    if t.is_empty() {
        s.toast_err("没读到可播放的音频文件。".to_owned());
        return;
    }
    let key = format!("item:use_start:{}", d.key);
    start_timeline(s, &key, &label, t);
}

/// 爪击单独试听：挥空 / 命中（坦克为重拳 / 击倒重击）
pub fn play_item_claw(s: &mut App, si: usize, label: &str) {
    let Some(d) = item_d(s) else { return };
    let Some(snd) = d.sounds.get(si).cloned() else { return };
    preload_item(s, &[&snd]);
    let t = seq_timeline(&s.audition, &[(&snd, 1)], 0.0, 0.03);
    if t.is_empty() {
        s.toast_err("没读到可播放的音频文件。".to_owned());
        return;
    }
    let key = format!("item:claw:{}:{}", d.key, snd.event);
    start_timeline(s, &key, label, t);
}

/// 电锯预设流程：启动 → 怠速（掐断循环）→ 全速锯切（掐断循环）+ 锯切血肉 → 熄火
pub fn play_item_chainsaw(s: &mut App) {
    let Some(d) = item_d(s) else { return };
    let find = |name: &str| -> Option<&WeaponSound> {
        d.sounds
            .iter()
            .find(|s| s.event.eq_ignore_ascii_case(name) && playable(s))
    };
    let start = find("Chainsaw.Start");
    let idle = find("Chainsaw.Idle");
    let full = find("Chainsaw.FullThrottle");
    let gore = find("Chainsaw.Gore");
    let stop = find("Chainsaw.Stop").or_else(|| find("Chainsaw.Die"));
    // (声音, 起点, 掐断终点)
    let mut plan: Vec<(&WeaponSound, f32, Option<f32>)> = Vec::new();
    if let Some(x) = start {
        plan.push((x, 0.0, None));
    }
    if let Some(x) = idle {
        plan.push((x, 2.0, Some(4.5)));
    }
    if let Some(x) = full {
        plan.push((x, 4.5, Some(8.0)));
    }
    if let Some(x) = gore {
        plan.push((x, 5.0, None));
        plan.push((x, 6.6, None));
    }
    if let Some(x) = stop {
        plan.push((x, 8.0, None));
    }
    if plan.is_empty() {
        return;
    }
    let need: Vec<&WeaponSound> = plan.iter().map(|(x, _, _)| *x).collect();
    preload_item(s, &need);
    let mut t = Timeline::new();
    for (snd, at, cut_at) in &plan {
        let Some(clip) = pick_clip(&s.audition, snd) else { continue };
        match cut_at {
            Some(c) => t.push(clip, *at, *c, true),
            None => {
                let end = *at + clip.audible();
                t.push(clip, *at, end, false);
            }
        }
    }
    if t.is_empty() {
        s.toast_err("没读到可播放的音频文件。".to_owned());
        return;
    }
    let key = format!("item:chainsaw:{}", d.key);
    start_timeline(s, &key, "启动 → 怠速 → 全速锯切 → 熄火", t);
}

/// 换弹 / 切枪（拔出 / 取出） / 开镜：按顺序逐条播
pub fn play_item_role(s: &mut App, kind: &str) {
    let Some(d) = item_d(s) else { return };
    let list = item_role_sounds(&d, kind);
    if list.is_empty() {
        return;
    }
    let label = item_role_label(&d.category, kind);
    preload_item(s, &list);
    let pairs: Vec<(&WeaponSound, usize)> = list.iter().map(|snd| (*snd, 1)).collect();
    let t = seq_timeline(&s.audition, &pairs, 0.0, 0.03);
    if t.is_empty() {
        s.toast_err(format!("没读到可播放的{label}音频文件。"));
        return;
    }
    let key = format!("item:{kind}:{}", d.key);
    start_timeline(s, &key, &label, t);
}

/// 逐条试听某条声音的某个 wave：同一条正在播就暂停，再点续播
pub fn toggle_item_wave(s: &mut App, id: &str, label: &str, path: &str) {
    if s.audition.key == id {
        let cached = s.audition.clip(path).cloned();
        if let Some(clip) = cached {
            let _ = s.audition.toggle(id, label, &clip);
        }
        return;
    }
    if s.audition.clip(path).is_none() {
        let bytes = match weapon_res::sound_bytes(path) {
            Ok(b) => b,
            Err(e) => {
                s.toast_err(e.to_string());
                return;
            }
        };
        if !s.audition.cache_bytes(path, &bytes) {
            s.toast_err(format!("解码音效失败：{}", wave_name(path)));
            return;
        }
    }
    let clip = s.audition.clip(path).cloned();
    if let Some(clip) = clip {
        if let Err(e) = s.audition.toggle(id, label, &clip) {
            s.toast_err(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用本机游戏目录的真实官方数据跑一遍：音频解码 + 连发时间轴混音。
    /// 设了 `SR_GAME_DIR` 才跑（不把本机路径写进仓库）。
    #[test]
    fn item_rifle_real_data() {
        let Ok(dir) = std::env::var("SR_GAME_DIR") else { return; };
        crate::vanilla::init(Some(dir.as_str()));
        let d = weapon_res::detail("weapon_rifle").expect("detail");
        let mut a = Audition::new();
        let mut ok = 0usize;
        let mut bad = 0usize;
        for snd in &d.sounds {
            for w in &snd.waves {
                if w.source == "missing" {
                    continue;
                }
                match weapon_res::sound_bytes(&w.path) {
                    Ok(b) => {
                        if a.cache_bytes(&w.path, &b) {
                            ok += 1;
                        } else {
                            bad += 1;
                            eprintln!("decode fail: {}", w.path);
                        }
                    }
                    Err(e) => eprintln!("read fail {}: {e}", w.path),
                }
            }
        }
        eprintln!("decoded ok={ok} bad={bad} sounds={}", d.sounds.len());
        assert!(ok > 0, "no clip decoded");
        assert_eq!(bad, 0, "some clips failed to decode");
        let gap = d.cycle_sec.unwrap_or(0.5);
        let snd = item_fire_sound(&d, "").expect("fire sound");
        let t = fire_timeline(&a, &d.sounds, d.fire_cycle.as_ref(), gap, snd, 5).expect("fire timeline");
        let out = t.mix().expect("mix");
        eprintln!(
            "fire: steps={} total={:.3}s mixed={:.3}s sr={} ch={}",
            t.steps.len(),
            t.total,
            out.duration().as_secs_f32(),
            out.sample_rate(),
            out.channels()
        );
        assert!(t.steps.len() >= 5);
        assert!(out.duration().as_secs_f32() > 0.1);
        // 混好的片段交给播放器：静音放 80ms，确认位置在推进（验证 WASAPI 输出这条链路）
        let len = out.duration().as_secs_f32();
        let player = rune::AudioClipPlayer::open(out).expect("open audio output");
        player.set_volume(0.0);
        player.play();
        std::thread::sleep(std::time::Duration::from_millis(80));
        let pos = player.frame_position();
        player.stop();
        eprintln!("player pos={pos} total={} clip={len:.3}s", player.total_frames());
        assert!(pos > 0, "playback did not advance");
        // 换弹序列也能混出来
        let rel = reload_timeline(&a, &d.sounds, shell_count(Some(item_clip_size(&d) as f32)), 0.0, 0.03);
        if !rel.is_empty() {
            let rout = rel.mix().expect("reload mix");
            eprintln!("reload: steps={} total={:.3}s", rel.steps.len(), rout.duration().as_secs_f32());
        }
    }
}
