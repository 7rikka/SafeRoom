//! 工具箱「人物资源」页：把官方游戏资源按具体人物归档，分成模型、贴图、脚本、语音四类。
//!
//! 数据源直接复用 [`crate::vanilla`] 的原版路径索引（启动时建好、每条路径都带
//! 生效来源），不另外扫盘：一条路径属于哪个人物、哪一类，全看路径命名规律
//! （见 [`classify`]），命中的资源带上生效来源（官方 VPK 或散装文件），前端
//! 据此预览——VPK 里的走 `vpk_entry_read`，散装的走 `game_file_read`。
//!
//! 人物分三组：幸存者 8 人（4 名 L4D2 + 4 名 L4D1）、特殊感染者 8 种、普通感染者。
//! 文件名里的内部代号与人物对应关系（`mechanic` = Ellis、`gambler` = Nick、
//! `producer` = Rochelle、`namvet` = Bill、`teenangst` = Zoey、`teengirl` = Zoey 的语音目录、
//! `biker` = Francis、`manager` = Louis、`hulk` = Tank）都写在各组定义里。

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use serde::Serialize;

use crate::l4d2::vpk::VpkArchive;
use crate::vanilla;

/// 四类资源在统计与筛选里的下标 / 键名
const CAT_MODEL: usize = 0;
const CAT_TEXTURE: usize = 1;
const CAT_SCRIPT: usize = 2;
const CAT_VOICE: usize = 3;
const CATEGORY_KEYS: [&str; 4] = ["model", "texture", "script", "voice"];

struct SurvivorDef {
    id: &'static str,
    name: &'static str,
    /// 中文定位（模型/语音目录用的内部代号，界面当副标题显示）
    role: &'static str,
    /// 模型与材质目录用的代号（`models/survivors/survivor_{model}.mdl` 等）
    model: &'static str,
    /// 语音目录代号（`sound/player/survivor/voice/{voice}/`）
    voice: &'static str,
    /// 脚本代号（`scripts/talker/{script}.txt`、`scripts/game_sounds_{script}*.txt`）
    script: &'static str,
}

const SURVIVORS: &[SurvivorDef] = &[
    SurvivorDef { id: "coach", name: "Coach", role: "教练", model: "coach", voice: "coach", script: "coach" },
    SurvivorDef { id: "ellis", name: "Ellis", role: "机械师", model: "mechanic", voice: "mechanic", script: "mechanic" },
    SurvivorDef { id: "nick", name: "Nick", role: "赌徒", model: "gambler", voice: "gambler", script: "gambler" },
    SurvivorDef { id: "rochelle", name: "Rochelle", role: "制作人", model: "producer", voice: "producer", script: "producer" },
    SurvivorDef { id: "bill", name: "Bill", role: "老兵", model: "namvet", voice: "namvet", script: "namvet" },
    SurvivorDef { id: "zoey", name: "Zoey", role: "少女", model: "teenangst", voice: "teengirl", script: "teengirl" },
    SurvivorDef { id: "francis", name: "Francis", role: "飞车党", model: "biker", voice: "biker", script: "biker" },
    SurvivorDef { id: "louis", name: "Louis", role: "经理", model: "manager", voice: "manager", script: "manager" },
];

struct SpecialDef {
    id: &'static str,
    name: &'static str,
    role: &'static str,
    /// 模型文件名里可能出现的代号（Boomer 还有女性变体 `boomette`）
    models: &'static [&'static str],
    /// 材质目录与第一人称手部贴图里的代号
    material: &'static str,
    /// 语音 / 音效目录代号（`sound/player/{sound}/`）
    sound: &'static str,
    /// `scripts/weapon_{claw}_claw.txt` 的代号；Witch 没有爪击脚本
    claw: Option<&'static str>,
}

