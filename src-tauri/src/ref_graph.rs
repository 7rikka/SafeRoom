//! 引用图：读 VPK 里会「指向别的文件」的那几类文件内容，建一张 from → to 的表，
//! 用来回答两个质检窗口要显示的问题：
//!
//! 1. 点开某个文件，它到底引用了谁、又被谁引用；
//! 2. 包里哪些文件「既不是入口、又没人引用」——冗余文件。
//!
//! 四类引用关系（来自原版 pak01 全包扫描）：
//! - VMT 的 `$basetexture` / `$bumpmap` / `$detail` … → VTF；
//! - MDL 的贴图目录 + 贴图名 → VMT（复用 `model_refs`）；
//! - 脚本 / 地图实体表 txt 里写的完整路径 → MDL / wav / txt；
//! - RES 布局的 `image` 字段 → 图片名（引擎按名字去 resource/ 找，不带扩展名）。
//!
//! 另外把「配套文件」单列：MDL 与同名的 VVD / DX90.VTX / PHY / ANI 是一套，
//! 引擎按文件名隐式配对，内容里不写路径。这类不算冗余，也不算「被引用」——
//! 标记出来给界面显眼展示。
//!
//! **只读需要的那几类文件**，且单个文件有 [`MAX_ENTRY_READ`] 上限；
//! 读失败就跳过那条边，不让一张坏图把整个质检拖垮。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::l4d2::vpk::{VpkArchive, VpkEntry, MAX_ENTRY_READ};

/// 一条引用边。`from` / `to` 都是包内路径（小写、`/`、无 `./`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefEdge {
    /// 引用方
    pub from: String,
    /// 被引用方（包里实际存在的那条路径）
    pub to: String,
    /// 引用类型
    pub kind: RefKind,
    /// 目标是否真的在包里（`false` = 引用了不存在的文件）
    pub resolved: bool,
}

/// 引用类型。前端按它决定标签和颜色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RefKind {
    /// VMT 的贴图参数 → VTF
    VmtTexture,
    /// MDL 的贴图名 → VMT
    MdlTexture,
    /// 脚本 / 实体表里的完整路径 → mdl / wav / txt
    ScriptPath,
    /// RES 的 image 字段 → 图片名
    ResImage,
    /// MDL → 同名 VVD / VTX / PHY / ANI（按文件名配对，内容里不写）
    Companion,
    /// BSP 的 texdata 字符串表 → VMT（地图贴的材质）
    BspTexture,
}

impl RefKind {
    pub fn label(self) -> &'static str {
        match self {
            RefKind::VmtTexture => "材质贴图",
            RefKind::MdlTexture => "模型贴图",
            RefKind::ScriptPath => "脚本引用",
            RefKind::ResImage => "界面图片",
            RefKind::Companion => "配套文件",
            RefKind::BspTexture => "地图贴图",
        }
    }
}

/// 目录树上的一个文件节点。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefFile {
    /// 包内路径（原样，保留大小写，用来显示）
    pub path: String,
    /// 小写规范路径（内部索引 / 比对用）
    pub key: String,
    /// 解包后字节数
    pub bytes: u64,
    /// 质检分类：`live` / `typo` / `foreign` / …
    pub category: String,
    /// 是不是配套文件（VVD / VTX / PHY / ANI 且同名 MDL 在包里）
    pub companion: bool,
    /// 冗余：属于「必须被引用才会加载」的资源，但没有任何入边
    pub redundant: bool,
    /// 覆盖了原版同名路径（装了会顶掉官方文件）
    pub overrides: bool,
    /// 覆盖来源，例如 `pak01 · update` / `散装 · sound`；没覆盖就是 `None`
    pub overrides_in: Option<String>,
    /// 被多少个包内文件引用（入边数，含原版脚本点名的那些）
    pub referenced: usize,
}

/// 完整引用图，写进 `QcReport.graph`，跟着质检记录存到 `meta.json`。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RefGraph {
    pub files: Vec<RefFile>,
    /// 全部引用边，按 from 排序
    pub edges: Vec<RefEdge>,
    /// 冗余文件列表（包内路径，原样）
    pub redundant: Vec<String>,
    /// 覆盖了原版路径的文件数（界面上的「覆盖」标签）
    pub overrides: usize,
    /// 实际解析了多少个文件的内容（预算截断时小于目标数）
    pub scanned: usize,
    /// 是否因为预算被截断（冗余列表可能不完整）
    pub truncated: bool,
}

