//! 原版（官方）路径索引：判断一个 MOD 里的文件是不是「顶掉」了原版同名文件。
//!
//! 判据只有一条：**这条路径原版就有**。来源有两处，都要算：
//!
//! - **官方 VPK**：`left4dead2`、`left4dead2_dlc1..3`、`update` 各自的
//!   `pak01_dir.vpk`。只读目录树、不解包，五份加起来约 38000 条路径，几十毫秒。
//! - **散装文件**：`left4dead2/{sound,materials,models,scripts,…}` 下真实存在的文件。
//!   原版武士刀的 `sound/weapons/katana/*.wav` 就躺在散装目录里（VPK 里没有），
//!   只在 VPK 里找会漏掉「换音效」这一类最常见的覆盖。内容根直属的零散文件
//!   （`lights.rad`、`maplist.txt`、`gameinfo.txt`）与 `cfg/`、`reslists/` 也算。
//!
//! 顺带把原版音效脚本里的 `"wave"` 引用收进来：判冗余要用——MOD 换的同名音效，
//! 引用方还留在原版 `scripts/game_sounds_*.txt` 里，只看 MOD 包内会把它误判成没人用。
//!
//! 启动时读一次，结果放进程级缓存。读不到游戏目录（没装 / 路径变了）就退回空索引，
//! 行为退回「不标覆盖」，不会误报。换游戏目录要重启才生效——这里用 `OnceLock`
//! 只认第一次，和 `cdn_ip` / `netstat` 那几个缓存同一个取舍。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::l4d2::vpk::VpkArchive;

static VANILLA: OnceLock<Vanilla> = OnceLock::new();

/// 官方 pak 的位置与标签。标签直接显示在界面上，写短一点。
///
/// 顺序就是加载顺序：后面的会盖住前面的，所以同一条路径以最后命中的为准
/// （`update` 是补丁包，真实文件也确实以它为准）。
const PAKS: &[&str] = &["left4dead2", "left4dead2_dlc1", "left4dead2_dlc2", "left4dead2_dlc3", "update"];

/// 散装资源目录：这些顶层目录游戏会去读，里面的文件等同原版内容。
///
/// 只列引擎的搜索路径，`addons/`、`bin/`、`cfg/` 之外的杂项目录不碰。
const LOOSE_DIRS: &[&str] = &[
    "sound",
    "materials",
    "models",
    "scripts",
    "resource",
    "particles",
    "maps",
    "missions",
    "modes",
    "media",
    "scenes",
    "expressions",
];

/// 走散装目录的最大深度：正常资源最多七八层，防符号链接成环。
const MAX_DEPTH: usize = 12;

/// 内容根下、[`LOOSE_DIRS`] 之外还有两个引擎会读的小目录。
///
/// `cfg/`（`autoexec.cfg` / `listenserver.cfg`）和 `reslists/`（`engine.lst`）都在
/// 内容根直属位置，原来一个都没索引，MOD 换同名文件时不会被标成「覆盖原版」。
const ROOT_EXTRA_DIRS: &[&str] = &["cfg", "reslists"];

#[derive(Debug, Default)]
pub struct Vanilla {
    /// 规范化路径 → 来源标签（`pak01 · update` / `散装 · sound`）
    paths: HashMap<String, String>,
    /// 原版脚本点名的资源路径 → 写着它的脚本路径。
    ///
    /// 两类来源：音效脚本的 `"wave"`（换皮音效靠它才不会被判成没人用），
    /// 近战脚本的 `"sprite_active"`（HUD 图标，引擎按名字去 `materials/vgui/hud/` 找）。
    refs: HashMap<String, String>,
    /// 索引到的路径数（日志 / 调试用）
    pub count: usize,
}

/// 应用启动时调一次；重复调用以第一次为准。
pub fn init(game_dir: Option<&str>) {
    let _ = VANILLA.set(load(game_dir));
}

pub fn get() -> &'static Vanilla {
    VANILLA.get_or_init(Vanilla::default)
}

/// 这条路径原版有没有？有就返回来源标签。
pub fn source_of(path: &str) -> Option<&'static str> {
    get()
        .paths
        .get(&crate::qc::normalize(path))
        .map(String::as_str)
}

