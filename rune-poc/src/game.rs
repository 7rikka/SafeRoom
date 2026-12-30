//! 游戏 addons 目录与 `addonlist.txt` 的同步（对齐原版 `library_toggle.rs` / `addonlist.rs`）。
//!
//! 自建库的启用状态以「游戏 `left4dead2/addons` 里有没有这份文件（名字和体积都对得上）
//! 且 `addonlist.txt` 没写 "0"」为准；启用时把库里的 vpk 复制进 addons，禁用时删掉，
//! 再把 `addonlist.txt` 整份重写成「正好是启用的这些，按库内加载顺序」。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 相对路径里最后一段（addons 里是平铺的）
pub fn base_name(rel: &str) -> String {
    rel.rsplit(['/', '\\']).next().unwrap_or(rel).to_owned()
}

fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// `left4dead2` 目录（允许传游戏根目录或直接传 left4dead2）
pub fn l4d2_dir(game_dir: &Path) -> PathBuf {
    if game_dir.file_name().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("left4dead2")).unwrap_or(false)
    {
        game_dir.to_path_buf()
    } else {
        game_dir.join("left4dead2")
    }
}

/// 解析 `addonlist.txt`：返回（保持原写法的名字，是否启用）
fn parse_addonlist(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with('{') || line.starts_with('}') {
            continue;
        }
        // 一行形如  "name.vpk"   "1"
        let parts: Vec<&str> = line.split('"').collect();
        // parts: [pre, name, mid, value, post]
        if parts.len() >= 4 {
            let name = parts[1].trim();
            let val = parts[3].trim();
            if name.is_empty() || name.eq_ignore_ascii_case("AddonList") {
                continue;
            }
            let on = !(val.is_empty() || val == "0" || val.eq_ignore_ascii_case("false"));
            out.push((name.to_owned(), on));
        }
    }
    out
}

fn write_addonlist(path: &Path, names: &[String]) -> Result<(), String> {
    let mut text = String::from("\"AddonList\"\n{\n");
    for n in names {
        let display = n.replace('/', "\\");
        text.push_str(&format!("\t\"{display}\"\t\t\"1\"\n"));
    }
    text.push_str("}\n");
    std::fs::write(path, text).map_err(|e| format!("写 addonlist.txt 失败：{e}"))
}

/// 读取游戏 addons 里此刻装着的 vpk：小写文件名 → 字节数。
///
/// 目录只扫一次，文件类型与体积都直接取 `read_dir` 已经拿到的目录项属性
/// （`DirEntry::file_type` / `metadata`，Windows 上是 `WIN32_FIND_DATA`），
/// 不再对每一项再发一次按路径的 `stat`（对齐主线 d8429f8 的做法）。
fn scan_addons(addons: &Path) -> HashMap<String, u64> {
    let mut files = HashMap::new();
    if let Ok(rd) = std::fs::read_dir(addons) {
        for entry in rd.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name.to_ascii_lowercase().ends_with(".vpk") {
                continue;
            }
            let Ok(ft) = entry.file_type() else { continue };
            if !ft.is_file() {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            files.insert(lower(name), meta.len());
        }
    }
    files
}

/// 算出库里此刻「已装进游戏」的条目（按 key 原样返回）。
///
/// 没配游戏目录（或游戏目录无效）时返回 `None`，调用方回落到库内 `state.json`。
pub fn installed_keys(
    lib_root: &Path,
    game_dir: &str,
    mods: &[(String, u64)],
) -> Option<HashSet<String>> {
    let dir = Path::new(game_dir);
    let l4d2 = l4d2_dir(dir);
    if !l4d2.is_dir() {
        return None;
    }
    let addons = l4d2.join("addons");
    let files = scan_addons(&addons);
    let off: HashSet<String> = std::fs::read_to_string(l4d2.join("addonlist.txt"))
        .map(|t| {
            parse_addonlist(&t)
                .into_iter()
                .filter(|(_, on)| !on)
                .map(|(n, _)| lower(&n))
                .collect()
        })
        .unwrap_or_default();
    let mut out = HashSet::new();
    for (key, size) in mods {
        let base = lower(&base_name(key));
        if off.contains(&base) {
            continue;
        }
        let Some(&sz) = files.get(&base) else { continue };
        // 库里的原件读不到（刚被删、权限不足）时，addons 里那份还在就算装着
        let _ = size;
        let same = match std::fs::metadata(lib_root.join(key)) {
            Ok(m) => m.len() == sz,
            Err(_) => true,
        };
        if same {
            out.insert(key.clone());
        }
    }
    Some(out)
}

