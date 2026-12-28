//! 把应用里配的启动参数写进 Steam 的 `localconfig.vdf`
//! （`UserLocalConfigStore → Software → Valve → Steam → apps → 550 → LaunchOptions`）。
//!
//! 简化版实现：按行扫描 VDF 结构，只改 L4D2（app 550）块里的 `LaunchOptions` 行，
//! 其余内容一个字符都不动；写之前备份，写完重新解析校验，失败就把备份放回去。

use std::path::{Path, PathBuf};

const APP_ID: &str = "550";

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct SyncReport {
    pub path: String,
    pub account_id: String,
    pub backup: Option<String>,
    pub previous: Option<String>,
    pub changed: bool,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn split_bom(bytes: &[u8]) -> (&[u8], &[u8]) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (&bytes[..3], &bytes[3..])
    } else {
        (&[], bytes)
    }
}

#[cfg(windows)]
fn reg_query_value(key: &str, value: &str) -> Option<String> {
    // 直接走 Win32 注册表 API，不 spawn reg.exe：
    // reg.exe 会被本机安全策略拦截，一旦拦了就既读不到 Steam 账号（订阅列表空）
    // 又会在启动时触发黑名单告警。与 data.rs::steam_win 保持同一套读法。
    use std::ffi::c_void;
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
    const HKLM: *mut c_void = 0x8000_0002usize as *mut c_void;
    const KEY_READ: u32 = 0x20019;
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let (root, sub) = if let Some(rest) = key.strip_prefix("HKCU\\") {
        (HKCU, rest)
    } else if let Some(rest) = key.strip_prefix("HKLM\\") {
        (HKLM, rest)
    } else {
        return None;
    };
    let mut h: *mut c_void = std::ptr::null_mut();
    unsafe {
        if RegOpenKeyExW(root, wide(sub).as_ptr(), 0, KEY_READ, &mut h) != 0 || h.is_null() {
            return None;
        }
        let mut ty = 0u32;
        let mut buf = [0u8; 1024];
        let mut size = buf.len() as u32;
        let rc = RegQueryValueExW(
            h,
            wide(value).as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr(),
            &mut size,
        );
        RegCloseKey(h);
        if rc != 0 {
            return None;
        }
        let used = (size as usize).min(buf.len());
        match ty {
            // REG_SZ / REG_EXPAND_SZ
            1 | 2 => {
                let n = (used / 2).min(511);
                let units: Vec<u16> = buf[..n * 2]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                let s = String::from_utf16_lossy(&units);
                let s = s.trim_end_matches('\0');
                (!s.is_empty()).then(|| s.to_owned())
            }
            // REG_DWORD
            4 if used >= 4 => Some(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]).to_string()),
            _ => None,
        }
    }
}

#[cfg(not(windows))]
fn reg_query_value(_key: &str, _value: &str) -> Option<String> {
    None
}

pub(crate) fn steam_root() -> Option<PathBuf> {
    let mut raw = reg_query_value(r"HKCU\Software\Valve\Steam", "SteamPath");
    if raw.is_none() {
        for key in [
            r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam",
            r"HKLM\SOFTWARE\Valve\Steam",
        ] {
            if let Some(v) = reg_query_value(key, "SteamPath") {
                raw = Some(v);
                break;
            }
        }
    }
    let path = raw.map(|v| PathBuf::from(v.replace('/', "\\")))?;
    path.is_dir().then_some(path)
}

pub(crate) fn registry_active_user() -> Option<String> {
    let raw = reg_query_value(r"HKCU\Software\Valve\Steam\ActiveProcess", "ActiveUser")?;
    let id: u32 = if let Some(hex) = raw.trim().strip_prefix("0x") {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        raw.trim().parse().ok()?
    };
    (id != 0).then(|| id.to_string())
}

fn active_account(root: &Path) -> Option<String> {
    if let Some(id) = registry_active_user() {
        if root.join("userdata").join(&id).is_dir() {
            return Some(id);
        }
    }
    let userdata = root.join("userdata");
    std::fs::read_dir(userdata)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let cfg = e.path().join("config").join("localconfig.vdf");
            let mtime = std::fs::metadata(&cfg).ok()?.modified().ok()?;
            Some((mtime, name))
        })
        .max_by_key(|(mtime, _)| *mtime)
        .map(|(_, name)| name)
}