const SPECIALS: &[SpecialDef] = &[
    SpecialDef { id: "boomer", name: "Boomer", role: "呕吐者", models: &["boomer", "boomette"], material: "boomer", sound: "boomer", claw: Some("boomer") },
    SpecialDef { id: "hunter", name: "Hunter", role: "猎人", models: &["hunter"], material: "hunter", sound: "hunter", claw: Some("hunter") },
    SpecialDef { id: "smoker", name: "Smoker", role: "烟鬼", models: &["smoker"], material: "smoker", sound: "smoker", claw: Some("smoker") },
    SpecialDef { id: "spitter", name: "Spitter", role: "吐酸者", models: &["spitter"], material: "spitter", sound: "spitter", claw: Some("spitter") },
    SpecialDef { id: "jockey", name: "Jockey", role: "骑师", models: &["jockey"], material: "jockey", sound: "jockey", claw: Some("jockey") },
    SpecialDef { id: "charger", name: "Charger", role: "冲锋者", models: &["charger"], material: "charger", sound: "charger", claw: Some("charger") },
    SpecialDef { id: "tank", name: "Tank", role: "坦克", models: &["hulk"], material: "hulk", sound: "tank", claw: Some("tank") },
    SpecialDef { id: "witch", name: "Witch", role: "女巫", models: &["witch"], material: "witch", sound: "witch", claw: None },
];

const COMMON: (&str, &str, &str) = ("common", "Common", "普通感染者");

fn special_index(id: &str) -> usize {
    SPECIALS.iter().position(|d| d.id == id).unwrap_or(0)
}

fn common_index() -> usize {
    SURVIVORS.len() + SPECIALS.len()
}

/// 一条归档到人物名下的资源。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterResource {
    /// 资源路径（相对游戏内容根，正斜杠、小写）
    pub path: String,
    /// 文件名（路径最后一段）
    pub name: String,
    /// 扩展名（小写，不带点）
    pub ext: String,
    /// `model` / `texture` / `script` / `voice`
    pub category: &'static str,
    /// 生效来源是 `vpk` 还是 `loose`
    pub source_kind: &'static str,
    /// 生效来源的标签（`pak01 · update` / `散装 · sound`）
    pub source_label: String,
    /// 生效来源的实际路径：VPK 是 `pak01_dir.vpk` 的完整路径，散装是文件本身的完整路径
    pub source_path: String,
    /// 引用这条资源的原版脚本路径（可能有多条；语音主要是 `scripts/game_sounds_*.txt`）
    pub refs: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterCounts {
    pub model: usize,
    pub texture: usize,
    pub script: usize,
    pub voice: usize,
    pub total: usize,
}

