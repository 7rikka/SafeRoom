//! 从系统拖入的 VPK 导入到库根目录。
//!
//! 两条路：
//! - `probe`：只**看**，把用户拖进来的文件/文件夹展开成候选清单（不落盘），
//!   前端据此勾选、决定复制还是移动；
//! - `import`：真正搬文件，并给搬进来的每个 vpk 打上「本地导入」标签。
//!
//! 几个约束：
//!
//! - 只认 `.vpk`。拖一整个 Steam 游戏目录进来也不会把几千个无关文件搬进库。
//! - 目标永远是**库根目录**（不是子目录）：游戏只扫 `addons` 根目录，
//!   放进子目录等于装了不生效。
//! - 同名不覆盖，自动改成 `名字_1.vpk`。丢文件比留个丑名字糟糕得多。

use std::path::{Path, PathBuf};

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::{AppError, AppResult};

/// 一次最多导入多少个（拖一整个下载目录进来时兜底，防止界面卡死）
pub const MAX_FILES: usize = 500;
/// 递归展开文件夹时的最大深度
const MAX_DEPTH: usize = 8;
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DroppedFile {
    /// 磁盘上的绝对路径（压缩包里的条目指向临时目录）
    pub path: String,
    /// 文件名（不含目录）
    pub file_name: String,
    pub size: u64,
    /// 库里已经有同名文件：导入时会自动改名，界面上提示一下
    pub exists: bool,
    /// `file` / `folder` / `archive`
    pub source_kind: String,
    /// 来自哪个压缩包（只在 `sourceKind == "archive"` 时有值）
    pub archive_name: Option<String>,
    /// 压缩包内的路径（只在 `sourceKind == "archive"` 时有值）
    pub entry_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    /// 实际落进库的文件名（可能带 `_1` 后缀）
    pub imported: Vec<String>,
    /// 跳过的（不是 vpk / 源文件不见了 / 重复拖入）
    pub skipped: Vec<String>,
    pub errors: Vec<String>,
    pub mode: String,
    /// 按「文件名 = 工坊 id + 内容 sha1 对得上」认出来的那几个
    pub recognized: Vec<Recognized>,
}

/// 一个被认成工坊物品的导入结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recognized {
    /// 库内相对路径（`<id>/<id>.vpk`）
    pub file: String,
    pub workshop_id: String,
    pub title: String,
}

/// 文件名是不是「就是工坊 id」：`3606059466.vpk`。
///
/// 只认纯数字主干，而且不认 `3606059466_1.vpk` —— 那是同名文件自动避让出来的
/// 副本，拿它当 id 只会把同一份内容再认一遍。
/// 位数限制在 6~20 位：`1.vpk`、`2.vpk` 这种短名字多半不是 id，别去接口瞎问。
pub fn workshop_id_of(file_name: &str) -> Option<String> {
    let stem = Path::new(file_name).file_stem()?.to_str()?;
    if !(6..=20).contains(&stem.len()) || !stem.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(stem.to_string())
}

/// 是 `.vpk` 吗（大小写不敏感）
pub fn is_vpk(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("vpk"))
        .unwrap_or(false)
}

/// 展开用户拖进来的路径：文件直接收，文件夹递归找 vpk，压缩包只解里面的 vpk。
///
/// 不做去重以外的过滤——同名同大小也算重复（拖同一个文件两次很常见）。
pub fn probe(paths: &[String], mods_dir: &Path) -> AppResult<Vec<DroppedFile>> {
    let mut out: Vec<DroppedFile> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    for raw in paths {
        let path = PathBuf::from(raw);
        if path.is_file() {
            collect_file(&path, &mut out, &mut seen, mods_dir)?;
        } else if path.is_dir() {
            walk(&path, &mut out, &mut seen, mods_dir, 0)?;
        }
        if out.len() >= MAX_FILES {
            break;
        }
    }

    if out.is_empty() {
        return Err(AppError::other(
            "没有找到 .vpk 文件。可以拖单个 vpk、文件夹，或者 zip / 7z / rar 压缩包",
        ));
    }
    Ok(out)
}

fn collect_file(
    path: &Path,
    out: &mut Vec<DroppedFile>,
    seen: &mut std::collections::BTreeSet<String>,
    mods_dir: &Path,
) -> AppResult<()> {
    if is_vpk(path) {
        push_candidate(out, seen, path, mods_dir, "file", None, None);
        return Ok(());
    }
    let Some(kind) = crate::import_archive::ArchiveKind::of(path) else {
        return Ok(());
    };
    // 只解命中的 vpk 到独立会话目录；失败时整会话撤掉，别留半个包在磁盘上。
    let session = crate::import_archive::new_session()?;
    let extracted = match crate::import_archive::extract(path, &session) {
        Ok(items) => items,
        Err(err) => {
            crate::import_archive::rollback(&session);
            return Err(AppError::other(format!("读取 {} 失败：{err}", kind.label())));
        }
    };
    let archive_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("archive")
        .to_string();
    for item in extracted {
        push_candidate(
            out,
            seen,
            &item.path,
            mods_dir,
            "archive",
            Some(archive_name.clone()),
            Some(item.entry_name),
        );
    }
    Ok(())
}

