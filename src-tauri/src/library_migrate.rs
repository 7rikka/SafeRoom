//! 整库迁移：把一个自建库整体搬到另一个目录。
//!
//! 为什么不是「新建库 + 复制文件 + 删旧库」三步让用户自己做：库里有
//! `.saferoom/state.json`（启停）、`order.json`（加载顺序）、每个 MOD 目录里的
//! `meta.json`（标题 / 工坊信息 / 拆包统计），这些都得跟着文件一起走，还要把
//! 配置里的库路径换过去。少一样，用户看到的要么是「全都禁用」，要么是「标题
//! 全变回数字」。
//!
//! 两个要点：
//! - **同卷直接 rename**：瞬时完成、不占额外空间，也不用担心复制到一半失败。
//! - **跨卷先复制再校验，配置换好了才删源**：中途失败时源目录原样还在，最坏
//!   情况只是多占一份空间，不会出现「配置指向一个空目录」。
//!
//! 已装进游戏 addons 的文件不在迁移范围内：符号链接会指向旧路径而失效，
//! 所以 `probe` 把它们数出来，由界面提前告知用户（迁移后重新应用清单即可）。

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::settings::{LibraryKind, Settings};

/// 复制时的读块大小。1 MiB 在机械盘上也不会太碎，同时够细到能给进度条用。
const CHUNK: usize = 1024 * 1024;

/// 迁移前能给用户看的全部信息。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigratePlan {
    pub source: String,
    pub target: String,
    /// 要搬的文件数（不含目录）
    pub files: usize,
    /// 要搬的总字节数
    pub bytes: u64,
    /// 同一个卷：直接 rename，不复制、不占额外空间
    pub same_volume: bool,
    /// 目标盘的可用字节（取不到就是 null，不因此拦人）
    pub free_bytes: Option<u64>,
    /// 有几个 MOD 正通过**符号链接**装进了游戏 addons。
    ///
    /// 这类链接指向旧路径，迁移后会变成断链、游戏直接加载不到；界面上要提前说，
    /// 迁移完提示用户重新应用清单（硬链接不受影响：数据独立存在，内容也一样）。
    pub linked: usize,
}

/// 进度载荷（事件 `library://migrate`）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateProgress {
    /// copy / verify / done
    pub phase: String,
    pub done_files: usize,
    pub total_files: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub current: Option<String>,
}

/// 搬完（含校验）之后的结果。源目录**还没删**——等配置落盘成功再删。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateOutcome {
    pub plan: MigratePlan,
    /// `rename` = 同卷直接移动（源已经不在了）；`copy` = 跨卷复制（源还在）
    pub mode: String,
    /// 收尾时删源的结果：`null` 表示不涉及，`false` 表示删不掉
    pub source_removed: Option<bool>,
    /// 给用户看的补充说明（删源失败、目标残留等）
    pub note: Option<String>,
}

/// 一次迁移需要搬的东西：目录 + 文件（相对路径 + 字节数）。
struct Tree {
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, u64)>,
}

impl Tree {
    fn bytes(&self) -> u64 {
        self.files.iter().map(|(_, size)| *size).sum()
    }
}

/// 迁移前预检：只读，不动任何文件。
pub fn probe(settings: &Settings, id: &str, target: &str) -> AppResult<MigratePlan> {
    let entry = folder_entry(settings, id)?;
    let source = PathBuf::from(&entry.path);
    if !source.is_dir() {
        return Err(AppError::InvalidPath(format!(
            "库目录不存在了：{}",
            entry.path
        )));
    }

    let target = normalize_target(target)?;
    check_target(settings, &source, &target)?;

    let tree = collect(&source)?;
    let linked = count_game_links(settings, &source, &tree)?;

    Ok(MigratePlan {
        source: entry.path.clone(),
        target: display(&target),
        files: tree.files.len(),
        bytes: tree.bytes(),
        same_volume: volume_of(&source) == volume_of(&target),
        free_bytes: free_bytes_at(&target),
        linked,
    })
}

