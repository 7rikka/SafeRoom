//! 把应用里配的启动参数写进 Steam 的 `localconfig.vdf`。
//!
//! Steam 的「启动选项」不存在注册表，只存在
//! `userdata/<账号>/config/localconfig.vdf` 的
//! `UserLocalConfigStore → Software → Valve → Steam → apps → 550 → LaunchOptions`。
//! 所以同步这件事本质是**改文本文件**：
//!
//! 1. 文件里全是别的游戏的配置，不能整个重排——只动 550 那个块；
//! 2. 必须等 Steam 退出，否则它退出时会把内存里的旧配置写回去（这点没法绕）；
//! 3. 动之前先备份，写完再重新解析一遍校验，失败就把备份放回去。
//!
//! 这里带一个只记录位置、不重排的 KeyValues 解析器：解析出每个键/值在原文里的
//! 字节区间，改的时候只替换那一小段，其余一个字符都不动。

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};

/// L4D2 的 AppID。
const APP_ID: &str = "550";

/// 一次同步的结果，前端拿来说清「改了哪个文件、原来是什么」。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    /// 实际写入的 localconfig.vdf
    pub path: String,
    /// 改的是哪个账号（`userdata` 下的数字目录）
    pub account_id: String,
    /// 备份文件；值没变化、没写盘时为 `None`
    pub backup: Option<String>,
    /// 改之前 Steam 里的那串（没有这个键就是 `None`）
    pub previous: Option<String>,
    /// 这次是否真的改了文件
    pub changed: bool,
}

/// 把 `options` 写进当前账号的 Steam 启动选项。
///
/// 空串表示**删掉**这个键（Steam 里就是「不填」），而不是写一个空字符串。
pub fn sync_launch_options(options: &str) -> AppResult<SyncReport> {
    // 启动选项是单行字符串，界面上多贴了几个换行也压平
    let wanted = options.replace(['\r', '\n'], " ");
    let wanted = wanted.trim();
    let value = (!wanted.is_empty()).then_some(wanted);

    if steam_running() {
        return Err(AppError::other(
            "Steam 正在运行：它退出时会把内存里的配置写回去，覆盖掉这次修改。\
             先在托盘里完全退出 Steam，再点同步。",
        ));
    }

    let root = steam_root()
        .ok_or_else(|| AppError::other("找不到 Steam 安装目录（注册表里没有 SteamPath）"))?;
    let account = active_account(&root).ok_or_else(|| {
        AppError::other("找不到 Steam 账号目录（userdata 下没有可用的 localconfig.vdf）")
    })?;
    let path = root
        .join("userdata")
        .join(&account)
        .join("config")
        .join("localconfig.vdf");
    let bytes = std::fs::read(&path).map_err(|e| {
        AppError::other(format!(
            "读不了 Steam 配置 {}：{e}（这个账号可能还没登录过 Steam）",
            path.display()
        ))
    })?;

    // Steam 的 vdf 是 UTF-8；个别版本会带 BOM，写回时按原样保留
    let (bom, body) = split_bom(&bytes);
    let text = std::str::from_utf8(body)
        .map_err(|e| AppError::other(format!("Steam 配置不是 UTF-8，不敢动：{e}")))?;

    let (updated, previous) = edit_launch_options(text, value)
        .map_err(|e| AppError::other(format!("解析 Steam 配置失败：{e}")))?;

    let mut report = SyncReport {
        path: display(&path),
        account_id: account.clone(),
        backup: None,
        previous,
        changed: false,
    };
    if updated == text {
        return Ok(report);
    }

    // 写之前再自检一次：新文本能被解析，且 550 的 LaunchOptions 就是想要的值
    let check = read_launch_options(&updated)
        .map_err(|e| AppError::other(format!("改完的配置解析不回去，已放弃写入：{e}")))?;
    if check.as_deref() != value {
        return Err(AppError::other(
            "改完的配置校验不通过（启动选项对不上），已放弃写入",
        ));
    }

    let backup = path.with_file_name(format!(
        "localconfig.vdf.saferoom-{}.bak",
        crate::libraries::now_millis()
    ));
    std::fs::write(&backup, &bytes)
        .map_err(|e| AppError::other(format!("备份 Steam 配置失败，没敢继续写：{e}")))?;

    let mut out = Vec::with_capacity(bom.len() + updated.len());
    out.extend_from_slice(bom);
    out.extend_from_slice(updated.as_bytes());
    if let Err(e) = std::fs::write(&path, &out) {
        // 写了一半失败：把备份放回去，别留个坏文件给 Steam
        let _ = std::fs::write(&path, &bytes);
        return Err(AppError::other(format!(
            "写 Steam 配置失败：{e}（已恢复原文件，备份在 {}）",
            backup.display()
        )));
    }

    crate::logs::info(
        "steam",
        format!(
            "启动选项已写入 Steam：{}（{}）",
            value.unwrap_or("（清空）"),
            path.display()
        ),
    );

    report.backup = Some(display(&backup));
    report.changed = true;
    Ok(report)
}