/// 单个文件的读取上限（和 VPK 预览一致），防止一个几十 MB 的地图把质检卡住。
const PER_FILE_CAP: usize = MAX_ENTRY_READ;
/// 整张图的读取预算：单条质检读 64 MB 封顶，批量质检也不至于拖垮。
const TOTAL_BUDGET: usize = 64 * 1024 * 1024;

/// 会去读别的文件、或值得建出边的扩展名。
fn ref_ext(ext: &str) -> bool {
    matches!(
        ext,
        "vmt" | "mdl" | "txt" | "res" | "vvd" | "vtx" | "phy" | "ani"
    )
}

/// 只有「被引用才会被加载」的资源才可能是冗余。
/// `addoninfo` / 说明 / 工程文件 / 地图本身都不算。
fn redundancy_candidate(key: &str, ext: &str) -> bool {
    if !matches!(ext, "vtf" | "vmt" | "wav" | "mp3" | "ogg" | "pcf" | "res") {
        return false;
    }
    // 引擎按固定名字找的入口：地图、战役清单、模式、脚本配置、界面布局入口
    if key.starts_with("maps/") || key.starts_with("missions/") || key.starts_with("modes/") {
        // 但 materials/materials/ 这类放错目录的贴图仍算候选
        if !key.starts_with("materials/materials/") && !key.starts_with("materials/vgui/vgui/") {
            return false;
        }
    }
    if key.starts_with("scripts/") && ext == "txt" {
        return false;
    }
    !key.contains("addoninfo") && !key.contains("addonimage")
}

/// 判「冗余」= 类型上必须被引用才加载 + 包内没人引用 + 不是模型配套文件 + 不顶原版。
///
/// 最后一条是踩出来的：只换贴图的皮肤包里，VTF 顶掉原版同名文件，引用它的 VMT 留在
/// 官方 pak01 里（我们只扫官方包的目录树，不解材质），于是出现「覆盖原版 + 冗余」同框。
fn redundant_file(key: &str, ext: &str, companion: bool, referenced: bool, overrides: bool) -> bool {
    !companion && !overrides && !referenced && redundancy_candidate(key, ext)
}

fn ext_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => "",
    }
}

fn read_limited<'a>(vpk: &VpkArchive, e: &'a VpkEntry, budget: &mut usize) -> Option<Vec<u8>> {
    let size = e.preload.len() + e.length as usize;
    if size > PER_FILE_CAP || size > *budget {
        return None;
    }
    *budget -= size;
    vpk.read_entry(e).ok()
}

/// 从 VMT 文本里抠出贴图参数值。`$basetexture "foo\bar"` → `foo\bar`。
fn vmt_textures(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let lower = text.to_ascii_lowercase();
    const KEYS: &[&str] = &[
        "$basetexture",
        "$bumpmap",
        "$detail",
        "$envmapmask",
        "$normalmap",
        "$selfillummask",
        "$phongexponenttexture",
        "$lightmap",
        "$lightwarptexture",
        "$blendmodulatetexture",
        "$texture2",
        "$texture1",
        "$hdrcompressedtexture",
        "$basetexture2",
        "$bumpmap2",
        "$hdrbasetexture",
    ];
    let mut out = Vec::new();
    for key in KEYS {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(key) {
            let at = from + pos + key.len();
            // 键后面必须空白 / 引号，避免 `$basetexture2` 被 `$basetexture` 截到
            if lower.as_bytes().get(at).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_') {
                from = at;
                continue;
            }
            // 键本身可能带引号：`"$basetexture" "models/x"` 才是 VMT 的常见写法
            // （VMT 编辑器、Valve 自己产出的都是这种）。这里先把键的右引号剥掉，
            // 否则下面取到的是一个空格，整张贴图就被当成没人引用了。
            let mut rest = text[at..].trim_start();
            if rest.starts_with('"') {
                rest = rest[1..].trim_start();
            }
            let val = if let Some(r) = rest.strip_prefix('"') {
                r.split('"').next().unwrap_or("")
            } else {
                // 值没写引号：截到空白 / `}` / 下一个引号为止
                rest.split(|c: char| c.is_whitespace() || c == '}' || c == '"')
                    .next()
                    .unwrap_or("")
            };
            let val = val.trim().replace('\\', "/");
            // env_cubemap 是引擎内置，不是包内文件；"-" 开头的也是占位符
            if !val.is_empty() && !val.starts_with('-') && val.to_ascii_lowercase() != "env_cubemap" {
                out.push(val.to_ascii_lowercase());
            }
            from = at;
        }
    }
    out
}