fn walk(
    dir: &Path,
    out: &mut Vec<DroppedFile>,
    seen: &mut std::collections::BTreeSet<String>,
    mods_dir: &Path,
    depth: usize,
) -> AppResult<()> {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return Ok(());
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return Ok(());
        }
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out, seen, mods_dir, depth + 1)?;
        } else if path.is_file() {
            collect_file(&path, out, seen, mods_dir)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn push_candidate(
    out: &mut Vec<DroppedFile>,
    seen: &mut std::collections::BTreeSet<String>,
    path: &Path,
    mods_dir: &Path,
    source_kind: &str,
    archive_name: Option<String>,
    entry_name: Option<String>,
) {
    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    // 同一个文件拖两次 / 文件夹和里面的文件各拖一次，只留一份
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if !seen.insert(abs.to_string_lossy().to_ascii_lowercase()) {
        return;
    }
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    out.push(DroppedFile {
        path: path.to_string_lossy().to_string(),
        file_name: file_name.to_string(),
        size,
        exists: mods_dir.join(file_name).exists(),
        source_kind: source_kind.to_string(),
        archive_name,
        entry_name,
    });
}

/// 导入方式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMode {
    Copy,
    Move,
}

impl ImportMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "move" => ImportMode::Move,
            _ => ImportMode::Copy,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ImportMode::Copy => "copy",
            ImportMode::Move => "move",
        }
    }
}

/// 把选中的文件搬进库里，每个 MOD 一个专用文件夹。
///
/// 文件夹名优先取包内 addoninfo 的标题，没有就退回 VPK 文件名（去扩展名）。
/// 封面取包内 `addonimage.*`，落到文件夹里；没有就只放 VPK，详情封面留空。
///
/// 单个文件失败不影响其余的：拖 50 个进来，其中 1 个被占用不该让另外 49 个白等。
pub fn import_into(
    paths: &[String],
    mode: ImportMode,
    mods_dir: &Path,
    meter: &mut ImportMeter<'_>,
) -> ImportReport {
    use crate::l4d2::addons;

    let mut report = ImportReport {
        mode: mode.as_str().to_string(),
        ..ImportReport::default()
    };
    std::fs::create_dir_all(mods_dir).ok();

    let mut used_folders: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    for raw in paths.iter().take(MAX_FILES) {
        let src = PathBuf::from(raw);
        let label = src
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(raw.as_str())
            .to_string();
        let size = std::fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
        // 靠不住的（不是文件 / 不是 vpk / 已经在库里）也要占一格进度，
        // 否则 10 个里 4 个被跳过时，进度条永远停在 60%
        meter.begin(&label, size);

        if !src.is_file() {
            report.skipped.push(format!("{label}（源文件不存在）"));
            meter.complete_file();
            continue;
        }
        if !is_vpk(&src) {
            report.skipped.push(format!("{label}（不是 vpk）"));
            meter.complete_file();
            continue;
        }
        // 已经在库里的源文件（拖库目录自己进来）直接跳过，否则会复制出一堆副本
        if same_dir(&src, mods_dir) {
            report.skipped.push(format!("{label}（已经在这个库里）"));
            meter.complete_file();
            continue;
        }

        // 标题 + 封面都要读包：移动模式下必须先读，搬走后源就没了
        let (addon_title, cover) = addons::local_import_info(&src);
        let vpk_stem = Path::new(&label)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("mod");
        let folder_base = clean_folder_name(addon_title.as_deref().unwrap_or(vpk_stem));
        let folder_name = unique_folder_name(mods_dir, &folder_base, &used_folders);
        let dir = mods_dir.join(&folder_name);
        if let Err(err) = std::fs::create_dir_all(&dir) {
            report.errors.push(format!("{label}: 建文件夹失败 {err}"));
            meter.complete_file();
            continue;
        }
        let target = dir.join(&label);

        let moved = match mode {
            ImportMode::Copy => copy_with_meter(&src, &target, meter),
            ImportMode::Move => move_file(&src, &target, meter),
        };
        if let Err(err) = moved {
            let _ = std::fs::remove_file(&target);
            // 空文件夹也清掉，别留下没内容的壳
            let _ = std::fs::remove_dir(&dir);
            report.errors.push(format!("{label}: {err}"));
            meter.complete_file();
            continue;
        }

        // 封面：包内有 addonimage 就存一份到文件夹；没有就什么都不写（详情留空）
        let cover_name = cover.as_ref().map(|(_, ext)| format!("addonimage.{ext}"));
        if let Some((bytes, _)) = cover.as_ref() {
            if let Some(name) = cover_name.as_deref() {
                if let Err(err) = std::fs::write(dir.join(name), bytes) {
                    crate::logs::warn("import", format!("写封面失败（{label}）：{err}"));
                }
            }
        }

        // meta.json：标题用 addoninfo 那份（列表展示），cover 指向刚写出的封面。
        // 这里不写工坊 id / 直链指纹——本地导入没有上游。
        let mut meta = addons::FolderMeta {
            title: addon_title.clone().filter(|t| !t.is_empty()),
            cover: cover_name,
            added_at: Some(addons::now_millis()),
            ..Default::default()
        };
        let (stamp_size, stamp_mtime) = addons::file_stamp(&target);
        meta.sha1_size = Some(stamp_size);
        meta.sha1_mtime = Some(stamp_mtime);
        if let Err(err) = addons::write_folder_meta(&target, &meta) {
            crate::logs::warn("import", format!("写 meta.json 失败（{label}）：{err}"));
        }

        meter.complete_file();
        used_folders.insert(folder_name.to_ascii_lowercase());
        // 报告里给的是相对库根的路径（`<文件夹>/<vpk>`），和工坊导入的口径一致
        report.imported.push(format!("{folder_name}/{label}"));
    }

    report
}