/* ---------------- 路径 / 账号 / 进程 ---------------- */

fn display(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

fn split_bom(bytes: &[u8]) -> (&[u8], &[u8]) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (&bytes[..3], &bytes[3..])
    } else {
        (&[], bytes)
    }
}

#[cfg(windows)]
pub(crate) fn steam_root() -> Option<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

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
pub(crate) fn steam_root() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    [format!("{home}/.steam/steam"), format!("{home}/.local/share/Steam")]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_dir())
}

/// 当前登录的账号（`ActiveProcess\ActiveUser` 就是 userdata 目录名）。
#[cfg(windows)]
pub(crate) fn registry_active_user() -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam\ActiveProcess")
        .ok()?;
    let id: u32 = key.get_value("ActiveUser").ok()?;
    (id != 0).then(|| id.to_string())
}

#[cfg(not(windows))]
pub(crate) fn registry_active_user() -> Option<String> {
    None
}

/// 账号目录：优先注册表里的当前账号，否则取最近改过配置的那个。
fn active_account(root: &Path) -> Option<String> {
    if let Some(id) = registry_active_user() {
        let dir = root.join("userdata").join(&id);
        if dir.is_dir() {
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

/// Steam 主进程在不在跑。
///
/// 查不到（tasklist 被拦、系统没有这个命令）时返回 `false`：这里只是防手滑，
/// 不该因为探测失败把同步整条路堵死——真写坏了还有备份。
#[cfg(windows)]
pub(crate) fn steam_running() -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq steam.exe", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .to_ascii_lowercase()
            .contains("steam.exe"),
        Err(_) => false,
    }
}

#[cfg(not(windows))]
pub(crate) fn steam_running() -> bool {
    // 非 Windows 没有 tasklist，保守当作没在跑
    false
}

/* ---------------- VDF：带位置的最小解析器 ---------------- */

#[derive(Debug, Clone)]
enum Tok {
    Str { text: String, start: usize, end: usize },
    Open(usize),
    Close(usize),
}

struct Node {
    key: String,
    /// 键名（含引号）在原文里的区间
    key_start: usize,
    /// 值（含引号）的区间；块节点为 `None`
    value: Option<(usize, usize)>,
    /// 值本身（去掉引号、解开转义）
    value_text: Option<String>,
    /// 块内容区间：`{` 之后到 `}` 之前
    body: Option<(usize, usize)>,
    children: Vec<Node>,
}

fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // `//` 行注释（Steam 自己写的不多，手改过的常有）
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        match b {
            b'{' => {
                out.push(Tok::Open(i));
                i += 1;
            }
            b'}' => {
                out.push(Tok::Close(i));
                i += 1;
            }
            b'"' => {
                let start = i;
                i += 1;
                let mut text = String::new();
                while i < bytes.len() {
                    match bytes[i] {
                        b'\\' if i + 1 < bytes.len() => {
                            match bytes[i + 1] {
                                b'n' => {
                                    text.push('\n');
                                    i += 2;
                                }
                                b't' => {
                                    text.push('\t');
                                    i += 2;
                                }
                                b'"' => {
                                    text.push('"');
                                    i += 2;
                                }
                                b'\\' => {
                                    text.push('\\');
                                    i += 2;
                                }
                                // 不认识的转义：原样留着，别把那个字节当 ASCII 吃掉
                                _ => {
                                    text.push('\\');
                                    i += 1;
                                }
                            }
                        }
                        b'"' => {
                            i += 1;
                            break;
                        }
                        _ => {
                            let ch = src[i..].chars().next().ok_or("字符串截断")?;
                            text.push(ch);
                            i += ch.len_utf8();
                        }
                    }
                }
                out.push(Tok::Str {
                    text,
                    start,
                    end: i,
                });
            }
            _ => {
                // 裸 token：极少数手写文件里键名不加引号，按到空白为止读
                let start = i;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'{' | b'}' | b'"')
                {
                    i += 1;
                }
                out.push(Tok::Str {
                    text: src[start..i].to_string(),
                    start,
                    end: i,
                });
            }
        }
    }
    Ok(out)
}

