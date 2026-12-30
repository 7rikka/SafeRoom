//! 界面字体：列出系统已安装字体、导入 / 管理外部字体文件。
//!
//! 字体选择本身存在前端的 localStorage（`l4d2.font`，和明暗 / 配色 / 字号同一套），
//! 这样每个窗口在首帧前就能自己套上，不用等 IPC。这里只负责三件事：
//!
//! 1. **系统字体列表**：Windows 下走 DirectWrite 拿真正的字体族名（本地化中文名优先），
//!    比翻注册表干净——注册表里既有 `Arial Bold (TrueType)` 这种带字重的条目，
//!    也有 `微软雅黑 & Microsoft YaHei UI (TrueType)` 这种合集名，拿去给 CSS 用
//!    大半对不上。
//! 2. **外部字体文件**：导入 = 拷一份进配置目录 `fonts/`，之后各窗口通过
//!    `custom_font_data` 拿裸字节，在前端用 `FontFace` 注册。不走 asset 协议是
//!    因为字体跨源加载要过 CORS，而 asset 协议的响应不带
//!    `Access-Control-Allow-Origin`，`@font-face` 会被直接拦下来。
//! 3. **删除导入的字体**：只删我们拷贝进 `fonts/` 的那一份，不动用户的原文件。

use super::prelude::*;

/// 单个字体文件上限：中文字体动辄十几 MB（比如霞鹜文楷 ~20 MB），留足余量，
/// 同时挡住误选的安装包 / 视频。
const MAX_FONT_BYTES: u64 = 48 * 1024 * 1024;

/// 允许的字体文件后缀（小写）
const FONT_EXTS: [&str; 4] = ["ttf", "otf", "woff", "woff2"];

/// 一条已导入的外部字体
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomFont {
    /// `fonts/` 里的文件名（唯一键，前端存这个）
    pub file: String,
    /// 展示名：文件主名（和原文件名一致，方便对上）
    pub label: String,
    pub size: u64,
}

