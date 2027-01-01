//! 界面字体：系统已安装字体枚举、外部字体导入 / 移除，以及把选择转成 Rune 的字体族栈。
//!
//! 对齐主线 `src-tauri/src/commands/fonts.rs`（字体选择存在设置里，这里只负责后端）：
//! 外部字体复制进配置目录的 `fonts/`，不动用户的原文件；删除只删那份拷贝。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::data;

/// 默认界面字体栈（`AppSpec::families` 的 sans，和主线 `--font` 一致）
pub const DEFAULT_SANS: &str =
    "Segoe UI Variable Display, Segoe UI, Microsoft YaHei, sans-serif";
/// 等宽字体栈（`AppSpec::families` 的 mono）。选择界面字体时不动它。
pub const MONO_STACK: &str =
    "Cascadia Mono, JetBrains Mono, Consolas, Courier New, monospace";

/// 单个字体文件上限（中文字体动辄十几 MB，留足余量）
const MAX_FONT_BYTES: u64 = 48 * 1024 * 1024;
/// 允许的字体文件后缀（小写）
const FONT_EXTS: [&str; 4] = ["ttf", "otf", "woff", "woff2"];

/// 一条已导入的外部字体
#[derive(Debug, Clone, serde::Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CustomFont {
    /// `fonts/` 里的文件名（唯一键）
    pub file: String,
    /// 展示名：文件主名
    pub label: String,
    pub size: u64,
}

pub fn fonts_dir() -> PathBuf {
    let dir = data::config_dir().join("fonts");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn ext_of(name: &str) -> Option<String> {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

fn is_font_ext(name: &str) -> bool {
    ext_of(name).is_some_and(|ext| FONT_EXTS.contains(&ext.as_str()))
}

/// 把用户选的文件名收拾成一个安全的落盘文件名：只留文件名本身（不要路径），
/// 去掉 Windows 不认的字符。中文保持原样——很多字体文件就叫「某某黑体.ttf」。
pub fn safe_file_name(raw: &str) -> Option<String> {
    let base = Path::new(raw).file_name()?.to_str()?;
    let ext = ext_of(base)?;
    if !FONT_EXTS.contains(&ext.as_str()) {
        return None;
    }
    let stem_raw = &base[..base.len() - ext.len() - 1];
    let stem: String = stem_raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let stem = stem.trim().trim_matches('.').trim();
    let stem = if stem.is_empty() { "font" } else { stem };
    Some(format!("{stem}.{ext}"))
}

/// 看文件头是不是真字体：只改扩展名的别的文件挡在这里。
fn looks_like_font(ext: &str, head: &[u8]) -> bool {
    let starts = |sig: &[u8]| head.len() >= sig.len() && &head[..sig.len()] == sig;
    match ext {
        "ttf" | "otf" => {
            starts(&[0x00, 0x01, 0x00, 0x00]) || starts(b"OTTO") || starts(b"true") || starts(b"ttcf")
        }
        "woff" => starts(b"wOFF"),
        "woff2" => starts(b"wOF2"),
        _ => false,
    }
}

/// 选落盘文件名：同名同内容直接复用；同名不同内容加 `-2`、`-3`……，不覆盖之前导入的
fn pick_target(dir: &Path, file: &str, bytes: &[u8]) -> PathBuf {
    let same = |p: &Path| std::fs::read(p).map(|old| old == bytes).unwrap_or(false);
    let direct = dir.join(file);
    if !direct.exists() || same(&direct) {
        return direct;
    }
    let (stem, ext) = match file.rsplit_once('.') {
        Some((s, e)) => (s, e),
        None => (file, ""),
    };
    for n in 2u32.. {
        let cand = dir.join(format!("{stem}-{n}.{ext}"));
        if !cand.exists() || same(&cand) {
            return cand;
        }
    }
    unreachable!("序号不会用完")
}

pub fn list_custom() -> Vec<CustomFont> {
    list_custom_in(&fonts_dir())
}

fn list_custom_in(dir: &Path) -> Vec<CustomFont> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !is_font_ext(&name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let label = Path::new(&name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&name)
            .to_string();
        out.push(CustomFont {
            file: name,
            label,
            size: meta.len(),
        });
    }
    out.sort_by(|a, b| {
        a.label
            .to_lowercase()
            .cmp(&b.label.to_lowercase())
            .then_with(|| a.file.cmp(&b.file))
    });
    out
}

/// 导入一份外部字体文件：拷进配置目录 `fonts/`，返回落盘后的条目。
pub fn import(path: &str) -> Result<CustomFont, String> {
    let src = PathBuf::from(path);
    let meta = std::fs::metadata(&src).map_err(|_| format!("找不到文件：{path}"))?;
    if !meta.is_file() {
        return Err(format!("不是文件：{path}"));
    }
    if meta.len() == 0 {
        return Err("这个字体文件是空的".to_owned());
    }
    if meta.len() > MAX_FONT_BYTES {
        return Err(format!(
            "字体文件超过 {} MB，太大了",
            MAX_FONT_BYTES / 1024 / 1024
        ));
    }
    let raw_name = src.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let file = safe_file_name(raw_name)
        .ok_or_else(|| "只支持 ttf / otf / woff / woff2 字体文件".to_owned())?;
    let ext = ext_of(&file).unwrap_or_default();
    let bytes = std::fs::read(&src).map_err(|e| format!("读字体文件失败：{e}"))?;
    if !looks_like_font(&ext, &bytes[..bytes.len().min(4)]) {
        return Err("文件内容不像字体文件（扩展名和内容对不上）".to_owned());
    }
    let dir = fonts_dir();
    let target = pick_target(&dir, &file, &bytes);
    std::fs::write(&target, &bytes).map_err(|e| format!("写入字体目录失败：{e}"))?;
    let saved = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&file)
        .to_string();
    let label = Path::new(&saved)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&saved)
        .to_string();
    Ok(CustomFont {
        file: saved,
        label,
        size: bytes.len() as u64,
    })
}

