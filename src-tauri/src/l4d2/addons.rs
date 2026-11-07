//! addon 扫描与元数据提取。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::l4d2::addonlist::EnabledSource;
use crate::l4d2::keyvalues;
use crate::l4d2::vpk::{decode_text, VpkArchive};

/// 封面图在 vpk 里的候选路径
const IMAGE_CANDIDATES: [&str; 3] = ["addonimage.jpg", "addonimage.jpeg", "addonimage.png"];
const ADDONINFO_PATH: &str = "scripts/addoninfo.txt";
const MAX_DESCRIPTION_CHARS: usize = 320;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModEntry {
    /// 相对 addons 目录的路径（正斜杠），同时是 addonlist.txt 里的键
    pub file_name: String,
    pub abs_path: String,
    pub title: String,
    /// 用户自定义名称（库内 mods.json 记录），空表示用 `title`
    pub custom_title: Option<String>,
    /// 从创意工坊下载时记录的物品 id
    pub workshop_id: Option<String>,
    /// 工坊上的物品标题（下载时记下来，vpk 里没有这个信息）
    pub workshop_title: Option<String>,
    /// 工坊发布时间（毫秒），只有工坊来源的 MOD 才有
    pub published_at: Option<u64>,
    /// 工坊页上的简介（作者主要维护的那份，可能比 addoninfo 里的新）
    pub workshop_description: Option<String>,
    /// 加载优先级序号（0 最高），未登记为 None
    pub priority_rank: Option<usize>,
    /// 拆包分析结果（点开详情时才生成并缓存）
    pub analysis: Option<ModAnalysis>,
    pub author: Option<String>,
    pub version: Option<String>,
    pub tags: Vec<String>,
    /// 列表用的简介（已截断）
    pub description: Option<String>,
    pub enabled: bool,
    pub size_bytes: u64,
    pub modified_at: u64,
    pub has_image: bool,
    pub is_workshop: bool,
    /// vpk 头能否正常解析；损坏文件也不隐藏，只是禁用操作
    pub valid: bool,
    pub parse_error: Option<String>,
}

/// 拆包分析：不真正解压，只读目录树统计。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModAnalysis {
    pub file_count: usize,
    /// 解包后的总字节数
    pub total_bytes: u64,
    /// vpk 里实际占用的字节数
    pub stored_bytes: u64,
    pub vpk_version: u32,
    /// 内容类型（中文，按文件数排序）
    pub kinds: Vec<String>,
    pub top_dirs: Vec<DirCount>,
    pub has_addoninfo: bool,
    /// 含 maps/ 或 missions/，大概率是战役/地图
    pub campaign: bool,
    pub analyzed_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirCount {
    pub dir: String,
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct AddonMeta {
    pub title: Option<String>,
    pub author: Option<String>,
    pub version: Option<String>,
    pub tags: Vec<String>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    /// 这次扫描的是哪个库
    pub library_id: String,
    pub library_name: String,
    /// `game` / `folder`
    pub library_kind: String,
    pub mods_dir: String,
    pub mods: Vec<ModEntry>,
    pub warnings: Vec<String>,
    pub scanned_at: u64,
    pub elapsed_ms: u64,
    pub enabled_count: usize,
    pub total_size: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModDetail {
    pub entry: ModEntry,
    pub description: String,
    pub addon_info_raw: String,
    pub vpk_version: Option<u32>,
    pub file_count: usize,
    /// 拆包分析（点开详情时顺带算一次，之后用库内缓存）
    pub analysis: Option<ModAnalysis>,
}

/// 收集 addons 目录（含 `workshop/` 子目录）下的 vpk 文件。
pub fn list_vpks(addons_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    collect_vpks(addons_dir, "", &mut out);

    let workshop = addons_dir.join("workshop");
    if workshop.is_dir() {
        collect_vpks(&workshop, "workshop/", &mut out);
    }

    out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    out
}

fn collect_vpks(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if !name.to_ascii_lowercase().ends_with(".vpk") {
            continue;
        }
        out.push((format!("{prefix}{name}"), path));
    }
}

/// 解析 addoninfo.txt 文本。
pub fn parse_addoninfo(text: &str) -> AddonMeta {
    let mut meta = AddonMeta::default();
    let Ok(root) = keyvalues::parse(text) else {
        return meta;
    };

    let obj = match keyvalues::get(&root, "AddonInfo") {
        Some(keyvalues::KvValue::Obj(obj)) => obj,
        _ => &root,
    };

    meta.title = keyvalues::get_first_str(obj, &["addonTitle", "title"]).map(str::to_string);
    meta.author = keyvalues::get_first_str(obj, &["addonAuthor", "author"]).map(str::to_string);
    meta.version =
        keyvalues::get_first_str(obj, &["addonVersion", "version"]).map(str::to_string);
    meta.description = keyvalues::get_first_str(
        obj,
        &["addonDesc", "addonDescription", "description", "desc"],
    )
    .map(|s| normalize_whitespace(s));

    if let Some(tags) = keyvalues::get_first_str(obj, &["addonTag", "addonTags", "tags"]) {
        meta.tags = tags
            .split([',', ';', '|'])
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect();
    }

    meta
}

fn normalize_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{cut}…")
}

