//! 数据模型与加载：MOD 扫描缓存、启用状态、排序、设置与库信息。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune::{Image, ImageCache};
use serde::{Deserialize, Serialize};

use crate::MOD_ROOT;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ModEntry {
    title: String,
    custom_title: Option<String>,
    cn_title: Option<String>,
    workshop_title: Option<String>,
    workshop_id: Option<String>,
    author: Option<String>,
    is_workshop: bool,
    size_bytes: u64,
    content_tags: Vec<String>,
    tags: Vec<String>,
    description: Option<String>,
    workshop_description: Option<String>,
    has_image: bool,
    enabled: bool,
    published_at: Option<u64>,
    workshop_updated: Option<u64>,
    filename: Option<String>,
    modified_at: Option<u64>,
    valid: Option<bool>,
    versions: Option<u32>,
    group_id: Option<String>,
    sha1: Option<String>,
    required_items: Vec<DepRef>,
    file_url: Option<String>,
    preview_url: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct CacheRecord {
    cover_name: Option<String>,
    mtime: Option<u64>,
    entry: ModEntry,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScanCache {
    entries: HashMap<String, CacheRecord>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct StateFile {
    enabled: HashMap<String, bool>,
}

/// 工坊页上的「必需物品」（前置依赖）
#[derive(Deserialize, Default, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct DepRef {
    pub id: String,
    pub title: String,
    pub preview_url: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OrderFile {
    order: Vec<String>,
}

/// 简介里的「文字 + 链接」分段（对应主线 `DescSeg`）
#[derive(Clone, Default, Debug)]
pub struct DescSeg {
    pub text: String,
    pub url: Option<String>,
}

pub struct ModItem {
    pub key: String,
    pub title: String,
    pub custom_title: Option<String>,
    /// 用户改名之前的原始标题（工坊标题 / 包内标题；纯数字或等于工坊 id 时为空）
    pub orig_title: String,
    pub author: String,
    pub size: u64,
    pub enabled: bool,
    pub workshop_id: String,
    pub is_workshop: bool,
    pub content_tags: Vec<String>,
    pub tags: Vec<String>,
    pub desc: String,
    /// 简介带链接分段（来自 meta.json 的 descSegs）
    pub desc_segs: Vec<DescSeg>,
    /// 简介来源标签（对应主线 descSource）
    pub desc_source: &'static str,
    pub cover: Option<PathBuf>,
    /// 工坊发表时间（毫秒）
    pub published_at: Option<u64>,
    /// 上次检查更新时记下的工坊更新时间（毫秒）；None = 还没检查过，下一轮只记基线
    pub workshop_updated: Option<u64>,
    /// meta.json 的 filename（详情「工坊文件」）
    pub filename: Option<String>,
    /// 工坊数据（详情「工坊数据」卡片）
    pub subscriptions: Option<u64>,
    pub favorited: Option<u64>,
    pub views: Option<u64>,
    pub lifetime_subscriptions: Option<u64>,
    pub lifetime_favorited: Option<u64>,
    /// 文件修改时间（毫秒）
    pub modified_at: Option<u64>,
    /// VPK 能否解析（解析失败的会在列表打「无法解析」）
    pub valid: bool,
    /// meta.json 的 qc.verdict == "invalid"（主线列表的「无效」红标与筛选）
    pub qc_invalid: bool,
    /// 同名版本数（>1 显示「多版本」）
    pub versions: u32,
    /// 所属合集 id（扫描缓存里的旧字段）
    pub group_id: Option<String>,
    /// 文件 sha1（详情里展示）
    pub sha1: Option<String>,
    /// 更新时留档的旧版本（`<id>_v1.vpk`，同基名下还有当前版本）：不进列表与统计，只算进占用空间
    pub archived: bool,
    /// 工坊页上的「必需物品」（前置依赖）
    pub deps: Vec<DepRef>,
    /// 工坊内容直链 / 预览图地址
    pub file_url: Option<String>,
    pub preview_url: Option<String>,
}

/// `foo_v1.vpk` / `foo_v2.vpk` 这类更新时留档的旧版本
fn archived_base_key(key: &str) -> Option<String> {
    let lower = key.to_ascii_lowercase();
    let stem = lower.strip_suffix(".vpk")?;
    let idx = stem.rfind("_v")?;
    let digits = &stem[idx + 2..];
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!("{}.vpk", &key[..idx]))
}

impl ModItem {
    pub fn matches(&self, q: &str) -> bool {
        self.title.to_lowercase().contains(q)
            || self.author.to_lowercase().contains(q)
            || self.workshop_id.contains(q)
            || self.key.to_lowercase().contains(q)
            || self.content_tags.iter().any(|t| t.to_lowercase().contains(q))
            || self.tags.iter().any(|t| t.to_lowercase().contains(q))
    }
}

fn read_json<T: serde::de::DeserializeOwned + Default>(path: PathBuf) -> T {
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

/// 去掉精细标签的类别前缀（`武器 · 手枪` → `手枪`），与前端 `labeledTags` 一致。
fn bare_subject(label: &str) -> String {
    let Some((prefix, rest)) = label.split_once(" · ") else {
        return label.to_owned();
    };
    if matches!(prefix.trim(), "武器" | "人物" | "特感" | "物品") {
        rest.to_owned()
    } else {
        label.to_owned()
    }
}

/// 把若干条启停状态写回 `<库>/.saferoom/state.json`（保留其它键与未知字段）
pub fn update_enabled_state(lib_root: &Path, updates: &[(String, bool)]) -> Result<(), String> {
    let dir = lib_root.join(".saferoom");
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建状态目录：{e}"))?;
    let path = dir.join("state.json");
    let mut root: serde_json::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .filter(|v: &serde_json::Value| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    if !root.get("enabled").map(|v| v.is_object()).unwrap_or(false) {
        root["enabled"] = serde_json::json!({});
    }
    if let Some(obj) = root.get_mut("enabled").and_then(|v| v.as_object_mut()) {
        for (k, v) in updates {
            obj.insert(k.clone(), serde_json::Value::Bool(*v));
        }
    }
    let text = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("写入 state.json 失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("替换 state.json 失败：{e}"))
}

/// 把文件移入系统回收站（Windows 走 `SHFileOperationW` + `FOF_ALLOWUNDO`，其它平台直接删除）
#[cfg(windows)]
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    struct ShFileOpStructW {
        hwnd: *mut core::ffi::c_void,
        w_func: u32,
        p_from: *const u16,
        p_to: *mut u16,
        f_flags: u16,
        f_any_operations_aborted: i32,
        h_name_mappings: *mut core::ffi::c_void,
        lpsz_progress_title: *const u16,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHFileOperationW(op: *mut ShFileOpStructW) -> i32;
    }
    const FO_DELETE: u32 = 3;
    const FOF_ALLOWUNDO: u16 = 0x40;
    const FOF_NOCONFIRMATION: u16 = 0x10;
    const FOF_SILENT: u16 = 0x4;
    const FOF_NOERRORUI: u16 = 0x400;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    wide.push(0);
    let mut op = ShFileOpStructW {
        hwnd: std::ptr::null_mut(),
        w_func: FO_DELETE,
        p_from: wide.as_ptr(),
        p_to: std::ptr::null_mut(),
        f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc == 0 && op.f_any_operations_aborted == 0 {
        Ok(())
    } else {
        Err(format!("系统回收站操作失败（代码 {rc}）"))
    }
}

#[cfg(not(windows))]
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

/// 从库内 `state.json` 的 `enabled` 里摘掉若干条目（删除 MOD 后调用）
pub fn forget_enabled_state(lib_root: &Path, files: &[String]) -> Result<(), String> {
    let path = lib_root.join(".saferoom").join("state.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    let mut root: serde_json::Value =
        match serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) {
            Ok(v) if v.is_object() => v,
            _ => return Ok(()),
        };
    if let Some(obj) = root.get_mut("enabled").and_then(|v| v.as_object_mut()) {
        for f in files {
            obj.remove(f);
        }
    }
    let out = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &out).map_err(|e| format!("写入 state.json 失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("替换 state.json 失败：{e}"))
}

/// 库内相对路径解析（拒绝绝对路径与 `..` 之类的越界段）
pub fn resolve_inside(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    for seg in rel.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains(':') {
            return None;
        }
        out.push(seg);
    }
    Some(out)
}

/// 把整库加载顺序写回 `<库>/.saferoom/order.json`（数组靠前 = 优先级高）
pub fn save_order(lib_root: &Path, order: &[String]) -> Result<(), String> {
    let dir = lib_root.join(".saferoom");
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建状态目录：{e}"))?;
    let path = dir.join("order.json");
    let text = serde_json::to_string_pretty(&serde_json::json!({ "order": order }))
        .map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("写入 order.json 失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("替换 order.json 失败：{e}"))
}

/// 修改某个 MOD 的自定义名称（写进它独占文件夹的 `meta.json` 并同步扫描缓存）。
/// 返回 `(保存的自定义名, 新的显示标题)`；传 `None` / 空串表示恢复原始名称。
pub fn set_custom_title(
    lib_root: &Path,
    key: &str,
    title: Option<&str>,
) -> Result<(Option<String>, String), String> {
    let vpk = resolve_inside(lib_root, key).ok_or_else(|| "路径不合法".to_owned())?;
    let dir = vpk
        .parent()
        .ok_or_else(|| "找不到 MOD 所在目录".to_owned())?;
    if dir == lib_root || dir == lib_root.join("workshop") {
        return Err(
            "这个 MOD 是散装 vpk，没有自己的 meta.json，改不了名；先把它放进一个文件夹"
                .to_owned(),
        );
    }
    let value = title
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty());
    let meta_path = dir.join("meta.json");
    let mut meta: serde_json::Value = std::fs::read_to_string(&meta_path)
        .ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .filter(|v: &serde_json::Value| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    match &value {
        Some(v) => meta["customTitle"] = serde_json::json!(v),
        None => {
            if let Some(obj) = meta.as_object_mut() {
                obj.remove("customTitle");
            }
        }
    }
    let text = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
    let tmp = dir.join("meta.json.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("写 meta.json 失败：{e}"))?;
    if meta_path.exists() {
        let _ = std::fs::remove_file(&meta_path);
    }
    std::fs::rename(&tmp, &meta_path).map_err(|e| format!("替换 meta.json 失败：{e}"))?;

    // 同步扫描缓存里的 customTitle，避免下次读缓存又变回旧标题
    let mut display = value.clone().unwrap_or_else(|| key.to_owned());
    let cache_path = lib_root.join(".saferoom").join("scan-cache.json");
    if let Ok(cache_text) = std::fs::read_to_string(&cache_path) {
        if let Ok(mut cache) =
            serde_json::from_str::<serde_json::Value>(cache_text.trim_start_matches('\u{feff}'))
        {
            if let Some(entry) = cache
                .get_mut("entries")
                .and_then(|e| e.get_mut(key))
                .and_then(|r| r.get_mut("entry"))
            {
                match &value {
                    Some(v) => entry["customTitle"] = serde_json::json!(v),
                    None => {
                        if let Some(obj) = entry.as_object_mut() {
                            obj.remove("customTitle");
                        }
                    }
                }
                display = non_empty(entry.get("customTitle").and_then(|v| v.as_str()))
                    .or_else(|| non_empty(entry.get("cnTitle").and_then(|v| v.as_str())))
                    .or_else(|| non_empty(entry.get("workshopTitle").and_then(|v| v.as_str())))
                    .or_else(|| non_empty(entry.get("title").and_then(|v| v.as_str())))
                    .unwrap_or(key)
                    .to_owned();
            }
            if let Ok(out) = serde_json::to_string(&cache) {
                let _ = std::fs::write(&cache_path, out);
            }
        }
    }
    Ok((value, display))
}

/// 读取某个 MOD 库的数据：`<库>/.saferoom/{scan-cache,state,order}.json`，
/// 封面在 `<库>/<工坊 id>/<封面文件>`。
/// 从每个 MOD 目录下的 meta.json 读质检结论与工坊统计（对应主线 `isQcInvalid` + 详情「工坊数据」）
/// 主线 qc::VERSION = 39，且要求 qcSize / qcMtime 与 vpk 文件一致，否则当没质检过。
const QC_VERSION: u64 = 39;

#[derive(Default)]
struct MetaFacts {
    qc_invalid: bool,
    cover: Option<String>,
    desc: Option<String>,
    description: Option<String>,
    desc_segs: Vec<DescSeg>,
    subscriptions: Option<u64>,
    favorited: Option<u64>,
    views: Option<u64>,
    lifetime_subscriptions: Option<u64>,
    lifetime_favorited: Option<u64>,
}

fn meta_facts(lib_root: &Path, wid: &str, key: &str) -> MetaFacts {
    let mut out = MetaFacts::default();
    let stem = Path::new(key).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let mut dirs: Vec<&str> = Vec::new();
    if !wid.is_empty() {
        dirs.push(wid);
    }
    if !stem.is_empty() && !dirs.contains(&stem) {
        dirs.push(stem);
    }
    let (vpk_size, vpk_mtime) = std::fs::metadata(lib_root.join(key))
        .ok()
        .map(|m| {
            let mt = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            (m.len(), mt)
        })
        .unwrap_or((0, 0));
    for d in dirs {
        let Ok(text) = std::fs::read_to_string(lib_root.join(d).join("meta.json")) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
        else {
            return out;
        };
        let num = |k: &str| v.get(k).and_then(|x| x.as_u64());
        let non_empty_str = |k: &str| {
            v.get(k)
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        out.cover = non_empty_str("cover");
        out.desc = non_empty_str("desc");
        out.description = non_empty_str("description");
        if let Some(arr) = v.get("descSegs").and_then(|x| x.as_array()) {
            for seg in arr {
                let text = seg
                    .get("text")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_owned();
                let url = seg
                    .get("url")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                out.desc_segs.push(DescSeg { text, url });
            }
        }
        out.subscriptions = num("subscriptions");
        out.favorited = num("favorited");
        out.views = num("views");
        out.lifetime_subscriptions = num("lifetimeSubscriptions");
        out.lifetime_favorited = num("lifetimeFavorited");
        if let Some(q) = v.get("qc") {
            if q.get("version").and_then(|x| x.as_u64()) == Some(QC_VERSION)
                && v.get("qcSize").and_then(|x| x.as_u64()) == Some(vpk_size)
                && v.get("qcMtime").and_then(|x| x.as_u64()) == Some(vpk_mtime)
            {
                out.qc_invalid = q.get("verdict").and_then(|x| x.as_str()) == Some("invalid");
            }
        }
        return out;
    }
    out
}

/// 与主线 `cover_candidates` 一致：扫描缓存的 coverName / meta.cover，
/// 再按 `<工坊id>`、`<vpk 同名>`、`<目录名>` 试 jpg/jpeg/png/gif/webp，
/// 本地 MOD（无工坊 id）最后回退 `addonimage.*`。
fn find_cover(
    lib_root: &Path,
    key: &str,
    wid: &str,
    cached: Option<&str>,
    meta_cover: Option<&str>,
) -> Option<PathBuf> {
    let vpk = lib_root.join(key);
    let dir = vpk.parent()?;
    let safe_name = |s: &str| {
        !s.is_empty() && !s.contains('/') && !s.contains('\\') && !s.contains("..")
    };
    let mut names: Vec<String> = Vec::new();
    if let Some(n) = cached.filter(|s| safe_name(s)) {
        names.push(n.to_owned());
    }
    // `addonimage.*` 是早期包内图：只对无工坊 id 的本地 MOD 生效
    if let Some(n) = meta_cover
        .filter(|s| safe_name(s) && (wid.is_empty() || !s.to_ascii_lowercase().starts_with("addonimage.")))
    {
        names.push(n.to_owned());
    }
    let mut stems: Vec<&str> = Vec::new();
    if !wid.is_empty() {
        stems.push(wid);
    }
    if let Some(s) = vpk.file_stem().and_then(|s| s.to_str()) {
        stems.push(s);
    }
    if let Some(s) = dir.file_name().and_then(|s| s.to_str()) {
        stems.push(s);
    }
    for stem in stems {
        for ext in ["jpg", "jpeg", "png", "gif", "webp"] {
            let n = format!("{stem}.{ext}");
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    if wid.is_empty() {
        for ext in ["jpg", "jpeg", "png", "gif", "webp"] {
            let n = format!("addonimage.{ext}");
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    names.into_iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

pub fn load_data(lib_root: &Path) -> (Vec<ModItem>, HashSet<String>) {
    let dir = lib_root.join(".saferoom");
    let mut cache: ScanCache = read_json(dir.join("scan-cache.json"));
    let state: StateFile = read_json(dir.join("state.json"));
    let order: OrderFile = read_json(dir.join("order.json"));

    // 更新时留档的旧版本（`<id>_v1.vpk`）：同基名下还有当前版本时不算单独一条 MOD
    let all_keys: HashSet<String> = cache.entries.keys().cloned().collect();
    let is_archived = |k: &str| -> bool {
        archived_base_key(k)
            .map(|base| all_keys.contains(&base))
            .unwrap_or(false)
    };
    let mut keys: Vec<String> = Vec::with_capacity(cache.entries.len());
    let mut seen: HashSet<String> = HashSet::with_capacity(cache.entries.len());
    for k in order.order {
        if cache.entries.contains_key(&k) && seen.insert(k.clone()) {
            keys.push(k);
        }
    }
    let mut rest: Vec<String> = cache
        .entries
        .keys()
        .filter(|k| !seen.contains(*k))
        .cloned()
        .collect();
    rest.sort();
    keys.extend(rest);

    let mut mods = Vec::with_capacity(keys.len());
    let mut enabled: HashSet<String> = HashSet::new();
    for key in keys {
        let Some(rec) = cache.entries.remove(&key) else {
            continue;
        };
        let rec_mtime = rec.mtime.unwrap_or(0);
        let e = rec.entry;
        let archived = is_archived(&key);
        let wid = e.workshop_id.clone().unwrap_or_default();
        let title = non_empty(e.custom_title.as_deref())
            .or_else(|| non_empty(e.cn_title.as_deref()))
            .or_else(|| non_empty(e.workshop_title.as_deref()))
            .or_else(|| non_empty(Some(e.title.as_str())))
            .unwrap_or(&key)
            .to_owned();
        let orig_title = [e.workshop_title.as_deref(), Some(e.title.as_str())]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|t| {
                !t.is_empty()
                    && !t.chars().all(|ch| ch.is_ascii_digit())
                    && (wid.is_empty() || *t != wid)
            })
            .unwrap_or("")
            .to_owned();
        let facts = meta_facts(lib_root, &wid, &key);
        let cover = find_cover(
            lib_root,
            &key,
            &wid,
            rec.cover_name.as_deref(),
            facts.cover.as_deref(),
        );
        let mut content_tags: Vec<String> = Vec::new();
        for t in &e.content_tags {
            let b = bare_subject(t);
            if !b.is_empty() && !content_tags.contains(&b) {
                content_tags.push(b);
            }
        }
        // 与主线默认「中文」一致：meta.json 的 desc（工坊网页）→ description（接口原文）
        // → scan-cache 里的工坊/包内简介；带链接分段只属于工坊网页那份。
        let (desc, desc_source, desc_segs) = if let Some(d) = facts.desc {
            (d, "工坊网页", facts.desc_segs)
        } else if let Some(d) = facts.description {
            (d, "工坊简介", Vec::new())
        } else {
            let fallback = non_empty(e.workshop_description.as_deref())
                .or_else(|| non_empty(e.description.as_deref()))
                .unwrap_or("")
                .to_owned();
            (fallback, "addoninfo.txt", Vec::new())
        };
        // 库内 state.json 是启停的权威记录；没记过的条目退回扫描时的值
        let is_enabled = state.enabled.get(&key).copied().unwrap_or(e.enabled);
        if is_enabled {
            enabled.insert(key.clone());
        }
        mods.push(ModItem {
            key,
            title,
            custom_title: non_empty(e.custom_title.as_deref()).map(str::to_owned),
            orig_title,
            author: non_empty(e.author.as_deref()).unwrap_or("").to_owned(),
            size: e.size_bytes,
            enabled: is_enabled,
            workshop_id: wid,
            is_workshop: e.is_workshop,
            content_tags,
            tags: e.tags,
            desc,
            desc_segs,
            desc_source,
            cover,
            published_at: e.published_at,
            workshop_updated: e.workshop_updated,
            filename: e.filename,
            subscriptions: facts.subscriptions,
            favorited: facts.favorited,
            views: facts.views,
            lifetime_subscriptions: facts.lifetime_subscriptions,
            lifetime_favorited: facts.lifetime_favorited,
            modified_at: e.modified_at.or(Some(rec_mtime)),
            valid: e.valid.unwrap_or(true),
            qc_invalid: facts.qc_invalid,
            versions: e.versions.unwrap_or(1),
            group_id: e.group_id.clone(),
            sha1: e.sha1.clone(),
            archived,
            deps: e
                .required_items
                .into_iter()
                .filter(|d| !d.id.trim().is_empty())
                .collect(),
            file_url: non_empty(e.file_url.as_deref()).map(str::to_owned),
            preview_url: non_empty(e.preview_url.as_deref()).map(str::to_owned),
        });
    }
    (mods, enabled)
}

// ---------------------------------------------------------------------------
// 封面缓存
// ---------------------------------------------------------------------------

pub struct Store {
    pub cache: Option<Arc<ImageCache>>,
    pub thumbs: HashMap<String, Option<Image>>,
}

impl Store {
    /// 从内存字节加载封面（工坊解析结果等没有落盘路径的图）
    pub fn thumb_bytes(&mut self, key: &str, bytes: Option<&[u8]>, size_pt: f32) -> Option<Image> {
        let cache_key = format!("{key}@{}", size_pt as u32);
        if let Some(Some(hit)) = self.thumbs.get(&cache_key) {
            return Some(hit.clone());
        }
        let img = match (self.cache.as_ref(), bytes) {
            (Some(cache), Some(b)) => Some(cache.load_scaled(b.to_vec(), size_pt, 2.0)),
            _ => return self.thumbs.get(&cache_key).and_then(|hit| hit.clone()),
        };
        self.thumbs.insert(cache_key, img.clone());
        img
    }

    pub fn thumb(&mut self, key: &str, cover: Option<&Path>, size_pt: f32) -> Option<Image> {
        let cache_key = format!("{key}@{}", size_pt as u32);
        if let Some(hit) = self.thumbs.get(&cache_key) {
            return hit.clone();
        }
        let img = match (self.cache.as_ref(), cover) {
            (Some(cache), Some(path)) => std::fs::read(path)
                .ok()
                .map(|bytes| cache.load_scaled(bytes, size_pt, 2.0)),
            _ => None,
        };
        self.thumbs.insert(cache_key, img.clone());
        img
    }
}

// ---------------------------------------------------------------------------
// 设置（%APPDATA%\com.saferoom.app\settings.json）与库信息
// ---------------------------------------------------------------------------

/// 原版配置目录：`%APPDATA%\com.saferoom.app`
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default();
    base.join("com.saferoom.app")
}

#[derive(Deserialize, Serialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct LibraryEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    /// `game` = 游戏自带 addons 目录（不算工作库）；`folder` = 自建库
    pub kind: String,
    pub game_dir: Option<String>,
    pub created_at: Option<u64>,
}

#[derive(Deserialize, Serialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct SettingsFile {
    pub game_dir: Option<String>,
    pub game_dir_source: Option<String>,
    pub launch_options: Option<String>,
    pub libraries: Vec<LibraryEntry>,
    pub active_library_id: Option<String>,
    pub last_scan_at: Option<u64>,
    pub last_scan_count: Option<u64>,
    pub update_channel: Option<String>,
    pub start_view: Option<String>,
    pub request_mode: Option<String>,
    pub first_run_done: Option<bool>,
    pub steam_api_key: Option<String>,
    pub workshop_relay: Option<String>,
    pub download_threads: Option<u32>,
    pub max_concurrent_downloads: Option<u32>,
    pub download_strategy: Option<String>,
    pub download_block_mb: Option<u64>,
    pub download_via_proxy: Option<bool>,
    pub download_egress: Option<String>,
    pub download_cdn_ip: Option<String>,
    pub proxy: Option<String>,
    pub proxy_username: Option<String>,
    pub proxy_password: Option<String>,
    pub proxy_mode: Option<String>,
    pub steam_accel: Option<bool>,
    pub ip_optimize: Option<bool>,
    pub auto_enable_after_download: Option<bool>,
    pub keep_old_version_on_update: Option<bool>,
    pub verify_downloads: Option<bool>,
    pub download_cdn_optimize: Option<bool>,
    pub tag_lang: Option<String>,
    pub tag_source: Option<String>,
    pub mod_text_lang: Option<String>,
    pub server_region: Option<String>,
    pub server_page_size: Option<u32>,
    pub close_behavior: Option<String>,
    pub show_fps: Option<bool>,
    pub page_motion: Option<String>,
    pub notifications: Option<bool>,
    pub debug_mode: Option<bool>,
    pub experimental_features: Option<bool>,
    pub auto_check_update: Option<bool>,
    pub update_url: Option<String>,
    /// 上次手动/自动检查更新的时间（毫秒时间戳）
    pub update_last_check: Option<u64>,
    /// 打开 / 关闭后台日志窗口的快捷键（默认 Ctrl+F12）
    pub debug_shortcut: Option<String>,
    pub install_mode: Option<String>,
    pub addonlist_lock: Option<bool>,
    pub metered_guard: Option<bool>,
    pub server_via_proxy: Option<bool>,
    pub server_blacklist: Vec<String>,
    pub server_blocks: Vec<crate::servers::ServerBlock>,
    pub server_filters: Option<crate::servers::ServerFilters>,
    /// 主窗口位置与大小（对齐主线 settings.windowState）
    pub window_state: Option<crate::window_state::WindowState>,
    pub favorite_servers: Vec<String>,
    pub auto_backfill_titles: Option<bool>,
    pub bulk_confirm_threshold: Option<u32>,
    // ---- 外观（Rune 自己持久化的界面偏好；主线对应 localStorage 的几项） ----
    /// "light" | "dark"
    pub theme: Option<String>,
    /// "liubai" | "wuli"
    pub skin: Option<String>,
    /// 雾璃配色："violet" | "ocean" | "mint" | "amber" | "rose" | "graphite" | "custom"
    pub accent: Option<String>,
    /// 自定义配色的主色 / 副色（`accent == "custom"` 时使用）
    pub accent_custom: Option<AccentCustomCfg>,
    /// "sm" | "md" | "lg" | "xl"
    pub font_scale: Option<String>,
    /// "list" | "grid" | "thumb"
    pub view_mode: Option<String>,
    /// 切页动画时长（毫秒）
    pub page_motion_ms: Option<u32>,
    /// 切页动画缓动："standard" | "soft" | "decel" | "spring"
    pub page_motion_ease: Option<String>,
    /// 封面填充 4 处（与主线 settings.json 的 `coverFit` 同构）
    pub cover_fit: Option<CoverFitCfg>,
    /// 「校验全部 MOD」里勾选的步骤（空/缺省 = 全选）：workshop/version/cover/paths/sha1
    pub verify_steps: Option<Vec<String>>,
}

/// 自定义配色的两个色值（hex 字符串，如 `#8b5cf6`）
#[derive(Deserialize, Serialize, Default, Clone, PartialEq, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct AccentCustomCfg {
    pub a: Option<String>,
    pub b: Option<String>,
}

/// 封面填充：`cover` 裁切填满 / `contain` 完整显示
#[derive(Deserialize, Serialize, Default, Clone, PartialEq, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct CoverFitCfg {
    pub workshop: Option<String>,
    pub card: Option<String>,
    pub row: Option<String>,
    pub detail: Option<String>,
}

impl SettingsFile {
    /// 自建库（不含游戏自带 addons 目录）
    pub fn mod_libraries(&self) -> Vec<&LibraryEntry> {
        self.libraries.iter().filter(|l| l.kind != "game").collect()
    }

    pub fn active_library(&self) -> Option<&LibraryEntry> {
        let id = self.active_library_id.as_deref()?;
        self.libraries.iter().find(|l| l.id == id)
    }

    pub fn game_library(&self) -> Option<&LibraryEntry> {
        self.libraries.iter().find(|l| l.kind == "game")
    }

    /// 游戏安装目录：优先 `gameDir`，其次游戏库条目里的 `gameDir`
    pub fn game_dir(&self) -> Option<String> {
        non_empty(self.game_dir.as_deref())
            .map(str::to_owned)
            .or_else(|| {
                self.game_library()
                    .and_then(|l| l.game_dir.clone())
                    .filter(|s| !s.trim().is_empty())
            })
    }
}

pub fn load_settings() -> SettingsFile {
    read_json(config_dir().join("settings.json"))
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

/// 原始 settings.json（保留未知字段，写回时只改我们知道的那几个键）
pub fn load_settings_raw() -> serde_json::Value {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
        .filter(|v: &serde_json::Value| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}))
}

/// 原子写回 settings.json（先写临时文件再改名）
pub fn save_settings_raw(raw: &serde_json::Value) -> Result<(), String> {
    let p = settings_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = serde_json::to_string_pretty(raw).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 游戏安装目录探测结果：(游戏根目录, left4dead2 目录, addons 目录, 来源说明)
pub struct GameLocation {
    pub game_dir: String,
    pub addons_dir: String,
    pub source: String,
}

/// 校验一个路径是否是 L4D2 安装目录（允许直接传 left4dead2 目录）。
pub fn validate_game_dir(path: &Path) -> Option<GameLocation> {
    if !path.is_dir() {
        return None;
    }
    let data_dir = if path.join("left4dead2").is_dir() {
        path.join("left4dead2")
    } else if path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("left4dead2"))
        .unwrap_or(false)
    {
        path.to_path_buf()
    } else {
        return None;
    };
    let game_dir = data_dir.parent()?.to_path_buf();
    let addons_dir = data_dir.join("addons");
    Some(GameLocation {
        game_dir: real_case_path(&game_dir),
        addons_dir: real_case_path(&addons_dir),
        source: "manual".to_owned(),
    })
}

/// 把路径逐段按磁盘上的真实大小写还原（对齐主线 `real_case_path`）：
/// 例如设置里存的小写 `c://program files (x86)\steam\…` 显示成 `C://Program Files (x86)\Steam\…`。
pub fn real_case_path(path: &Path) -> String {
    use std::path::{Component, Prefix};

    let raw = path.to_string_lossy().to_string();
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let mut out = String::new();
    let mut current = PathBuf::new();

    for comp in Path::new(raw).components() {
        match comp {
            Component::Prefix(p) => {
                let fixed = match p.kind() {
                    Prefix::Disk(d) => format!("{}:", (d as char).to_ascii_uppercase()),
                    _ => p.as_os_str().to_string_lossy().into_owned(),
                };
                out.push_str(&fixed);
                current.push(&fixed);
            }
            Component::RootDir => {
                out.push('\\');
                current.push("\\");
            }
            Component::Normal(seg) => {
                let want = seg.to_string_lossy();
                let real = std::fs::read_dir(&current)
                    .ok()
                    .and_then(|entries| {
                        entries.flatten().find_map(|e| {
                            let name = e.file_name();
                            let s = name.to_string_lossy();
                            s.eq_ignore_ascii_case(&want).then(|| s.into_owned())
                        })
                    })
                    .unwrap_or_else(|| want.into_owned());
                if !out.ends_with('\\') && !out.is_empty() {
                    out.push('\\');
                }
                out.push_str(&real);
                current.push(&real);
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.ends_with('\\') && !out.is_empty() {
                    out.push('\\');
                }
                out.push_str("..");
                current.push("..");
            }
        }
    }
    out
}

/// 自动探测游戏目录：环境变量 L4D2_DIR → Steam 注册表 + libraryfolders.vdf → 常见默认路径。
pub fn detect_game_dir() -> Option<GameLocation> {
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    if let Ok(dir) = std::env::var("L4D2_DIR") {
        if !dir.trim().is_empty() {
            candidates.push((PathBuf::from(dir), "env:L4D2_DIR".to_owned()));
        }
    }
    if let Some(root) = steam_root() {
        for lib in steam_libraries(&root) {
            candidates.push((
                lib.join("steamapps").join("common").join("Left 4 Dead 2"),
                format!("steam:{}", root.to_string_lossy()),
            ));
        }
    }
    for guess in [
        r"C:\Program Files (x86)\Steam\steamapps\common\Left 4 Dead 2",
        r"C:\Program Files\Steam\steamapps\common\Left 4 Dead 2",
        r"D:\Steam\steamapps\common\Left 4 Dead 2",
        r"D:\SteamLibrary\steamapps\common\Left 4 Dead 2",
        r"E:\SteamLibrary\steamapps\common\Left 4 Dead 2",
        r"F:\SteamLibrary\steamapps\common\Left 4 Dead 2",
        r"D:\Games\Left 4 Dead 2",
        r"E:\Games\Left 4 Dead 2",
    ] {
        candidates.push((PathBuf::from(guess), "default-path".to_owned()));
    }
    for (cand, source) in candidates {
        if let Some(mut loc) = validate_game_dir(&cand) {
            loc.source = source;
            return Some(loc);
        }
    }
    None
}

#[cfg(windows)]
fn steam_root() -> Option<PathBuf> {
    // 用 reg.exe 读，省一个 winreg 依赖
    for (key, value) in [
        (r"HKCU\Software\Valve\Steam", "SteamPath"),
        (r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        (r"HKLM\SOFTWARE\Valve\Steam", "InstallPath"),
    ] {
        let Ok(out) = std::process::Command::new("reg")
            .args(["query", key, "/v", value])
            .output()
        else {
            continue;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some(pos) = line.find("REG_SZ") {
                let raw = line[pos + "REG_SZ".len()..].trim();
                if raw.is_empty() {
                    continue;
                }
                let p = PathBuf::from(raw.replace('/', "\\"));
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn steam_root() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    [
        format!("{home}/.steam/steam"),
        format!("{home}/.local/share/Steam"),
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_dir())
}

/// 解析 `steamapps/libraryfolders.vdf`，返回所有 Steam 库根目录。
fn steam_libraries(steam_root: &Path) -> Vec<PathBuf> {
    let mut out = vec![steam_root.to_path_buf()];
    for name in ["libraryfolders.vdf", "libraryfolders.vdf.bak"] {
        let vdf = steam_root.join("steamapps").join(name);
        let Ok(bytes) = std::fs::read(&vdf) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines() {
            let trimmed = line.trim();
            let raw = if let Some(rest) = trimmed.strip_prefix("\"path\"") {
                rest.trim().trim_matches('"').replace("\\\\", "\\")
            } else {
                // 旧格式： "1"  "D:////SteamLibrary"
                let Some((key, rest)) = trimmed.split_once('"') else {
                    continue;
                };
                let _ = key;
                let rest = rest.trim_start_matches(|c: char| c == '"' || c.is_whitespace());
                if !rest.starts_with('"') {
                    continue;
                }
                let val = rest.trim_matches('"');
                if !val.contains(':') {
                    continue;
                }
                val.replace("\\\\", "\\")
            };
            let p = PathBuf::from(&raw);
            if p.is_dir() && !out.iter().any(|x| x == &p) {
                out.push(p);
            }
        }
        break;
    }
    out
}

/// 相对时间（对应原版 `formatRelative`）
pub fn format_relative(ms: Option<u64>) -> String {
    let Some(ms) = ms.filter(|&v| v > 0) else {
        return "从未".to_owned();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if now <= ms {
        return "刚刚".to_owned();
    }
    let diff = now - ms;
    if diff < 60_000 {
        "刚刚".to_owned()
    } else if diff < 3_600_000 {
        format!("{} 分钟前", diff / 60_000)
    } else if diff < 86_400_000 {
        format!("{} 小时前", diff / 3_600_000)
    } else if diff < 30 * 86_400_000 {
        format!("{} 天前", diff / 86_400_000)
    } else {
        format_date(ms)[..10].to_owned()
    }
}

/// `YYYY-MM-DD HH:MM`（本地时间）
pub fn format_date(ms: u64) -> String {
    // 不引 chrono：毫秒 → UTC 的 SYSTEMTIME，再交给 Win32 换算成本地时间
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (hour, minute) = (rem / 3600, (rem % 3600) / 60);
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTime {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            ms: u16,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn SystemTimeToTzSpecificLocalTime(
                tz: *const core::ffi::c_void,
                utc: *const SystemTime,
                local: *mut SystemTime,
            ) -> i32;
        }
        let utc = SystemTime {
            year: y as u16,
            month: m as u16,
            day_of_week: 0,
            day: d as u16,
            hour: hour as u16,
            minute: minute as u16,
            second: (rem % 60) as u16,
            ms: (ms % 1000) as u16,
        };
        let mut local = SystemTime {
            year: 0,
            month: 0,
            day_of_week: 0,
            day: 0,
            hour: 0,
            minute: 0,
            second: 0,
            ms: 0,
        };
        if unsafe {
            SystemTimeToTzSpecificLocalTime(core::ptr::null(), &utc, &mut local)
        } != 0
        {
            return format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                local.year, local.month, local.day, local.hour, local.minute
            );
        }
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, m, d, hour, minute)
}

/// 由 Unix 天数换算公历日期（Howard Hinnant 算法）
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// ---------------------------------------------------------------------------
// 本机 Steam 状态（注册表 + loginusers.vdf，不需要网络）
// ---------------------------------------------------------------------------

#[derive(Default, Clone)]
pub struct SteamStatus {
    /// 是否装了 Steam / 注册表里能找到安装目录
    pub installed: bool,
    /// Steam 客户端是否在运行（ActiveProcess\pid 非 0）
    pub running: bool,
    /// 当前登录的账号（ActiveUser 非 0）
    pub logged_in: bool,
    pub persona: Option<String>,
    pub steamid: Option<String>,
    /// 本机账号头像（`config\avatarcache\<steamid64>.png|jpg` 的原始字节）
    pub avatar: Option<Vec<u8>>,
}

#[cfg(windows)]
mod steam_win {
    use std::ffi::c_void;

    #[repr(C)]
    struct RegSz {
        len: u32,
        data: [u16; 260],
    }

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        fn Process32FirstW(snap: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snap: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
    }

    /// 与主线 `steam_config::steam_running()` 同语义：真的有 steam.exe 进程才算在跑。
    /// 注册表 `ActiveProcess\pid` / `ActiveUser` 在 Steam 退出后经常残留非零值，
    /// 只信它会把「上次登录的账号」当成当前账号显示出来。
    fn steam_running() -> bool {
        const TH32CS_SNAPPROCESS: u32 = 0x2;
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap as isize == -1 {
                return false;
            }
            let mut e: ProcessEntry32W = std::mem::zeroed();
            e.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            let mut found = false;
            if Process32FirstW(snap, &mut e) != 0 {
                loop {
                    let n = e.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(260);
                    let name = String::from_utf16_lossy(&e.sz_exe_file[..n]);
                    if name.eq_ignore_ascii_case("steam.exe") {
                        found = true;
                        break;
                    }
                    if Process32NextW(snap, &mut e) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            found
        }
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            key: *mut c_void,
            sub: *const u16,
            options: u32,
            access: u32,
            out: *mut *mut c_void,
        ) -> i32;
        fn RegQueryValueExW(
            key: *mut c_void,
            name: *const u16,
            reserved: *mut u32,
            ty: *mut u32,
            data: *mut u8,
            size: *mut u32,
        ) -> i32;
        fn RegCloseKey(key: *mut c_void) -> i32;
    }

    const HKCU: *mut c_void = 0x8000_0001usize as *mut c_void;
    const KEY_READ: u32 = 0x20019;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open(sub: &str) -> Option<*mut c_void> {
        unsafe {
            let mut h: *mut c_void = std::ptr::null_mut();
            let rc = RegOpenKeyExW(HKCU, wide(sub).as_ptr(), 0, KEY_READ, &mut h);
            if rc == 0 && !h.is_null() {
                Some(h)
            } else {
                None
            }
        }
    }

    fn query_sz(h: *mut c_void, name: &str) -> Option<String> {
        unsafe {
            let mut buf = RegSz {
                len: (260 * 2) as u32,
                data: [0; 260],
            };
            let mut ty = 0u32;
            let rc = RegQueryValueExW(
                h,
                wide(name).as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                buf.data.as_mut_ptr() as *mut u8,
                &mut buf.len,
            );
            if rc != 0 || ty != 1 {
                return None;
            }
            let n = (buf.len as usize / 2).min(260);
            let s = String::from_utf16_lossy(&buf.data[..n]);
            Some(s.trim_end_matches('\0').to_owned())
        }
    }

    fn query_dword(h: *mut c_void, name: &str) -> Option<u32> {
        unsafe {
            let mut val = 0u32;
            let mut size = 4u32;
            let mut ty = 0u32;
            let rc = RegQueryValueExW(
                h,
                wide(name).as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                &mut val as *mut u32 as *mut u8,
                &mut size,
            );
            if rc != 0 || ty != 4 {
                return None;
            }
            Some(val)
        }
    }

    pub fn read() -> super::SteamStatus {
        let mut st = super::SteamStatus::default();
        let Some(steam_key) = open(r"Software\Valve\Steam") else {
            return st;
        };
        let path = query_sz(steam_key, "SteamPath");
        unsafe {
            RegCloseKey(steam_key);
        }
        let Some(path) = path.filter(|p| !p.is_empty()) else {
            return st;
        };
        st.installed = true;
        st.running = steam_running();
        if let Some(active) = open(r"Software\Valve\Steam\ActiveProcess") {
            let user = query_dword(active, "ActiveUser").unwrap_or(0);
            // 主线 SteamPresence：运行中且注册表里有非零 ActiveUser 才算已登录
            st.logged_in = st.running && user != 0;
            unsafe {
                RegCloseKey(active);
            }
        }
        if st.logged_in {
            // loginusers.vdf：找 MostRecent "1" 的那个账号
            let vdf = std::fs::read_to_string(
                std::path::Path::new(&path).join("config").join("loginusers.vdf"),
            )
            .unwrap_or_default();
            let mut cur_id = String::new();
            let mut cur_name: Option<String> = None;
            let mut cur_recent = false;
            let mut best: Option<(String, String)> = None;
            for raw in vdf.lines() {
                let line = raw.trim();
                if line.starts_with('"') && line.matches('"').count() == 2 && line.ends_with('"')
                {
                    // 块头：一个 SteamID64 键
                    let key = line.trim_matches('"');
                    if key.chars().all(|c| c.is_ascii_digit()) && key.len() >= 15 {
                        if let Some(n) = cur_name.take() {
                            if cur_recent || best.is_none() {
                                best = Some((cur_id.clone(), n));
                            }
                        }
                        cur_id = key.to_owned();
                        cur_name = None;
                        cur_recent = false;
                    }
                } else if let Some(rest) = line.strip_prefix("\"PersonaName\"") {
                    let v = rest.trim().trim_start_matches('"');
                    if let Some(end) = v.rfind('"') {
                        cur_name = Some(v[..end].to_owned());
                    }
                } else if line.starts_with("\"MostRecent\"") {
                    cur_recent = line.contains("\"1\"");
                }
            }
            if let Some(n) = cur_name.take() {
                if cur_recent || best.is_none() {
                    best = Some((cur_id.clone(), n));
                }
            }
            if let Some((id, name)) = best {
                // 本机账号头像：Steam 把当前账号的头像缓存在 config\avatarcache\<steamid64>.png
                let cache = std::path::Path::new(&path.replace('/', "\\"))
                    .join("config")
                    .join("avatarcache");
                for ext in ["png", "jpg"] {
                    if let Ok(bytes) = std::fs::read(cache.join(format!("{id}.{ext}"))) {
                        if !bytes.is_empty() {
                            st.avatar = Some(bytes);
                            break;
                        }
                    }
                }
                st.steamid = Some(id);
                st.persona = Some(name);
            }
        }
        st
    }
}

#[cfg(not(windows))]
mod steam_win {
    pub fn read() -> super::SteamStatus {
        super::SteamStatus::default()
    }
}

pub fn steam_status() -> SteamStatus {
    steam_win::read()
}

/// 收藏列表条数（`%APPDATA%\com.saferoom.app\favorites.json` 的 items 长度）
pub fn favorites_count() -> usize {
    let v: serde_json::Value = read_json(config_dir().join("favorites.json"));
    v.get("items")
        .and_then(|i| i.as_array())
        .map(|a| a.len())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 下载任务记录（%APPDATA%\com.saferoom.app\downloads.json）
// ---------------------------------------------------------------------------

/// 下载进度分块（对齐主线 `ChunkProgress`；单线程 / 游戏缓存复制时为空）
#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct ChunkProgress {
    pub index: usize,
    /// 负责区间的起止字节（含两端）
    pub start: u64,
    pub end: u64,
    pub done: u64,
    /// 该线程瞬时速度（字节/秒）
    pub speed: f64,
    /// waiting / running / retrying / done
    pub status: String,
}

/// 合集任务里的一个子项（对齐主线 `DownloadItem`）
#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct DownloadItem {
    pub workshop_id: String,
    pub title: String,
    pub status: String,
    pub bytes_total: u64,
    /// 落盘后的相对文件名（完成后才有）
    pub file: Option<String>,
    pub error: Option<String>,
    /// 对应的子任务 key（从没离开任务列表，只是列表里不显示）
    pub task_key: Option<String>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct DownloadTask {
    pub key: String,
    pub workshop_id: Option<String>,
    pub title: String,
    pub library_name: Option<String>,
    pub library_id: Option<String>,
    pub status: String,
    pub percent: Option<f64>,
    pub message: Option<String>,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub speed: Option<f64>,
    pub created_at: Option<u64>,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub error: Option<String>,
    pub group_name: Option<String>,
    pub collection_id: Option<String>,
    pub parent: Option<String>,
    /// 封面地址（原版记录里存的是 Steam 图床 URL）
    pub thumb: Option<String>,
    /// 下载线程数
    pub threads: Option<u32>,
    /// 钉住的 CDN 节点 IP / 地区（IP 优选）
    pub cdn_ip: Option<String>,
    pub cdn_geo: Option<String>,
    pub cdn: Option<bool>,
    /// 走代理时的代理地址
    pub proxy: Option<String>,
    /// 来源（cdn / game-cache 等）
    pub source: Option<String>,
    /// 下好的文件还在不在库里
    pub files_present: Option<bool>,
    /// 入队时从详情页带过来的 CDN 直链
    pub direct_url: Option<String>,
    /// 落盘后的相对文件名
    pub files: Vec<String>,
    /// 多线程分块下载时每个线程的独立进度
    pub chunks: Vec<ChunkProgress>,
    /// 合集任务的子项（空 = 普通单物品任务）
    pub items: Vec<DownloadItem>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DownloadsFile {
    tasks: Vec<DownloadTask>,
}

pub fn load_downloads() -> Vec<DownloadTask> {
    let f: DownloadsFile = read_json(config_dir().join("downloads.json"));
    f.tasks
}

/// 下载任务是否仍在队列里（未结束）
pub fn download_active(status: &str) -> bool {
    matches!(
        status,
        "queued" | "resolving" | "downloading" | "copying" | "verifying" | "paused" | "grouping"
    )
}

/// 读写 downloads.json 里的原始任务数组（保留我们结构体没解析的字段）
pub fn edit_downloads(f: impl FnOnce(&mut Vec<serde_json::Value>)) -> Result<(), String> {
    let path = config_dir().join("downloads.json");
    let raw = std::fs::read_to_string(&path).unwrap_or_default();
    let mut v: serde_json::Value = serde_json::from_str(&raw)
        .unwrap_or_else(|_| serde_json::json!({ "tasks": [] }));
    let mut tasks: Vec<serde_json::Value> = v
        .get("tasks")
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default();
    f(&mut tasks);
    v["tasks"] = serde_json::Value::Array(tasks);
    if let Some(obj) = v.as_object_mut() {
        obj.entry("version").or_insert(serde_json::json!(1));
    }
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写入 downloads.json 失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("替换 downloads.json 失败：{e}"))
}

/// 记一条新完成的下载任务（插到最前面）
pub fn prepend_download_task(task: serde_json::Value) -> Result<(), String> {
    edit_downloads(move |tasks| {
        tasks.insert(0, task);
    })
}