/// 把标题/文件名洗成 Windows 能用的文件夹名：非法字符替换成 `_`，
/// 去掉首尾空白和结尾的点，控制字符剔除，空串和超长都有兜底。
pub(crate) fn clean_folder_name(raw: &str) -> String {
    const INVALID: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
    let mut out: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if INVALID.contains(&c) { '_' } else { c })
        .collect();
    let trimmed = out.trim().trim_end_matches('.').trim();
    out = trimmed.to_string();
    if out.is_empty() {
        return "未命名 MOD".to_string();
    }
    // 文件系统单段一般 255 字节，留点余量；按字符截，别切出半个中文
    if out.chars().count() > 80 {
        out = out.chars().take(80).collect();
    }
    out
}

/// 文件夹重名避让：`名字` → `名字_1` → `名字_2`…
pub(crate) fn unique_folder_name(
    mods_dir: &Path,
    base: &str,
    used: &std::collections::BTreeSet<String>,
) -> String {
    let taken = |name: &str| {
        mods_dir.join(name).exists() || used.contains(&name.to_ascii_lowercase())
    };
    if !taken(base) {
        return base.to_string();
    }
    for i in 1..1000 {
        let next = format!("{base}_{i}");
        if !taken(&next) {
            return next;
        }
    }
    format!("{base}_{}", crate::l4d2::addons::now_millis())
}

/// 入库进度事件：`{ done, total, file, index, files, mode }`，前端拿来画进度条。
pub const PROGRESS_EVENT: &str = "import://progress";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgress {
    /// 已处理字节（跨文件累计，到 `total` 就是全部搬完）
    pub done: u64,
    /// 这批文件的总体积
    pub total: u64,
    /// 正在搬的文件名
    pub file: String,
    /// 第几个（1 基）
    pub index: usize,
    pub files: usize,
    /// copy / move
    pub mode: String,
}

/// 入库进度表：一个 190 MB 的包复制要十几秒，以前界面上只有一句「导入中…」，
/// 看着像卡死。这里按 1 MB 一块读、累计到 120ms 才推一次 —— 既不闷着，
/// 也不会因为每个 4 KB 块都发事件把 WebView 的队列灌满。
///
/// 认成工坊物品的那几个（`adopt_workshop_items`）和平铺导入（`import_into`）
/// 共用**同一个** meter：进度条从 0 一路走到 100%，不会中途重置。
pub struct ImportMeter<'a> {
    app: Option<&'a tauri::AppHandle>,
    mode: String,
    total: u64,
    done: u64,
    index: usize,
    files: usize,
    file: String,
    /// 当前这个文件多大、已经搬了多少
    file_size: u64,
    file_done: u64,
    last: Option<Instant>,
}

impl<'a> ImportMeter<'a> {
    pub fn new(
        app: Option<&'a tauri::AppHandle>,
        mode: ImportMode,
        total: u64,
        files: usize,
    ) -> Self {
        Self {
            app,
            mode: mode.as_str().to_string(),
            total,
            done: 0,
            index: 0,
            files,
            file: String::new(),
            file_size: 0,
            file_done: 0,
            last: None,
        }
    }

    /// 没有界面的时候用（单测、内部调用）：所有方法都算数，只是不发事件
    #[cfg(test)]
    pub fn detached(mode: ImportMode) -> Self {
        Self::new(None, mode, 0, 0)
    }

    /// 开始搬下一个文件
    pub fn begin(&mut self, label: &str, size: u64) {
        self.index += 1;
        self.file = label.to_string();
        self.file_size = size;
        self.file_done = 0;
        self.emit(false);
    }

    /// 搬了 `bytes` 个字节
    pub fn advance(&mut self, bytes: u64) {
        self.file_done += bytes;
        self.done += bytes;
        self.emit(false);
    }

    /// 这个文件到此为止（复制成功、跳过、失败都算）：
    /// 把没搬的差额补齐，进度条才不会被跳过的那几个卡在半路。
    pub fn complete_file(&mut self) {
        if self.file_size > self.file_done {
            self.done += self.file_size - self.file_done;
        }
        self.file_done = self.file_size;
        self.emit(true);
    }

    fn emit(&mut self, force: bool) {
        let Some(app) = self.app else { return };
        if !force {
            if let Some(last) = self.last {
                if last.elapsed() < Duration::from_millis(120) {
                    return;
                }
            }
        }
        self.last = Some(Instant::now());
        use tauri::Emitter;
        let _ = app.emit(
            PROGRESS_EVENT,
            ImportProgress {
                done: self.done,
                total: self.total,
                file: self.file.clone(),
                index: self.index,
                files: self.files,
                mode: self.mode.clone(),
            },
        );
    }
}