pub fn steam_running() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq steam.exe", "/NH"])
            .creation_flags(0x0800_0000)
            .output();
        match out {
            Ok(o) => String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("steam.exe"),
            Err(_) => false,
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 从一行里按顺序取出带引号的 token（支持 `\"` 与 `\\` 转义）。
fn quoted_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            while let Some(ch) = chars.next() {
                match ch {
                    '\\' => {
                        if let Some(&next) = chars.peek() {
                            if next == '"' || next == '\\' {
                                s.push(chars.next().unwrap());
                                continue;
                            }
                        }
                        s.push('\\');
                    }
                    '"' => break,
                    _ => s.push(ch),
                }
            }
            out.push(s);
        } else if c == '/' && chars.peek() == Some(&'/') {
            break;
        }
    }
    out
}

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

struct Scan {
    /// LaunchOptions 所在行号（0 起始）
    option_line: Option<usize>,
    /// 该行解析出的当前值
    value: Option<String>,
    /// `apps` 里 `550` 块的开括号所在行号（用于插入）
    block_open: Option<usize>,
    /// `550` 块的闭括号行号
    block_close: Option<usize>,
}

fn scan(text: &str) -> Scan {
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut pending: Option<String> = None;
    let mut res = Scan {
        option_line: None,
        value: None,
        block_open: None,
        block_close: None,
    };
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        // 先判断是不是块开 / 闭
        let has_open = line.contains('{');
        let has_close = line.contains('}');
        if has_open && !has_close {
            let toks = quoted_tokens(line);
            let key = toks.last().cloned().or_else(|| pending.take());
            let is_app550 = key.as_deref() == Some(APP_ID)
                && stack.last().and_then(|s| s.as_deref()) == Some("apps");
            stack.push(key);
            pending = None;
            if is_app550 {
                res.block_open = Some(idx);
            }
            continue;
        }
        if has_close && !has_open {
            if stack.len() >= 2
                && stack.last().and_then(|s| s.as_deref()) == Some(APP_ID)
                && stack.get(stack.len() - 2).and_then(|s| s.as_deref()) == Some("apps")
            {
                res.block_close = Some(idx);
            }
            stack.pop();
            pending = None;
            continue;
        }
        if has_open && has_close {
            // 单行 `{ ... }`：按净变化处理
            let opens = line.matches('{').count();
            let closes = line.matches('}').count();
            for _ in 0..opens {
                let toks = quoted_tokens(line);
                stack.push(toks.first().cloned().or(pending.take()));
            }
            for _ in 0..closes {
                stack.pop();
            }
            continue;
        }
        if pending.is_none() {
            let toks = quoted_tokens(line);
            if toks.is_empty() {
                continue;
            }
            if toks.len() == 1 {
                // 可能是下一行 `{` 的键
                pending = Some(toks[0].clone());
                continue;
            }
            let in_app = stack.len() >= 2
                && stack.last().and_then(|s| s.as_deref()) == Some(APP_ID)
                && stack.get(stack.len() - 2).and_then(|s| s.as_deref()) == Some("apps");
            if in_app && toks[0] == "LaunchOptions" && res.option_line.is_none() {
                res.option_line = Some(idx);
                res.value = Some(toks[1].clone());
            }
        } else {
            // 上一行是单独的键名，这一行是值
            let toks = quoted_tokens(line);
            let key = pending.take();
            if toks.len() == 1 {
                let in_app = stack.len() >= 2
                    && stack.last().and_then(|s| s.as_deref()) == Some(APP_ID)
                    && stack.get(stack.len() - 2).and_then(|s| s.as_deref()) == Some("apps");
                if in_app && key.as_deref() == Some("LaunchOptions") && res.option_line.is_none() {
                    res.option_line = Some(idx);
                    res.value = Some(toks[0].clone());
                }
            }
        }
    }
    res
}

/// 读当前 Steam 里 L4D2 的启动选项（没有这个键返回 None）。
pub fn read_launch_options(text: &str) -> Option<String> {
    scan(text).value
}