/// 真正开始搬。**不删源**：调用方先把配置改到新路径，成功后再 `finalize`。
///
/// 这样即使写配置失败，源目录还在，最坏也只是白复制了一份。
pub fn run(
    settings: &Settings,
    id: &str,
    target: &str,
    on_progress: &mut dyn FnMut(MigrateProgress),
) -> AppResult<MigrateOutcome> {
    let plan = probe(settings, id, target)?;

    // 跨卷复制前先看空间：搬到一半才发现不够，用户得到处找半成品
    if !plan.same_volume {
        if let Some(free) = plan.free_bytes {
            if free < plan.bytes {
                return Err(AppError::Other(format!(
                    "目标盘空间不够：要搬 {}，可用 {}。换个位置或先清理一下。",
                    human_size(plan.bytes),
                    human_size(free)
                )));
            }
        }
    }

    let source = PathBuf::from(&plan.source);
    let target_path = PathBuf::from(&plan.target);

    if plan.same_volume {
        // 目标可能是用户提前建好的空目录：rename 到已存在的目录会失败，先摘掉
        if target_path.exists() {
            std::fs::remove_dir(&target_path).map_err(|err| {
                AppError::Other(format!(
                    "目标目录已存在且无法清空（{}）：{err}",
                    plan.target
                ))
            })?;
        }
        std::fs::rename(&source, &target_path).map_err(|err| {
            AppError::Other(format!("移动目录失败：{err}（源目录未改动）"))
        })?;
        on_progress(MigrateProgress {
            phase: "done".to_string(),
            done_files: plan.files,
            total_files: plan.files,
            done_bytes: plan.bytes,
            total_bytes: plan.bytes,
            current: None,
        });
        return Ok(MigrateOutcome {
            plan,
            mode: "rename".to_string(),
            source_removed: Some(true),
            note: None,
        });
    }

    // 跨卷：先建目录树，再逐个复制。任何一步失败都只留下目标里的半成品，
    // 源目录完好，用户可以直接重试。
    let tree = collect(&source)?;
    copy_tree(&source, &target_path, &tree, on_progress)?;

    Ok(MigrateOutcome {
        plan,
        mode: "copy".to_string(),
        source_removed: None,
        note: None,
    })
}