/// 按块复制，边写边报进度。`std::fs::copy` 是黑盒，几百 MB 的包复制期间
/// 一个像素都不会动，所以只能自己读自己写。
fn copy_with_meter(src: &Path, target: &Path, meter: &mut ImportMeter<'_>) -> std::io::Result<()> {
    use std::io::{Read, Write};

    let mut input = std::fs::File::open(src)?;
    let mut output = std::fs::File::create(target)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n])?;
        meter.advance(n as u64);
    }
    output.flush()?;
    drop(output);
    // std::fs::copy 会带上权限位，自己写的这个不能少
    if let Ok(meta) = std::fs::metadata(src) {
        let _ = std::fs::set_permissions(target, meta.permissions());
    }
    Ok(())
}

/// 一个 vpk 的「体检」结论。
#[derive(Debug, Clone)]
pub enum Verdict {
    /// 认成功：文件名主干就是工坊 id，内容指纹也对得上
    Workshop {
        id: String,
        item: Box<crate::workshop::WorkshopItem>,
        sha1: String,
    },
    /// 当普通 vpk 平铺导入（名字不是 id / 接口查不到 / 体积或指纹不符）
    Plain { note: String },
    /// 不用导：库里已经有这个工坊物品了
    Skip { note: String },
    /// 读盘失败之类，得让用户看见
    Error { note: String },
}

/// 核对结果的缓存：`(文件, 库目录)` → 结论。
///
/// 拖进窗口的那一刻就核对一遍，用户点「入库」时同一批文件会再走一次
/// [`verify_one`]。不缓存的话，190 MB 的包要被读两遍、同一个 id 要被接口问两遍。
/// 只留 10 分钟：拖进来当时代理是断的，修好代理再拖一次时不该还拿旧结论。
struct Cached {
    size: u64,
    mtime: u64,
    at: Instant,
    verdict: Verdict,
}

static CACHE: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();
const CACHE_TTL: Duration = Duration::from_secs(600);
const CACHE_MAX: usize = 256;

fn cache_slot() -> &'static Mutex<HashMap<String, Cached>> {
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_key(path: &Path, mods_dir: &Path) -> String {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    format!(
        "{}|{}",
        abs.to_string_lossy().to_ascii_lowercase(),
        mods_dir.to_string_lossy().to_ascii_lowercase()
    )
}

/// 核对一个待导入的 vpk：名字 → 工坊 id → 接口 → 直链指纹 → 本地 sha1。
///
/// 判据是**两条都要对上**：
/// 1. 文件名主干就是工坊 id（`3606059466.vpk`），拿它去问工坊接口；
/// 2. 本地文件的 sha1 和接口给的直链指纹（`file_url` 里那串 sha1）一致。
///
/// 只对上了 id、内容却不是那一份（作者更新过、别人改过包）就不算 —— 按普通本地
/// 文件导入，别给一个错的来源标签。
/// 体积先粗筛再算 sha1：几百 MB 的包算一遍要一两秒，体积都不一样就根本没必要读。
pub fn verify_one(path: &Path, settings: &crate::settings::Settings, mods_dir: &Path) -> Verdict {
    use crate::l4d2::addons;

    let (size, mtime) = addons::file_stamp(path);
    let key = cache_key(path, mods_dir);
    if let Ok(map) = cache_slot().lock() {
        if let Some(hit) = map.get(&key) {
            if hit.size == size && hit.mtime == mtime && hit.at.elapsed() < CACHE_TTL {
                // 缓存靠文件指纹认人，认不出「库里刚装好这一份」。同一批再拖一次时
                // 得在这里拦一下，否则会把已经装好的 `<id>/<id>.vpk` 又覆盖一遍。
                if let Verdict::Workshop { id, .. } = &hit.verdict {
                    if installed_vpk(mods_dir, id).is_some() {
                        let label = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(id.as_str());
                        return Verdict::Skip {
                            note: format!("{label}（库里已经有 #{id} 了）"),
                        };
                    }
                }
                return hit.verdict.clone();
            }
        }
    }

    let verdict = check_one(path, settings, mods_dir, size);
    if matches!(verdict, Verdict::Workshop { .. } | Verdict::Plain { .. }) {
        if let Ok(mut map) = cache_slot().lock() {
            if map.len() >= CACHE_MAX {
                map.clear();
            }
            map.insert(
                key,
                Cached {
                    size,
                    mtime,
                    at: Instant::now(),
                    verdict: verdict.clone(),
                },
            );
        }
    }
    verdict
}

