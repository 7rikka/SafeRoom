#![allow(dead_code)]

//! 极简 KeyValues（VDF）解析器。
//!
//! Source 引擎的 `addoninfo.txt`、`addonlist.txt`、Steam 的 `libraryfolders.vdf`
//! 都是这种格式：
//!
//! ```text
//! "AddonList"
//! {
//!     "my_addon.vpk"      "1"
//! }
//! ```
//!
//! 为了保持键的顺序、并允许同名键重复出现（addonlist 里不会重复，但 VDF 允许），
//! 使用 `Vec<(String, KvValue)>` 而不是 `HashMap`。

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq)]
pub enum KvValue {
    Str(String),
    Obj(KvObject),
}

impl KvValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            KvValue::Str(s) => Some(s),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_obj(&self) -> Option<&KvObject> {
        match self {
            KvValue::Obj(o) => Some(o),
            _ => None,
        }
    }
}

pub type KvObject = Vec<(String, KvValue)>;

/// 在对象里按键名取值（大小写不敏感，Source 引擎本身就不区分）。
pub fn get<'a>(obj: &'a KvObject, key: &str) -> Option<&'a KvValue> {
    obj.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

/// 在对象里按键名取字符串值。
pub fn get_str<'a>(obj: &'a KvObject, key: &str) -> Option<&'a str> {
    get(obj, key).and_then(|v| v.as_str())
}

/// 依次尝试多个候选键名，返回第一个非空字符串。
pub fn get_first_str<'a>(obj: &'a KvObject, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(v) = get_str(obj, key) {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

/// 解析整个文档，返回根对象（顶层所有 `key value` 对）。
pub fn parse(src: &str) -> AppResult<KvObject> {
    let src = src.trim_start_matches('\u{feff}');
    let bytes = src.as_bytes();
    let mut p = Parser {
        s: bytes,
        i: 0,
        depth: 0,
    };
    p.parse_object(false)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
}

const MAX_DEPTH: usize = 32;

impl<'a> Parser<'a> {
    fn parse_object(&mut self, nested: bool) -> AppResult<KvObject> {
        if self.depth > MAX_DEPTH {
            return Err(AppError::parse("KeyValues 嵌套层级过深"));
        }
        let mut out: KvObject = Vec::new();

        loop {
            self.skip_ws_and_comments();
            if self.i >= self.s.len() {
                if nested {
                    return Err(AppError::parse("KeyValues 缺少结束的 '}'"));
                }
                break;
            }
            if self.s[self.i] == b'}' {
                if nested {
                    self.i += 1;
                    break;
                }
                return Err(AppError::parse("KeyValues 出现多余的 '}'"));
            }

            // 条件编译标记/平台标记（如 [$WIN32]、[!$X360]）直接跳过
            while self.i < self.s.len() && self.s[self.i] == b'[' {
                while self.i < self.s.len() && self.s[self.i] != b']' {
                    self.i += 1;
                }
                self.i += 1;
                self.skip_ws_and_comments();
            }

            let key = match self.next_token()? {
                Some(k) => k,
                None => break,
            };

            self.skip_ws_and_comments();
            if self.i >= self.s.len() {
                // 只有键没有值：视为空字符串
                out.push((key, KvValue::Str(String::new())));
                break;
            }

            if self.s[self.i] == b'{' {
                self.i += 1;
                self.depth += 1;
                let child = self.parse_object(true)?;
                self.depth -= 1;
                out.push((key, KvValue::Obj(child)));
            } else {
                let value = self.next_token()?.unwrap_or_default();
                // 跳过可能存在的尾随条件标记
                self.skip_ws_and_comments();
                while self.i < self.s.len() && self.s[self.i] == b'[' {
                    while self.i < self.s.len() && self.s[self.i] != b']' {
                        self.i += 1;
                    }
                    self.i += 1;
                    self.skip_ws_and_comments();
                }
                out.push((key, KvValue::Str(value)));
            }
        }

        Ok(out)
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            // // 行注释 与 /* 块注释 */
            if self.i + 1 < self.s.len() && self.s[self.i] == b'/' {
                if self.s[self.i + 1] == b'/' {
                    while self.i < self.s.len() && self.s[self.i] != b'\n' {
                        self.i += 1;
                    }
                    continue;
                }
                if self.s[self.i + 1] == b'*' {
                    self.i += 2;
                    while self.i + 1 < self.s.len()
                        && !(self.s[self.i] == b'*' && self.s[self.i + 1] == b'/')
                    {
                        self.i += 1;
                    }
                    self.i = (self.i + 2).min(self.s.len());
                    continue;
                }
            }
            break;
        }
    }

    /// 读取一个 token：带引号的字符串，或不带引号的裸词。
    fn next_token(&mut self) -> AppResult<Option<String>> {
        if self.i >= self.s.len() {
            return Ok(None);
        }
        if self.s[self.i] == b'"' {
            self.i += 1;
            let mut buf: Vec<u8> = Vec::new();
            while self.i < self.s.len() {
                let b = self.s[self.i];
                if b == b'\\' {
                    // VDF 只把 `\\` 和 `\"` 当转义。路径里的反斜杠（如
                    // `workshop\123.vpk`）必须原样保留，否则键名会被改坏。
                    match self.s.get(self.i + 1).copied() {
                        Some(b'\\') => {
                            buf.push(b'\\');
                            self.i += 2;
                            continue;
                        }
                        Some(b'"') => {
                            buf.push(b'"');
                            self.i += 2;
                            continue;
                        }
                        _ => {
                            buf.push(b'\\');
                            self.i += 1;
                            continue;
                        }
                    }
                }
                if b == b'"' {
                    self.i += 1;
                    return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
                }
                buf.push(b);
                self.i += 1;
            }
            // 引号未闭合，宽松处理：返回已读内容
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }

        let start = self.i;
        while self.i < self.s.len() {
            let b = self.s[self.i];
            if b.is_ascii_whitespace() || b == b'{' || b == b'}' || b == b'"' {
                break;
            }
            self.i += 1;
        }
        if start == self.i {
            // 遇到无法识别的字符，跳过以避免死循环
            self.i += 1;
            return Ok(Some(String::new()));
        }
        Ok(Some(
            String::from_utf8_lossy(&self.s[start..self.i]).into_owned(),
        ))
    }
}

