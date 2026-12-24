//! 工坊简介 BBCode → 结构化「块 + 片段」（对应原版 `src/bbcode.ts`）。
//!
//! 接口给的 `description` 是作者写的 BBCode 原文：`[h1]` `[b]` `[color=#66c0f4]` `[list][*]`
//! 在网页端有排版，直接压成纯文本就全丢了。这里只做解析不拼 HTML，输出纯数据，
//! 由 `views/workshop.rs` 用 `rune::rich` 画成带样式的文字。

/// 一段同格式的文字（链接、加粗、颜色…）
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineSpan {
    pub text: String,
    pub url: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// 已校验的颜色：`#rgb` / `#rrggbb` / `#rrggbbaa` 或纯字母颜色名
    pub color: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    P,
    H1,
    H2,
    H3,
    Li,
    Quote,
    Hr,
    Img,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub kind: BlockKind,
    pub spans: Vec<InlineSpan>,
    /// 列表层级（`[list]` 嵌套），0 起
    pub level: usize,
    /// `[hr]` / `[img]` 用
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct Style {
    url: Option<String>,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    color: Option<String>,
}

pub fn is_cjk(c: char) -> bool {
    ('\u{3400}'..='\u{4dbf}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c)
}

/// 中日韩汉字占比（空白不计）：判断一份简介「是不是中文写的」
pub fn cjk_ratio(s: &str) -> f32 {
    let mut total = 0usize;
    let mut cjk = 0usize;
    for ch in s.chars() {
        if ch.is_whitespace() {
            continue;
        }
        total += 1;
        if is_cjk(ch) {
            cjk += 1;
        }
    }
    if total == 0 {
        0.0
    } else {
        cjk as f32 / total as f32
    }
}

/// 颜色白名单：`#rgb` / `#rgba` / `#rrggbb` / `#rrggbbaa` 或 3–20 位纯字母颜色名。
fn safe_color(raw: &str) -> Option<String> {
    let value = raw.trim();
    if let Some(h) = value.strip_prefix('#') {
        if matches!(h.len(), 3 | 4 | 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(value.to_ascii_lowercase());
        }
        return None;
    }
    if (3..=20).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Some(value.to_ascii_lowercase());
    }
    None
}

/// 只放行 http(s)：简介是别人写的，`steam://` / `file://` 一律不当链接
fn safe_url(raw: &str) -> Option<String> {
    let url = raw.trim().trim_matches('"');
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")).then(|| url.to_owned())
}

/// 拆 `[b]` `[url=…]` `/h1` 这类标签；返回值不带方括号。标签不跨行。
fn read_tag(src: &str, at: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    if at >= bytes.len() || bytes[at] != b'[' {
        return None;
    }
    let close = src[at + 1..].find(']')? + at + 1;
    let inner = &src[at + 1..close];
    if inner.contains('\n') || inner.len() > 200 {
        return None;
    }
    Some((inner.to_owned(), close + 1))
}

fn push_span(spans: &mut Vec<InlineSpan>, chunk: &str, url: Option<&str>, style: &Style) {
    if chunk.is_empty() {
        return;
    }
    let same = spans
        .last()
        .map(|last| {
            last.url.as_deref() == url
                && last.bold == style.bold
                && last.italic == style.italic
                && last.underline == style.underline
                && last.strike == style.strike
                && last.color == style.color
        })
        .unwrap_or(false);
    if same {
        if let Some(last) = spans.last_mut() {
            last.text.push_str(chunk);
            return;
        }
    }
    spans.push(InlineSpan {
        text: chunk.to_owned(),
        url: url.map(str::to_owned),
        bold: style.bold,
        italic: style.italic,
        underline: style.underline,
        strike: style.strike,
        color: style.color.clone(),
    });
}

fn is_url_breaker(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '<' | '>'
                | '"'
                | '\''
                | '`'
                | '，'
                | '。'
                | '、'
                | '；'
                | '：'
                | '！'
                | '？'
                | '（'
                | '）'
                | '《'
                | '》'
                | '「'
                | '」'
                | '『'
                | '』'
                | '【'
                | '】'
        )
}

fn is_url_tail(ch: char) -> bool {
    matches!(ch, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '>' | '\'' | '"')
}