fn check_one(
    path: &Path,
    settings: &crate::settings::Settings,
    mods_dir: &Path,
    size: u64,
) -> Verdict {
    use crate::l4d2::addons;

    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return Verdict::Plain {
            note: "文件名不是有效文本".into(),
        };
    };
    let Some(id) = workshop_id_of(file_name) else {
        return Verdict::Plain {
            note: "文件名不是工坊 id".into(),
        };
    };
    if !path.is_file() {
        return Verdict::Plain {
            note: "源文件不在了".into(),
        };
    }
    // 库里已经有这个工坊物品：再搬一份只会变成「同一个 id 两个文件夹」
    if installed_vpk(mods_dir, &id).is_some() {
        return Verdict::Skip {
            note: format!("{file_name}（库里已经有 #{id} 了）"),
        };
    }

    let item = match crate::workshop::item_meta(&id, settings) {
        Ok(item) => item,
        Err(err) => {
            // id 不存在 / 断网 / 代理挂了：当普通 vpk 导入，别把人挡在门外
            crate::logs::warn(
                "import",
                format!("{file_name} 按工坊 #{id} 解析失败，按本地文件导入：{err}"),
            );
            return Verdict::Plain {
                note: format!("工坊接口查不到 #{id}"),
            };
        }
    };
    // 直链里那串 sha1 才是这份内容的指纹；接口只给 UGC 数字 id 的不算
    let Some(expected) = item
        .file_url
        .as_deref()
        .and_then(crate::workshop::url_sha1)
    else {
        return Verdict::Plain {
            note: "工坊没给文件指纹".into(),
        };
    };
    if item.file_size > 0 && item.file_size != size {
        crate::logs::info(
            "import",
            format!(
                "{file_name} 体积和工坊 #{id} 对不上（本地 {size} / 工坊 {}），按本地文件导入",
                item.file_size
            ),
        );
        return Verdict::Plain {
            note: "体积和工坊不一致".into(),
        };
    }
    match addons::file_sha1(path) {
        Ok(actual) if actual == expected => Verdict::Workshop {
            id,
            item: Box::new(item),
            sha1: actual,
        },
        Ok(_) => {
            crate::logs::info(
                "import",
                format!("{file_name} 内容指纹和工坊 #{id} 不一致，按本地文件导入"),
            );
            Verdict::Plain {
                note: "内容指纹和工坊不一致".into(),
            }
        }
        Err(err) => Verdict::Error {
            note: format!("算 sha1 失败（{err}）"),
        },
    }
}

/// 核对进度事件。载荷按**文件**推，界面按路径归并，最后一条 `done == total` 即收尾。
pub const VERIFY_EVENT: &str = "import://verify";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyUpdate {
    pub path: String,
    /// `checking` / `workshop` / `plain` / `skip` / `error`
    pub verdict: String,
    pub workshop_id: Option<String>,
    pub title: Option<String>,
    pub note: Option<String>,
    /// 已完成几个（`checking` 时是「前面已核完的」，界面显示 `done + 1`）
    pub done: usize,
    pub total: usize,
}

fn emit_update(app: &tauri::AppHandle, update: VerifyUpdate) {
    use tauri::Emitter;
    let _ = app.emit(VERIFY_EVENT, &update);
}

fn update_of(raw: &str, verdict: &Verdict, done: usize, total: usize) -> VerifyUpdate {
    let (kind, id, title, note) = match verdict {
        Verdict::Workshop { id, item, .. } => (
            "workshop",
            Some(id.clone()),
            Some(item.title.trim().to_string()),
            None,
        ),
        Verdict::Plain { note } => ("plain", None, None, Some(note.clone())),
        Verdict::Skip { note } => ("skip", None, None, Some(note.clone())),
        Verdict::Error { note } => ("error", None, None, Some(note.clone())),
    };
    VerifyUpdate {
        path: raw.to_string(),
        verdict: kind.to_string(),
        workshop_id: id,
        title,
        note,
        done,
        total,
    }
}

/// 同时核对几个文件。
///
/// 串行核对时，每个像工坊 id 的文件都要排队等：问一次接口（跨境 TLS + JSON，
/// 几百毫秒到两秒）→ 读盘算 sha1（几百 MB 的包要一两秒）。拖 7 个进来就是十几秒，
/// 期间用户只能盯着「核对中」。这些活儿彼此独立，开几个线程一起干就行。
///
/// 4 个是拍出来的：再多 sha1 会把磁盘读满、接口也容易被限流，
/// 而 4 个线程已经能把 7 个文件的耗时压到「最慢那两个」的量级。
const VERIFY_WORKERS: usize = 4;

/// 拖进来就开核对：逐个问接口 + 比指纹，进度通过 [`VERIFY_EVENT`] 推给界面。
///
/// 放后台线程里跑，界面该弹弹窗该勾勾选，不会被这串网络 + 读盘卡住。
pub fn verify_in_background(
    app: tauri::AppHandle,
    paths: Vec<String>,
    settings: crate::settings::Settings,
    mods_dir: PathBuf,
) {
    std::thread::spawn(move || {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let total = paths.len();
        if total == 0 {
            return;
        }
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        let workers = VERIFY_WORKERS.min(total);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= total {
                        break;
                    }
                    let raw = &paths[index];
                    emit_update(
                        &app,
                        VerifyUpdate {
                            path: raw.clone(),
                            verdict: "checking".into(),
                            workshop_id: None,
                            title: None,
                            note: None,
                            // 并行下这个数只是「此刻已完成的」，界面只用它推进度
                            done: done.load(Ordering::Relaxed),
                            total,
                        },
                    );
                    let verdict = verify_one(Path::new(raw), &settings, &mods_dir);
                    let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
                    emit_update(&app, update_of(raw, &verdict, finished, total));
                });
            }
        });
    });
}

/// 不该核对的场合（游戏库是平铺的）：直接回「普通文件」，别让界面一直转圈。
pub fn verify_none(app: &tauri::AppHandle, paths: &[String]) {
    let total = paths.len();
    for (index, raw) in paths.iter().enumerate() {
        let verdict = Verdict::Plain {
            note: "游戏库是平铺的，不做工坊识别".into(),
        };
        emit_update(app, update_of(raw, &verdict, index + 1, total));
    }
}