impl CharacterCounts {
    fn add(&mut self, cat: usize) {
        match cat {
            CAT_MODEL => self.model += 1,
            CAT_TEXTURE => self.texture += 1,
            CAT_SCRIPT => self.script += 1,
            _ => self.voice += 1,
        }
        self.total += 1;
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterSummary {
    pub id: &'static str,
    pub name: &'static str,
    pub role: &'static str,
    /// `survivor` / `infected`
    pub faction: &'static str,
    pub counts: CharacterCounts,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterCatalog {
    pub game_dir: Option<String>,
    pub characters: Vec<CharacterSummary>,
    /// 归档到人物的资源总数
    pub total: usize,
}

/// 引用脚本计数：给「语音按引用脚本分类」用；`path` 为空表示没有脚本直接引用。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefScriptCount {
    pub path: String,
    pub count: usize,
}

/// 文件类型（扩展名）计数：给界面第二层「文件类型」筛选与分组用。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtCount {
    pub ext: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterPage {
    pub id: String,
    pub category: String,
    /// 当前筛选（人物 + 分类 + 关键字 + 文件类型）命中的条数
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
    /// 当前人物 + 分类 + 关键字下各文件类型的数量（不受 `ext` / 引用脚本筛选影响）
    pub exts: Vec<ExtCount>,
    /// 同上，按引用脚本统计（语音分类用）
    pub ref_scripts: Vec<RefScriptCount>,
    pub items: Vec<CharacterResource>,
}

struct Catalog {
    summaries: Vec<CharacterSummary>,
    resources: Vec<Vec<CharacterResource>>,
    total: usize,
}

static CATALOG: OnceLock<Catalog> = OnceLock::new();

fn catalog_data() -> &'static Catalog {
    CATALOG.get_or_init(build)
}

fn build() -> Catalog {
    let mut summaries: Vec<CharacterSummary> = Vec::new();
    let mut resources: Vec<Vec<CharacterResource>> = Vec::new();

    for d in SURVIVORS {
        summaries.push(CharacterSummary {
            id: d.id,
            name: d.name,
            role: d.role,
            faction: "survivor",
            counts: CharacterCounts::default(),
        });
        resources.push(Vec::new());
    }
    for d in SPECIALS {
        summaries.push(CharacterSummary {
            id: d.id,
            name: d.name,
            role: d.role,
            faction: "infected",
            counts: CharacterCounts::default(),
        });
        resources.push(Vec::new());
    }
    summaries.push(CharacterSummary {
        id: COMMON.0,
        name: COMMON.1,
        role: COMMON.2,
        faction: "infected",
        counts: CharacterCounts::default(),
    });
    resources.push(Vec::new());

    for entry in vanilla::entries() {
        // 取生效来源（`finalize` 已把优先级最高的排在第一位）
        let Some(src) = entry.sources.first() else { continue };
        let path = entry.path.as_str();
        let hits = classify(path);
        if hits.is_empty() {
            continue;
        }
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        let ext = path
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_string();
        let refs = vanilla::script_refs_all()
            .get(path)
            .cloned()
            .unwrap_or_default();
        for (ci, cat) in hits {
            if let Some(bucket) = resources.get_mut(ci) {
                summaries[ci].counts.add(cat);
                bucket.push(CharacterResource {
                    path: path.to_string(),
                    name: name.clone(),
                    ext: ext.clone(),
                    category: CATEGORY_KEYS[cat],
                    source_kind: src.kind,
                    source_label: src.label.clone(),
                    source_path: src.path.clone(),
                    refs: refs.clone(),
                });
            }
        }
    }

    let mut total = 0usize;
    for bucket in resources.iter_mut() {
        // 分类 → 文件类型 → 路径：界面上按「模型 / 贴图 / 脚本 / 语音」再按扩展名分组显示
        bucket.sort_by(|a, b| {
            cat_rank(a.category)
                .cmp(&cat_rank(b.category))
                .then_with(|| a.ext.cmp(&b.ext))
                .then_with(|| a.path.cmp(&b.path))
        });
        total += bucket.len();
    }

    Catalog { summaries, resources, total }
}

fn cat_rank(key: &str) -> usize {
    CATEGORY_KEYS.iter().position(|k| *k == key).unwrap_or(9)
}

/// 目录 / 文件列表：不带缓存，给单测和 [`catalog`] 用。
pub fn catalog() -> CharacterCatalog {
    let data = catalog_data();
    CharacterCatalog {
        game_dir: vanilla::get().game_dir.clone(),
        characters: data.summaries.clone(),
        total: data.total,
    }
}

/// 按人物 + 分类 + 关键字 + 文件类型 + 引用脚本查询资源，分页返回。
///
/// `ext` / `ref_script` 传 `all` 表示不过滤；`ref_script` 传 `__none__` 表示只看
/// 没有脚本直接引用的资源。`exts` / `ref_scripts` 始终按「分类 + 关键字」统计，
/// 这样切到某一项后，筛选条上的其它数量不会跟着归零。
pub fn resources(
    id: &str,
    category: &str,
    query: &str,
    ext: &str,
    ref_script: &str,
    page: usize,
    page_size: usize,
) -> CharacterPage {
    let data = catalog_data();
    let page_size = page_size.clamp(10, 300);
    let category = category.trim();
    let ext = ext.trim().to_ascii_lowercase();
    let ext = if ext == "all" { "" } else { ext.as_str() };
    let ref_script = ref_script.trim();
    let ref_script = if ref_script == "all" { "" } else { ref_script };
    let needle = query.trim().replace('\\', "/").to_ascii_lowercase();

    let Some(ci) = data.summaries.iter().position(|c| c.id == id) else {
        return CharacterPage {
            id: id.to_string(),
            category: category.to_string(),
            total: 0,
            page: 1,
            page_size,
            exts: Vec::new(),
            ref_scripts: Vec::new(),
            items: Vec::new(),
        };
    };

    // 先按人物 + 分类 + 关键字筛一遍，同时统计各文件类型数量
    let base: Vec<&CharacterResource> = data.resources[ci]
        .iter()
        .filter(|r| {
            (category.is_empty() || category == "all" || r.category == category)
                && (needle.is_empty() || r.path.contains(&needle))
        })
        .collect();

    let mut ext_counts: HashMap<&str, usize> = HashMap::new();
    for r in &base {
        *ext_counts.entry(r.ext.as_str()).or_insert(0) += 1;
    }
    let mut exts: Vec<ExtCount> = ext_counts
        .into_iter()
        .map(|(ext, count)| ExtCount { ext: ext.to_string(), count })
        .collect();
    exts.sort_by(|a, b| a.ext.cmp(&b.ext));

    // 引用脚本统计（空串 = 没被任何脚本直接引用），按路径排序；无引用的排最前面
    let mut ref_counts: HashMap<&str, usize> = HashMap::new();
    for r in &base {
        if r.refs.is_empty() {
            *ref_counts.entry("").or_insert(0) += 1;
        } else {
            for s in &r.refs {
                *ref_counts.entry(s.as_str()).or_insert(0) += 1;
            }
        }
    }
    let mut ref_scripts: Vec<RefScriptCount> = ref_counts
        .into_iter()
        .map(|(path, count)| RefScriptCount { path: path.to_string(), count })
        .collect();
    ref_scripts.sort_by(|a, b| a.path.cmp(&b.path));

    let mut matched: Vec<&CharacterResource> = base
        .into_iter()
        .filter(|r| ext.is_empty() || r.ext == ext)
        .filter(|r| {
            if ref_script.is_empty() {
                true
            } else if ref_script == "__none__" {
                r.refs.is_empty()
            } else {
                r.refs.iter().any(|s| s == ref_script)
            }
        })
        .collect();

    // 语音分类按引用脚本分组（同一条语音被多个脚本引用时按第一条排）
    if category == "voice" {
        matched.sort_by(|a, b| {
            a.refs
                .first()
                .map(String::as_str)
                .unwrap_or("")
                .cmp(b.refs.first().map(String::as_str).unwrap_or(""))
                .then_with(|| a.path.cmp(&b.path))
        });
    }

    let total = matched.len();
    let pages = total.div_ceil(page_size).max(1);
    let page = page.clamp(1, pages);
    let start = (page - 1) * page_size;
    let items = matched
        .into_iter()
        .skip(start)
        .take(page_size)
        .cloned()
        .collect();

    CharacterPage {
        id: id.to_string(),
        category: category.to_string(),
        total,
        page,
        page_size,
        exts,
        ref_scripts,
        items,
    }
}

/* ---------------- 语音引用脚本原文片段 ---------------- */

/// 一条语音在某个脚本里的引用现场：连带上面的 `//` 注释一起返回。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRefContext {
    /// 引用脚本路径（`scripts/game_sounds_coach.txt`）
    pub script: String,
    /// 脚本来自哪个官方来源（VPK / 散装）
    pub source_label: String,
    /// 被引用的资源路径
    pub resource: String,
    /// soundscript 条目的名字（引号里的第一段）
    pub entry_name: String,
    /// 界面上直接显示的原文字段，含上方注释
    pub text: String,
    /// 单独摘出的注释（含 `//`），方便界面强调
    pub comment: Option<String>,
    /// 片段在脚本里的起止行号（1 起）
    pub line_start: usize,
    pub line_end: usize,
    /// 找不到时的说明；正常有片段时为 None
    pub note: Option<String>,
}