/// 把字符串转义成 VDF 可用的带引号形式。
///
/// 反斜杠不转义：游戏自己写的 `addonlist.txt` 里就是 `"workshop\123.vpk"`，
/// 写成 `\\` 反而会让路径对不上。只有引号需要转义。
pub fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_addonlist() {
        let src = "\u{feff}\"AddonList\"\n{\n\t\"a.vpk\"\t\t\"1\"\n\t\"workshop/123.vpk\"\t\t\"0\"\n}\n";
        let root = parse(src).unwrap();
        let list = get(&root, "AddonList").and_then(|v| v.as_obj()).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(get_str(list, "a.vpk"), Some("1"));
        assert_eq!(get_str(list, "workshop/123.vpk"), Some("0"));
    }

    #[test]
    fn parses_nested_with_comments() {
        let src = r#"
        // 注释
        "AppState"
        {
            "appid"    "550"
            /* 块注释 */
            "nested" { "k" "v" }
        }
        "#;
        let root = parse(src).unwrap();
        let obj = get(&root, "appstate").and_then(|v| v.as_obj()).unwrap();
        assert_eq!(get_str(obj, "appid"), Some("550"));
        let nested = get(obj, "nested").and_then(|v| v.as_obj()).unwrap();
        assert_eq!(get_str(nested, "k"), Some("v"));
    }

    #[test]
    fn quotes_values() {
        assert_eq!(quote(r#"a"b"#), r#""a\"b""#);
        // 路径里的单个反斜杠必须原样保留
        assert_eq!(quote(r"workshop\123.vpk"), r#""workshop\123.vpk""#);
    }

    #[test]
    fn keeps_path_backslashes() {
        // 游戏写出来的真实格式
        let src = "\"AddonList\"\n{\n\t\"workshop\\3482847628.vpk\"\t\t\"1\"\n}\n";
        let root = parse(src).unwrap();
        let list = get(&root, "AddonList").and_then(|v| v.as_obj()).unwrap();
        assert_eq!(get_str(list, r"workshop\3482847628.vpk"), Some("1"));
        assert_eq!(list[0].0, r"workshop\3482847628.vpk");

        // `\\` 仍然当转义（libraryfolders.vdf 的路径长这样）
        let vdf = "\"libraryfolders\"\n{\n\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n}\n";
        let root = parse(vdf).unwrap();
        let libs = get(&root, "libraryfolders").and_then(|v| v.as_obj()).unwrap();
        assert_eq!(get_str(libs, "path"), Some(r"D:\SteamLibrary"));
    }
}