/// 先按工坊物品认一遍，认出来的直接入成「工坊 MOD」；返回没认出来、该走平铺导入的路径。
///
/// 结论来自 [`verify_one`]：界面在弹窗打开时已经核对过一次，这里是缓存命中，
/// 不会再问一遍接口、也不会重算 sha1。
pub fn adopt_workshop_items(
    paths: &[String],
    mode: ImportMode,
    settings: &crate::settings::Settings,
    mods_dir: &Path,
    report: &mut ImportReport,
    meter: &mut ImportMeter<'_>,
) -> Vec<String> {
    let mut rest: Vec<String> = Vec::new();
    for raw in paths.iter().take(MAX_FILES) {
        let src = PathBuf::from(raw);
        let label = src
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(raw.as_str())
            .to_string();
        match verify_one(&src, settings, mods_dir) {
            Verdict::Workshop { id, item, sha1 } => {
                match install_as_workshop(
                    &src, &id, &item, &sha1, mode, settings, mods_dir, meter,
                ) {
                    Ok(rel) => {
                        crate::logs::info(
                            "import",
                            format!(
                                "{label} 认成工坊 #{id}「{}」，不用重下",
                                item.title.trim()
                            ),
                        );
                        report.imported.push(rel.clone());
                        report.recognized.push(Recognized {
                            file: rel,
                            workshop_id: id,
                            title: item.title.trim().to_string(),
                        });
                    }
                    Err(err) => report.errors.push(format!("{label}: {err}")),
                }
            }
            Verdict::Plain { .. } => rest.push(raw.clone()),
            Verdict::Skip { note } => {
                // 不搬文件：进度条也得走完这一格
                let size = std::fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
                meter.begin(&label, size);
                meter.complete_file();
                report.skipped.push(note);
            }
            Verdict::Error { note } => {
                let size = std::fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
                meter.begin(&label, size);
                meter.complete_file();
                report.errors.push(format!("{label}: {note}"));
            }
        }
    }
    rest
}

/// 库内这个工坊 id 已经装好的那份 vpk（`<id>/<id>.vpk`，也认别的文件名）。
fn installed_vpk(mods_dir: &Path, id: &str) -> Option<PathBuf> {
    let dir = mods_dir.join(id);
    let entries = std::fs::read_dir(&dir).ok()?;
    entries
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_file() && is_vpk(p))
}

/// 把一份「内容确认过是工坊物品」的 vpk 按工坊 MOD 的布局入库：
/// `<mods>/<id>/<id>.vpk` + 封面 `<id>.<ext>` + `meta.json`（标题/作者/简介/标签/
/// 订阅数/直链指纹全补上，跟下载下来的那份长得一样，只是没走网络）。
// 参数全是本次入库要用到的上下文（源文件 / 身份 / 元数据 / 目标目录 / 进度上报），
// 拆成结构体只是把它们挪个地方，调用点反而更啰嗦。
#[allow(clippy::too_many_arguments)]
fn install_as_workshop(
    src: &Path,
    id: &str,
    item: &crate::workshop::WorkshopItem,
    sha1: &str,
    mode: ImportMode,
    settings: &crate::settings::Settings,
    mods_dir: &Path,
    meter: &mut ImportMeter<'_>,
) -> AppResult<String> {
    use crate::l4d2::addons;

    let dir = mods_dir.join(id);
    std::fs::create_dir_all(&dir)
        .map_err(|e| AppError::other(format!("建目录失败（{}）：{e}", dir.display())))?;
    let target = dir.join(format!("{id}.vpk"));
    let label = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(id)
        .to_string();
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    meter.begin(&label, size);
    let moved = match mode {
        ImportMode::Copy => copy_with_meter(src, &target, meter)
            .map_err(|e| AppError::other(format!("复制失败（{}）：{e}", target.display()))),
        ImportMode::Move => move_file(src, &target, meter)
            .map_err(|e| AppError::other(format!("移动失败（{}）：{e}", target.display()))),
    };
    meter.complete_file();
    moved?;

    // 封面：工坊缩略图存一份到 MOD 旁边，跟下载路径同一个命名（`<id>.<ext>`）
    let cover = item
        .preview_url
        .as_deref()
        .and_then(|url| crate::workshop::save_cover(settings, url, &dir, id, false).ok())
        .flatten();

    let mut meta = addons::FolderMeta {
        workshop_id: Some(id.to_string()),
        title: Some(item.title.trim().to_string()).filter(|t| !t.is_empty()),
        cover: cover.clone(),
        added_at: Some(crate::l4d2::addons::now_millis()),
        source_url: Some(format!(
            "https://steamcommunity.com/sharedfiles/filedetails/?id={id}"
        )),
        ..Default::default()
    };
    // 作者 / 中文标题 / 简介 / 标签 / 体积 / 直链 / 订阅收藏浏览数，接口给什么补什么
    meta.fill_workshop(item);
    let (size, mtime) = addons::file_stamp(&target);
    meta.sha1 = Some(sha1.to_string());
    meta.sha1_size = Some(size);
    meta.sha1_mtime = Some(mtime);
    addons::write_folder_meta(&target, &meta)?;
    Ok(format!("{id}/{id}.vpk"))
}