fn parse_nodes(src: &str) -> Result<Vec<Node>, String> {
    let toks = tokenize(src)?;
    let mut i = 0;
    let nodes = parse_block(&toks, &mut i, false)?;
    Ok(nodes)
}

fn parse_block(toks: &[Tok], i: &mut usize, nested: bool) -> Result<Vec<Node>, String> {
    let mut out = Vec::new();
    while *i < toks.len() {
        match &toks[*i] {
            Tok::Close(_) => {
                if nested {
                    *i += 1;
                    return Ok(out);
                }
                return Err("多出来一个 `}`".to_string());
            }
            Tok::Open(_) => return Err("`{` 前面没有键名".to_string()),
            Tok::Str {
                text,
                start,
                end: _,
            } => {
                let (key, key_start) = (text.clone(), *start);
                *i += 1;
                match toks.get(*i) {
                    Some(Tok::Open(open_pos)) => {
                        let open = *open_pos;
                        *i += 1;
                        let children = parse_block(toks, i, true)?;
                        let close = match toks.get(*i - 1) {
                            Some(Tok::Close(pos)) => *pos,
                            _ => return Err(format!("块 `{key}` 没闭合")),
                        };
                        out.push(Node {
                            key,
                            key_start,
                            value: None,
                            value_text: None,
                            body: Some((open + 1, close)),
                            children,
                        });
                    }
                    Some(Tok::Str {
                        text: v,
                        start: vs,
                        end: ve,
                    }) => {
                        out.push(Node {
                            key,
                            key_start,
                            value: Some((*vs, *ve)),
                            value_text: Some(v.clone()),
                            body: None,
                            children: Vec::new(),
                        });
                        *i += 1;
                    }
                    _ => return Err(format!("键 `{key}` 后面既不是值也不是块")),
                }
            }
        }
    }
    if nested {
        Err("文件在块里就结束了".to_string())
    } else {
        Ok(out)
    }
}

fn find<'a>(nodes: &'a [Node], key: &str) -> Option<&'a Node> {
    nodes
        .iter()
        .find(|n| n.key.eq_ignore_ascii_case(key))
}

/// 按 `UserLocalConfigStore/Software/Valve/Steam` 走一遍，拿到 Steam 块。
fn steam_block(nodes: &[Node]) -> Option<&Node> {
    let root = find(nodes, "UserLocalConfigStore")?;
    let software = find(&root.children, "Software")?;
    let valve = find(&software.children, "Valve")?;
    find(&valve.children, "Steam")
}