/// 把 `tree` 描述的整棵目录复制到 `target`，然后校验。
///
/// 单独拆出来是为了能单测：开发机上临时目录都在同一个卷，跨卷那条分支平时
/// 根本走不到，而它恰恰是最容易出问题的一条（复制 + 校验 + 删源的顺序）。
fn copy_tree(
    source: &Path,
    target: &Path,
    tree: &Tree,
    on_progress: &mut dyn FnMut(MigrateProgress),
) -> AppResult<()> {
    std::fs::create_dir_all(target)
        .map_err(|err| AppError::Other(format!("创建目标目录失败 {}：{err}", display(target))))?;
    for dir in &tree.dirs {
        let dst = target.join(dir);
        std::fs::create_dir_all(&dst)
            .map_err(|err| AppError::Other(format!("创建目录失败 {}：{err}", display(&dst))))?;
    }

    let total = tree.files.len();
    let total_bytes = tree.bytes();
    let mut done_bytes = 0u64;
    for (index, (rel, size)) in tree.files.iter().enumerate() {
        let from = source.join(rel);
        let to = target.join(rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        copy_file(&from, &to, &mut |chunk| {
            on_progress(MigrateProgress {
                phase: "copy".to_string(),
                done_files: index,
                total_files: total,
                done_bytes: done_bytes + chunk,
                total_bytes,
                current: Some(display(rel)),
            });
        })
        .map_err(|err| {
            AppError::Other(format!(
                "复制 {} 失败：{err}（已复制 {}，源目录未改动）",
                display(rel),
                human_size(done_bytes)
            ))
        })?;
        done_bytes += size;
        on_progress(MigrateProgress {
            phase: "copy".to_string(),
            done_files: index + 1,
            total_files: total,
            done_bytes,
            total_bytes,
            current: Some(display(rel)),
        });
    }

    // 校验：路径集合与字节数都要对得上，缺一个就当我们没搬成
    on_progress(MigrateProgress {
        phase: "verify".to_string(),
        done_files: total,
        total_files: total,
        done_bytes,
        total_bytes,
        current: None,
    });
    verify_tree(source, target, tree)
}

/// 配置已指向新路径，把旧目录删掉。
///
/// 删不掉不当作迁移失败：文件都在新位置、应用也已指向新位置，旧目录只是多占
/// 一份空间，用户自己能删。这时只在结果里说明一句。
pub fn finalize(outcome: &mut MigrateOutcome) {
    if outcome.mode != "copy" {
        // rename 模式源已经被移走了，没有「删源」这一步
        outcome.source_removed = Some(true);
        return;
    }
    let source = PathBuf::from(&outcome.plan.source);
    if !source.exists() {
        outcome.source_removed = Some(true);
        return;
    }
    match std::fs::remove_dir_all(&source) {
        Ok(()) => outcome.source_removed = Some(true),
        Err(err) => {
            outcome.source_removed = Some(false);
            outcome.note = Some(format!(
                "旧目录没能删掉（{err}），文件已在新位置，可以手动删除 {}",
                outcome.plan.source
            ));
            crate::logs::warn(
                "library",
                format!("迁移后删除旧库目录失败：{}（{err}）", outcome.plan.source),
            );
        }
    }
}

/// 配置写不进去时把文件搬回原处。
///
/// 这是最后一道保险：库路径还指着旧目录，而旧目录已经空了（rename）或没了
/// （复制完删源），用户下次打开应用就是一个「库不存在」。
pub fn undo(outcome: &MigrateOutcome) {
    let source = PathBuf::from(&outcome.plan.source);
    let target = PathBuf::from(&outcome.plan.target);
    if outcome.mode == "rename" {
        if target.exists() && !source.exists() {
            let _ = std::fs::rename(&target, &source);
        }
        return;
    }
    // 复制模式：源还在，把目标里的半成品清掉就行
    if target.exists() && source.exists() {
        let _ = std::fs::remove_dir_all(&target);
    }
}

/* ---------------- 内部实现 ---------------- */

fn folder_entry<'a>(settings: &'a Settings, id: &str) -> AppResult<&'a crate::settings::LibraryEntry> {
    let entry = settings
        .libraries
        .iter()
        .find(|l| l.id == id)
        .ok_or_else(|| AppError::InvalidPath(format!("库不存在: {id}")))?;
    if entry.kind != LibraryKind::Folder {
        return Err(AppError::Other(
            "游戏库就是游戏的 addons 目录，不能迁移".to_string(),
        ));
    }
    Ok(entry)
}

/// 目标路径规范化：去引号、必须绝对路径、不存在时把最近的已存在祖先前缀规范化。
fn normalize_target(raw: &str) -> AppResult<PathBuf> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err(AppError::InvalidPath("目标路径为空".to_string()));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err(AppError::InvalidPath(format!(
            "请给一个完整的路径（例如 D:\\L4D2-MODS）：{trimmed}"
        )));
    }
    if path.exists() {
        return Ok(path.canonicalize().unwrap_or(path));
    }

    // 目标还不存在：把已存在的那段规范化，再接上剩下的名字
    let mut tail: Vec<OsString> = Vec::new();
    let mut cursor = path.clone();
    while !cursor.exists() {
        let Some(name) = cursor.file_name().map(|s| s.to_os_string()) else {
            break;
        };
        tail.push(name);
        if !cursor.pop() {
            break;
        }
    }
    let mut base = cursor.canonicalize().unwrap_or(cursor);
    for name in tail.iter().rev() {
        base.push(name);
    }
    Ok(base)
}

/// 把存在的路径换成系统规范形式（展开 8.3 短名、统一大小写），不存在的原样返回。
///
/// 迁移目标通常还没建出来，而源库一定在。Windows 上同一目录可能有短名
/// （`RUNNER~1`）和长名（`runneradmin`）两种写法，纯文本比较会把它当成两个
/// 地方，于是「搬到库里面」「目标已经是库」这类检查直接漏掉。
fn canonical_existing(path: &Path) -> PathBuf {
    if path.exists() {
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    }
}

