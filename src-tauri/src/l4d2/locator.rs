//! L4D2 安装目录探测。
//!
//! 优先顺序：
//! 1. 环境变量 `L4D2_DIR`（方便开发调试）
//! 2. Windows 注册表里的 Steam 安装路径 -> `libraryfolders.vdf` 的所有库 -> `steamapps/common/Left 4 Dead 2`
//! 3. 常见默认路径兜底

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::l4d2::keyvalues::{self, KvValue};
use crate::l4d2::vpk::decode_text;

pub const GAME_FOLDER: &str = "Left 4 Dead 2";
pub const GAME_DATA_FOLDER: &str = "left4dead2";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameLocation {
    /// 游戏根目录，例如 `D:\SteamLibrary\steamapps\common\Left 4 Dead 2`
    pub game_dir: String,
    /// `.../left4dead2`
    pub data_dir: String,
    /// `.../left4dead2/addons`
    pub addons_dir: String,
    pub addons_dir_exists: bool,
    /// 探测来源，用于前端展示"自动检测到"
    pub source: String,
}

/// 校验一个路径是否是 L4D2 安装目录（允许直接传 `left4dead2` 目录）。
pub fn validate(path: impl AsRef<Path>) -> Option<GameLocation> {
    let path = path.as_ref();
    if !path.is_dir() {
        return None;
    }

    let data_dir = if path.join(GAME_DATA_FOLDER).is_dir() {
        path.join(GAME_DATA_FOLDER)
    } else if path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case(GAME_DATA_FOLDER))
        .unwrap_or(false)
    {
        path.to_path_buf()
    } else {
        return None;
    };

    let game_dir = data_dir.parent()?.to_path_buf();
    let addons_dir = data_dir.join("addons");
    let addons_dir_exists = addons_dir.is_dir();

    Some(GameLocation {
        game_dir: display_path(&game_dir),
        data_dir: display_path(&data_dir),
        addons_dir: display_path(&addons_dir),
        addons_dir_exists,
        source: "manual".to_string(),
    })
}

/// 自动探测，返回第一个命中的安装位置。
pub fn detect() -> Option<GameLocation> {
    for (candidate, source) in candidates() {
        if let Some(mut loc) = validate(&candidate) {
            loc.source = source;
            return Some(loc);
        }
    }
    None
}

/// 所有 Steam 库根目录（第一个通常是 Steam 安装目录本身）。
/// 用于定位 `steamapps/workshop/content/550/<id>` 这类工坊缓存。
pub fn library_roots() -> Vec<PathBuf> {
    let Some(root) = steam_root() else {
        return Vec::new();
    };
    steam_libraries(&root)
}

fn candidates() -> Vec<(PathBuf, String)> {
    let mut out: Vec<(PathBuf, String)> = Vec::new();

    if let Ok(dir) = std::env::var("L4D2_DIR") {
        if !dir.trim().is_empty() {
            out.push((PathBuf::from(dir), "env:L4D2_DIR".to_string()));
        }
    }

    if let Some(steam_root) = steam_root() {
        for lib in steam_libraries(&steam_root) {
            out.push((
                lib.join("steamapps").join("common").join(GAME_FOLDER),
                format!("steam:{}", display_path(&steam_root)),
            ));
        }
    }

    // 兜底：常见安装路径
    let guesses = [
        r"C:\Program Files (x86)\Steam\steamapps\common\Left 4 Dead 2",
        r"C:\Program Files\Steam\steamapps\common\Left 4 Dead 2",
        r"D:\Steam\steamapps\common\Left 4 Dead 2",
        r"D:\SteamLibrary\steamapps\common\Left 4 Dead 2",
        r"E:\SteamLibrary\steamapps\common\Left 4 Dead 2",
        r"F:\SteamLibrary\steamapps\common\Left 4 Dead 2",
        r"D:\Games\Left 4 Dead 2",
        r"E:\Games\Left 4 Dead 2",
    ];
    for guess in guesses {
        out.push((PathBuf::from(guess), "default-path".to_string()));
    }

    out
}

#[cfg(windows)]
fn steam_root() -> Option<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    /// 从 `HKEY\Software\Valve\Steam` 读取 SteamPath
    fn from_key(key: &RegKey) -> Option<PathBuf> {
        let value: String = key.get_value("SteamPath").ok()?;
        let path = PathBuf::from(value.replace('/', "\\"));
        path.is_dir().then_some(path)
    }

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Some(path) = hkcu
        .open_subkey(r"Software\Valve\Steam")
        .ok()
        .and_then(|key| from_key(&key))
    {
        return Some(path);
    }

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for sub in [r"SOFTWARE\WOW6432Node\Valve\Steam", r"SOFTWARE\Valve\Steam"] {
        if let Some(path) = hklm.open_subkey(sub).ok().and_then(|key| from_key(&key)) {
            return Some(path);
        }
    }

    None
}

#[cfg(not(windows))]
fn steam_root() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let candidates = [
        format!("{home}/.steam/steam"),
        format!("{home}/.local/share/Steam"),
    ];
    candidates.into_iter().map(PathBuf::from).find(|p| p.is_dir())
}

/// 解析 `steamapps/libraryfolders.vdf`，返回所有 Steam 库根目录。
fn steam_libraries(steam_root: &Path) -> Vec<PathBuf> {
    let mut out = vec![steam_root.to_path_buf()];

    for name in ["libraryfolders.vdf", "libraryfolders.vdf.bak"] {
        let vdf = steam_root.join("steamapps").join(name);
        let Ok(bytes) = std::fs::read(&vdf) else {
            continue;
        };
        let Ok(root) = keyvalues::parse(&decode_text(&bytes)) else {
            continue;
        };
        let Some(KvValue::Obj(libs)) = keyvalues::get(&root, "libraryfolders") else {
            continue;
        };

        for (_, value) in libs.iter() {
            let raw = match value {
                // 新格式： "0" { "path" "D:\\SteamLibrary" ... }
                KvValue::Obj(obj) => keyvalues::get_str(obj, "path").map(|s| s.to_string()),
                // 旧格式： "1" "D:\\SteamLibrary"
                KvValue::Str(s) => Some(s.clone()),
            };
            if let Some(raw) = raw {
                let p = PathBuf::from(raw.replace("\\\\", "\\"));
                if p.is_dir() && !out.iter().any(|x| x == &p) {
                    out.push(p);
                }
            }
        }
        break;
    }

    out
}

/// 把 Windows 路径还原成磁盘上真实的大小写，并统一盘符大写。
///
/// Steam 注册表与 `libraryfolders.vdf` 里的路径常写成小写（`c:\program files (x86)\steam`），
/// 跟磁盘实际的 `C:\Program Files (x86)\Steam` 对不上。逐级 `read_dir` 取真实目录名，
/// 读不到或不存在的一级就原样保留（例如还没生成的文件）。
#[cfg(windows)]
pub(crate) fn real_case_path(path: &Path) -> String {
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

#[cfg(not(windows))]
pub(crate) fn real_case_path(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

fn display_path(path: &Path) -> String {
    real_case_path(path)
}