/// 读取单个 addon 的完整信息（含封面图存在性判断）。
pub fn load_mod(rel_name: &str, abs_path: &Path, list: &dyn EnabledSource) -> ModEntry {
    let meta = std::fs::metadata(abs_path).ok();
    let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let modified_at = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let stem = abs_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(rel_name)
        .to_string();

    let mut entry = ModEntry {
        file_name: rel_name.to_string(),
        abs_path: abs_path.to_string_lossy().to_string(),
        title: stem,
        custom_title: None,
        workshop_id: None,
        workshop_title: None,
        published_at: None,
        workshop_description: None,
        priority_rank: None,
        analysis: None,
        author: None,
        version: None,
        tags: Vec::new(),
        description: None,
        // 未记录在 addonlist.txt 中的 vpk 默认启用（与游戏行为一致）
        enabled: list.is_enabled(rel_name, true),
        size_bytes,
        modified_at,
        has_image: false,
        is_workshop: rel_name.starts_with("workshop/"),
        valid: false,
        parse_error: None,
    };

    match VpkArchive::open(abs_path) {
        Ok(vpk) => {
            entry.valid = true;
            entry.has_image = IMAGE_CANDIDATES
                .iter()
                .any(|candidate| vpk.find(candidate).is_some());

            if let Some(text) = vpk
                .read_path(ADDONINFO_PATH)
                .ok()
                .flatten()
                .map(|bytes| decode_text(&bytes))
            {
                let meta = parse_addoninfo(&text);
                if let Some(title) = meta.title {
                    entry.title = title;
                }
                entry.author = meta.author;
                entry.version = meta.version;
                entry.tags = meta.tags;
                entry.description = meta.description.map(|d| truncate_chars(&d, MAX_DESCRIPTION_CHARS));
            }
        }
        Err(err) => {
            entry.parse_error = Some(err.to_string());
        }
    }

    entry
}

/// 扫描库目录。
///
/// 返回值第二项只放**单个文件**的解析失败（`文件名：原因`），界面上是按
/// 「N 个文件无法解析」展示的。目录空不空不算警告——空库有专门的空状态卡片，
/// 而且这里的目录既可能是游戏 addons，也可能是自建库，文案里别写死「addons」。
pub fn scan(addons_dir: &Path, list: &dyn EnabledSource) -> (Vec<ModEntry>, Vec<String>) {
    let mut warnings = Vec::new();
    let files = list_vpks(addons_dir);

    let mut mods = Vec::with_capacity(files.len());
    for (rel_name, abs_path) in files {
        let entry = load_mod(&rel_name, &abs_path, list);
        if !entry.valid {
            if let Some(err) = &entry.parse_error {
                warnings.push(format!("{}：{}", entry.file_name, err));
            }
        }
        mods.push(entry);
    }

    // 已启用的排在前面，其次按标题排序
    mods.sort_by(|a, b| {
        b.enabled
            .cmp(&a.enabled)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });

    (mods, warnings)
}

/// 读取封面图并转成 data URI。
pub fn read_image_data_uri(abs_path: &Path) -> AppResult<Option<String>> {
    use base64::Engine;

    let vpk = VpkArchive::open(abs_path)?;
    for candidate in IMAGE_CANDIDATES {
        if let Some(entry) = vpk.find(candidate) {
            let bytes = vpk.read_entry(entry)?;
            if bytes.is_empty() {
                continue;
            }
            let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
                "image/png"
            } else if bytes.starts_with(&[0xFF, 0xD8]) {
                "image/jpeg"
            } else if bytes.starts_with(b"GIF8") {
                "image/gif"
            } else {
                "image/jpeg"
            };
            let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
            return Ok(Some(format!("data:{mime};base64,{encoded}")));
        }
    }
    Ok(None)
}

/// 读取完整的 addoninfo 文本用于详情页。
pub fn read_detail(abs_path: &Path, list: &dyn EnabledSource, rel_name: &str) -> AppResult<ModDetail> {
    let entry = load_mod(rel_name, abs_path, list);
    let vpk = VpkArchive::open(abs_path)?;

    let addon_info_raw = vpk
        .read_path(ADDONINFO_PATH)
        .ok()
        .flatten()
        .map(|bytes| decode_text(&bytes))
        .unwrap_or_default();

    let description = parse_addoninfo(&addon_info_raw)
        .description
        .unwrap_or_default();

    Ok(ModDetail {
        entry,
        description,
        addon_info_raw,
        vpk_version: Some(vpk.version),
        file_count: vpk.entries.len(),
        analysis: analyze_vpk(abs_path).ok(),
    })
}