fn strip_comment(line: &str) -> &str {
    line.find("//").map(|i| &line[..i]).unwrap_or(line)
}

fn brace_delta(line: &str) -> i32 {
    let line = strip_comment(line);
    let open = line.bytes().filter(|b| *b == b'{').count() as i32;
    let close = line.bytes().filter(|b| *b == b'}').count() as i32;
    open - close
}

fn quoted_value(line: &str) -> Option<String> {
    let first = line.find('"')?;
    let rest = &line[first + 1..];
    let last = rest.find('"')?;
    Some(rest[..last].trim().to_string())
}

/// 取一行里 `"wave"` 后面的引号值，和 `vanilla::soundscript_waves` 同一套前缀清洗。
fn wave_value(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let at = lower.find("\"wave\"")?;
    let rest = &line[at + "\"wave\"".len()..];
    let q1 = rest.find('"')?;
    let after = &rest[q1 + 1..];
    let q2 = after.find('"')?;
    Some(after[..q2].trim().to_string())
}

fn normalized_wave(raw: &str) -> String {
    // 与 `vanilla::soundscript_waves` 同一套：前缀控制符（`@#`、`^`、`(`、`)`…）
    // 可以任意组合，统一剥掉开头所有非路径字符
    let value = raw
        .trim()
        .trim_start_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '/'));
    let value = crate::qc::normalize(value);
    if value.starts_with("sound/") {
        value.to_ascii_lowercase()
    } else {
        format!("sound/{value}").to_ascii_lowercase()
    }
}