/// 落一段正文：已经在 `[url]` 里的整段当链接；否则把裸地址切成可点的链接。
fn push_text(spans: &mut Vec<InlineSpan>, text: &str, style: &Style) {
    if text.is_empty() {
        return;
    }
    if let Some(u) = &style.url {
        push_span(spans, text, Some(u.as_str()), style);
        return;
    }
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut last = 0usize;
    let mut i = 0usize;
    while i < text.len() {
        let scheme_len = if bytes[i] == b'h' {
            if lower[i..].starts_with("https://") {
                8
            } else if lower[i..].starts_with("http://") {
                7
            } else {
                0
            }
        } else {
            0
        };
        if scheme_len == 0 {
            let ch = text[i..].chars().next().unwrap();
            i += ch.len_utf8();
            continue;
        }
        let mut j = i + scheme_len;
        while j < text.len() {
            let ch = text[j..].chars().next().unwrap();
            if is_url_breaker(ch) {
                break;
            }
            j += ch.len_utf8();
        }
        let mut end = j;
        while end > i {
            let ch = text[i..end].chars().next_back().unwrap();
            if is_url_tail(ch) {
                end -= ch.len_utf8();
            } else {
                break;
            }
        }
        if end > i + scheme_len {
            if i > last {
                push_span(spans, &text[last..i], None, style);
            }
            let raw = &text[i..end];
            push_span(spans, raw, Some(raw), style);
            last = end;
            i = end;
        } else {
            i += scheme_len;
        }
    }
    if last < text.len() {
        push_span(spans, &text[last..], None, style);
    }
}

fn find_ci(haystack: &str, needle_lower: &str) -> Option<usize> {
    let lower = haystack.to_ascii_lowercase();
    lower.find(needle_lower)
}

/// 解析一行正文里的内联标签
fn parse_inline(line: &str, base: &Style) -> Vec<InlineSpan> {
    let mut spans: Vec<InlineSpan> = Vec::new();
    let mut stack: Vec<(String, Style)> = Vec::new();
    let mut style = base.clone();
    let mut text = String::new();
    let mut i = 0usize;

    macro_rules! flush {
        () => {
            if !text.is_empty() {
                push_text(&mut spans, &text, &style);
                text.clear();
            }
        };
    }

    while i < line.len() {
        let Some((raw_tag, end)) = read_tag(line, i) else {
            let ch = line[i..].chars().next().unwrap();
            text.push(ch);
            i += ch.len_utf8();
            continue;
        };
        i = end;
        let raw = raw_tag.trim();
        let lower = raw.to_ascii_lowercase();

        if lower == "noparse" || lower == "code" {
            let close_tag = format!("[/{lower}]");
            let rest_lower = line[i..].to_ascii_lowercase();
            let (body, next) = match rest_lower.find(&close_tag) {
                Some(rel) => (line[i..i + rel].to_owned(), i + rel + close_tag.len()),
                None => (line[i..].to_owned(), line.len()),
            };
            if lower == "code" {
                flush!();
                spans.push(InlineSpan { text: body, ..Default::default() });
            } else {
                text.push_str(&body);
            }
            i = next;
            continue;
        }

        if let Some(name) = lower.strip_prefix('/') {
            // 弹出到最近的同名标签（作者偶尔漏写闭合，不能因此丢掉整行）
            if let Some(k) = stack.iter().rposition(|(n, _)| n == name) {
                flush!();
                style = stack[k].1.clone();
                stack.truncate(k);
            }
            continue;
        }

        let (name_raw, value_raw) = match raw.find('=') {
            Some(eq) => (&raw[..eq], raw[eq + 1..].trim().trim_matches('"')),
            None => (raw, ""),
        };
        let name = name_raw.to_ascii_lowercase();

        if matches!(name.as_str(), "b" | "i" | "u" | "s" | "strike" | "color" | "url") {
            // `[url]地址[/url]` 不带参数时，正文本身就是地址
            if name == "url" && value_raw.is_empty() {
                let rest_lower = line[i..].to_ascii_lowercase();
                if let Some(rel) = rest_lower.find("[/url]") {
                    let body = &line[i..i + rel];
                    if let Some(href) = safe_url(body) {
                        flush!();
                        push_span(&mut spans, body, Some(href.as_str()), &style);
                        i = i + rel + "[/url]".len();
                        continue;
                    }
                }
            }
            flush!();
            stack.push((name.clone(), style.clone()));
            let mut next = style.clone();
            match name.as_str() {
                "b" => next.bold = true,
                "i" => next.italic = true,
                "u" => next.underline = true,
                "s" | "strike" => next.strike = true,
                "color" => next.color = safe_color(value_raw),
                "url" => next.url = safe_url(value_raw),
                _ => {}
            }
            style = next;
            continue;
        }
        // 其余标签（`[list]` `[table]` `[size]` `[video]` …）在这里没有内联意义，
        // 直接吃掉标签本身、保留正文
    }
    flush!();
    spans
}