fn fonts_dir(app: &AppHandle) -> PathBuf {
    let dir = crate::portable::config_dir(app).join("fonts");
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
fn safe_file_name(raw: &str) -> Option<String> {
    let base = Path::new(raw).file_name()?.to_str()?;
    let ext = ext_of(base)?;
    if !FONT_EXTS.contains(&ext.as_str()) {
        return None;
    }
    // 后缀是 ASCII，`.` + 后缀都占一字节，按字节切是安全的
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
    // Windows 下文件名结尾不能是点或空格；开头/结尾的空白也一并去掉
    let stem = stem.trim().trim_matches('.').trim();
    let stem = if stem.is_empty() { "font" } else { stem };
    Some(format!("{stem}.{ext}"))
}

/// 看文件头是不是真字体：只改扩展名的别的文件（比如把 exe 改名成 .ttf）挡在这里。
/// 这不是安全边界（字体最终只交给 Chromium 解码），只是避免导入一个坏文件后
/// 界面字体变回退、用户还找不到原因。
fn looks_like_font(ext: &str, head: &[u8]) -> bool {
    let starts = |sig: &[u8]| head.len() >= sig.len() && &head[..sig.len()] == sig;
    match ext {
        // TrueType / OpenType：0x00010000、CFF 轮廓的 'OTTO'、苹果老格式 'true'，
        // 以及把多个字形打包在一起的 'ttcf'
        "ttf" | "otf" => {
            starts(&[0x00, 0x01, 0x00, 0x00]) || starts(b"OTTO") || starts(b"true") || starts(b"ttcf")
        }
        "woff" => starts(b"wOFF"),
        "woff2" => starts(b"wOF2"),
        _ => false,
    }
}

/// 选落盘文件名：同名同内容直接复用；同名不同内容加 `-2`、`-3`……，
/// 不覆盖用户之前导入的另一份字体。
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
#[tauri::command]
pub fn fonts_import(app: AppHandle, path: String) -> AppResult<CustomFont> {
    let src = PathBuf::from(&path);
    let meta = std::fs::metadata(&src).map_err(|_| AppError::InvalidPath(path.clone()))?;
    if !meta.is_file() {
        return Err(AppError::InvalidPath(path));
    }
    if meta.len() == 0 {
        return Err(AppError::other("这个字体文件是空的"));
    }
    if meta.len() > MAX_FONT_BYTES {
        return Err(AppError::other(format!(
            "字体文件超过 {} MB，太大了",
            MAX_FONT_BYTES / 1024 / 1024
        )));
    }
    let raw_name = src.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let file = safe_file_name(raw_name)
        .ok_or_else(|| AppError::other("只支持 ttf / otf / woff / woff2 字体文件"))?;
    let ext = ext_of(&file).unwrap_or_default();
    let bytes = std::fs::read(&src)?;
    if !looks_like_font(&ext, &bytes[..bytes.len().min(4)]) {
        return Err(AppError::other("文件内容不像字体文件（扩展名和内容对不上）"));
    }

    let dir = fonts_dir(&app);
    let target = pick_target(&dir, &file, &bytes);
    std::fs::write(&target, &bytes)?;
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
    logs::info("font", format!("已导入字体 {saved}（{} KB）", bytes.len() / 1024));
    Ok(CustomFont {
        file: saved,
        label,
        size: bytes.len() as u64,
    })
}

/// 列出已导入的外部字体文件。
#[tauri::command]
pub fn fonts_list_custom(app: AppHandle) -> AppResult<Vec<CustomFont>> {
    Ok(list_custom_in(&fonts_dir(&app)))
}

/// 移除一份已导入的字体（只删 `fonts/` 里那份拷贝）。
#[tauri::command]
pub fn fonts_remove(app: AppHandle, file: String) -> AppResult<()> {
    let target = resolve_custom(&app, &file)?;
    if target.exists() {
        std::fs::remove_file(&target)?;
        logs::info("font", format!("已移除导入的字体 {file}"));
    }
    Ok(())
}

/// 读一份已导入字体的原始字节（前端用 `FontFace` 注册）。
///
/// 返回 `ipc::Response` 而不是 `Vec<u8>`：后者会被序列化成 JSON 数字数组，
/// 十几 MB 的字体文件会膨胀成几十 MB 文本，IPC 直接卡死。
#[tauri::command]
pub fn custom_font_data(app: AppHandle, file: String) -> AppResult<tauri::ipc::Response> {
    let target = resolve_custom(&app, &file)?;
    let meta = std::fs::metadata(&target).map_err(|_| AppError::InvalidPath(file.clone()))?;
    if !meta.is_file() {
        return Err(AppError::InvalidPath(file));
    }
    Ok(tauri::ipc::Response::new(std::fs::read(&target)?))
}

/// 把前端传来的文件名解析成 `fonts/` 下的路径：只接受纯文件名 + 字体后缀，
/// 挡掉 `..` 和路径分隔符，别让这条命令变成任意文件读取。
fn resolve_custom(app: &AppHandle, file: &str) -> AppResult<PathBuf> {
    let valid = !file.is_empty()
        && !file.contains(['/', '\\'])
        && file == Path::new(file).file_name().and_then(|n| n.to_str()).unwrap_or("")
        && is_font_ext(file);
    if !valid {
        return Err(AppError::InvalidPath(file.to_string()));
    }
    Ok(fonts_dir(app).join(file))
}

/// 列出系统已安装的字体族名。
#[tauri::command]
pub fn fonts_list_system() -> AppResult<Vec<String>> {
    Ok(system_font_families())
}

#[cfg(windows)]
fn system_font_families() -> Vec<String> {
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    // 线程可能已经初始化过 COM（tao 主线程是 STA），失败（RPC_E_CHANGED_MODE 等）
    // 无所谓，DirectWrite 的共享工厂不挑套间类型
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut out = Vec::new();
    unsafe {
        let Ok(factory) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) else {
            return out;
        };
        let mut collection = None;
        if factory
            .GetSystemFontCollection(&mut collection, false)
            .is_err()
        {
            return out;
        }
        let Some(collection) = collection else {
            return out;
        };
        let mut seen = std::collections::HashSet::new();
        for i in 0..collection.GetFontFamilyCount() {
            let Ok(family) = collection.GetFontFamily(i) else {
                continue;
            };
            let Ok(names) = family.GetFamilyNames() else {
                continue;
            };
            let Some(name) = pick_family_name(&names) else {
                continue;
            };
            if seen.insert(name.to_lowercase()) {
                out.push(name);
            }
        }
        out.sort_by_key(|s| s.to_lowercase());
    }
    out
}

