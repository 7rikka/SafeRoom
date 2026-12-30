//! 标签翻译与分类（移植自主线 `src/tags.ts`）。
//!
//! 工坊标签是英文枚举，内容标签是后端算出来的中文；筛选面板按中文名归类，
//! 同一套归类表同时服务「标签筛选」弹层与后续的标签显示。
#![allow(dead_code)]

/// 本地导入时后端打上的来源标签（与主线 `IMPORT_TAG` 一致）
pub const IMPORT_TAG: &str = "本地导入";

/// 工坊标签的中文显示名（只收常见且有确定含义的，未收录原样显示）
pub fn translate_tag(tag: &str, _lang: &str) -> String {
    if let Some((_, v)) = TAG_ZH.iter().find(|(k, _)| *k == tag) {
        return (*v).to_owned();
    }
    if let Some((_, v)) = TAG_ZH.iter().find(|(k, _)| k.eq_ignore_ascii_case(tag)) {
        return (*v).to_owned();
    }
    tag.to_owned()
}

/// 筛选面板里的一行文字：`Survivors` 在工坊分组里显示「幸存者」而不是内容标签的「角色」
pub fn workshop_tag_label(tag: &str) -> String {
    if tag == "Survivors" {
        return "幸存者".to_owned();
    }
    // 特感在工坊里玩家一律按英文原名认（Boomer / Charger …），中文译名反而对不上号
    if let Some(name) = ["Boomer", "Charger", "Hunter", "Jockey", "Smoker", "Spitter", "Tank", "Witch"]
        .iter()
        .find(|n| n.eq_ignore_ascii_case(tag))
    {
        return (*name).to_owned();
    }
    translate_tag(tag, "zh")
}

/// 工坊网页的标签分组标题（`Game Content` → 「游戏内容」），未收录的原样显示
pub fn translate_tag_group(label: &str) -> String {
    match label.trim() {
        "Game Content" => "游戏内容",
        "Game Modes" => "游戏模式",
        "Infected" => "感染者",
        "Survivors" => "幸存者",
        "Weapons" => "武器",
        "Items" => "物品",
        "Maps" => "地图",
        "Media" => "媒体",
        "Miscellaneous" => "杂项",
        "Other" => "其它",
        "Tools" => "工具",
        other => other,
    }
    .to_owned()
}

/// 一组标签按中文显示，去重（翻译后同名只留一个），保持原顺序
pub fn translate_tag_list(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let text = translate_tag(tag, "zh");
        if !out.iter().any(|t| *t == text) {
            out.push(text);
        }
    }
    out
}

const TAG_ZH: &[(&str, &str)] = &[
    ("Campaigns", "战役"),
    ("Campaign", "战役"),
    ("Versus", "对抗"),
    ("Survival", "生存"),
    ("Scavenge", "清道夫"),
    ("Realism Versus", "写实对抗"),
    ("Realism", "写实模式"),
    ("Co-op", "合作"),
    ("Single Player", "单人"),
    ("Singleplayer", "单人"),
    ("Mutations", "突变模式"),
    ("ScavengeMode", "清道夫"),
    ("Maps", "地图"),
    ("Map", "地图"),
    ("Scripts", "脚本"),
    ("Survivors", "角色"),
    ("Survivor", "角色"),
    ("Sounds", "音效"),
    ("Sound", "音效"),
    ("Models", "模型"),
    ("Model", "模型"),
    ("Textures", "贴图"),
    ("Texture", "贴图"),
    ("Weapons", "武器"),
    ("Weapon", "武器"),
    ("Melee", "近战武器"),
    ("UI", "界面"),
    ("HUD", "界面 HUD"),
    ("Animations", "动作"),
    ("Particles", "粒子特效"),
    ("Sprays", "喷漆"),
    ("Spray", "喷漆"),
    ("Items", "物品"),
    ("Item", "物品"),
    ("Adrenaline", "肾上腺素"),
    ("Defibrillator", "除颤器"),
    ("Medkit", "医疗包"),
    ("Pills", "止痛药"),
    ("Rifle", "步枪"),
    ("Pistol", "手枪"),
    ("Shotgun", "霰弹枪"),
    ("SMG", "冲锋枪"),
    ("Sniper", "狙击枪"),
    ("Grenade Launcher", "榴弹发射器"),
    ("M60", "M60 机枪"),
    ("Throwable", "投掷物"),
    ("Special Infected", "特殊感染者"),
    ("Common Infected", "普通感染者"),
    ("Tank", "坦克"),
    ("Witch", "女巫"),
    ("Hunter", "猎人"),
    ("Smoker", "烟鬼"),
    ("Boomer", "呕吐者"),
    ("Charger", "冲撞者"),
    ("Jockey", "骑师"),
    ("Spitter", "吐酸者"),
    ("Zoey", "佐伊"),
    ("Louis", "路易斯"),
    ("Francis", "弗朗西斯"),
    ("Bill", "比尔"),
    ("Nick", "尼克"),
    ("Coach", "教练"),
    ("Ellis", "埃利斯"),
    ("Rochelle", "罗谢尔"),
    ("Other", "其它"),
    ("Miscellaneous", "杂项"),
    ("Fun", "趣味"),
    ("Music", "音乐"),
    ("Server", "服务器"),
    ("Tools", "工具"),
    ("Addon", "插件"),
];