/// 纯文本简介兜底：把裸地址切成「文字 + 链接」的分段（没有 BBCode 原文时用）
pub fn linkify_spans(text: &str) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    push_text(&mut out, text, &Style::default());
    out
}

fn heading_level(line: &str) -> Option<u8> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("[h1]") || lower.contains("[/h1]") {
        Some(1)
    } else if lower.contains("[h2]") || lower.contains("[/h2]") {
        Some(2)
    } else if lower.contains("[h3]") || lower.contains("[/h3]") {
        Some(3)
    } else {
        None
    }
}

fn is_blank_block(b: &Block) -> bool {
    b.kind == BlockKind::P && b.spans.is_empty()
}

/// 剥掉所有 `[img]…[/img]`，只保留文本（给行内混排用）
fn strip_img_tags(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    loop {
        let Some(open) = find_ci(rest, "[img]") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..open]);
        let after = &rest[open + 5..];
        match find_ci(after, "[/img]") {
            Some(close) => rest = &after[close + 6..],
            None => break,
        }
    }
    out
}

/// 把 `[url=图][img]图[/img][/url]` 外面的 `[url]` 剥掉，别让整行退化成一条指向图片的链接
fn unwrap_url_around_img(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    loop {
        let Some(open) = find_ci(rest, "[url=") else {
            out.push_str(rest);
            break;
        };
        // `[url=...]` 开标签到 `]`
        let Some(gt) = rest[open..].find(']') else {
            out.push_str(rest);
            break;
        };
        let body_start = open + gt + 1;
        let after = &rest[body_start..];
        let trimmed = after.trim_start();
        let ws_len = after.len() - trimmed.len();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("[img]") {
            if let Some(img_close) = find_ci(trimmed, "[/img]") {
                let img_end = 5 + img_close + 6;
                let tail = &trimmed[img_end..];
                let tail_trim = tail.trim_start();
                let tail_ws = tail.len() - tail_trim.len();
                if tail_trim.to_ascii_lowercase().starts_with("[/url]") {
                    out.push_str(&rest[..open]);
                    out.push_str(&trimmed[..img_end]);
                    rest = &tail[tail_ws + 6..];
                    let _ = ws_len;
                    continue;
                }
            }
        }
        out.push_str(&rest[..body_start]);
        rest = after;
    }
    out
}

/// 去掉 `[tag]` / `[/tag]` 本身（大小写不敏感），保留区间外的文字
fn remove_tag_ci(line: &str, tag_lower: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    let open = format!("[{tag_lower}]");
    let close = format!("[/{tag_lower}]");
    loop {
        let a = find_ci(rest, &open);
        let b = find_ci(rest, &close);
        let hit = match (a, b) {
            (Some(x), Some(y)) if x <= y => Some((x, open.len())),
            (Some(_), Some(y)) => Some((y, close.len())),
            (Some(x), None) => Some((x, open.len())),
            (None, Some(y)) => Some((y, close.len())),
            (None, None) => None,
        };
        match hit {
            Some((at, len)) => {
                out.push_str(&rest[..at]);
                rest = &rest[at + len..];
            }
            None => {
                out.push_str(rest);
                break;
            }
        }
    }
    out
}

/// 去掉行内所有 `[quote…]` / `[/quote]`（带参数写法也认）
fn strip_quote_tags(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    loop {
        let Some(open) = find_ci(rest, "[quote") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..open]);
        let Some(rel) = rest[open..].find(']') else {
            break;
        };
        rest = &rest[open + rel + 1..];
    }
    remove_tag_ci(&out, "quote")
}