/// 原版脚本点名过的资源路径（音效 + HUD 图标），判冗余时用。
pub fn script_refs() -> &'static HashMap<String, String> {
    &get().refs
}

fn load(game_dir: Option<&str>) -> Vanilla {
    let Some(dir) = game_dir else {
        return Vanilla::default();
    };
    let root = PathBuf::from(dir);
    let mut out = Vanilla::default();

    // ① 官方 pak：只要目录树，不解包
    for name in PAKS {
        let pak = root.join(name).join("pak01_dir.vpk");
        let Ok(vpk) = VpkArchive::open(&pak) else {
            continue;
        };
        let label = format!("pak01 · {name}");
        for entry in &vpk.entries {
            out.paths
                .insert(crate::qc::normalize(&entry.path), label.clone());
        }
        // 脚本点名过的资源：`"wave"`（音效）+ `"sprite_active"`（近战 HUD 图标）
        for entry in &vpk.entries {
            let key = entry.path.to_ascii_lowercase();
            if !key.starts_with("scripts/") || !key.ends_with(".txt") {
                continue;
            }
            // game_sounds_weapons.txt 才 56KB；设个上限避免手改坏文件把索引拖住
            if entry.preload.len() + entry.length as usize > 2 * 1024 * 1024 {
                continue;
            }
            let Ok(data) = vpk.read_entry(entry) else {
                continue;
            };
            let targets = soundscript_waves(&data)
                .into_iter()
                .chain(melee_sprites(&data));
            for target in targets {
                out.refs.entry(target).or_insert_with(|| entry.path.clone());
            }
        }
    }

    // ② 散装文件：后写覆盖前面的标签（散装本来就盖过 pak01）
    //
    // `left4dead2/` 是基础内容根；DLC 和 update 是另几个内容根，里面的散装资源
    // 有两种放法：`left4dead2_dlc1/left4dead2/sound/…`（整棵覆盖）和
    // `update/sound/…`。只扫 `left4dead2/` 会把它们全漏掉，判「覆盖原版」时就
    // 少一大片——update 换过的音效、DLC 补的贴图本来都算原版文件。
    for name in PAKS {
        let base = root.join(*name);
        let mut roots = vec![base.clone()];
        // 基础目录本身就是 `left4dead2`，再拼一层就是自己
        if *name != "left4dead2" {
            roots.push(base.join("left4dead2"));
        }
        for dir_root in roots {
            for sub in LOOSE_DIRS {
                let label = if *name == "left4dead2" {
                    format!("散装 · {sub}")
                } else {
                    format!("散装 · {name} · {sub}")
                };
                walk(&dir_root.join(sub), &format!("{sub}/"), &label, &mut out.paths, 0);
            }
            // 内容根直属文件（`lights.rad`、`maplist.txt`、`gameinfo.txt`）——
            // 它们不在任何 LOOSE_DIRS 里，漏了「覆盖原版」就会少数。
            // 只取直属文件，不递归：同一层还有 `addons/`，把玩家装的 MOD 索引成
            // 「原版」会把覆盖判定彻底搞反。
            let root_label = if *name == "left4dead2" {
                "散装 · 根".to_string()
            } else {
                format!("散装 · {name} · 根")
            };
            walk_root_files(&dir_root, &root_label, &mut out.paths);
            for extra in ROOT_EXTRA_DIRS {
                let label = if *name == "left4dead2" {
                    format!("散装 · {extra}")
                } else {
                    format!("散装 · {name} · {extra}")
                };
                walk(&dir_root.join(extra), &format!("{extra}/"), &label, &mut out.paths, 0);
            }
        }
    }

    out.count = out.paths.len();
    out
}

/// 只索引内容根**直属**的文件，不递归（`addons/` 就在同一层，见调用处）。
///
/// `.vpk` 要跳过：`update/pak01_002.vpk` 这类是官方的**搜索路径归档**，不是
/// 可覆盖的内容文件；不跳的话，包里带一个同名 `pak01_002.vpk` 就会被标成
/// 「覆盖原版」（其实引擎根本不把它当同名文件读）。
fn walk_root_files(dir: &Path, label: &str, out: &mut HashMap<String, String>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        if !entry.file_type().is_ok_and(|k| k.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.ends_with(".vpk") {
            continue;
        }
        out.insert(name, label.to_string());
    }
}