/// 拆包分析：读目录树，统计文件数、解包体积、内容类型分布。
///
/// 不做真正的全量解包（一个几百 MB 的 mod 没必要为了看统计解一遍），
/// `preload + length` 就是解包后的真实大小。
pub fn analyze_vpk(abs_path: &Path) -> AppResult<ModAnalysis> {
    let vpk = VpkArchive::open(abs_path)?;
    let mut dirs: std::collections::BTreeMap<String, DirCount> = std::collections::BTreeMap::new();
    let mut kinds: std::collections::BTreeMap<&'static str, usize> = std::collections::BTreeMap::new();
    let mut total_bytes = 0u64;
    let mut stored_bytes = 0u64;

    for entry in &vpk.entries {
        let size = entry.preload.len() as u64 + entry.length as u64;
        total_bytes += size;
        stored_bytes += entry.length as u64;

        let top = entry.path.split('/').next().unwrap_or("").to_string();
        let bucket = dirs.entry(top.clone()).or_insert_with(|| DirCount {
            dir: top.clone(),
            ..Default::default()
        });
        bucket.files += 1;
        bucket.bytes += size;

        if let Some(kind) = classify(&entry.path) {
            *kinds.entry(kind).or_insert(0) += 1;
        }
    }

    let mut top_dirs: Vec<DirCount> = dirs.into_values().collect();
    top_dirs.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    top_dirs.truncate(8);

    let mut kind_list: Vec<(&str, usize)> = kinds.into_iter().collect();
    kind_list.sort_by(|a, b| b.1.cmp(&a.1));
    let kind_names: Vec<String> = kind_list.into_iter().map(|(k, _)| k.to_string()).collect();

    let has_addoninfo = vpk.find(ADDONINFO_PATH).is_some();
    let campaign = vpk
        .entries
        .iter()
        .any(|e| e.path.starts_with("maps/") || e.path.starts_with("missions/"));

    Ok(ModAnalysis {
        file_count: vpk.entries.len(),
        total_bytes,
        stored_bytes,
        vpk_version: vpk.version,
        kinds: kind_names,
        top_dirs,
        has_addoninfo,
        campaign,
        analyzed_at: now_millis(),
    })
}

/// 按 Valve 的内容目录归类。顺序有讲究：先判特殊目录，再落到大类。
fn classify(path: &str) -> Option<&'static str> {
    const RULES: [(&str, &str); 11] = [
        ("maps/", "地图"),
        ("missions/", "战役"),
        ("models/", "模型"),
        ("materials/", "材质贴图"),
        ("sound/", "音效"),
        ("particles/", "粒子特效"),
        ("scripts/", "脚本"),
        ("resource/", "界面文本"),
        ("scenes/", "场景"),
        ("cfg/", "配置"),
        ("survivors/", "角色配置"),
    ];
    RULES
        .iter()
        .find(|(prefix, _)| path.starts_with(prefix))
        .map(|(_, name)| *name)
}

/// 把 addonlist 里的相对名解析成真实路径，并保证不会越出 addons 目录。
pub fn resolve_inside(addons_dir: &Path, rel_name: &str) -> AppResult<PathBuf> {
    if rel_name.contains("..") || rel_name.starts_with('/') || rel_name.starts_with('\\') {
        return Err(AppError::InvalidPath(rel_name.to_string()));
    }
    let joined = addons_dir.join(rel_name.replace('/', std::path::MAIN_SEPARATOR_STR));
    let canonical_root = addons_dir
        .canonicalize()
        .map_err(|e| AppError::InvalidPath(format!("{e}")))?;
    let canonical = joined
        .canonicalize()
        .map_err(|_| AppError::InvalidPath(format!("文件不存在: {rel_name}")))?;

    if !canonical.starts_with(&canonical_root) {
        return Err(AppError::InvalidPath(rel_name.to_string()));
    }
    Ok(canonical)
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::l4d2::addonlist::EnabledSource;

    struct AllEnabled;

    impl EnabledSource for AllEnabled {
        fn is_enabled(&self, _rel_name: &str, default: bool) -> bool {
            default
        }
    }

    /// 空库不该产生任何警告：界面按「N 个文件无法解析」展示 warnings，
    /// 空目录只是没东西，不是解析失败。
    #[test]
    fn empty_dir_produces_no_warnings() {
        let dir = std::env::temp_dir().join(format!("l4d2_scan_empty_{}", now_millis()));
        std::fs::create_dir_all(&dir).unwrap();

        let (mods, warnings) = scan(&dir, &AllEnabled);
        assert!(mods.is_empty());
        assert!(warnings.is_empty(), "空目录不该有警告: {warnings:?}");

        std::fs::remove_dir_all(&dir).ok();
    }
}