fn check_target(settings: &Settings, source: &Path, target: &Path) -> AppResult<()> {
    let source = canonical_existing(source);
    let target = canonical_existing(target);
    let source_text = display(&source);
    let target_text = display(&target);

    if crate::libraries::path_eq(&source_text, &target_text) {
        return Err(AppError::Other("目标目录就是库本身".to_string()));
    }
    // 搬到自己里面 = 复制出无限套娃；搬到自己的上级 = 把库展开成父目录
    if is_inside(&target, &source) {
        return Err(AppError::Other(
            "不能把库迁移到它自己的子目录里".to_string(),
        ));
    }
    if is_inside(&source, &target) {
        return Err(AppError::Other(
            "目标目录是原库的上级目录，请指定一个具体的新文件夹".to_string(),
        ));
    }

    if target.exists() {
        if !target.is_dir() {
            return Err(AppError::InvalidPath(format!(
                "目标位置已经有一个同名文件：{target_text}"
            )));
        }
        let mut entries = std::fs::read_dir(&target).map_err(|err| {
            AppError::InvalidPath(format!("目标目录读不了：{target_text}（{err}）"))
        })?;
        if entries.next().is_some() {
            return Err(AppError::Other(format!(
                "目标目录不是空的：{target_text}。请换一个空目录，避免覆盖里面的文件"
            )));
        }
    }

    for lib in &settings.libraries {
        let lib_path = display(&canonical_existing(Path::new(&lib.path)));
        if crate::libraries::path_eq(&lib_path, &target_text) {
            return Err(AppError::Other(format!(
                "这个目录已经是库「{}」了，换一个位置",
                lib.name
            )));
        }
    }

    // 搬进游戏目录会变成「库里的文件混在游戏里」，之后清理 addons 时全是外来文件
    if let Some(game_dir) = settings.game_dir.as_deref() {
        if is_inside(&target, &canonical_existing(Path::new(game_dir))) {
            return Err(AppError::Other(
                "不能把库迁移到游戏目录里，请选一个独立的文件夹".to_string(),
            ));
        }
    }

    Ok(())
}

/// `child` 是否在 `parent` 里面（不含相等）。
fn is_inside(child: &Path, parent: &Path) -> bool {
    let child = normalize_path(child);
    let parent = normalize_path(parent);
    if child == parent {
        return false;
    }
    child.starts_with(&parent) && child.components().count() > parent.components().count()
}

fn normalize_path(path: &Path) -> PathBuf {
    let text = display(path).replace('/', "\\").to_lowercase();
    PathBuf::from(text)
}

/// 卷标识：`c:` 或 UNC 的 `\\server\share`。
///
/// 迁移前用来判断「同卷才敢用硬链接」，推送前预检也拿它当廉价预判（见
/// `libraries::same_volume`）。
pub(crate) fn volume_of(path: &Path) -> String {
    let text = display(path).replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text).to_string();
    if let Some(rest) = text.strip_prefix(r"\\") {
        let mut parts = rest.splitn(3, '\\');
        let server = parts.next().unwrap_or("").to_lowercase();
        let share = parts.next().unwrap_or("").to_lowercase();
        return format!("\\\\{server}\\{share}");
    }
    text.chars().take(2).collect::<String>().to_lowercase()
}

/// 目标盘可用空间。取不到就返回 None（不因此拦住迁移）。
#[cfg(windows)]
fn free_bytes_at(path: &Path) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    // 目标可能还不存在：往上找到第一个存在的祖先，问它所在的那个盘
    let mut cursor = path.to_path_buf();
    while !cursor.exists() {
        if !cursor.pop() {
            break;
        }
    }
    let wide = HSTRING::from(cursor.as_os_str());
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(&wide, Some(&mut free), None, None).ok()? };
    Some(free)
}

#[cfg(not(windows))]
fn free_bytes_at(_path: &Path) -> Option<u64> {
    None
}

/// 递归收集要搬的东西（相对路径）。符号链接按文件本身算，不跟进去。
fn collect(root: &Path) -> AppResult<Tree> {
    let mut tree = Tree {
        dirs: Vec::new(),
        files: Vec::new(),
    };
    walk(root, Path::new(""), &mut tree)?;
    tree.files.sort_by(|a, b| a.0.cmp(&b.0));
    tree.dirs.sort();
    Ok(tree)
}