/// 从脚本文本里抠出完整路径。
fn script_paths(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let lower = text.to_ascii_lowercase();
    const ROOTS: &[&str] = &["models/", "materials/", "sound/", "scripts/", "resource/"];
    const EXTS: &[&str] = &[".mdl", ".vmt", ".vtf", ".wav", ".mp3", ".ogg", ".txt", ".res", ".pcf", ".ani"];
    let mut out = Vec::new();
    for root in ROOTS {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(root) {
            let start = from + pos;
            // 往前一点，确认不是更长路径的一部分
            if start > 0 {
                let prev = lower.as_bytes()[start - 1];
                if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'/' || prev == b'\\' {
                    from = start + root.len();
                    continue;
                }
            }
            let rest = &text[start..];
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | ',' | '{' | '}' | ')' | '('))
                .unwrap_or(rest.len());
            let token = &rest[..end];
            let token = token.trim_end_matches(|c: char| matches!(c, '"' | '\'' | ';' | ',' | ')' | '('));
            if EXTS.iter().any(|ext| token.to_ascii_lowercase().ends_with(ext)) {
                out.push(token.replace('\\', "/").to_ascii_lowercase());
            }
            from = start + root.len();
        }
    }
    out
}

/// 从 RES 布局里抠出 `image` 字段的图片名（不带扩展名）。
fn res_images(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(pos) = lower[from..].find("image") {
        let at = from + pos + 5;
        // 只认 "image" 或 image 后面是引号 / 空白 / "="
        match lower.as_bytes().get(at) {
            Some(b'"') | Some(b' ') | Some(b'\t') | Some(b'=') | None => {}
            _ => {
                from = at;
                continue;
            }
        }
        let rest = text[at..].trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
        // rest 以键的右引号开头：`" "foo"`，先去掉它再取值
        let val = if let Some(r) = rest.strip_prefix('"') {
            let r = r.trim_start();
            // 值本身是 `"foo"`，去掉左引号后截到下一个引号
            if let Some(v) = r.strip_prefix('"') {
                v.split('"').next().unwrap_or("")
            } else {
                r.split(|c: char| c.is_whitespace()).next().unwrap_or("")
            }
        } else {
            ""
        };
        let val = val.trim().replace('\\', "/");
        if !val.is_empty() && !val.starts_with('$') {
            out.push(val.to_ascii_lowercase());
        }
        from = at;
    }
    out
}

