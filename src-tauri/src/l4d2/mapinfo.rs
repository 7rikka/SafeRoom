//! 从 VPK 里读「这是什么地图」。
//!
//! 地图包的信息不在 `addoninfo.txt` 里，而在两处：
//! - `missions/<campaign>.txt`：战役文件，写标题、作者、每个模式下的关卡顺序和关卡标题；
//! - `maps/*.bsp`：实际打出来的地图，能对上「这个分卷里到底有哪几关」。
//!
//! 战役文件本身是 KeyValues，用 `keyvalues` 的宽松解析器读——里面常混着大段 `//`
//! 注释、制表符和重复键（每个模式下的 `"1" "2" …`），严格解析器在这里没用。

use serde::{Deserialize, Serialize};

use crate::l4d2::keyvalues::{self, KvObject, KvValue};
use crate::l4d2::vpk::{decode_text, VpkArchive};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapInfo {
    /// 包里的战役文件（一般只有一份，合集包可能有多份）
    pub campaigns: Vec<MapCampaign>,
    /// 包里实际存在的 bsp（去掉 `maps/` 和 `.bsp`，小写）
    pub maps: Vec<String>,
    /// 有没有战役文件：没有时只能靠 bsp 名字列关卡，模式也无从得知
    pub has_mission: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapCampaign {
    /// 战役文件在包里的路径，例如 `missions/bts.txt`
    pub file: String,
    /// `Name`：服务器匹配战役用的短名，也是控制台里 `map` 之外最常用的标识
    pub name: String,
    /// `DisplayTitle`
    pub title: String,
    pub author: Option<String>,
    pub description: Option<String>,
    /// 支持的模式及各自关卡数（`coop` / `versus` / `survival` / `scavenge`）
    pub modes: Vec<MapMode>,
    /// 展示用的关卡表：优先取 coop，没有就取关卡最多的那个模式，再没有就取根下的数字键
    pub chapters: Vec<MapChapter>,
    /// 建图代码用的地图名：本包里有的第一关（`map <start_map>`）
    pub start_map: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapMode {
    pub key: String,
    pub chapters: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapChapter {
    /// 战役文件里的序号（`"1"` `"2"` …）；没有序号时按 bsp 名字排序后的位次
    pub index: u32,
    /// bsp 名，不含 `maps/` 和扩展名，例如 `l4d2_bts01_forest`
    pub map: String,
    /// `DisplayName`；官方图这里是 `#L4D360UI_…` 之类的本地化 token，原样带出去
    pub title: String,
    /// 这个 bsp 在不在当前包里：合集的每个分卷常常各自只带一两关
    pub in_vpk: bool,
}

/// 读一个 VPK 的地图信息；没有任何 bsp 也没有战役文件时返回 None。
pub fn read_map_info(vpk: &VpkArchive) -> Option<MapInfo> {
    let maps = collect_bsp(vpk);
    let mut campaigns = Vec::new();

    for entry in &vpk.entries {
        let path = entry.path.trim();
        let lower = path.to_ascii_lowercase();
        // 战役文件只认 `missions/*.txt`；根目录的 .txt 是说明文件，不是战役
        if !lower.starts_with("missions/") || !lower.ends_with(".txt") {
            continue;
        }
        let Ok(bytes) = vpk.read_entry(entry) else {
            continue;
        };
        let text = decode_text(&bytes);
        let Ok(root) = keyvalues::parse(&text) else {
            continue;
        };
        if let Some(campaign) = campaign_from(&root, path, &maps) {
            campaigns.push(campaign);
        }
    }

    if campaigns.is_empty() && maps.is_empty() {
        return None;
    }
    let has_mission = !campaigns.is_empty();
    // 没有战役文件：用 bsp 名字凑一份，界面就只有一份形状、不用分两套写法
    let mut info = MapInfo {
        campaigns,
        maps,
        has_mission,
    };
    if !has_mission {
        if let Some(synth) = campaign_from_maps(&info) {
            info.campaigns.push(synth);
        }
    }
    Some(info)
}

/// 包里的 bsp（小写、无序；顺序由战役文件决定）
fn collect_bsp(vpk: &VpkArchive) -> Vec<String> {
    vpk.entries
        .iter()
        .filter_map(|e| {
            let path = e.path.trim();
            let lower = path.to_ascii_lowercase();
            lower
                .strip_prefix("maps/")
                .and_then(|rest| rest.strip_suffix(".bsp"))
                .map(|name| name.to_string())
        })
        .collect()
}

fn campaign_from(root: &KvObject, file: &str, maps: &[String]) -> Option<MapCampaign> {
    // 正常写法是 `"mission" { … }`；老一点的包把战役名当根键、内容包在那一层里
    let mission = match keyvalues::get(root, "mission") {
        Some(KvValue::Obj(obj)) => obj,
        _ => {
            let blocks: Vec<&KvObject> = root
                .iter()
                .filter_map(|(_, v)| match v {
                    KvValue::Obj(o) => Some(o),
                    _ => None,
                })
                .collect();
            // 根下只有一个对象 → 那就是战役块；多个对象时分不清，干脆按根读
            if blocks.len() == 1 {
                blocks[0]
            } else {
                root
            }
        }
    };

    let name = keyvalues::get_str(mission, "Name")
        .unwrap_or_default()
        .trim()
        .to_string();
    let title = keyvalues::get_first_str(mission, &["DisplayTitle", "Name", "title"])
        .unwrap_or("")
        .to_string();
    let author = keyvalues::get_first_str(mission, &["Author", "author"]).map(str::to_string);
    let description = keyvalues::get_first_str(mission, &["Description", "description"])
        .map(str::to_string);

    let mut modes: Vec<MapMode> = Vec::new();
    let mut chapters: Vec<MapChapter> = Vec::new();

    if let Some(KvValue::Obj(block)) = keyvalues::get(mission, "modes") {
        // 每个模式一组关卡：`"coop" { "1" { "Map" … } }`
        let mut best: Option<Vec<MapChapter>> = None;
        for (key, value) in block {
            let KvValue::Obj(chunk) = value else {
                continue;
            };
            let list = chapters_in(chunk, maps);
            if list.is_empty() {
                continue;
            }
            modes.push(MapMode {
                key: key.clone(),
                chapters: list.len(),
            });
            let take = if key.eq_ignore_ascii_case("coop") {
                true
            } else {
                best.as_ref().map(|b| list.len() > b.len()).unwrap_or(true)
            };
            if take {
                best = Some(list);
            }
        }
        chapters = best.unwrap_or_default();
    }

    // 没有 modes 块（老格式）：根下的 `"1" "2" …` 直接就是关卡
    if chapters.is_empty() {
        chapters = chapters_in(mission, maps);
    }

    if name.is_empty() && title.is_empty() && chapters.is_empty() {
        return None;
    }

    // 建图代码优先给「本包里真有这一关」的那张：合集分卷里第一关可能根本不在包里
    let start_map = chapters
        .iter()
        .find(|c| c.in_vpk)
        .or_else(|| chapters.first())
        .map(|c| c.map.clone());
    Some(MapCampaign {
        file: file.to_string(),
        name,
        title,
        author,
        description,
        modes,
        chapters,
        start_map,
    })
}

/// 从一个对象里按数字键取关卡，按序号排序。
fn chapters_in(obj: &KvObject, maps: &[String]) -> Vec<MapChapter> {
    let mut out: Vec<MapChapter> = Vec::new();
    for (key, value) in obj {
        let Ok(index) = key.trim().parse::<u32>() else {
            continue;
        };
        let KvValue::Obj(chapter) = value else {
            continue;
        };
        let Some(map) = keyvalues::get_str(chapter, "Map") else {
            continue;
        };
        let map = map.trim().to_ascii_lowercase();
        if map.is_empty() {
            continue;
        }
        let title = keyvalues::get_str(chapter, "DisplayName")
            .unwrap_or_default()
            .trim()
            .to_string();
        let in_vpk = maps.iter().any(|m| m == &map);
        out.push(MapChapter {
            index,
            map,
            title,
            in_vpk,
        });
    }
    out.sort_by_key(|c| c.index);
    out
}

/// 包里没有战役文件时，用 bsp 名字凑一份关卡表（序号按名字排序）。
fn campaign_from_maps(info: &MapInfo) -> Option<MapCampaign> {
    if info.has_mission || info.maps.is_empty() {
        return None;
    }
    let mut names = info.maps.clone();
    names.sort();
    let chapters: Vec<MapChapter> = names
        .into_iter()
        .enumerate()
        .map(|(i, map)| MapChapter {
            // 没有战役文件就没有序号，用位次；标题留空，界面回落显示地图名
            index: i as u32 + 1,
            title: String::new(),
            in_vpk: true,
            map,
        })
        .collect();
    let start_map = chapters.first().map(|c| c.map.clone());
    Some(MapCampaign {
        file: String::new(),
        name: String::new(),
        title: String::new(),
        author: None,
        description: None,
        modes: Vec::new(),
        chapters,
        start_map,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_campaign(text: &str) -> MapCampaign {
        let root = keyvalues::parse(text).expect("kv");
        let maps = vec!["l4d2_bts01_forest".to_string(), "l4d2_bts02_station".to_string()];
        campaign_from(&root, "missions/bts.txt", &maps).expect("campaign")
    }

    #[test]
    fn reads_modes_and_chapters() {
        let text = r#"
            // 注释
            "mission"
            {
                "Name" "bts"
                "DisplayTitle" "Back To School"
                "Author" "someone"
                "modes"
                {
                    "coop"
                    {
                        "1" { "Map" "l4d2_bts01_forest" "DisplayName" "1: Forest" }
                        "2" { "Map" "l4d2_bts02_station" "DisplayName" "2: Station" }
                        "3" { "Map" "l4d2_bts03_town" "DisplayName" "3: Town" }
                    }
                    "survival"
                    {
                        "1" { "Map" "l4d2_bts03_town" "DisplayName" "Town" }
                    }
                }
            }
        "#;
        let c = parse_campaign(text);
        assert_eq!(c.name, "bts");
        assert_eq!(c.title, "Back To School");
        assert_eq!(c.author.as_deref(), Some("someone"));
        // coop 优先做展示关卡表，即使 survival 先出现
        assert_eq!(c.chapters.len(), 3);
        assert_eq!(c.chapters[0].map, "l4d2_bts01_forest");
        assert_eq!(c.chapters[0].title, "1: Forest");
        assert_eq!(c.start_map.as_deref(), Some("l4d2_bts01_forest"));
        assert_eq!(c.modes.len(), 2);
        assert_eq!(c.modes[0].key, "coop");
        assert_eq!(c.modes[1].chapters, 1);
        // 本包只有前两关
        assert!(c.chapters[0].in_vpk);
        assert!(!c.chapters[2].in_vpk);
    }

    #[test]
    fn legacy_root_chapters() {
        let text = r#"
            "campaign"
            {
                "DisplayTitle" "Old Style"
                "1" { "Map" "old01" }
                "2" { "Map" "old02" }
            }
        "#;
        let root = keyvalues::parse(text).expect("kv");
        let c = campaign_from(&root, "missions/old.txt", &[]).expect("campaign");
        assert_eq!(c.title, "Old Style");
        assert_eq!(c.chapters.len(), 2);
        assert_eq!(c.chapters[1].map, "old02");
        assert!(c.modes.is_empty());
        assert!(!c.chapters[0].in_vpk);
    }

    #[test]
    fn start_map_prefers_chapter_in_vpk() {
        let text = r#"
            "mission"
            {
                "DisplayTitle" "Part Four"
                "modes"
                {
                    "coop"
                    {
                        "1" { "Map" "part01" }
                        "2" { "Map" "part02" }
                    }
                }
            }
        "#;
        let root = keyvalues::parse(text).expect("kv");
        // 这个分卷只有第二关
        let c = campaign_from(&root, "missions/p.txt", &["part02".to_string()]).expect("campaign");
        assert_eq!(c.start_map.as_deref(), Some("part02"));
    }

    #[test]
    fn fallback_from_bsp_names() {
        let info = MapInfo {
            campaigns: Vec::new(),
            maps: vec!["b_map".into(), "a_map".into()],
            has_mission: false,
        };
        let c = campaign_from_maps(&info).expect("fallback");
        assert_eq!(c.chapters.len(), 2);
        assert_eq!(c.chapters[0].map, "a_map");
        assert_eq!(c.start_map.as_deref(), Some("a_map"));
    }
}