const CONTENT_TAG_EN: &[(&str, &str)] = &[
    ("地图", "Map"),
    ("战役脚本", "Campaign Scripts"),
    ("幸存者模型", "Survivor Models"),
    ("感染者模型", "Infected Models"),
    ("武器模型", "Weapon Models"),
    ("场景模型", "Prop Models"),
    ("模型", "Models"),
    ("幸存者贴图", "Survivor Textures"),
    ("感染者贴图", "Infected Textures"),
    ("武器贴图", "Weapon Textures"),
    ("模型贴图", "Model Textures"),
    ("界面 HUD", "UI / HUD"),
    ("喷漆", "Spray"),
    ("粒子特效", "Particles"),
    ("材质贴图", "Textures"),
    ("音乐", "Music"),
    ("音效", "Sounds"),
    ("玩法脚本", "VScript"),
    ("数值调整", "Gameplay Tweaks"),
    ("字幕文本", "Captions"),
    ("角色语音", "Voice Lines"),
    ("配置", "Config"),
    ("SourceMod插件", "SourceMod Plugin"),
    ("SourceMod插件源码", "SourceMod Plugin Source"),
    ("人物", "Survivor"),
    ("特感", "Special Infected"),
    ("武器", "Weapon"),
    ("物品", "Item"),
];


/// 分类表：`(key, 中文名, 英文名)`，顺序即面板里的分组顺序
pub const TAG_CATEGORIES: &[(&str, &str, &str)] = &[
    ("mode", "玩法模式", "Game Modes"),
    ("map", "地图", "Maps"),
    ("model", "模型", "Models"),
    ("texture", "贴图", "Textures"),
    ("audio", "音频", "Audio"),
    ("ui", "界面", "Interface"),
    ("effect", "特效", "Effects"),
    ("gameplay", "玩法", "Gameplay"),
    ("firearm", "枪械", "Firearms"),
    ("melee", "近战武器", "Melee"),
    ("infected", "感染者", "Infected"),
    ("role", "角色", "Survivors"),
    ("item", "物品", "Items"),
    ("sourcemod", "SourceMod插件", "SourceMod Plugin"),
    ("other", "其它", "Other"),
];

const MELEE_WEAPONS: &[&str] = &[
    "电锯", "撬棍", "高尔夫球杆", "警棍", "草叉", "武士刀", "砍刀", "铁锹", "棒球棍", "板球棍",
    "平底锅", "吉他", "小刀", "斧头",
];

fn category_members(key: &str) -> &'static [&'static str] {
    match key {
        "mode" => &["战役", "对抗", "生存", "清道夫", "写实对抗", "写实模式", "合作", "单人", "突变模式"],
        "map" => &["地图"],
        "model" => &["模型", "场景模型", "幸存者模型", "感染者模型", "武器模型", "动作"],
        "texture" => &["贴图", "模型贴图", "材质贴图", "幸存者贴图", "感染者贴图", "武器贴图"],
        "audio" => &["音效", "音乐", "角色语音"],
        "ui" => &["界面", "界面 HUD", "字幕文本"],
        "effect" => &["粒子特效", "喷漆"],
        "gameplay" => &["脚本", "玩法脚本", "战役脚本", "数值调整", "配置"],
        "firearm" => &["武器", "步枪", "手枪", "霰弹枪", "冲锋枪", "狙击枪", "榴弹发射器", "M60 机枪", "投掷物"],
        "melee" => &[
            "近战武器", "电锯", "撬棍", "高尔夫球杆", "警棍", "草叉", "武士刀", "砍刀", "铁锹",
            "棒球棍", "板球棍", "平底锅", "吉他", "小刀", "斧头",
        ],
        "infected" => &[
            "特殊感染者", "普通感染者", "坦克", "女巫", "猎人", "烟鬼", "呕吐者", "冲撞者", "骑师", "吐酸者",
        ],
        "role" => &["角色", "佐伊", "路易斯", "弗朗西斯", "比尔", "尼克", "教练", "埃利斯", "罗谢尔"],
        "item" => &["物品", "医疗包", "除颤器", "肾上腺素", "止痛药"],
        "sourcemod" => &["SourceMod插件", "SourceMod插件源码"],
        _ => &["其它", "杂项", "趣味", "服务器", "工具", "插件"],
    }
}

/// 标签（中文名）→ 分类 key；认不出来归「其它」
pub fn category_key_of(zh: &str) -> &'static str {
    if let Some(at) = zh.find(" · ") {
        let prefix = &zh[..at];
        let name = &zh[at + 3..];
        match prefix {
            "武器" => {
                return if MELEE_WEAPONS.contains(&name) { "melee" } else { "firearm" };
            }
            "人物" => return "role",
            "特感" => return "infected",
            "物品" => return "item",
            _ => {}
        }
    }
    for (key, _, _) in TAG_CATEGORIES {
        if *key == "other" {
            continue;
        }
        if category_members(key).contains(&zh) {
            return key;
        }
    }
    "other"
}

/// 标签中文名（用于分组与搜索）
pub fn zh_name(tag: &str, source: &str) -> String {
    if source == "content" {
        tag.to_owned()
    } else {
        translate_tag(tag, "zh")
    }
}

/// 精细标签（`武器 · AK-47`）在分组内只显示去掉前缀的名字
pub fn bare_subject(zh: &str) -> Option<&str> {
    let at = zh.find(" · ")?;
    let prefix = &zh[..at];
    if ["武器", "人物", "特感", "物品"].contains(&prefix) {
        Some(&zh[at + 3..])
    } else {
        None
    }
}