/// BBCode 原文 → 渲染块。按行切块：工坊作者就是一行一行写的。
pub fn parse(src: &str) -> Vec<Block> {
    let text = src.replace("\r\n", "\n").replace('\r', "\n");
    let mut blocks: Vec<Block> = Vec::new();
    let mut list_depth: i32 = 0;
    let mut blank = false;

    for raw_line in text.split('\n') {
        let mut line = raw_line.trim_end().to_owned();
        let lower_line = line.to_ascii_lowercase();

        if lower_line.contains("[list") {
            list_depth += 1;
        }
        if lower_line.contains("[/list]") {
            list_depth = (list_depth - 1).max(0);
        }

        if line.trim().is_empty() {
            if !blocks.is_empty() && !blank {
                blocks.push(Block {
                    kind: BlockKind::P,
                    spans: Vec::new(),
                    level: 0,
                    url: None,
                });
                blank = true;
            }
            continue;
        }

        // 分隔线
        if line.trim().eq_ignore_ascii_case("[hr]") || lower_line.contains("[hr]") {
            line = remove_tag_ci(&line, "hr");
            blocks.push(Block { kind: BlockKind::Hr, spans: Vec::new(), level: 0, url: None });
            blank = false;
            if line.trim().is_empty() {
                continue;
            }
        }

        // 图片：整行 / 夹在正文里
        let mut unwrapped = unwrap_url_around_img(&line);
        if find_ci(&unwrapped, "[img]").is_some() {
            // 按 [img]…[/img] 拆成交替的「文字、图、文字、图…」
            let mut segs: Vec<Result<String, String>> = Vec::new();
            let mut rest = unwrapped.as_str();
            loop {
                let Some(open) = find_ci(rest, "[img]") else {
                    if !rest.is_empty() {
                        segs.push(Ok(rest.to_owned()));
                    }
                    break;
                };
                if open > 0 {
                    segs.push(Ok(rest[..open].to_owned()));
                }
                let after = &rest[open + 5..];
                match find_ci(after, "[/img]") {
                    Some(close) => {
                        segs.push(Err(after[..close].to_owned()));
                        rest = &after[close + 6..];
                    }
                    None => {
                        segs.push(Ok(rest[open..].to_owned()));
                        break;
                    }
                }
            }
            for seg in segs {
                match seg {
                    Err(raw_url) => match safe_url(&raw_url) {
                        Some(url) => blocks.push(Block {
                            kind: BlockKind::Img,
                            spans: Vec::new(),
                            level: 0,
                            url: Some(url),
                        }),
                        None => {
                            let t = raw_url.trim();
                            if !t.is_empty() {
                                blocks.push(Block {
                                    kind: BlockKind::P,
                                    spans: vec![InlineSpan { text: t.to_owned(), ..Default::default() }],
                                    level: 0,
                                    url: None,
                                });
                            }
                        }
                    },
                    Ok(txt) => {
                        if !txt.trim().is_empty() {
                            let spans = parse_inline(&txt, &Style::default());
                            if !spans.is_empty() {
                                blocks.push(Block { kind: BlockKind::P, spans, level: 0, url: None });
                            }
                        }
                    }
                }
            }
            blank = false;
            continue;
        }

        // 行首 `[*]`：列表项，一行多个也拆开
        if line.trim_start().starts_with("[*]") {
            let no_close = line.replace("[/*]", "");
            let mut parts: Vec<&str> = no_close.split("[*]").collect();
            if parts.first().map(|p| p.trim().is_empty()).unwrap_or(false) {
                parts.remove(0);
            }
            for part in parts {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                blocks.push(Block {
                    kind: BlockKind::Li,
                    spans: parse_inline(part, &Style::default()),
                    level: (list_depth - 1).max(0) as usize,
                    url: None,
                });
            }
            blank = false;
            continue;
        }

        if let Some(level) = heading_level(&line) {
            let spans = parse_inline(&line, &Style::default());
            if !spans.is_empty() {
                let kind = match level {
                    1 => BlockKind::H1,
                    2 => BlockKind::H2,
                    _ => BlockKind::H3,
                };
                blocks.push(Block { kind, spans, level: 0, url: None });
                blank = false;
            }
            continue;
        }

        if line.trim_start().to_ascii_lowercase().starts_with("[quote") {
            let stripped = strip_quote_tags(&line);
            let spans = parse_inline(&stripped, &Style::default());
            if !spans.is_empty() {
                blocks.push(Block { kind: BlockKind::Quote, spans, level: 0, url: None });
                blank = false;
            }
            continue;
        }

        // 行内还夹着 [img] 的残片时（上面已处理），这里按普通段落解析
        unwrapped = strip_img_tags(&line);
        let spans = parse_inline(&unwrapped, &Style::default());
        if spans.is_empty() {
            continue;
        }
        blocks.push(Block { kind: BlockKind::P, spans, level: 0, url: None });
        blank = false;
    }

    while blocks.last().map(is_blank_block).unwrap_or(false) {
        blocks.pop();
    }
    blocks
}