fn read_script_bytes(script_key: &str) -> Option<(Vec<u8>, &'static str)> {
    let entry = vanilla::entries()
        .iter()
        .find(|e| e.path == script_key)?;
    let src = entry.sources.first()?;
    let bytes = if src.kind == "vpk" {
        let archive = VpkArchive::open(Path::new(&src.path)).ok()?;
        let hit = archive
            .entries
            .iter()
            .find(|e| e.path.to_ascii_lowercase() == script_key)?;
        archive.read_entry(hit).ok()?
    } else {
        std::fs::read(&src.path).ok()?
    };
    Some((bytes, src.label.as_str()))
}

/// 从脚本原文里截出引用指定资源的那一段，返回片段 / 条目名 / 注释 / 行号。
fn snippet_for(text: &str, resource_key: &str) -> Option<(String, String, Option<String>, usize, usize)> {
    let lines: Vec<&str> = text.lines().collect();

    let wave_line = lines.iter().position(|line| {
        wave_value(line)
            .map(|v| normalized_wave(&v) == resource_key)
            .unwrap_or(false)
    })?;

    // 从 wave 行往上找它所属的 `{`。如果上面是 rndwave 这种内层块，再往外找一层。
    let mut open = wave_line;
    while open > 0 && !strip_comment(lines[open]).trim_end().ends_with('{') {
        open -= 1;
    }
    let mut key_line = open.saturating_sub(1);
    while key_line > 0 {
        let t = lines[key_line].trim();
        if t.is_empty() || t.starts_with("//") {
            key_line -= 1;
        } else if quoted_value(t).is_some() && t != "\"rndwave\"" {
            break;
        } else {
            key_line -= 1;
        }
    }
    let entry_name = lines
        .get(key_line)
        .and_then(|l| quoted_value(l))
        .unwrap_or_default();

    // 注释块：`//` 行连着（中间允许空行）都算进片段，这正是 voice script 里
    // 作者吐槽 / 说明所在的位置，丢掉它用户看到的就是一段没头没尾的配置。
    // 只从「第一条 //」开始，别把文件开头或上一段末尾的空行也吞进来。
    let mut start = key_line;
    let mut i = key_line;
    let mut seen_comment = false;
    while i > 0 {
        let t = lines[i - 1].trim();
        if t.starts_with("//") {
            seen_comment = true;
            start = i - 1;
            i -= 1;
        } else if t.is_empty() {
            // 可能是注释和条目之间的空行，先跨过去；真有注释时 start 会落到注释行
            i -= 1;
        } else {
            if !seen_comment {
                // 没找到注释，别把上面那条空行算进来
                break;
            }
            break;
        }
    }

    let mut depth = 0i32;
    let mut end = open;
    for idx in open..lines.len() {
        depth += brace_delta(lines[idx]);
        if depth <= 0 {
            end = idx;
            break;
        }
    }

    let snippet = lines[start..=end.max(start)].join("\n");
    let comment_lines: Vec<&str> = lines[start..key_line]
        .iter()
        .copied()
        .filter(|l| l.trim_start().starts_with("//"))
        .collect();
    let comment = if comment_lines.is_empty() {
        None
    } else {
        Some(comment_lines.join("\n"))
    };
    Some((snippet, entry_name, comment, start + 1, end + 1))
}