/// 优先 rename（同卷瞬间完成），跨卷时退回复制 + 删源文件。
///
/// 同卷改名一个字节都不用搬，但进度条得往前走：直接把这个文件记成做完。
fn move_file(src: &Path, target: &Path, meter: &mut ImportMeter<'_>) -> std::io::Result<()> {
    match std::fs::rename(src, target) {
        Ok(()) => {
            let size = std::fs::metadata(target).map(|m| m.len()).unwrap_or(0);
            meter.advance(size);
            Ok(())
        }
        Err(_) => {
            copy_with_meter(src, target, meter)?;
            // 复制成功了但删不掉源文件（被占用）不算失败，文件已经进库了
            let _ = std::fs::remove_file(src);
            Ok(())
        }
    }
}

fn same_dir(file: &Path, dir: &Path) -> bool {
    match (file.parent(), dir.canonicalize()) {
        (Some(parent), Ok(target)) => parent
            .canonicalize()
            .map(|p| p == target)
            .unwrap_or(false),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "l4d2_import_{tag}_{}",
            crate::l4d2::addons::now_millis()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_plain_digit_names_count_as_workshop_ids() {
        assert_eq!(
            workshop_id_of("3606059466.vpk").as_deref(),
            Some("3606059466")
        );
        // 同名避让出来的副本不认：它是同一份内容的第 2 份，不是另一个 id
        assert_eq!(workshop_id_of("3606059466_1.vpk"), None);
        // 太短的别去接口瞎问
        assert_eq!(workshop_id_of("123.vpk"), None);
        // 有字母就不是 id
        assert_eq!(workshop_id_of("my_mod.vpk"), None);
        assert_eq!(workshop_id_of("3606059466a.vpk"), None);
    }

    #[test]
    fn probe_expands_folders_and_ignores_other_files() {
        let src = temp_dir("src");
        let lib = temp_dir("lib");
        std::fs::write(src.join("a.vpk"), b"aaa").unwrap();
        std::fs::write(src.join("b.txt"), b"bbb").unwrap();
        std::fs::create_dir_all(src.join("nested")).unwrap();
        std::fs::write(src.join("nested/c.vpk"), b"ccc").unwrap();

        let found = probe(&[src.to_string_lossy().to_string()], &lib).unwrap();
        let mut names: Vec<String> = found.iter().map(|f| f.file_name.clone()).collect();
        names.sort();
        assert_eq!(names, vec!["a.vpk", "c.vpk"], "只收 vpk，且文件夹要递归");

        // 没有 vpk 时给出人话
        let empty = temp_dir("empty");
        assert!(probe(&[empty.to_string_lossy().to_string()], &lib).is_err());

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&lib).ok();
        std::fs::remove_dir_all(&empty).ok();
    }

    #[test]
    fn copy_keeps_source_and_avoids_overwrite() {
        let src = temp_dir("copy_src");
        let lib = temp_dir("copy_lib");
        let file = src.join("a.vpk");
        std::fs::write(&file, b"payload").unwrap();
        // 库里已有同名文件：不能覆盖
        std::fs::write(lib.join("a.vpk"), b"original").unwrap();

        let report = import_into(
            &[file.to_string_lossy().to_string()],
            ImportMode::Copy,
            &lib,
            &mut ImportMeter::detached(ImportMode::Copy),
        );
        // 每个本地 MOD 一个专用文件夹：文件夹名取文件名主干（这条假 vpk 没有 addoninfo）
        assert_eq!(report.imported, vec!["a/a.vpk".to_string()]);
        assert!(file.exists(), "复制模式源文件必须还在");
        assert_eq!(std::fs::read(lib.join("a.vpk")).unwrap(), b"original");
        assert_eq!(std::fs::read(lib.join("a/a.vpk")).unwrap(), b"payload");

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&lib).ok();
    }

    #[test]
    fn move_removes_source() {
        let src = temp_dir("move_src");
        let lib = temp_dir("move_lib");
        let file = src.join("b.vpk");
        std::fs::write(&file, b"payload").unwrap();

        let report = import_into(
            &[file.to_string_lossy().to_string()],
            ImportMode::Move,
            &lib,
            &mut ImportMeter::detached(ImportMode::Move),
        );
        assert_eq!(report.imported, vec!["b/b.vpk".to_string()]);
        assert!(!file.exists(), "移动模式源文件要消失");
        assert_eq!(std::fs::read(lib.join("b/b.vpk")).unwrap(), b"payload");

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&lib).ok();
    }

    #[test]
    fn probe_expands_archives_and_marks_source() {
        use std::io::Write;
        let src = temp_dir("probe_zip");
        let lib = temp_dir("probe_zip_lib");
        let archive = src.join("pack.zip");
        let options = zip::write::SimpleFileOptions::default();
        {
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
            writer.start_file("addons/a.vpk", options).unwrap();
            writer.write_all(b"aaa").unwrap();
            writer.start_file("skip.txt", options).unwrap();
            writer.write_all(b"nope").unwrap();
            writer.finish().unwrap();
        }

        let found = probe(&[archive.to_string_lossy().to_string()], &lib).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source_kind, "archive");
        assert_eq!(found[0].archive_name.as_deref(), Some("pack.zip"));
        assert_eq!(found[0].entry_name.as_deref(), Some("addons/a.vpk"));
        assert_eq!(std::fs::read(&found[0].path).unwrap(), b"aaa");

        crate::import_archive::discard_sessions();
        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&lib).ok();
    }

    #[test]
    fn two_same_named_files_in_one_batch_do_not_clobber() {
        let one = temp_dir("one");
        let two = temp_dir("two");
        let lib = temp_dir("batch_lib");
        std::fs::write(one.join("x.vpk"), b"first").unwrap();
        std::fs::write(two.join("x.vpk"), b"second").unwrap();

        let report = import_into(
            &[
                one.join("x.vpk").to_string_lossy().to_string(),
                two.join("x.vpk").to_string_lossy().to_string(),
            ],
            ImportMode::Copy,
            &lib,
            &mut ImportMeter::detached(ImportMode::Copy),
        );
        assert_eq!(report.imported.len(), 2);
        assert_ne!(report.imported[0], report.imported[1], "同名要自动改名");
        let mut contents = vec![
            std::fs::read(lib.join(&report.imported[0])).unwrap(),
            std::fs::read(lib.join(&report.imported[1])).unwrap(),
        ];
        contents.sort();
        assert_eq!(contents, vec![b"first".to_vec(), b"second".to_vec()]);

        std::fs::remove_dir_all(&one).ok();
        std::fs::remove_dir_all(&two).ok();
        std::fs::remove_dir_all(&lib).ok();
    }

    #[test]
    fn clean_folder_name_sanitizes_and_keeps_chinese() {
        // Windows 非法字符换成 _，首尾空白/结尾的点去掉，中文原样保留
        assert_eq!(clean_folder_name("  寂静村: 交叉火力?  "), "寂静村_ 交叉火力_");
        assert_eq!(clean_folder_name("a/b\\c*d"), "a_b_c_d");
        assert_eq!(clean_folder_name("  ...  "), "未命名 MOD");
        // 超长按字符截，不切出半个字
        let long = "战".repeat(100);
        assert_eq!(clean_folder_name(&long).chars().count(), 80);
    }

    #[test]
    fn unique_folder_name_avoids_existing_dirs_and_batch_duplicates() {
        let lib = temp_dir("folder_names");
        std::fs::create_dir(lib.join("map")).unwrap();
        let used: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        // 磁盘上已有 map 文件夹 → map_1
        assert_eq!(unique_folder_name(&lib, "map", &used), "map_1");
        // 本批已占用 map_1 → map_2
        let used2: std::collections::BTreeSet<String> =
            ["map_1".to_string()].into_iter().collect();
        assert_eq!(unique_folder_name(&lib, "map", &used2), "map_2");

        std::fs::remove_dir_all(&lib).ok();
    }

    #[test]
    fn local_import_uses_addoninfo_title_and_extracts_cover() {
        use crate::l4d2::vpk::fixtures::build_vpk;

        let src = temp_dir("local_info_src");
        let lib = temp_dir("local_info_lib");
        let addoninfo = "\"AddonInfo\" { \"addonTitle\" \"我的地图\" \"addonAuthor\" \"me\" }".to_string();
        let cover_bytes: &[u8] = b"\x89PNG\r\n\x1a\nFAKEIMAGE";
        let bytes = build_vpk(&[
            ("txt", "", "addoninfo", addoninfo.as_bytes()),
            ("png", "", "addonimage", cover_bytes),
        ]);
        let file = src.join("random_name.vpk");
        std::fs::write(&file, &bytes).unwrap();

        let report = import_into(
            &[file.to_string_lossy().to_string()],
            ImportMode::Copy,
            &lib,
            &mut ImportMeter::detached(ImportMode::Copy),
        );
        // 文件夹名取 addoninfo 标题，不是 VPK 文件名
        assert_eq!(report.imported, vec!["我的地图/random_name.vpk".to_string()]);
        // 封面从包内抽到文件夹
        assert_eq!(
            std::fs::read(lib.join("我的地图/addonimage.png")).unwrap(),
            cover_bytes
        );
        // meta.json 记了标题和封面文件名
        let meta = crate::l4d2::addons::read_folder_meta(&lib.join("我的地图/random_name.vpk")).unwrap();
        assert_eq!(meta.title.as_deref(), Some("我的地图"));
        assert_eq!(meta.cover.as_deref(), Some("addonimage.png"));

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&lib).ok();
    }

    #[test]
    fn local_import_no_addoninfo_falls_back_to_vpk_stem() {
        let src = temp_dir("local_noinfo_src");
        let lib = temp_dir("local_noinfo_lib");
        // 没有 addoninfo、也没有 addonimage 的裸 VPK（用假字节，local_import_info 优雅返回 None）
        let file = src.join("MyCoolMap.vpk");
        std::fs::write(&file, b"not a real vpk").unwrap();

        let report = import_into(
            &[file.to_string_lossy().to_string()],
            ImportMode::Copy,
            &lib,
            &mut ImportMeter::detached(ImportMode::Copy),
        );
        assert_eq!(report.imported, vec!["MyCoolMap/MyCoolMap.vpk".to_string()]);
        // 没有封面就不写 addonimage 文件（详情留空）
        assert!(!lib.join("MyCoolMap/addonimage.jpg").exists());
        assert!(!lib.join("MyCoolMap/addonimage.png").exists());

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&lib).ok();
    }
}