fn walk(dir: &Path, prefix: &str, label: &str, out: &mut HashMap<String, String>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if kind.is_dir() {
            walk(
                &entry.path(),
                &format!("{prefix}{name}/"),
                label,
                out,
                depth + 1,
            );
        } else if kind.is_file() {
            out.insert(format!("{prefix}{name}"), label.to_string());
        }
    }
}

/// 从 soundscript 文本里抠出 `"wave" ">weapons/foo/bar.wav"` 这样的值。
///
/// Source 的音效路径相对 `sound/` 目录，且可能带 `>`（流式）、`)`（不延迟）
/// 等前缀；这些前缀不是文件名的一部分，必须先剥掉。
pub(crate) fn soundscript_waves(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0usize;

    while let Some(pos) = lower[from..].find("\"wave\"") {
        let after_key = from + pos + "\"wave\"".len();
        let Some(q1) = text[after_key..].find('"') else { break };
        let value_start = after_key + q1 + 1;
        let Some(q2) = text[value_start..].find('"') else { break };
        let raw = &text[value_start..value_start + q2];

        let value = raw
            .trim()
            .trim_start_matches(|c: char| matches!(c, '>' | ')' | '#' | '*' | '@' | ' ' | '\t'));
        // 同脚本侧：`weapons\\katana\\x.wav`（双反斜杠）也要折成正常的相对路径
        let value = crate::qc::normalize(value);
        if value.ends_with(".wav") || value.ends_with(".mp3") || value.ends_with(".ogg") {
            let full = if value.starts_with("sound/") {
                value
            } else {
                format!("sound/{value}")
            };
            out.push(full);
        }

        from = value_start + q2 + 1;
    }
    out
}