/// 只读：现在 Steam 里配的是哪串。
pub fn read_launch_options(text: &str) -> Result<Option<String>, String> {
    let nodes = parse_nodes(text)?;
    let Some(steam) = steam_block(&nodes) else {
        return Ok(None);
    };
    let Some(apps) = find(&steam.children, "apps") else {
        return Ok(None);
    };
    let Some(app) = find(&apps.children, APP_ID) else {
        return Ok(None);
    };
    Ok(find(&app.children, "LaunchOptions").and_then(|n| n.value_text.clone()))
}

/// 改一小段：返回（新全文，改之前的启动选项）。
fn edit_launch_options(
    text: &str,
    value: Option<&str>,
) -> Result<(String, Option<String>), String> {
    let nodes = parse_nodes(text)?;
    let steam = steam_block(&nodes).ok_or("没有 UserLocalConfigStore/Software/Valve/Steam")?;
    let apps = find(&steam.children, "apps").ok_or("Steam 块里没有 apps")?;

    let Some(app) = find(&apps.children, APP_ID) else {
        // 这个账号还没给 550 存过任何配置：没有就什么都不用做
        let Some(value) = value else {
            return Ok((text.to_string(), None));
        };
        let insert_at = apps.body.ok_or("apps 不是块")?.1;
        let indent = indent_of(text, insert_at);
        let app_indent = format!("{indent}\t");
        let opt_indent = format!("{app_indent}\t");
        let snippet = format!(
            "{app_indent}\"{APP_ID}\"\n{app_indent}{{\n{opt_indent}\"LaunchOptions\"\t\t\"{}\"\n{app_indent}}}\n{indent}",
            escape(value)
        );
        let mut out = String::with_capacity(text.len() + snippet.len());
        out.push_str(&text[..insert_at]);
        out.push_str(&snippet);
        out.push_str(&text[insert_at..]);
        return Ok((out, None));
    };

    let previous = find(&app.children, "LaunchOptions").and_then(|n| n.value_text.clone());

    match (find(&app.children, "LaunchOptions"), value) {
        // 原来就有，换成新值：只替换引号之间那一段
        (Some(node), Some(value)) => {
            let (vs, ve) = node.value.ok_or("LaunchOptions 不是字符串")?;
            let mut out = String::with_capacity(text.len() + value.len());
            out.push_str(&text[..vs]);
            out.push('"');
            out.push_str(&escape(value));
            out.push('"');
            out.push_str(&text[ve..]);
            Ok((out, previous))
        }
        // 要清空：整行删掉（包括行尾换行），别留一堆空行
        (Some(node), None) => {
            let (_, ve) = node.value.ok_or("LaunchOptions 不是字符串")?;
            let start = line_start(text, node.key_start);
            let end = line_end(text, ve);
            let mut out = String::with_capacity(text.len());
            out.push_str(&text[..start]);
            out.push_str(&text[end..]);
            Ok((out, previous))
        }
        // 原来没有，插在这个块的 `}` 前面
        (None, Some(value)) => {
            let close = app.body.ok_or("550 不是块")?.1;
            let indent = indent_of(text, close);
            let child_indent = format!("{indent}\t");
            let snippet = format!(
                "{child_indent}\"LaunchOptions\"\t\t\"{}\"\n{indent}",
                escape(value)
            );
            let mut out = String::with_capacity(text.len() + snippet.len());
            out.push_str(&text[..close]);
            out.push_str(&snippet);
            out.push_str(&text[close..]);
            Ok((out, previous))
        }
        // 本来没有、也不写：什么都不用做
        (None, None) => Ok((text.to_string(), previous)),
    }
}

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn line_start(text: &str, pos: usize) -> usize {
    text[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn line_end(text: &str, pos: usize) -> usize {
    text[pos..]
        .find('\n')
        .map(|i| pos + i + 1)
        .unwrap_or(text.len())
}

/// 取 `pos` 所在行、`pos` 之前那段空白（当缩进用）。
fn indent_of(text: &str, pos: usize) -> String {
    text[line_start(text, pos)..pos]
        .chars()
        .take_while(|c| *c == '\t' || *c == ' ')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n\t\t\t\t\t\"550\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"-novid\"\n\t\t\t\t\t\t\"LastPlayed\"\t\t\"1700000000\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";

    #[test]
    fn replaces_existing_option() {
        let (out, prev) = edit_launch_options(SAMPLE, Some("-console -novid")).unwrap();
        assert_eq!(prev.as_deref(), Some("-novid"));
        assert_eq!(read_launch_options(&out).unwrap().as_deref(), Some("-console -novid"));
        // 别的键一个都不能动
        assert!(out.contains("\"LastPlayed\"\t\t\"1700000000\""));
    }

    #[test]
    fn removes_key_when_cleared() {
        let (out, prev) = edit_launch_options(SAMPLE, None).unwrap();
        assert_eq!(prev.as_deref(), Some("-novid"));
        assert_eq!(read_launch_options(&out).unwrap(), None);
        assert!(!out.contains("LaunchOptions"));
        assert!(out.contains("\"LastPlayed\""));
    }

    #[test]
    fn inserts_key_when_missing() {
        let no_opt = SAMPLE.replace("\t\t\t\t\t\t\"LaunchOptions\"\t\t\"-novid\"\n", "");
        let (out, prev) = edit_launch_options(&no_opt, Some("-windowed")).unwrap();
        assert_eq!(prev, None);
        assert_eq!(read_launch_options(&out).unwrap().as_deref(), Some("-windowed"));
    }

    #[test]
    fn creates_app_block_when_missing() {
        let no_app = SAMPLE.replace(
            "\t\t\t\t\t\"550\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"-novid\"\n\t\t\t\t\t\t\"LastPlayed\"\t\t\"1700000000\"\n\t\t\t\t\t}\n",
            "",
        );
        let (out, prev) = edit_launch_options(&no_app, Some("-dev")).unwrap();
        assert_eq!(prev, None);
        assert_eq!(read_launch_options(&out).unwrap().as_deref(), Some("-dev"));
        // 插入后结构还是完整的：能解析、apps 之后还有两层收尾括号
        assert!(parse_nodes(&out).is_ok());
    }

    #[test]
    fn escapes_quotes_and_backslashes() {
        let (out, _) = edit_launch_options(SAMPLE, Some(r#"-path "D:\mods""#)).unwrap();
        // 写进去的必须是转义后的，解析回来还是原文
        assert!(out.contains(r#"-path \"D:\\mods\""#));
        assert_eq!(
            read_launch_options(&out).unwrap().as_deref(),
            Some(r#"-path "D:\mods""#)
        );
    }

    #[test]
    fn handles_crlf_files() {
        // 有些机器上 localconfig.vdf 是 CRLF；删行时不能把 `\r` 留成空行
        let crlf = SAMPLE.replace('\n', "\r\n");
        let (out, prev) = edit_launch_options(&crlf, None).unwrap();
        assert_eq!(prev.as_deref(), Some("-novid"));
        assert!(!out.contains("LaunchOptions"));
        assert!(out.contains("\"LastPlayed\"\t\t\"1700000000\"\r\n"));
    }

    #[test]
    fn missing_steam_block_is_an_error() {
        let text = "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t}\n}\n";
        assert!(edit_launch_options(text, Some("-dev")).is_err());
    }

    #[test]
    fn no_change_when_nothing_to_write() {
        let no_app = SAMPLE.replace(
            "\t\t\t\t\t\"550\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"-novid\"\n\t\t\t\t\t\t\"LastPlayed\"\t\t\"1700000000\"\n\t\t\t\t\t}\n",
            "",
        );
        let (out, prev) = edit_launch_options(&no_app, None).unwrap();
        assert_eq!(out, no_app);
        assert_eq!(prev, None);
    }
}