/// 把游戏 addons 与 `addonlist.txt` 调成 `mods`（按加载顺序的 `(key, size, enabled)`）描述的状态。
///
/// - 启用：addons 里没有（或体积不一致）就从库里复制过去
/// - 禁用：addons 里有且体积一致就删掉
/// - 最后把 `addonlist.txt` 整份重写成「正好是启用的这些」
///
/// 返回写进 addonlist 的条目数。
pub fn sync_game(
    game_dir: &Path,
    lib_root: &Path,
    mods: &[(String, u64, bool)],
) -> Result<usize, String> {
    let l4d2 = l4d2_dir(game_dir);
    let addons = l4d2.join("addons");
    std::fs::create_dir_all(&addons).map_err(|e| format!("创建 addons 目录失败：{e}"))?;
    // addons 目录只枚举一次，之后按内存里的清单判断是否存在 / 体积是否一致，
    // 不再对每个 MOD 都去 stat 一次目标路径（对齐主线 d8429f8：启用 / 禁用单个 MOD 时
    // 整库上千条逐项 stat 是主要耗时）
    let mut present = scan_addons(&addons);
    let mut names: Vec<String> = Vec::new();
    for (key, size, enabled) in mods {
        let base = base_name(key);
        let lower_base = lower(&base);
        let dest = addons.join(&base);
        let existing = present.get(&lower_base).copied();
        if *enabled {
            let need_copy = match existing {
                Some(sz) => sz != *size,
                None => true,
            };
            if need_copy {
                let src = lib_root.join(key);
                std::fs::copy(&src, &dest)
                    .map_err(|e| format!("复制 {} 到 addons 失败：{e}", base))?;
                present.insert(lower_base, *size);
            }
            names.push(base);
        } else if let Some(sz) = existing {
            if sz == *size {
                let _ = std::fs::remove_file(&dest);
                present.remove(&lower_base);
            }
        }
    }
    write_addonlist(&l4d2.join("addonlist.txt"), &names)?;
    Ok(names.len())
}

/// 删除 MOD 之后：把它们在 addons 里的那份也撤掉（体积对得上才删）
pub fn detach(game_dir: &Path, lib_root: &Path, removed: &[(String, u64)]) {
    let l4d2 = l4d2_dir(game_dir);
    let addons = l4d2.join("addons");
    let present = scan_addons(&addons);
    for (key, size) in removed {
        let base = base_name(key);
        if present.get(&lower(&base)).copied() == Some(*size) {
            let _ = std::fs::remove_file(addons.join(&base));
        }
        let _ = lib_root;
    }
}

// ============================================================================
// 应用清单推送进度（对应主线 ApplyListDialog.vue / useApplyList.ts）
// ============================================================================

#[derive(Clone, Default)]
pub struct ApplyProgress {
    /// start / push / apply / done / blocked / error
    pub phase: &'static str,
    pub list_name: String,
    pub done: usize,
    pub total: usize,
    pub current: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub enabled: usize,
    pub disabled: usize,
    pub pushed: usize,
    pub reused: usize,
    pub missing: usize,
    pub message: String,
    pub finished_at: u64,
}

/// 带进度与取消的同步（逐条推送启用的 VPK 到游戏 addons，再重写 addonlist.txt）。
/// 与 `sync_game` 的落盘语义完全一致，区别只在每处理完一条回传进度。
pub fn sync_game_with_progress(
    game_dir: &Path,
    lib_root: &Path,
    mods: &[(String, u64, bool)],
    list_name: &str,
    prog: &std::sync::Mutex<ApplyProgress>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<usize, String> {
    use std::sync::atomic::Ordering;
    let l4d2 = l4d2_dir(game_dir);
    let addons = l4d2.join("addons");
    std::fs::create_dir_all(&addons).map_err(|e| format!("创建 addons 目录失败：{e}"))?;

    let enabling: Vec<&(String, u64, bool)> = mods.iter().filter(|m| m.2).collect();
    let total_bytes: u64 = enabling.iter().map(|m| m.1).sum();
    {
        if let Ok(mut g) = prog.lock() {
            g.phase = "push";
            g.list_name = list_name.to_owned();
            g.total = enabling.len();
            g.done = 0;
            g.bytes_total = total_bytes;
            g.bytes_done = 0;
        }
    }

    let mut present = scan_addons(&addons);
    let mut names: Vec<String> = Vec::new();
    let mut pushed = 0usize;
    let mut reused = 0usize;
    for (key, size, enabled) in mods {
        if cancel.load(Ordering::Relaxed) {
            if let Ok(mut g) = prog.lock() {
                g.phase = "blocked";
                g.message = "已停止，未写入 addonlist.txt".into();
            }
            return Err("已停止".into());
        }
        let base = base_name(key);
        let lower_base = lower(&base);
        let dest = addons.join(&base);
        let existing = present.get(&lower_base).copied();
        if *enabled {
            let need_copy = match existing {
                Some(sz) => sz != *size,
                None => true,
            };
            if need_copy {
                let src = lib_root.join(key);
                std::fs::copy(&src, &dest)
                    .map_err(|e| format!("复制 {} 到 addons 失败：{e}", base))?;
                present.insert(lower_base, *size);
                pushed += 1;
            } else {
                reused += 1;
            }
            names.push(base.clone());
        } else if let Some(sz) = existing {
            if sz == *size {
                let _ = std::fs::remove_file(&dest);
                present.remove(&lower_base);
            }
        }
        if *enabled {
            if let Ok(mut g) = prog.lock() {
                g.done += 1;
                g.current = base;
                g.bytes_done += *size;
                g.pushed = pushed;
                g.reused = reused;
            }
        }
    }
    {
        if let Ok(mut g) = prog.lock() {
            g.phase = "apply";
        }
    }
    write_addonlist(&l4d2.join("addonlist.txt"), &names)?;
    {
        if let Ok(mut g) = prog.lock() {
            g.phase = "done";
            g.message = format!("已写入 {} 条到 addonlist.txt", names.len());
            g.finished_at = crate::data::now_millis();
        }
    }
    Ok(names.len())
}