/// 从近战武器脚本里抠出 HUD 图标名：`"sprite_active" "icon_katana"`。
///
/// 脚本只写名字，引擎自己去 `materials/vgui/hud/<名字>.vmt` 找——所以这里直接
/// 补成材质路径。名字里已经带目录的（少见）按原样处理。
pub(crate) fn melee_sprites(data: &[u8]) -> Vec<String> {
    const KEYS: &[&str] = &["sprite_active", "sprite_inactive", "sprite"];
    let text = String::from_utf8_lossy(data);
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    for key in KEYS {
        let mut from = 0usize;
        while let Some(pos) = lower[from..].find(key) {
            let at = from + pos + key.len();
            from = at;
            // `sprite` 是 `sprite_active` 的前缀，靠这个跳过，避免同一个值记两遍
            if lower
                .as_bytes()
                .get(at)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                continue;
            }
            // 键自己带引号（`"sprite_active" "icon_katana"`）：先把键的右引号吃掉，
            // 否则下面找到的第一个引号就是它，取到的是一个空格
            let mut rest = at;
            if text.as_bytes().get(rest) == Some(&b'"') {
                rest += 1;
            }
            let Some(q1) = text[rest..].find('"') else { break };
            let start = rest + q1 + 1;
            let Some(q2) = text[start..].find('"') else { break };
            from = start + q2 + 1;
            let name = crate::qc::normalize(text[start..start + q2].trim());
            if name.is_empty() || name.starts_with('-') {
                continue;
            }
            let path = if name.starts_with("materials/") {
                name
            } else if name.contains('/') {
                format!("materials/{name}")
            } else {
                format!("materials/vgui/hud/{name}.vmt")
            };
            let path = if path.ends_with(".vmt") {
                path
            } else {
                format!("{path}.vmt")
            };
            out.push(path);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn melee_sprite_resolves_to_hud_material() {
        // 近战脚本只写图标名字（`scripts/melee/katana.txt`：sprite_active "icon_katana"），
        // 引擎按名字去 materials/vgui/hud/ 找。认不出来就会把 HUD 图标当成没人用的文件。
        let data = br#"
        MeleeWeaponData
        {
            "viewmodel"     "models/weapons/melee/v_katana.mdl"
            "sprite_active" "icon_katana"
            "sprite_inactive" "icon_katana_off"
        }
        "#;
        let got = melee_sprites(data);
        assert!(got.contains(&"materials/vgui/hud/icon_katana.vmt".to_string()), "{got:?}");
        assert!(got.contains(&"materials/vgui/hud/icon_katana_off.vmt".to_string()), "{got:?}");
    }

    #[test]
    fn soundscript_strips_prefix_and_adds_sound_root() {
        let data = br#"
        "Katana.Miss"
        {
            "rndwave"
            {
                "wave"  ")weapons/katana/katana_swing_miss1.wav"
                "wave"  ">weapons/katana/katana_swing_miss2.wav"
            }
        }
        "Katana.ImpactFlesh"
        {
            "wave"  "weapons\katana\melee_katana_01.wav"
        }
        "#;
        let got = soundscript_waves(data);
        assert_eq!(
            got,
            vec![
                "sound/weapons/katana/katana_swing_miss1.wav".to_string(),
                "sound/weapons/katana/katana_swing_miss2.wav".to_string(),
                "sound/weapons/katana/melee_katana_01.wav".to_string(),
            ]
        );
    }

    #[test]
    fn empty_index_when_game_dir_missing() {
        // 没装游戏 / 路径写错：不 panic，也不标覆盖
        assert!(load(None).paths.is_empty());
        assert!(load(Some("Z:\\nope")).paths.is_empty());
    }

    #[test]
    fn loose_files_at_content_root_are_indexed() {
        // 内容根直属的零散文件与 `cfg/`、`reslists/`：300 包复核里
        // `lights.rad`、`cfg/autoexec.cfg`、`maplist.txt`、`reslists/engine.lst`
        // 四个都没被索引，MOD 换了同名文件也不标「覆盖原版」。
        let root = std::env::temp_dir().join("l4d2_vanilla_root_test");
        let _ = std::fs::remove_dir_all(&root);
        let mk = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        };
        mk("left4dead2/lights.rad");
        mk("left4dead2/maplist.txt");
        mk("left4dead2/cfg/autoexec.cfg");
        mk("left4dead2/reslists/engine.lst");
        // `addons/` 在同一个目录里，但那是玩家装的 MOD，绝不能当成原版
        mk("left4dead2/addons/x/addoninfo.txt");
        // 官方搜索路径归档：不能被当成「可覆盖的内容文件」
        mk("left4dead2/pak01_002.vpk");

        let v = load(Some(root.to_str().unwrap()));
        assert_eq!(v.paths.get("lights.rad").map(String::as_str), Some("散装 · 根"));
        assert_eq!(v.paths.get("maplist.txt").map(String::as_str), Some("散装 · 根"));
        assert!(v.paths.contains_key("cfg/autoexec.cfg"), "{:?}", v.count);
        assert!(v.paths.contains_key("reslists/engine.lst"));
        assert!(!v.paths.keys().any(|k| k.starts_with("addons/")), "addons 不是原版");
        assert!(!v.paths.contains_key("pak01_002.vpk"), "vpk 归档不是内容文件");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn loose_files_of_dlc_and_update_are_indexed() {
        // DLC / update 是独立的内容根，散装资源各有两种放法：
        // `update/sound/…` 和 `left4dead2_dlc1/left4dead2/sound/…`。
        // 只扫 `left4dead2/` 时，这两个目录里的原版文件会被当成「MOD 新增」，不再标覆盖。
        let root = std::env::temp_dir().join("l4d2_vanilla_loose_dlc_test");
        let _ = std::fs::remove_dir_all(&root);
        let mk = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        };
        mk("left4dead2/sound/ui/click.wav");
        mk("update/sound/weapons/new_rifle.wav");
        mk("left4dead2_dlc1/left4dead2/materials/models/dlc_skin.vmt");

        let v = load(Some(root.to_str().unwrap()));
        assert!(v.paths.contains_key("sound/ui/click.wav"), "基础目录");
        assert_eq!(
            v.paths.get("sound/weapons/new_rifle.wav").map(String::as_str),
            Some("散装 · update · sound"),
            "update 下的散装音效"
        );
        assert_eq!(
            v.paths.get("materials/models/dlc_skin.vmt").map(String::as_str),
            Some("散装 · left4dead2_dlc1 · materials"),
            "DLC 整棵覆盖的布局"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