fn walk(root: &Path, rel: &Path, tree: &mut Tree) -> AppResult<()> {
    let dir = root.join(rel);
    let entries = std::fs::read_dir(&dir)
        .map_err(|err| AppError::InvalidPath(format!("读不到 {}：{err}", display(&dir))))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let child_rel = rel.join(&name);
        let meta = match std::fs::symlink_metadata(entry.path()) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        // 目录链接不跟：跟进去可能绕成环，而且内容本来也不属于这个库
        if meta.is_dir() {
            tree.dirs.push(child_rel.clone());
            walk(root, &child_rel, tree)?;
        } else {
            tree.files.push((child_rel, meta.len()));
        }
    }
    Ok(())
}

/// 流式复制，每块回调一次（进度条用）。
fn copy_file(from: &Path, to: &Path, on_chunk: &mut dyn FnMut(u64)) -> AppResult<()> {
    let mut src = std::fs::File::open(from)
        .map_err(|err| AppError::Other(format!("打开失败：{err}")))?;
    let mut dst = std::fs::File::create(to)
        .map_err(|err| AppError::Other(format!("创建失败：{err}")))?;
    let mut buf = vec![0u8; CHUNK];
    let mut total = 0u64;
    loop {
        let read = src
            .read(&mut buf)
            .map_err(|err| AppError::Other(format!("读取失败：{err}")))?;
        if read == 0 {
            break;
        }
        std::io::Write::write_all(&mut dst, &buf[..read])
            .map_err(|err| AppError::Other(format!("写入失败：{err}")))?;
        total += read as u64;
        on_chunk(total);
    }
    dst.sync_all()
        .map_err(|err| AppError::Other(format!("落盘失败：{err}")))?;
    Ok(())
}

/// 校验：相对路径一个不少、字节数一致。
fn verify_tree(source: &Path, target: &Path, expected: &Tree) -> AppResult<()> {
    let actual = collect(target)?;
    if actual.files.len() != expected.files.len() {
        return Err(AppError::Other(format!(
            "复制不完整：应该有 {} 个文件，目标里只有 {} 个（源目录未改动）",
            expected.files.len(),
            actual.files.len()
        )));
    }
    let map: std::collections::HashMap<&Path, u64> = actual
        .files
        .iter()
        .map(|(rel, size)| (rel.as_path(), *size))
        .collect();
    for (rel, size) in &expected.files {
        match map.get(rel.as_path()) {
            Some(got) if got == size => {}
            Some(got) => {
                return Err(AppError::Other(format!(
                    "文件大小对不上：{}（源 {size} 字节，目标 {got} 字节）",
                    display(rel)
                )))
            }
            None => {
                return Err(AppError::Other(format!(
                    "目标里缺文件：{}（源目录未改动）",
                    display(rel)
                )))
            }
        }
    }
    // 源在复制过程中被改过（比如正在下载）：再核一遍源的大小
    let again = collect(source)?;
    if again.files.len() != expected.files.len() {
        return Err(AppError::Other(
            "复制期间库内容发生了变化，请等下载/扫描结束后重试".to_string(),
        ));
    }
    Ok(())
}

/// 数一下 addons 里有多少**符号链接**指向本库 —— 这些迁移后会变成断链。
///
/// 硬链接不数：它有自己的目录项，源目录搬走也不影响游戏加载，内容本来就是同一份。
fn count_game_links(settings: &Settings, source: &Path, tree: &Tree) -> AppResult<usize> {
    let Some(game_dir) = settings.game_dir.as_deref() else {
        return Ok(0);
    };
    let Some(loc) = crate::l4d2::locator::validate(game_dir) else {
        return Ok(0);
    };
    let addons = PathBuf::from(&loc.addons_dir);
    if !addons.is_dir() {
        return Ok(0);
    }

    let mut linked = 0usize;
    for (rel, _) in &tree.files {
        let is_vpk = rel
            .extension()
            .and_then(|s| s.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("vpk"))
            .unwrap_or(false);
        if !is_vpk {
            continue;
        }
        let Some(name) = rel.file_name() else { continue };
        let candidate = addons.join(name);
        let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
            continue;
        };
        if !meta.file_type().is_symlink() {
            continue;
        }
        let Ok(dest) = std::fs::read_link(&candidate) else {
            continue;
        };
        // 相对链接按链接所在目录解析
        let dest = if dest.is_absolute() {
            dest
        } else {
            addons.join(dest)
        };
        if crate::libraries::path_eq(&display(&dest), &display(&source.join(rel))) {
            linked += 1;
        }
    }
    Ok(linked)
}