/// 从本地化名表里取一个给 CSS 用的族名：有中文名优先中文名（中文系统上
/// 看到「微软雅黑」比「Microsoft YaHei」顺手），没有就退回英文名 / 第一条。
#[cfg(windows)]
unsafe fn pick_family_name(names: &windows::Win32::Graphics::DirectWrite::IDWriteLocalizedStrings) -> Option<String> {
    use windows::core::{w, BOOL};
    if names.GetCount() == 0 {
        return None;
    }
    let mut chosen = 0u32;
    for locale in [w!("zh-cn"), w!("en-us")] {
        let mut index = 0u32;
        let mut exists = BOOL(0);
        if names
            .FindLocaleName(locale, &mut index, &mut exists)
            .is_ok()
            && exists.0 != 0
        {
            chosen = index;
            break;
        }
    }
    let len = names.GetStringLength(chosen).ok()? as usize;
    let mut buf = vec![0u16; len + 1];
    names.GetString(chosen, &mut buf).ok()?;
    let name = String::from_utf16_lossy(&buf[..len]).trim().to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

#[cfg(not(windows))]
fn system_font_families() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_import_file_names() {
        assert_eq!(safe_file_name("LXGWWenKai-Regular.ttf").unwrap(), "LXGWWenKai-Regular.ttf");
        assert_eq!(safe_file_name("C:\\Users\\me\\字体\\霞鹜文楷.OTF").unwrap(), "霞鹜文楷.otf");
        assert_eq!(safe_file_name("a<b>c?.woff2").unwrap(), "a_b_c_.woff2");
        assert_eq!(safe_file_name(".. hidden .ttf").unwrap(), "hidden.ttf");
        assert_eq!(safe_file_name("....ttf").unwrap(), "font.ttf");
        assert!(safe_file_name("not-a-font.exe").is_none());
        assert!(safe_file_name("noext").is_none());
        assert!(safe_file_name(".ttf").is_none());
    }

    #[test]
    fn checks_font_magic() {
        assert!(looks_like_font("ttf", &[0x00, 0x01, 0x00, 0x00]));
        assert!(looks_like_font("otf", b"OTTO"));
        assert!(looks_like_font("ttf", b"ttcf"));
        assert!(looks_like_font("woff", b"wOFF"));
        assert!(looks_like_font("woff2", b"wOF2"));
        assert!(!looks_like_font("ttf", b"MZ\x90\x00"));
        assert!(!looks_like_font("woff2", b"wOFF"));
        assert!(!looks_like_font("ttf", b"OT"));
    }

    #[test]
    fn refuses_path_tricks_in_resolve() {
        // resolve_custom 需要 AppHandle，这里只验证判定条件用到的纯文本规则
        for bad in ["../a.ttf", "sub/a.ttf", "sub\\a.ttf", "", "a.exe"] {
            let valid = !bad.is_empty()
                && !bad.contains(['/', '\\'])
                && bad == Path::new(bad).file_name().and_then(|n| n.to_str()).unwrap_or("")
                && is_font_ext(bad);
            assert!(!valid, "{bad} 不该通过");
        }
        assert!(is_font_ext("a.ttf") && is_font_ext("A.WOFF2"));
    }

    #[test]
    fn unique_names_do_not_clobber_other_files() {
        let dir = std::env::temp_dir().join(format!("saferoom-font-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let a = b"font-a";
        let first = pick_target(&dir, "MyFont.ttf", a);
        assert_eq!(first.file_name().unwrap(), "MyFont.ttf");
        std::fs::write(&first, a).unwrap();

        // 同内容复用同一个名字
        assert_eq!(pick_target(&dir, "MyFont.ttf", a), first);
        // 不同内容另起 -2，再不同 -3
        let second = pick_target(&dir, "MyFont.ttf", b"font-b");
        assert_eq!(second.file_name().unwrap(), "MyFont-2.ttf");
        std::fs::write(&second, b"font-b").unwrap();
        let third = pick_target(&dir, "MyFont.ttf", b"font-c");
        assert_eq!(third.file_name().unwrap(), "MyFont-3.ttf");
        std::fs::write(&third, b"font-c").unwrap();

        let listed = list_custom_in(&dir);
        let names: Vec<_> = listed.iter().map(|f| f.file.as_str()).collect();
        assert_eq!(names, vec!["MyFont.ttf", "MyFont-2.ttf", "MyFont-3.ttf"]);
        assert_eq!(listed[0].label, "MyFont");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
