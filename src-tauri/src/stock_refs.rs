//! 原版 `pak01` 里「点名过」的文件路径。
//!
//! 质检判冗余时不能只看 MOD 自己包内的引用边：很多替换包只是把原版已有的同名文件
//! 换掉，引用方还在原版的 `scripts/game_sounds_*.txt` 里。比如近战武器的
//! `sound/weapons/katana/*.wav`，原版音效脚本明确写了这些路径，MOD 里的同名文件
//! 会被照常加载，不能算冗余。
//!
//! 应用启动时读一次原版 pak01 的 soundscript，结果放在进程级缓存里；后面每次质检
//! 只要查表。读不到游戏目录 / pak01 时缓存为空，行为退回「只看包内引用」。

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use crate::l4d2::vpk::VpkArchive;

/// 目标路径（规范小写、带 `sound/` 前缀） → 引用它的原版脚本路径。
static STOCK_REFS: OnceLock<HashMap<String, String>> = OnceLock::new();

/// 应用启动时调一次；重复调用以第一次为准。
pub fn init(game_dir: Option<&str>) {
    let _ = STOCK_REFS.set(load(game_dir));
}

pub fn get() -> &'static HashMap<String, String> {
    STOCK_REFS.get_or_init(HashMap::new)
}

fn load(game_dir: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(dir) = game_dir else { return out };
    let pak = Path::new(dir).join("left4dead2").join("pak01_dir.vpk");
    let Ok(vpk) = VpkArchive::open(&pak) else { return out };

    for entry in &vpk.entries {
        let key = entry.path.to_ascii_lowercase();
        if !key.starts_with("scripts/") || !key.ends_with(".txt") {
            continue;
        }
        // game_sounds_weapons.txt 才 56KB；设个上限避免手改坏文件把质检拖住
        if entry.preload.len() + entry.length as usize > 2 * 1024 * 1024 {
            continue;
        }
        let Ok(data) = vpk.read_entry(entry) else { continue };
        for target in soundscript_waves(&data) {
            out.entry(target).or_insert_with(|| entry.path.clone());
        }
    }
    out
}

/// 从 soundscript 文本里抠出 `"wave" ">weapons/foo/bar.wav"` 这样的值。
///
/// Source 的音效路径相对 `sound/` 目录，且可能带 `>`（流式）、`)`（不延迟）
/// 等前缀；这些前缀不是文件名的一部分，必须先剥掉。
fn soundscript_waves(data: &[u8]) -> Vec<String> {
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
        let value = value.replace('\\', "/").to_ascii_lowercase();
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