/// 从 BSP 的 texdata 字符串表取出材质名。L4D2 用的是 VBSP v20/21：
/// 头部 4 字节版本 + 64 个 lump（每个 8 字节 offset/len），
/// lump 43 = TexdataStringTable（i32 偏移数组），lump 44 = TexdataStringData。
/// 只读这两个 lump（通常几 KB），不碰几十 MB 的几何数据。
fn bsp_materials(vpk: &VpkArchive, e: &VpkEntry) -> Vec<String> {
    let Ok(head) = vpk.read_entry_range(e, 0, 8 + 64 * 16) else {
        return Vec::new();
    };
    if head.len() < 8 + 64 * 16 {
        return Vec::new();
    }
    // L4D2 的 VBSP v21：每个 lump 16 字节，字段顺序 version / fileofs / filelen / fourcc
    let lump = |i: usize| -> Option<(u32, u32)> {
        let at = 8 + i * 16;
        let off = u32::from_le_bytes(head[at + 4..at + 8].try_into().ok()?);
        let len = u32::from_le_bytes(head[at + 8..at + 12].try_into().ok()?);
        Some((off, len))
    };
    let (Some((a_off, a_len)), Some((b_off, b_len))) = (lump(43), lump(44)) else {
        return Vec::new();
    };
    // 标准 VBSP：43=string table(4 字节偏移数组)，44=string data。
    // 有些地图把两张表对调（43 的长度刚好是 4 的倍数也不奇怪），
    // 用「哪段看起来是连续 NUL 结尾的字符串」来判。
    let (tbl_off, tbl_len, data_off, data_len) = if a_len > 0 && a_len < 4 * 1024 * 1024
        && b_len > 0 && b_len < 16 * 1024 * 1024
        && (a_len > 64 * 1024 || a_len % 4 != 0)
    {
        (b_off, b_len, a_off, a_len)
    } else {
        (a_off, a_len, b_off, b_len)
    };
    if tbl_len == 0 || tbl_len > 2 * 1024 * 1024 || data_len == 0 || data_len > 16 * 1024 * 1024 {
        return Vec::new();
    }
    let (Ok(tbl), Ok(strings)) = (
        vpk.read_entry_range(e, tbl_off as u64, tbl_len as usize),
        vpk.read_entry_range(e, data_off as u64, data_len as usize),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for chunk in tbl.chunks_exact(4) {
        let off = u32::from_le_bytes(chunk.try_into().unwrap()) as usize;
        if off >= strings.len() {
            continue;
        }
        let end = strings[off..]
            .iter()
            .position(|b| *b == 0)
            .map(|n| off + n)
            .unwrap_or(strings.len());
        let name = String::from_utf8_lossy(&strings[off..end]);
        let name = name.trim().replace('\\', "/").to_ascii_lowercase();
        if !name.is_empty() && name != "**" && !name.starts_with('/') {
            out.push(name);
        }
    }
    out
}

/// 建一张引用图。纯函数（只读 VPK），可以直接拿测试包跑。
pub fn build(vpk: &VpkArchive) -> RefGraph {
    // 包内所有文件的规范路径 → 原样路径
    let mut path_map: HashMap<String, String> = HashMap::new();
    for e in &vpk.entries {
        path_map.entry(crate::qc::normalize(&e.path)).or_insert_with(|| e.path.clone());
    }

    let mut edges: Vec<RefEdge> = Vec::new();
    let mut budget = TOTAL_BUDGET;
    let mut scanned = 0usize;

    let push = |edges: &mut Vec<RefEdge>, from: &str, raw_to: &str, kind: RefKind, map: &HashMap<String, String>| {
        let to = crate::qc::normalize(raw_to);
        if to.is_empty() || to == crate::qc::normalize(from) {
            return;
        }
        let resolved = map.contains_key(&to);
        edges.push(RefEdge {
            from: from.to_string(),
            to,
            kind,
            resolved,
        });
    };

    for e in &vpk.entries {
        let key = crate::qc::normalize(&e.path);
        let ext = ext_of(&key);

        // BSP 单独处理：整张地图可能几十 MB，只读 texdata 的两个小 lump。
        if ext == "bsp" {
            for name in bsp_materials(vpk, e) {
                let target = if name.starts_with("materials/") {
                    name.clone()
                } else {
                    format!("materials/{name}")
                };
                let target = if target.ends_with(".vmt") { target } else { format!("{target}.vmt") };
                push(&mut edges, &key, &target, RefKind::BspTexture, &path_map);
            }
            continue;
        }

        if !ref_ext(ext) {
            continue;
        }
        if budget == 0 {
            break;
        }
        let Some(data) = read_limited(vpk, e, &mut budget) else {
            continue;
        };
        scanned += 1;

        match ext {
            "vmt" => {
                for tex in vmt_textures(&data) {
                    let target = if tex.starts_with("materials/") {
                        tex.clone()
                    } else {
                        format!("materials/{tex}")
                    };
                    let target = if target.ends_with(".vtf") { target } else { format!("{target}.vtf") };
                    push(&mut edges, &key, &target, RefKind::VmtTexture, &path_map);
                }
            }
            "mdl" => {
                if let Some(mats) = crate::model_refs::mdl_materials(&data) {
                    for mat in mats {
                        push(&mut edges, &key, &mat, RefKind::MdlTexture, &path_map);
                    }
                }
            }
            "txt" => {
                for raw in script_paths(&data) {
                    push(&mut edges, &key, &raw, RefKind::ScriptPath, &path_map);
                }
            }
            "res" => {
                for name in res_images(&data) {
                    // 引擎按名字去 resource/ 找，尝试几种常见落点
                    let candidates = [
                        format!("resource/{name}.vtf"),
                        format!("resource/{name}.vmt"),
                        format!("resource/ui/{name}.vtf"),
                        format!("materials/vgui/{name}.vmt"),
                        format!("materials/vgui/{name}.vtf"),
                        name.clone(),
                    ];
                    let best = candidates
                        .iter()
                        .find(|c| path_map.contains_key(&crate::qc::normalize(c)))
                        .cloned()
                        .unwrap_or_else(|| format!("resource/{name}.vtf"));
                    push(&mut edges, &key, &best, RefKind::ResImage, &path_map);
                }
            }
            _ => {}
        }
    }

    // 配套文件：MDL → 同名 VVD / DX90.VTX / PHY / ANI。
    // 这是按文件名隐式配对的，内容里不写路径，所以要单独补边。
    let mdl_keys: HashSet<String> = path_map
        .keys()
        .filter(|k| k.ends_with(".mdl"))
        .cloned()
        .collect();
    for mdl in &mdl_keys {
        let stem = &mdl[..mdl.len() - 4];
        for suffix in [".vvd", ".dx90.vtx", ".vtx", ".phy", ".ani"] {
            let companion = format!("{stem}{suffix}");
            if path_map.contains_key(&companion) {
                push(&mut edges, mdl, &companion, RefKind::Companion, &path_map);
            }
        }
    }

    // 原版 pak01 也会点名这些文件：MOD 只是换了同名文件，引用方还在原版脚本里。
    // 典型是 sound/weapons/katana/*.wav —— scripts/game_sounds_weapons.txt 明确写了它们，
    // 只看 MOD 包内就会把 5 个正在响的音效误判成冗余。
    for (target, script) in crate::vanilla::script_refs() {
        if path_map.contains_key(target) {
            push(&mut edges, script, target, RefKind::ScriptPath, &path_map);
        }
    }

    edges.sort_by(|a, b| a.from.cmp(&b.from).then(a.to.cmp(&b.to)).then(a.kind.label().cmp(b.kind.label())));
    edges.dedup();

    // 入边集合：任何一个 resolved 的边都算「被引用」
    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut referenced: BTreeSet<String> = BTreeSet::new();
    for edge in &edges {
        if edge.resolved {
            *in_degree.entry(edge.to.clone()).or_default() += 1;
            referenced.insert(edge.to.clone());
        }
    }
    // 配套文件按定义就是配套的，不算冗余
    let companions: HashSet<String> = edges
        .iter()
        .filter(|e| e.kind == RefKind::Companion && e.resolved)
        .map(|e| e.to.clone())
        .collect();

    let mut files = Vec::with_capacity(vpk.entries.len());
    let mut redundant = Vec::new();
    let mut overrides = 0usize;
    for e in &vpk.entries {
        let key = crate::qc::normalize(&e.path);
        let ext = ext_of(&key);
        let is_companion = companions.contains(&key);
        // 覆盖：这条路径原版就有。来源标签给界面解释「顶掉的是哪个包里的文件」
        let overrides_in = crate::vanilla::source_of(&e.path).map(str::to_string);
        if overrides_in.is_some() {
            overrides += 1;
        }
        // 顶掉原版文件的路径一定读得到：引用它的是原版 pak01 里的 VMT / 模型 / 脚本，
        // 而官方包我们只扫目录树、不解材质，所以「包内没有入边」并不等于没人要。
        // 少了这个前提，一套只换贴图的皮肤会同时显示「覆盖原版」和「冗余」，自相矛盾。
        let is_redundant = redundant_file(
            &key,
            ext,
            is_companion,
            referenced.contains(&key),
            overrides_in.is_some(),
        );
        if is_redundant {
            redundant.push(e.path.clone());
        }
        files.push(RefFile {
            path: e.path.clone(),
            key: key.clone(),
            bytes: e.preload.len() as u64 + e.length as u64,
            category: crate::qc::category_of(&e.path).to_string(),
            companion: is_companion,
            redundant: is_redundant,
            overrides: overrides_in.is_some(),
            overrides_in,
            referenced: in_degree.get(&key).copied().unwrap_or(0),
        });
    }
    redundant.sort();

    RefGraph {
        files,
        edges,
        redundant,
        overrides,
        scanned,
        truncated: budget == 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vmt_extracts_texture_params() {
        let s = b"LightmappedGeneric\r\n{\r\n$basetexture \"ads/burger\"\r\n$bumpmap \"ads\\subway_nor\"\r\n$envmap env_cubemap\r\n}\r\n";
        let out = vmt_textures(s);
        assert!(out.contains(&"ads/burger".to_string()), "{out:?}");
        assert!(out.contains(&"ads/subway_nor".to_string()), "{out:?}");
        assert!(!out.iter().any(|x| x.contains("env_cubemap")), "{out:?}");
    }

    #[test]
    fn vmt_quoted_keys_are_parsed() {
        // 真实 VMT（Valve 自己产出的、VMT 编辑器产出的）键都带引号；
        // 只认不带引号的写法会让整包贴图全变成「没人引用」
        let s = b"\"VertexLitGeneric\"\r\n{\r\n    \"$basetexture\" \"models/sjz/x_d\"\r\n    \"$bumpmap\" \"models/sjz/x_n\"\r\n    $lightwarptexture \"models/sjz/x_lw\"\r\n}\r\n";
        let out = vmt_textures(s);
        assert!(out.contains(&"models/sjz/x_d".to_string()), "{out:?}");
        assert!(out.contains(&"models/sjz/x_n".to_string()), "{out:?}");
        assert!(out.contains(&"models/sjz/x_lw".to_string()), "{out:?}");
    }

    #[test]
    fn script_extracts_full_paths() {
        let s = b"{\n\"model\" \"models/weapons/v_rifle.mdl\"\n\"sound\" \"sound/weapons/ak47.wav\"\n}\n";
        let out = script_paths(s);
        assert!(out.contains(&"models/weapons/v_rifle.mdl".to_string()), "{out:?}");
        assert!(out.contains(&"sound/weapons/ak47.wav".to_string()), "{out:?}");
    }

    #[test]
    fn res_extracts_image_names() {
        let s = b"resource/ui/x.res\x00\"image\" \"common/l4d_spinner\"\x00";
        let out = res_images(s);
        assert!(out.contains(&"common/l4d_spinner".to_string()), "{out:?}");
    }

    #[test]
    fn redundancy_skips_entries_and_companions() {
        assert!(redundancy_candidate("materials/foo.vtf", "vtf"));
        assert!(redundancy_candidate("materials/materials/tt/foo.vmt", "vmt"));
        assert!(!redundancy_candidate("maps/c1m1.bsp", "bsp"));
        assert!(!redundancy_candidate("scripts/weapon_rifle.txt", "txt"));
        assert!(!redundancy_candidate("addoninfo.txt", "txt"));
    }

    #[test]
    fn redundancy_skips_overridden_paths() {
        // 只换贴图的皮肤：贴图顶掉原版同名文件，包内没人引用它，但原版 VMT 会读它。
        assert!(!redundant_file(
            "materials/models/l4d2_survivors/mechanic/mechanic_bd_color.vtf",
            "vtf",
            false,
            false,
            true
        ));
        // 反例：同类型、包内没人引用、也不顶原版 —— 这才是真的装进去没人读
        assert!(redundant_file("materials/models/xxx/unused.vtf", "vtf", false, false, false));
        // 被引用、或是模型配套文件都不算
        assert!(!redundant_file("materials/models/xxx/used.vtf", "vtf", false, true, false));
        assert!(!redundant_file("materials/models/xxx/companion.vtf", "vtf", true, false, false));
    }
}