/// 读出这条语音在指定脚本里的完整引用块（含上方注释）。
///
/// 只找第一条命中；同一个脚本里重复引用同一条 wav 的情况极少，界面也不需要一次
/// 铺开几段几乎一样的原文。脚本本身是官方原版文件，读不到就返回带说明的空结果，
/// 不让预览卡整块报错。
pub fn ref_context(resource: &str, script: &str) -> Option<ScriptRefContext> {
    let script_key = crate::qc::normalize(script).to_ascii_lowercase();
    let resource_key = crate::qc::normalize(resource).to_ascii_lowercase();
    let (bytes, source_label) = read_script_bytes(&script_key)?;
    let text = crate::l4d2::vpk::decode_text(&bytes);
    let (snippet, entry_name, comment, line_start, line_end) = snippet_for(&text, &resource_key)?;

    Some(ScriptRefContext {
        script: script_key,
        source_label: source_label.to_string(),
        resource: resource_key,
        entry_name,
        text: snippet,
        comment,
        line_start,
        line_end,
        note: None,
    })
}

/* ---------------- 路径 → (人物下标, 分类) 的归档规则 ---------------- */

/// `tok` 在 `hay` 里是否作为一个完整片段出现（前后是开头/结尾或 `_ / . -`）。
///
/// 避免 `coach` 命中 `coachman`、`tank` 命中 `tanker001` 这类误伤。
fn has_token(hay: &str, tok: &str) -> bool {
    if tok.is_empty() {
        return false;
    }
    let bytes = hay.as_bytes();
    let mut from = 0usize;
    while let Some(pos) = hay[from..].find(tok) {
        let start = from + pos;
        let end = start + tok.len();
        let before_ok = start == 0 || matches!(bytes[start - 1], b'_' | b'/' | b'.' | b'-');
        let after_ok = end == bytes.len() || matches!(bytes[end], b'_' | b'/' | b'.' | b'-');
        if before_ok && after_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

/// 去掉脚本文件名末尾的 `_dlcN`（`coach_dlc1` → `coach`）。
fn strip_dlc(stem: &str) -> &str {
    if let Some(pos) = stem.rfind("_dlc") {
        let rest = &stem[pos + 4..];
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            return &stem[..pos];
        }
    }
    stem
}

/// 把一条原版路径归档到人物与分类；返回空表示与人物无关。
///
/// 输入应当是原版索引里的规范路径（小写、正斜杠）。
fn classify(path: &str) -> Vec<(usize, usize)> {
    let p = path;

    // ---------- 幸存者 ----------
    if let Some(rest) = p.strip_prefix("models/survivors/") {
        for (i, d) in SURVIVORS.iter().enumerate() {
            if has_token(rest, d.model) {
                return vec![(i, CAT_MODEL)];
            }
        }
        return Vec::new();
    }
    if let Some(rest) = p.strip_prefix("materials/models/survivors/") {
        let dir = rest.split('/').next().unwrap_or("");
        for (i, d) in SURVIVORS.iter().enumerate() {
            if dir == d.model {
                return vec![(i, CAT_TEXTURE)];
            }
        }
        return Vec::new();
    }
    if let Some(rest) = p.strip_prefix("sound/player/survivor/voice/") {
        let dir = rest.split('/').next().unwrap_or("");
        for (i, d) in SURVIVORS.iter().enumerate() {
            if dir == d.voice {
                return vec![(i, CAT_VOICE)];
            }
        }
        return Vec::new();
    }
    if let Some(rest) = p.strip_prefix("expressions/survivors/survivor_") {
        let dir = rest.split('/').next().unwrap_or("");
        for (i, d) in SURVIVORS.iter().enumerate() {
            if dir == d.model {
                // 表情定义（.txt / .vfe）归到脚本类
                return vec![(i, CAT_SCRIPT)];
            }
        }
        return Vec::new();
    }

    // ---------- 脚本 ----------
    if let Some(rest) = p.strip_prefix("scripts/") {
        let file = rest.rsplit('/').next().unwrap_or(rest);
        let Some(stem) = file.strip_suffix(".txt") else {
            return Vec::new();
        };
        if let Some(after) = rest.strip_prefix("talker/") {
            let _ = after;
            let key = strip_dlc(stem);
            for (i, d) in SURVIVORS.iter().enumerate() {
                if key == d.script {
                    return vec![(i, CAT_SCRIPT)];
                }
            }
            return Vec::new();
        }
        if let Some(after) = stem.strip_prefix("game_sounds_") {
            let after = after.strip_prefix("l4d1dlc2_").unwrap_or(after);
            let key = strip_dlc(after);
            for (i, d) in SURVIVORS.iter().enumerate() {
                if key == d.script {
                    return vec![(i, CAT_SCRIPT)];
                }
            }
        }
        if stem == "game_sounds_infected_common" {
            return vec![(common_index(), CAT_SCRIPT)];
        }
        if stem == "game_sounds_infected_special" {
            return SPECIALS
                .iter()
                .enumerate()
                .map(|(j, _)| (SURVIVORS.len() + j, CAT_SCRIPT))
                .collect();
        }
        if let Some(after) = stem.strip_prefix("weapon_") {
            if let Some(claw) = after.strip_suffix("_claw") {
                for (j, d) in SPECIALS.iter().enumerate() {
                    if d.claw == Some(claw) {
                        return vec![(SURVIVORS.len() + j, CAT_SCRIPT)];
                    }
                }
            }
        }
        return Vec::new();
    }

    // ---------- 感染者模型 ----------
    if let Some(rest) = p.strip_prefix("models/infected/") {
        // 爆散肢体里的 Boomer 碎片（exploded_boomer / exploded_boomette）
        if has_token(rest, "boomer") || has_token(rest, "boomette") {
            return vec![(SURVIVORS.len() + special_index("boomer"), CAT_MODEL)];
        }
        for (j, d) in SPECIALS.iter().enumerate() {
            if d.models.iter().any(|k| has_token(rest, k)) {
                return vec![(SURVIVORS.len() + j, CAT_MODEL)];
            }
        }
        // 其余（common_* / cim_* / limbs / gibs / anim_common* / anim_mechanic …）都归普通感染者
        return vec![(common_index(), CAT_MODEL)];
    }

    // ---------- 感染者贴图 ----------
    if let Some(rest) = p.strip_prefix("materials/models/infected/") {
        let dir = rest.split('/').next().unwrap_or("");
        for (j, d) in SPECIALS.iter().enumerate() {
            if dir == d.material {
                return vec![(SURVIVORS.len() + j, CAT_TEXTURE)];
            }
        }
        // common / gibs 等共享材质归普通感染者
        return vec![(common_index(), CAT_TEXTURE)];
    }
    if let Some(rest) = p.strip_prefix("materials/models/v_models/infected/") {
        for (j, d) in SPECIALS.iter().enumerate() {
            if has_token(rest, d.material) {
                return vec![(SURVIVORS.len() + j, CAT_TEXTURE)];
            }
        }
        return Vec::new();
    }

    // ---------- 感染者语音 / 音效 ----------
    if let Some(rest) = p.strip_prefix("sound/player/") {
        let mut parts = rest.split('/');
        let first = parts.next().unwrap_or("");
        if first == "survivor" {
            // 幸存者个人语音已在上面处理；剩下的 heal / hit / swing 是全员共用的
            return Vec::new();
        }
        let who = if first == "footsteps" {
            parts.next().unwrap_or("")
        } else {
            first
        };
        if who == "infected" {
            return vec![(common_index(), CAT_VOICE)];
        }
        for (j, d) in SPECIALS.iter().enumerate() {
            if d.sound == who {
                return vec![(SURVIVORS.len() + j, CAT_VOICE)];
            }
        }
        return Vec::new();
    }
    if let Some(rest) = p.strip_prefix("sound/npc/") {
        if rest.starts_with("infected/") {
            return vec![(common_index(), CAT_VOICE)];
        }
        if rest.starts_with("witch/") {
            return vec![(SURVIVORS.len() + special_index("witch"), CAT_VOICE)];
        }
        return Vec::new();
    }

    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(path: &str) -> Vec<(&'static str, &'static str)> {
        classify(path)
            .into_iter()
            .map(|(ci, cat)| {
                let id = if ci < SURVIVORS.len() {
                    SURVIVORS[ci].id
                } else if ci < common_index() {
                    SPECIALS[ci - SURVIVORS.len()].id
                } else {
                    COMMON.0
                };
                (id, CATEGORY_KEYS[cat])
            })
            .collect()
    }

    #[test]
    fn survivors_are_split_by_internal_code_names() {
        assert_eq!(who("models/survivors/survivor_coach.mdl"), vec![("coach", "model")]);
        assert_eq!(who("models/survivors/namvet/namvet_deathpose.mdl"), vec![("bill", "model")]);
        assert_eq!(who("models/survivors/anim_mechanic.mdl"), vec![("ellis", "model")]);
        assert_eq!(
            who("materials/models/survivors/teenangst/zoey_color.vmt"),
            vec![("zoey", "texture")]
        );
        assert_eq!(
            who("sound/player/survivor/voice/teengirl/alertgiveitem01.wav"),
            vec![("zoey", "voice")]
        );
        assert_eq!(who("scripts/talker/teengirl_dlc1.txt"), vec![("zoey", "script")]);
        assert_eq!(who("scripts/game_sounds_l4d1dlc2_biker.txt"), vec![("francis", "script")]);
        assert_eq!(who("expressions/survivors/survivor_gambler/gambler_expressions.txt"), vec![("nick", "script")]);
        // 共用贴图不属于任何一个人
        assert!(who("materials/models/survivors/survivors_it_shared.vmt").is_empty());
    }

    #[test]
    fn infected_are_split_by_model_material_sound_and_script() {
        assert_eq!(who("models/infected/hulk.mdl"), vec![("tank", "model")]);
        assert_eq!(who("models/infected/boomette.mdl"), vec![("boomer", "model")]);
        assert_eq!(who("models/infected/limbs/exploded_boomer_head.mdl"), vec![("boomer", "model")]);
        assert_eq!(who("models/infected/common_male01.mdl"), vec![("common", "model")]);
        assert_eq!(who("models/infected/cim_faceplate.mdl"), vec![("common", "model")]);
        assert_eq!(who("materials/models/infected/charger/charger_diffuse.vmt"), vec![("charger", "texture")]);
        assert_eq!(who("materials/models/v_models/infected/v_hulk.vmt"), vec![("tank", "texture")]);
        assert_eq!(who("sound/player/footsteps/charger/charger_step1.wav"), vec![("charger", "voice")]);
        assert_eq!(who("sound/npc/witch/voice/attack1.wav"), vec![("witch", "voice")]);
        assert_eq!(who("sound/npc/infected/alert/alert1.wav"), vec![("common", "voice")]);
        assert_eq!(who("scripts/weapon_tank_claw.txt"), vec![("tank", "script")]);
        // 特感共用音效脚本挂到全部特感名下
        let shared = who("scripts/game_sounds_infected_special.txt");
        assert_eq!(shared.len(), SPECIALS.len());
        assert!(shared.iter().all(|(_, cat)| *cat == "script"));
        // 道具 / 场景贴图不能被 tank、witch 这些词误伤
        assert!(who("materials/models/props_vehicles/tanker001a_01.vmt").is_empty());
        assert!(who("materials/models/props_placeable/witch_hatch.vmt").is_empty());
    }

    #[test]
    fn ref_context_keeps_the_comment_above_the_soundscript_entry() {
        // 用户截图里的那段：注释不属于 KeyValues 结构，表格 / JSON 视图会丢掉，
        // 但「这条语音为什么这么配」往往就写在那一行，所以原文片段必须带上。
        let script = r#"
//That's some bullshit!
"Coach_FriendlyFire26"
{
    "channel" "CHAN_VOICE"
    "volume" "0.65"
    "pitch" "PITCH_NORM"
    "soundlevel" "SNDLVL_90dB"
    "wave" "player\survivor\voice\Coach\FriendlyFire26.wav"
}
"#;
        let (text, entry, comment, start, end) = snippet_for(
            script,
            "sound/player/survivor/voice/coach/friendlyfire26.wav",
        )
        .expect("应该找到引用段");
        assert!(text.contains("//That's some bullshit!"), "{text}");
        assert!(text.contains("\"wave\""), "{text}");
        assert_eq!(entry, "Coach_FriendlyFire26");
        assert_eq!(comment.as_deref(), Some("//That's some bullshit!"));
        assert_eq!((start, end), (2, 10));
    }
}