fn edit_launch_options(text: &str, wanted: Option<&str>) -> Result<String, String> {
    let info = scan(text);
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let join = |v: &[&str]| -> String { v.concat() };
    match (info.option_line, wanted) {
        (Some(line_idx), Some(val)) => {
            let orig = lines.get(line_idx).copied().unwrap_or("");
            let indent: String = orig.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let ending = if orig.ends_with("\r\n") {
                "\r\n"
            } else if orig.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let mut out = lines.clone();
            let new_line = format!("{indent}\"LaunchOptions\"\t\t\"{}\"{ending}", escape(val));
            out[line_idx] = &new_line;
            Ok(join(&out))
        }
        (Some(line_idx), None) => {
            let mut out = lines.clone();
            out.remove(line_idx);
            let s = join(&out);
            Ok(s)
        }
        (None, None) => Ok(text.to_owned()),
        (None, Some(val)) => {
            let close = info
                .block_close
                .ok_or_else(|| format!("在 localconfig.vdf 里没找到 Left 4 Dead 2（app {APP_ID}）的配置块"))?;
            let close_line = lines.get(close).copied().unwrap_or("}");
            let indent: String = close_line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let line = format!("{indent}\t\"LaunchOptions\"\t\t\"{}\"{eol}", escape(val));
            let mut out: Vec<&str> = Vec::with_capacity(lines.len() + 1);
            out.extend_from_slice(&lines[..close]);
            out.push(&line);
            out.extend_from_slice(&lines[close..]);
            Ok(join(&out))
        }
    }
}

/// 把 `options` 写进当前账号的 Steam 启动选项；空串表示删掉这个键。
pub fn sync_launch_options(options: &str) -> Result<SyncReport, String> {
    let wanted = options.replace(['\r', '\n'], " ");
    let wanted = wanted.trim();
    let value = (!wanted.is_empty()).then_some(wanted);
    if steam_running() {
        return Err(
            "Steam 正在运行：它退出时会把内存里的配置写回去，覆盖掉这次修改。先在托盘里完全退出 Steam，再点写入。"
                .to_owned(),
        );
    }
    let root = steam_root().ok_or_else(|| "找不到 Steam 安装目录（注册表里没有 SteamPath）".to_owned())?;
    let account = active_account(&root).ok_or_else(|| {
        "找不到 Steam 账号目录（userdata 下没有可用的 localconfig.vdf）".to_owned()
    })?;
    let path = root
        .join("userdata")
        .join(&account)
        .join("config")
        .join("localconfig.vdf");
    let bytes = std::fs::read(&path).map_err(|e| {
        format!(
            "读不了 Steam 配置 {}：{e}（这个账号可能还没登录过 Steam）",
            path.display()
        )
    })?;
    let (bom, body) = split_bom(&bytes);
    let text = std::str::from_utf8(body).map_err(|e| format!("Steam 配置不是 UTF-8，不敢动：{e}"))?;
    let previous = read_launch_options(text);
    let updated = edit_launch_options(text, value).map_err(|e| format!("解析 Steam 配置失败：{e}"))?;
    let mut report = SyncReport {
        path: path.to_string_lossy().to_string(),
        account_id: account.clone(),
        backup: None,
        previous,
        changed: false,
    };
    if updated == text {
        return Ok(report);
    }
    if read_launch_options(&updated).as_deref() != value {
        return Err("改完的配置校验不通过（启动选项对不上），已放弃写入".to_owned());
    }
    let backup = path.with_file_name(format!("localconfig.vdf.saferoom-{}.bak", now_ms()));
    std::fs::write(&backup, &bytes).map_err(|e| format!("备份 Steam 配置失败，没敢继续写：{e}"))?;
    let mut out = Vec::with_capacity(bom.len() + updated.len());
    out.extend_from_slice(bom);
    out.extend_from_slice(updated.as_bytes());
    if let Err(e) = std::fs::write(&path, &out) {
        let _ = std::fs::write(&path, &bytes);
        return Err(format!(
            "写 Steam 配置失败：{e}（已恢复原文件，备份在 {}）",
            backup.display()
        ));
    }
    report.backup = Some(backup.to_string_lossy().to_string());
    report.changed = true;
    Ok(report)
}