/// 只接受纯文件名 + 字体后缀，挡掉 `..` 和路径分隔符。
pub fn resolve_custom(file: &str) -> Option<PathBuf> {
    let valid = !file.is_empty()
        && !file.contains(['/', '\\'])
        && file == Path::new(file).file_name().and_then(|n| n.to_str()).unwrap_or("")
        && is_font_ext(file);
    valid.then(|| fonts_dir().join(file))
}

/// 移除一份已导入的字体（只删 `fonts/` 里那份拷贝）。
pub fn remove(file: &str) -> Result<(), String> {
    let target = resolve_custom(file).ok_or_else(|| "字体文件名不合法".to_owned())?;
    if target.exists() {
        std::fs::remove_file(&target).map_err(|e| format!("删除字体文件失败：{e}"))?;
    }
    Ok(())
}

/// 读一份已导入字体的原始字节（注册到 Rune 用）。
pub fn read_custom(file: &str) -> Result<Vec<u8>, String> {
    let target = resolve_custom(file).ok_or_else(|| "字体文件名不合法".to_owned())?;
    std::fs::read(&target).map_err(|e| format!("读字体文件失败：{e}"))
}

/// 把某个字体族名拼成 Rune 的 sans 字体栈：`"族名", <默认 sans>`。
/// 族名里的引号 / 反斜杠 / 换行先去掉（对齐主线 `quoteFamily`）。
pub fn family_stack(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !matches!(c, '"' | '\\' | '\r' | '\n'))
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        return DEFAULT_SANS.to_owned();
    }
    format!("\"{clean}\", {DEFAULT_SANS}")
}

/// 设置页字体列表里的一行（对齐主线 `FontPicker.vue` 的 `virtualList`）：
/// 默认字体 → 「已导入」分组（有才显示）→ 「系统已安装」分组 → 没匹配到时的提示行。
#[derive(Debug, Clone, PartialEq)]
pub enum FontRow {
    Default,
    Group { key: &'static str, label: String },
    Custom(CustomFont),
    System(String),
    /// 系统字体未加载时的占位行：说明 + 「加载 / 重试」按钮
    Prompt { text: String, action: String },
    /// 正在枚举系统字体 / 没有匹配项时的提示行
    Empty(String),
}

impl FontRow {
    /// 虚拟列表的行键：同一行在过滤 / 重排后仍能认出自己（借用，不分配）。
    pub fn key(&self) -> &str {
        match self {
            FontRow::Default => "0:default",
            FontRow::Group { key, .. } => key,
            FontRow::Custom(f) => f.file.as_str(),
            FontRow::System(name) => name.as_str(),
            FontRow::Prompt { .. } => "p:system",
            FontRow::Empty(s) => s.as_str(),
        }
    }
}

/// 把「默认 + 已导入 + 系统字体」摊平成带搜索过滤的行序列。
/// 系统字体默认不枚举（`system_loaded == false`），只放一个「加载」占位行，
/// 对齐主线 `FontPicker.vue` 的按需加载；搜索词大小写不敏感。
pub fn rows(
    query: &str,
    custom: &[CustomFont],
    system: &[String],
    system_loaded: bool,
    loading: bool,
    load_error: Option<&str>,
) -> Vec<FontRow> {
    let raw = query.trim();
    let q = raw.to_lowercase();
    let mut out = Vec::with_capacity(system.len() + custom.len() + 4);
    out.push(FontRow::Default);

    let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
    let shown_custom: Vec<&CustomFont> = custom
        .iter()
        .filter(|f| hit(&f.label) || hit(&f.file))
        .collect();
    if !shown_custom.is_empty() {
        out.push(FontRow::Group {
            key: "1:custom",
            label: "已导入".to_owned(),
        });
        for f in shown_custom {
            out.push(FontRow::Custom(f.clone()));
        }
    }

    let shown_system: Vec<&String> = if system_loaded {
        system.iter().filter(|n| hit(n)).collect()
    } else {
        Vec::new()
    };
    out.push(FontRow::Group {
        key: "2:system",
        label: if system_loaded {
            format!("系统已安装（{}）", shown_system.len())
        } else {
            "系统已安装".to_owned()
        },
    });
    if !system_loaded && !loading {
        out.push(FontRow::Prompt {
            text: if let Some(err) = load_error {
                format!("读取系统字体失败：{err}")
            } else if raw.is_empty() {
                "系统字体列表尚未加载".to_owned()
            } else {
                "搜索系统字体前需要先加载列表".to_owned()
            },
            action: if load_error.is_some() { "重试" } else { "加载" }.to_owned(),
        });
    } else if loading {
        out.push(FontRow::Empty("正在读取系统字体…".to_owned()));
    } else if shown_system.is_empty() {
        out.push(FontRow::Empty(if raw.is_empty() {
            "没有读取到系统字体".to_owned()
        } else {
            format!("没有找到匹配「{raw}」的字体")
        }));
    }
    for name in shown_system {
        out.push(FontRow::System(name.clone()));
    }
    out
}

/// 系统已安装的字体族名（Rune 自带系统字体发现；去重并按小写排序）。
/// 枚举一次就缓存：系统字体列表在一次运行里不会变，设置页每帧重建不用重复扫。
pub fn system_families() -> &'static [String] {
    static CACHE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for f in rune::text::installed_families() {
            let name = f.name().trim();
            if name.is_empty() {
                continue;
            }
            if seen.insert(name.to_lowercase()) {
                out.push(name.to_owned());
            }
        }
        out.sort_by_key(|s| s.to_lowercase());
        out
    })
}