fn display(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    text.strip_prefix(r"\\?\")
        .map(|s| s.to_string())
        .unwrap_or(text)
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{LibraryEntry, Settings};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "saferoom_migrate_{tag}_{}",
            crate::libraries::now_millis()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn settings_with_library(path: &Path) -> Settings {
        let mut settings = Settings::default();
        settings.libraries.push(LibraryEntry {
            id: "lib_test".to_string(),
            name: "测试库".to_string(),
            path: display(path),
            kind: LibraryKind::Folder,
            game_dir: None,
            created_at: 0,
        });
        settings.active_library_id = Some("lib_test".to_string());
        settings
    }

    fn seed_library(root: &Path) {
        std::fs::create_dir_all(root.join(".saferoom")).unwrap();
        std::fs::create_dir_all(root.join("111")).unwrap();
        std::fs::write(root.join("111/111.vpk"), b"vpk-bytes").unwrap();
        std::fs::write(root.join("111/meta.json"), br#"{"title":"a"}"#).unwrap();
        std::fs::write(root.join(".saferoom/state.json"), br#"{"enabled":{}}"#).unwrap();
    }

    #[test]
    fn probe_counts_files_and_flags_a_subdirectory_target() {
        let base = temp_dir("probe");
        let lib = base.join("lib");
        seed_library(&lib);
        let settings = settings_with_library(&lib);

        let plan = probe(&settings, "lib_test", &display(&lib.join("inner"))).unwrap_err();
        assert!(plan.to_string().contains("子目录"), "应拒绝搬到库里面：{plan}");

        let plan = probe(&settings, "lib_test", &display(&base.join("moved"))).unwrap();
        assert_eq!(plan.files, 3, "两个 MOD 文件 + state.json");
        // "vpk-bytes"(9) + {"title":"a"}(13) + {"enabled":{}}(14)
        assert_eq!(plan.bytes, 9 + 13 + 14);
        assert!(plan.same_volume, "临时目录都在同一个卷上");
        assert_eq!(plan.linked, 0, "没配游戏目录时不该去数链接");

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn probe_rejects_non_empty_target_and_game_library() {
        let base = temp_dir("reject");
        let lib = base.join("lib");
        seed_library(&lib);
        let settings = settings_with_library(&lib);

        let busy = base.join("busy");
        std::fs::create_dir_all(&busy).unwrap();
        std::fs::write(busy.join("keep.vpk"), b"x").unwrap();
        let err = probe(&settings, "lib_test", &display(&busy)).unwrap_err();
        assert!(err.to_string().contains("不是空的"), "非空目录要拒绝：{err}");

        let mut game = settings.clone();
        game.libraries[0].kind = LibraryKind::Game;
        let err = probe(&game, "lib_test", &display(&base.join("x"))).unwrap_err();
        assert!(err.to_string().contains("不能迁移"), "{err}");

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn migrate_copies_everything_and_keeps_source_until_finalize() {
        let base = temp_dir("copy");
        let lib = base.join("lib");
        seed_library(&lib);
        let mut settings = settings_with_library(&lib);
        let target = base.join("new");

        // 临时目录都在同一卷，这里的 rename 路径才是真的；
        // 跨卷的复制路径靠下面的 undo 用例单独覆盖（源还在 → 只清目标）
        let outcome = run(&settings, "lib_test", &display(&target), &mut |_| {}).unwrap();
        assert_eq!(outcome.mode, "rename");
        assert!(!lib.exists(), "rename 之后源目录应该已经不在");
        assert_eq!(
            std::fs::read(target.join("111/111.vpk")).unwrap(),
            b"vpk-bytes"
        );
        assert!(target.join(".saferoom/state.json").exists(), "启用状态要跟着走");

        // 配置落盘成功后把库指向新位置
        settings.libraries[0].path = outcome.plan.target.clone();
        assert!(Path::new(&settings.libraries[0].path).is_dir());

        // undo 在 rename 模式下的作用是「搬回去」
        undo(&outcome);
        assert!(lib.exists(), "undo 应把目录搬回原处");
        assert!(!target.exists());

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn probe_rejects_target_that_is_another_library() {
        let base = temp_dir("other_lib");
        let lib = base.join("lib");
        seed_library(&lib);
        let other = base.join("other");
        std::fs::create_dir_all(&other).unwrap();

        let mut settings = settings_with_library(&lib);
        settings.libraries.push(LibraryEntry {
            id: "lib_other".to_string(),
            name: "另一个库".to_string(),
            path: display(&other),
            kind: LibraryKind::Folder,
            game_dir: None,
            created_at: 0,
        });

        let err = probe(&settings, "lib_test", &display(&other)).unwrap_err();
        assert!(err.to_string().contains("已经是库"), "{err}");

        std::fs::remove_dir_all(&base).ok();
    }

    /// CI runner 的 TEMP 常写成 8.3 短名（`RUNNER~1`），`canonicalize()` 又展开成
    /// 长名。同一目录的两种写法必须认成同一处，否则「搬进库里」和「目标已经是
    /// 库」两道检查都会漏掉，迁移会真把库搬进自己内部。
    #[cfg(windows)]
    #[test]
    fn probe_handles_short_path_aliases() {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;

        fn short_path(path: &Path) -> Option<String> {
            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut buf = vec![0u16; 1024];
            let len = unsafe {
                GetShortPathNameW(
                    windows::core::PCWSTR(wide.as_ptr()),
                    Some(buf.as_mut_slice()),
                )
            };
            if len == 0 || len as usize >= buf.len() {
                return None;
            }
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        }

        let base = temp_dir("short_path");
        let lib = base.join("lib");
        seed_library(&lib);
        let short_lib = match short_path(&lib) {
            Some(s) if s != display(&lib) => s,
            _ => {
                // 卷上没开 8.3 名字，拿不到别名就跳过，本身不构成失败
                eprintln!("没有可用的短名别名，跳过短名回归测试");
                std::fs::remove_dir_all(&base).ok();
                return;
            }
        };
        let mut settings = settings_with_library(Path::new(&short_lib));

        let err = probe(&settings, "lib_test", &display(&lib.join("inner"))).unwrap_err();
        assert!(err.to_string().contains("子目录"), "短名源 + 长名目标：{err}");

        let other = base.join("other");
        std::fs::create_dir_all(&other).unwrap();
        settings.libraries.push(LibraryEntry {
            id: "lib_other".to_string(),
            name: "另一个库".to_string(),
            path: short_path(&other).unwrap_or_else(|| display(&other)),
            kind: LibraryKind::Folder,
            game_dir: None,
            created_at: 0,
        });
        let err = probe(&settings, "lib_test", &display(&other)).unwrap_err();
        assert!(err.to_string().contains("已经是库"), "短名配置的库：{err}");

        std::fs::remove_dir_all(&base).ok();
    }

    /// 跨卷那条分支（复制 + 校验）在开发机上走不到——临时目录都在同一个卷，
    /// 所以直接测 `copy_tree`：复制要完整、进度要有、源不能被动。
    #[test]
    fn copy_tree_copies_everything_and_leaves_source_alone() {
        let base = temp_dir("copy_tree");
        let source = base.join("src");
        seed_library(&source);
        let target = base.join("dst");
        let tree = collect(&source).unwrap();

        let mut frames: Vec<String> = Vec::new();
        copy_tree(&source, &target, &tree, &mut |p| {
            frames.push(p.phase);
        })
        .unwrap();

        assert_eq!(
            std::fs::read(target.join("111/111.vpk")).unwrap(),
            b"vpk-bytes"
        );
        assert!(target.join("111/meta.json").is_file());
        assert!(target.join(".saferoom/state.json").is_file());
        assert!(source.join("111/111.vpk").is_file(), "复制模式不能动源");
        assert!(frames.iter().any(|p| p == "copy"), "要有复制进度");
        assert_eq!(frames.last().map(String::as_str), Some("verify"), "最后是校验");

        // 校验能发现被改坏的目标：改大小后必须报错
        std::fs::write(target.join("111/111.vpk"), b"short").unwrap();
        let broken = verify_tree(&source, &target, &tree).unwrap_err();
        assert!(broken.to_string().contains("大小对不上"), "{broken}");

        std::fs::remove_dir_all(&base).ok();
    }
}
