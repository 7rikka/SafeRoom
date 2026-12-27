//! SMX 容器与元数据解析（只读，带边界检查）。

use std::collections::BTreeMap;

use flate2::read::ZlibDecoder;
use std::io::Read;

use super::*;

const MAGIC: u32 = 0x5350_4646; // "FFPS"
const MAX_IMAGE: usize = 128 * 1024 * 1024;
// 大插件（如 l4d2_item_hint，.data 段 270KB）里可打印片段可达 1.6 万条以上，
// 而字节码真正引用的字符串常量集中在 .data 尾部。早期上限 8000 会在扫描到
// 一半时提前截断，导致后面被引用的字符串地址（如 `info_target`）查不到，
// 伪源码里只剩裸地址整数（`CreateEntityByName(0x43628, -1)`）。
// 上限放宽到 20 万，仍远小于单个 SMX 的合理字符串规模。
const MAX_STRINGS: usize = 200_000;

/// 解析后的内存镜像：段表、名称表、字节码、调试信息等都已解引用。
pub struct SmxImage {
    pub bytes: Vec<u8>,
    pub header: SmxHeader,
    pub sections: Vec<SmxSection>,
    pub sec: BTreeMap<String, (usize, usize)>,
    pub names: Vec<u8>,
    pub debug_names: Vec<u8>,
    pub data: Vec<u8>,
    pub data_base: usize,
    pub cells: Vec<i32>,
    pub pubs: Vec<SmxPublic>,
    pub pubvars: Vec<SmxPublic>,
    pub natives: Vec<String>,
    pub tags: Vec<(u32, String)>,
    pub methods: Vec<SmxMethod>,
    pub globals: Vec<SmxVar>,
    pub source_files: Vec<String>,
    /// 代码 cell 地址 → 源码行号
    pub lines: BTreeMap<u32, u32>,
    pub strings: Vec<SmxDataString>,
    /// 数据段地址 → 字符串（注释用）
    pub string_at: BTreeMap<u32, String>,
    pub enums: Vec<String>,
    pub classdefs: Vec<String>,
    pub file_name: String,
    /// `rtti.data` 段（类型签名 blob，用于解码全局变量的类型 ID）
    pub rtti_data: Vec<u8>,
    /// v1 `rtti.enumstructs` + `rtti.enumstruct_fields` 还原的 enum struct 定义
    pub enum_structs: Vec<EnumStructDef>,
}

/// enum struct 字段类型（按 SMX RTTI 编码解码）
#[derive(Clone, Debug)]
pub enum RttType {
    /// 基础类型（0x01 bool / 0x06 int / 0x0c float / 0x0e char 等）
    Scalar(u8),
    /// 定长数组 `T x[N]`
    FixedArray(u32, Box<RttType>),
    /// 动态数组 `T x[]`
    Array(Box<RttType>),
    /// 嵌套 enum struct（索引到 rtti.enumstructs）
    EnumStruct(u32),
    /// 其它未建模类型（function/class/typeset 等）
    Other,
}

#[derive(Clone, Debug)]
pub struct EnumStructField {
    pub name: String,
    pub ty: RttType,
    /// 字段相对结构体起点的偏移（单位 cell，1 cell = 4 字节）
    pub offset_cells: u32,
}

#[derive(Clone, Debug)]
pub struct EnumStructDef {
    pub name: String,
    /// 结构体总大小（cell 数）
    pub size_cells: u32,
    pub fields: Vec<EnumStructField>,
}

fn u8_at(b: &[u8], o: usize) -> Option<u8> {
    b.get(o).copied()
}
fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    let s = b.get(o..o.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    let s = b.get(o..o.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn i32_at(b: &[u8], o: usize) -> Option<i32> {
    u32_at(b, o).map(|v| v as i32)
}

/// SMX 字符串表里的文本多数是 UTF-8，但中文 Windows 下编译的老插件常用 GBK/CP936。
/// 先严格按 UTF-8 解，失败再用 GBK 回退；若两者都含无法解码的字节（如 CP1252 的
/// `0x99`/`0xB0`  trademark 字节），则用 `\u{e002}` 前缀 + 已转义的 ASCII 串表示，
/// 由 `decompile::sanitize` 原样输出成 `\xNN`，避免伪源码里出现 U+FFFD 且精确
/// 保留原始字节值。
fn decode_text(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => return s.to_string(),
        Err(_) => {}
    }
    let gbk = encoding_rs::GBK.decode(b).0.into_owned();
    if !gbk.contains('\u{fffd}') {
        return gbk;
    }
    let mut out = String::with_capacity(b.len() * 4 + 1);
    out.push('\u{e002}');
    for &c in b {
        match c {
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(c as char),
            _ => out.push_str(&format!("\\x{:02x}", c)),
        }
    }
    out
}

fn cstr(b: &[u8], off: usize) -> String {
    if off >= b.len() {
        return String::new();
    }
    let end = b[off..].iter().position(|&c| c == 0).map(|p| off + p).unwrap_or(b.len());
    decode_text(&b[off..end])
}

fn version_label(v: u16) -> String {
    match v {
        0x0101 => "0x0101 · SourcePawn 1.0 / SM 1.0".into(),
        0x0102 => "0x0102 · SourcePawn 1.1 / SM 1.1+".into(),
        0x0107 => "0x0107 · SourcePawn 1.7".into(),
        0x0113 => "0x0113 · SourcePawn 1.13".into(),
        0x0200 => "0x0200 · SourcePawn 2.0".into(),
        _ => format!("0x{v:04x} · 未知/更高版本"),
    }
}

fn vclass_label(v: u8) -> String {
    match v {
        0 => "global".into(),
        1 => "local".into(),
        2 => "static".into(),
        3 => "arg".into(),
        _ => format!("class{v}"),
    }
}

/// RTTI 行表：`<header_size, row_size, row_count>` + 连续定长行。
fn rtti_rows<'a>(b: &'a [u8], range: (usize, usize)) -> Option<(usize, usize, Vec<&'a [u8]>)> {
    let (off, size) = range;
    let s = b.get(off..off.checked_add(size)?)?;
    if s.len() < 12 {
        return None;
    }
    let hs = u32_at(s, 0)? as usize;
    let rs = u32_at(s, 4)? as usize;
    let rc = u32_at(s, 8)? as usize;
    if rs == 0 || hs.checked_add(rs.checked_mul(rc)?)? > s.len() || rc > 200_000 {
        return None;
    }
    let rows = (0..rc)
        .map(|i| &s[hs + i * rs..hs + (i + 1) * rs])
        .collect();
    Some((hs, rs, rows))
}

/// 识别编译器写在 `.data` 段开头的固定元数据块（构建时间戳 + `Core`/`core` +
/// 内置 native 名表 `GetFeatureStatus` … `Protobuf.AddMessage`），返回块尾偏移。
///
/// 识别方法：从偏移 16 起找第一段「密集标识符串表」——连续 ≥ 40 个
/// `[A-Za-z_][A-Za-z0-9_.]*` token，token 之间只隔 1~4 个 NUL。
/// 这段区间内的字节不是插件自己的字符串常量，必须排除在字符串表之外，
/// 否则 `256`(FCVAR_NOTIFY)、`1024`(ADMFLAG_*) 这类地址会撞上 `BfWriteFloat`
/// 之类的 native 名，反编译输出里冒出大量伪字符串字面量。
fn compiler_meta_end(data: &[u8]) -> usize {
    let n = data.len();
    let mut i = 16usize;
    while i < n && i < 600 {
        if !(data[i].is_ascii_alphabetic() || data[i] == b'_') {
            i += 1;
            continue;
        }
        let mut j = i;
        let mut toks = 0usize;
        let mut last_end = i;
        loop {
            let mut k = j;
            while k < n
                && (data[k].is_ascii_alphanumeric() || data[k] == b'_' || data[k] == b'.')
            {
                k += 1;
            }
            if k == j {
                break;
            }
            toks += 1;
            last_end = k;
            // token 后是 1~4 个 NUL，再紧跟下一个标识符才算同一张表
            let mut z = k;
            while z < n && data[z] == 0 && z - k <= 4 {
                z += 1;
            }
            if z == k || z - k > 4 || z >= n {
                break;
            }
            if !(data[z].is_ascii_alphabetic() || data[z] == b'_') {
                break;
            }
            j = z;
        }
        if toks >= 40 {
            // 块尾：最后一个 token 的结尾偏移（其后是 NUL 填充）
            return last_end;
        }
        i += 1;
    }
    0
}

fn extract_strings(
    data: &[u8],
    base: u32,
    data_refs: &std::collections::BTreeSet<u32>,
) -> (Vec<SmxDataString>, BTreeMap<u32, String>) {
    let mut out = Vec::new();
    let mut map = BTreeMap::new();
    let mut i = 0usize;
    let printable = |c: u8| {
        (c >= 0x20 && c != 0x7f)
            || c == b'\t'
            || c == b'\r'
            || c == b'\n'
            // SourceMod 聊天颜色控制码 \x01..\x07 常出现在字符串开头（如
            // "\x07FFD700[SKYNET]..."）。若把它们当非可打印字节跳过，串首地址
            // 会错开几个字节，字节码里引用的真实地址就匹配不到字符串表。
            // 另有一类翻译/提示前缀（\x01\x0b\x01\x03…，\x0b 垂直制表），
            // 同样要以串首地址为准，故把 0x08..=0x0d 也纳入（0x0a/0x0d 已含）。
            // ESC（\x1b）在 VDF/KeyValues 输出的转义序列里出现（`"...\x1bKill\x1b..."`），
            // 不纳入会把整条字符串从 ESC 处截断。
            || (0x01..=0x0d).contains(&c)
            || c == 0x1b
    };
    while i < data.len() && out.len() < MAX_STRINGS {
        let c = data[i];
        if !printable(c) {
            i += 1;
            continue;
        }
        let start = i;
        while i < data.len() && printable(data[i]) {
            i += 1;
        }
        // 短字符串（"pw"、"no"、"%t"、颜色码前缀 "\x07FFD700"）也是合法的字符串常量，
        // 字节码会直接引用它们的地址。只收 >=4 会把这类地址漏掉，伪源码里就剩下裸数字。
        // 2~3 字节的片段噪音较多，要求后面紧跟 NUL（真正的字符串常量都带终止符）。
        let nul_terminated = data.get(i) == Some(&0);
        // 0.3f 之类的 float 常量（位模式 `9a 99 99 3e`）高位字节会被当成可打印字节，
        // 与紧随其后的字符串（如 `CPistol`）连成一段，整段解码会带替换字符。
        // 这时在段内找最早的合法起点重新切出字符串：优先严格 UTF-8（中文串也是 UTF-8），
        // 退而求其次用 GBK 且要求首字节是可打印 ASCII。
        let mut s_ok: Option<(usize, String)> = {
            let s = decode_text(&data[start..i]);
            if !s.contains('\u{fffd}') { Some((start, s)) } else { None }
        };
        if s_ok.is_none() && nul_terminated {
            let seg = &data[start..i];
            let mut best_utf8: Option<(usize, String)> = None;
            let mut best_gbk: Option<(usize, String)> = None;
            for j in 1..seg.len() {
                let sub = &seg[j..];
                if sub.len() > 512 || sub.len() < 2 {
                    continue;
                }
                if let Ok(t) = std::str::from_utf8(sub) {
                    best_utf8 = Some((start + j, t.to_string()));
                    break;
                }
                if best_gbk.is_none() && sub[0] >= 0x20 && sub[0] != 0x7f {
                    let t = encoding_rs::GBK.decode(sub).0.into_owned();
                    if !t.contains('\u{fffd}') && !t.trim().is_empty() {
                        best_gbk = Some((start + j, t));
                    }
                }
            }
            s_ok = best_utf8.or(best_gbk);
        }
        // float 常量的位模式（如 50.0f = 00 00 48 42、0.3f = 9a 99 99 3e）高位字节
        // 落在可打印区间，会与紧随其后的字符串常量粘成一段（"HBm_vecMaxs"）。
        // 字节码里引用的是真实字符串起点（data_refs 中直接出现的地址）：
        // 若该地址落在段的起始 4 字节内、后缀是合法的 NUL 结尾 UTF-8 串，
        // 且该地址前 4 字节按小端解释是个量级合理的 float，就以该地址重新切分。
        if nul_terminated && i - start >= 4 {
            // 最多只有 float 的高 3 个字节可能是可打印 ASCII（低位字节通常不可打印，
            // 所以段起点落在 float 尾字节上）。偏移 4 字节（如 "FORC"）是普通英文
            // 单词前缀，不可能是 float 尾字节。
            let hi = (start as u32 + 3).min(i as u32 - 4);
            if start as u32 + 1 <= hi {
                for &rv in data_refs.range(start as u32 + 1..=hi) {
                    let r = rv as usize;
                    if r < 4 || r <= start {
                        continue;
                    }
                    // 段起点必须是 float 位模式里的第一个可打印字节：它前面的字节
                    // 只能是 0x00 或高位字节（>=0x80），否则就是普通文本被误切。
                    if !data[r - 4..start].iter().all(|&b| b == 0 || b >= 0x80) {
                        continue;
                    }
                    let tail = &data[r..i];
                    if tail.len() < 4 {
                        continue;
                    }
                    let Ok(t) = std::str::from_utf8(tail) else { continue };
                    let bits = u32::from_le_bytes([
                        data[r - 4],
                        data[r - 3],
                        data[r - 2],
                        data[r - 1],
                    ]);
                    let mag = f32::from_bits(bits).abs();
                    // 量级过滤：0.3 / 50.0 / -1.0 这类正常常量通过；
                    // 把操作数误当地址的假阳性（如 "20:10:58" 的 27）会解出
                    // ~1e-4 或 ~1e25 的异常值而被拒绝。
                    if f32::from_bits(bits).is_finite() && (1e-3..=1e6).contains(&mag) {
                        s_ok = Some((r, t.to_string()));
                        break;
                    }
                }
            }
        }
        if let Some((st, s)) = s_ok {
            // 段内还有字节码直接引用的子串起点：例如 `"free"` 与 `"%s by %N"`
            // 没有各自的 NUL 分隔，会被粘成一段 `"free%s by %N"`；但字节码
            // 引用的地址是 6080（`"%s by %N"`）。按被引用的地址再切一次，
            // 让两个起点都能命中字符串表（`"free"` 与 `"%s by %N"` 各归其位）。
            let mut cands: Vec<(usize, String)> = vec![(st, s)];
            if nul_terminated {
                for &rv in data_refs.range(st as u32 + 1..i as u32) {
                    let r = rv as usize;
                    if r < st + 1 || r >= i {
                        continue;
                    }
                    let tail = &data[r..i];
                    if tail.len() < 2 {
                        continue;
                    }
                    let decoded = match std::str::from_utf8(tail) {
                        Ok(t) => t.to_string(),
                        Err(_) => {
                            let t = decode_text(tail);
                            if t.contains('\u{fffd}') {
                                continue;
                            }
                            t
                        }
                    };
                    if decoded.contains('\u{fffd}') {
                        continue;
                    }
                    cands.push((r, decoded));
                }
            }
            for (st, s) in cands {
                let len = i - st;
                // 长 SQL：源码里用 `...` 续行拼接的语句（CREATE TABLE / INSERT ...）
                // 编译后是整条 800+ 字节的字符串常量，且以 NUL 结尾。上限放宽到 4096，
                // 但仍要求 NUL 终止，避免把 .data 里无终止的随机可打印区间也当成串。
                // 单字节串（`"1"`、`"0"`，常见于 ConVar 默认值或 `char c = 'x'`）只在
                // 字节码确实引用了该地址时才收，否则 `"1\0"` 会从海量常量里误报。
                let addr = base.wrapping_add(st as u32);
                let referenced = data_refs.contains(&addr);
                let accept = (4..=512).contains(&len)
                    || ((2..=3).contains(&len) && nul_terminated)
                    || ((512..=4096).contains(&len) && nul_terminated)
                    || (len == 1 && nul_terminated && referenced);
                if accept {
                    // 0..15 是 NULL / 布尔 / 小枚举常量的常见取值；.data 偏移 0 往往是
                    // 编译器版本元数据字符串，绝不能让整数 0 被解析成字符串指针。
                    if addr >= 16 {
                        map.entry(addr).or_insert_with(|| s.clone());
                    }
                    out.push(SmxDataString { address: addr, value: s });
                }
            }
        }
        i += 1;
    }
    (out, map)
}

/// 二进制签名字符串：`PrepSDKCall_SetSignature(..., "\x55\x8B\xEC...", 25)` 的
/// 常量是含非可打印/高位字节、以 NUL 结尾的 blob，`extract_strings` 会按可打印
/// 字符切成碎片甚至整段丢弃，伪源码里只剩裸地址整数（`PrepSDKCall_SetSignature(0, 29184, 25)`）。
/// 对字节码直接引用的地址：若前字节是 NUL、NUL 结尾长度 8..=128、且不是合法
/// UTF-8（确认是二进制而非普通文本），就以「U+E000 前缀 + 逐字节 Latin-1 字符」
/// 的形态写入 string_at，由 `decompile::sanitize` 渲染成 `"\xNN\xMM..."`。
fn binary_signature_strings(
    data: &[u8],
    data_refs: &std::collections::BTreeSet<u32>,
    string_at: &mut BTreeMap<u32, String>,
) {
    for &rv in data_refs {
        let a = rv as usize;
        if a < 16 || a >= data.len() || string_at.contains_key(&rv) {
            continue;
        }
        if data[a - 1] != 0 || data[a] == 0 {
            continue;
        }
        let lim = (a + 129).min(data.len());
        let Some(zrel) = data[a..lim].iter().position(|&c| c == 0) else { continue };
        // 签名串可能内嵌 NUL（如 `\xbe\x01\x00\x00\x00\x57`）。
        // 只有在 NUL 之后读到 ≥4 个连续 0（cell 尾部的终止符+对齐填充），
        // 或零段后正好对齐 4 字节且后一 cell 看起来是另一条文本串时，才认为串到此结束。
        let mut end = zrel;
        loop {
            let mut z = end;
            while z < lim - a && data[a + z] == 0 {
                z += 1;
            }
            let run = z - end;
            if run == 0 {
                end += 1;
                if end >= lim - a {
                    break;
                }
                continue;
            }
            if run >= 4 {
                break;
            }
            let next = a + z;
            let aligned = z % 4 == 0;
            let next_is_text = next >= data.len() || {
                let stop = (next + 64).min(data.len());
                match data[next..stop].iter().position(|&c| c == 0) {
                    Some(rel) => {
                        let t = &data[next..next + rel];
                        !t.is_empty()
                            && std::str::from_utf8(t).is_ok()
                            && t.iter().all(|&c| c >= 0x20 && c != 0x7f)
                    }
                    None => false,
                }
            };
            if aligned && next_is_text {
                break;
            }
            end = z;
            if end >= lim - a {
                break;
            }
            match data[a + end..lim].iter().position(|&c| c == 0) {
                Some(rel) => end += rel,
                None => {
                    end = lim - a;
                    break;
                }
            }
        }
        let seg = &data[a..a + end];
        if !(8..=128).contains(&seg.len()) {
            continue;
        }
        if std::str::from_utf8(seg).is_ok() {
            continue;
        }
        let hi: Vec<usize> = seg
            .iter()
            .enumerate()
            .filter(|(_, &c)| (0x80..=0xf5).contains(&c))
            .map(|(i, _)| i)
            .collect();
        // 少于 2 个高位字节、或高位字节全挤在头 4 字节（多为 float 常量尾字节），
        // 大概率是普通文本/数值数据，不是签名串。
        if hi.len() < 2 || *hi.last().unwrap_or(&0) < 4 {
            continue;
        }
        // 4 字节对齐且每个 cell 都是量级合理的 float：是 float 常量数组，不是签名。
        if seg.len() % 4 == 0 {
            let all_f32 = seg.chunks_exact(4).all(|c| {
                let f = f32::from_bits(u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
                f.is_finite() && (1e-6..=1e6).contains(&f.abs())
            });
            if all_f32 {
                continue;
            }
        }
        let s: String = std::iter::once('\u{e000}')
            .chain(seg.iter().map(|&b| b as char))
            .collect();
        string_at.insert(rv, s);
    }
}

/// 入口：把磁盘字节解析成完整的 SMX 分析对象。
pub fn analyze(bytes: &[u8], path: &str) -> Result<SmxAnalysis, String> {
    let (image, analysis) = parse_only(bytes, path)?;
    Ok(finish(&image, analysis))
}

fn parse_only(bytes: &[u8], path: &str) -> Result<(SmxImage, SmxAnalysis), String> {
    let file_name = std::path::Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    if bytes.len() < 24 {
        return Err("文件太短，不是有效的 SMX".into());
    }
    let magic = u32_at(bytes, 0).unwrap();
    if magic != MAGIC {
        return Err(format!("SMX 魔数不匹配：0x{magic:08x}，应为 0x53504646 (\"FFPS\")"));
    }
    let version = u16_at(bytes, 4).unwrap();
    let compression = u8_at(bytes, 6).unwrap();
    let disk_size = u32_at(bytes, 7).unwrap();
    let image_size = u32_at(bytes, 11).unwrap();
    let section_count = u8_at(bytes, 15).unwrap() as usize;
    let stringtab = u32_at(bytes, 16).unwrap() as usize;
    let dataoffs = u32_at(bytes, 20).unwrap() as usize;

    if !(0x0101..=0x0200).contains(&version) {
        return Err(format!("不支持的 SMX 容器版本 {}", version_label(version)));
    }
    if compression > 1 {
        return Err(format!("不支持的 SMX 压缩方式 {compression}（0=无，1=zlib）"));
    }
    if image_size as usize > MAX_IMAGE || disk_size as usize > MAX_IMAGE {
        return Err("SMX 解压后过大，拒绝解析".into());
    }

    // 解压区是「就地展开」：镜像 = 原始头部段 + 解压后的内容，段偏移直接是镜像偏移。
    let image = if compression == 1 {
        let end = (disk_size as usize).min(bytes.len());
        if dataoffs > end {
            return Err("SMX dataoffs 超出文件大小".into());
        }
        let mut out = Vec::with_capacity(image_size as usize);
        out.extend_from_slice(&bytes[..dataoffs]);
        let mut dec = ZlibDecoder::new(&bytes[dataoffs..end]);
        let mut buf = Vec::new();
        dec.read_to_end(&mut buf)
            .map_err(|e| format!("SMX zlib 解压失败: {e}"))?;
        out.extend_from_slice(&buf);
        out
    } else {
        bytes.to_vec()
    };
    if image.len() < stringtab || image.len() < image_size as usize {
        return Err("SMX 镜像不完整".into());
    }

    let sec_list_end = 24 + section_count * 12;
    if sec_list_end > stringtab || stringtab > image.len() {
        return Err("SMX 段表偏移非法".into());
    }
    let strtab = &image[stringtab..dataoffs.min(image.len())];
    let mut sections = Vec::with_capacity(section_count);
    let mut sec = BTreeMap::new();
    for i in 0..section_count {
        let o = 24 + i * 12;
        let nameoffs = u32_at(&image, o).unwrap() as usize;
        let doffs = u32_at(&image, o + 4).unwrap() as usize;
        let size = u32_at(&image, o + 8).unwrap() as usize;
        let name = cstr(strtab, nameoffs);
        if name.is_empty() || doffs.checked_add(size).map_or(true, |e| e > image.len()) {
            continue;
        }
        sections.push(SmxSection {
            name: name.clone(),
            data_offset: doffs as u32,
            size: size as u32,
        });
        sec.insert(name, (doffs, size));
    }
    let get = |name: &str| -> Option<&[u8]> {
        sec.get(name).map(|&(o, s)| &image[o..o + s])
    };
    let names = get(".names").unwrap_or(&[]).to_vec();

    // ---- .code / .data ----
    let code_sec = get(".code").ok_or("缺少 .code 段")?;
    if code_sec.len() < 20 {
        return Err(".code 段头不完整".into());
    }
    let codesize = u32_at(code_sec, 0).unwrap();
    let cell_size = u8_at(code_sec, 4).unwrap();
    let code_version = u8_at(code_sec, 5).unwrap();
    let code_flags = u16_at(code_sec, 6).unwrap();
    let main = u32_at(code_sec, 8).unwrap();
    let codeoff = u32_at(code_sec, 12).unwrap() as usize;
    let code_features = if code_version >= 13 { u32_at(code_sec, 16).unwrap_or(0) } else { 0 };
    let code_end = codeoff.checked_add(codesize as usize).ok_or("代码段溢出")?;
    if code_end > code_sec.len() {
        return Err("代码段长度超出 .code 段范围".into());
    }
    let cells: Vec<i32> = code_sec[codeoff..code_end]
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    let is_v2_code = code_version >= 14; // CODE_VERSION_TYPED_STACK：v2 类型化栈

    let data_sec = get(".data").unwrap_or(&[]);
    let (data_base, data) = if data_sec.len() >= 12 {
        let off = u32_at(data_sec, 8).unwrap() as usize;
        let slice = data_sec.get(off..).unwrap_or(&[]);
        (off as u32, slice.to_vec())
    } else {
        (0, Vec::new())
    };
    // 字节码 const.pri / 全局变量的地址均以 .data 数据块起点为 0（blob 相对偏移），
    // 不能再叠加 data_base，否则字符串常量会错位 data_base 个字节。
    // 字节码里直接引用的数据地址很有用：float 常量（如 50.0f 的 `00 00 48 42`）高位字节
    // 恰好是可打印 ASCII 时，会把它后面的字符串粘成一段 `"HBm_vecMaxs"`，
    // 仅靠「整段解码不含替换字符」判断会误接受这串拼接文本，真实字符串地址就丢了。
    // 这时用「字节码明确引用了段内某个偏移」来确认真正的起点并重新切分。
    let data_refs: std::collections::BTreeSet<u32> = cells
        .iter()
        .filter(|&&c| c >= 16 && (c as u32) < data.len() as u32)
        .map(|&c| c as u32)
        .collect();
    // 编译器在 .data 段开头写了一段固定元数据：编译时间戳、`Core`/`core`、
    // 内置 native 名表（`GetFeatureStatus` … `Protobuf.AddMessage`）。
    // 这段区间里的字节**永远不是**插件自己的字符串常量，但地址值会与
    // 小整数/2 的幂标志位（256 = FCVAR_NOTIFY、1024 = ADMFLAG_*、4096 = 标志位…）
    // 撞上：一旦把 256 当成字符串地址，伪源码里就会出现 7500+ 处
    // `CreateConVar(..., "BfWriteFloat", ...)` 之类的误报。
    // 因此先识别这段元数据区间，让它**不参与**字符串表构建。
    let meta_end = compiler_meta_end(&data);
    let (mut strings, mut string_at) = extract_strings(&data, 0, &data_refs);
    if meta_end > 0 {
        let mut kept = Vec::with_capacity(strings.len());
        for s in strings.drain(..) {
            // 区间内部的串（含跨在边界上的短片段）一律丢弃；
            // 边界前 1 字节起算的串仍保留（`Core` 等是边界内的，不在此列）。
            if (s.address as usize) < meta_end {
                continue;
            }
            if meta_end <= s.address as usize {
                kept.push(s);
            }
        }
        // 重建 string_at：只保留地址 >= meta_end 的条目
        string_at.retain(|&a, _| (a as usize) >= meta_end);
        strings = kept;
    }
    binary_signature_strings(&data, &data_refs, &mut string_at);

    // ---- 符号表 ----
    let mut pubs = Vec::new();
    if let Some(b) = get(".publics") {
        for c in b.chunks_exact(8) {
            pubs.push(SmxPublic {
                address: u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                name: cstr(&names, u32::from_le_bytes([c[4], c[5], c[6], c[7]]) as usize),
            });
        }
    }
    let mut pubvars = Vec::new();
    if let Some(b) = get(".pubvars") {
        for c in b.chunks_exact(8) {
            pubvars.push(SmxPublic {
                address: u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                name: cstr(&names, u32::from_le_bytes([c[4], c[5], c[6], c[7]]) as usize),
            });
        }
    }
    let mut natives = Vec::new();
    if let Some(b) = get(".natives") {
        for c in b.chunks_exact(4) {
            natives.push(cstr(&names, u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize));
        }
    }
    let mut tags = Vec::new();
    if let Some(b) = get(".tags") {
        for c in b.chunks_exact(8) {
            tags.push((
                u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                cstr(&names, u32::from_le_bytes([c[4], c[5], c[6], c[7]]) as usize),
            ));
        }
    }
    let mut enums = Vec::new();
    if let Some((_, _, rows)) = sec.get("rtti.enums").and_then(|&(o, s)| rtti_rows(&image, (o, s))) {
        for r in rows {
            if let Some(n) = u32_at(r, 0) {
                enums.push(cstr(&names, n as usize));
            }
        }
    }
    let mut classdefs = Vec::new();
    if let Some((_, _, rows)) = sec.get("rtti.classdefs").and_then(|&(o, s)| rtti_rows(&image, (o, s))) {
        for r in rows {
            let flags = u32_at(r, 0).unwrap_or(0);
            let n = u32_at(r, 4).unwrap_or(0);
            let kind = match flags & 7 {
                0 => "struct",
                1 => "enum struct",
                2 => "class",
                _ => "classdef",
            };
            classdefs.push(format!("{kind} {}", cstr(&names, n as usize)));
        }
    }

    // ---- RTTI enum struct 定义（v1：rtti.enumstructs + rtti.enumstruct_fields） ----
    let rtti_data: Vec<u8> = get("rtti.data").unwrap_or(&[]).to_vec();
    let mut enum_structs: Vec<EnumStructDef> = Vec::new();
    if let (Some((_, _, srows)), Some((_, _, frows))) = (
        sec.get("rtti.enumstructs").and_then(|&(o, s)| rtti_rows(&image, (o, s))),
        sec.get("rtti.enumstruct_fields").and_then(|&(o, s)| rtti_rows(&image, (o, s))),
    ) {
        for (si, sr) in srows.iter().enumerate() {
            if sr.len() < 12 {
                continue;
            }
            let name_off = u32_at(sr, 0).unwrap_or(0) as usize;
            let first_field = u32_at(sr, 4).unwrap_or(0) as usize;
            let size_cells = u32_at(sr, 8).unwrap_or(0);
            let next_first = srows
                .get(si + 1)
                .and_then(|r| u32_at(r, 4))
                .map(|v| v as usize)
                .unwrap_or(frows.len())
                .min(frows.len());
            let first_field = first_field.min(frows.len());
            let mut fields = Vec::new();
            for fr in &frows[first_field..next_first.max(first_field)] {
                if fr.len() < 12 {
                    continue;
                }
                let fname_off = u32_at(fr, 0).unwrap_or(0) as usize;
                let ty_id = u32_at(fr, 4).unwrap_or(0);
                let offset_cells = u32_at(fr, 8).unwrap_or(0);
                let ty = decode_type_id(ty_id, &rtti_data, 0).unwrap_or(RttType::Other);
                fields.push(EnumStructField {
                    name: cstr(&names, fname_off),
                    ty,
                    offset_cells,
                });
            }
            enum_structs.push(EnumStructDef {
                name: cstr(&names, name_off),
                size_cells,
                fields,
            });
        }
    }

    // ---- RTTI 方法表 ----
    let mut methods: Vec<SmxMethod> = Vec::new();
    if let Some((_, _rs, rows)) = sec.get("rtti.methods").and_then(|&(o, s)| rtti_rows(&image, (o, s))) {
        for (idx, r) in rows.into_iter().enumerate() {
            if r.len() < 16 {
                continue;
            }
            let name = cstr(&names, u32_at(r, 0).unwrap() as usize);
            let start = u32_at(r, 4).unwrap() / 4; // 字节偏移 → cell 地址
            let end = u32_at(r, 8).unwrap() / 4;
            let sig = u32_at(r, 12).unwrap();
            let pub_name = pubs.iter().find(|p| p.address / 4 == start).map(|p| p.name.clone());
            methods.push(SmxMethod {
                index: idx,
                name: if name.is_empty() { pub_name.clone().unwrap_or_else(|| format!("sub_{start}")) } else { name },
                public_name: pub_name,
                start,
                end,
                signature_offset: sig,
                return_type: String::new(),
                param_count: 0,
                is_public: false,
                start_line: None,
                locals: Vec::new(),
                disassembly: String::new(),
                pseudo_code: String::new(),
                notes: Vec::new(),
            });
            // .publics 里以 '.' 开头的条目（如 `.3488.SQLite_UseDatabase`）是编译器生成的
            // 内部入口，并非源码里的 `public` 函数；rtti.methods 的 flags 位也不能可靠区分 public。
            let is_pub = methods[idx]
                .public_name
                .as_ref()
                .map_or(false, |n| !n.starts_with('.'));
            methods[idx].is_public = is_pub;
            // 签名解析（vm/rtti.cpp::decodeFunction）：argc(u8) + 可选 0x71 变参 + 返回类型
            if let Some(rd) = get("rtti.data") {
                let p = sig as usize;
                if p < rd.len() {
                    methods[idx].param_count = rd[p].min(32);
                    let mut rp = p + 1;
                    if rp < rd.len() && rd[rp] == 0x71 {
                        rp += 1;
                    }
                    methods[idx].return_type = rd
                        .get(rp)
                        .map(|&c| type_char_name(c).to_string())
                        .unwrap_or_else(|| "int".into());
                }
            }
        }
    }
    // 没有 rtti.methods 时退回 .publics
    if methods.is_empty() {
        for (idx, p) in pubs.iter().enumerate() {
            let start = p.address / 4;
            methods.push(SmxMethod {
                index: idx,
                name: p.name.clone(),
                public_name: Some(p.name.clone()),
                start,
                end: (cells.len() as u32).max(start),
                signature_offset: 0,
                return_type: "int".into(),
                param_count: 0,
                is_public: true,
                start_line: None,
                locals: Vec::new(),
                disassembly: String::new(),
                pseudo_code: String::new(),
                notes: Vec::new(),
            });
        }
    }

    // ---- 调试信息 ----
    let debug_names = get(".dbg.strings").unwrap_or(&names).to_vec();
    let dbg_info = get(".dbg.info");
    let num_files = dbg_info.and_then(|b| u32_at(b, 0)).unwrap_or(0) as usize;
    let num_lines = dbg_info.and_then(|b| u32_at(b, 4)).unwrap_or(0) as usize;
    let _num_syms = dbg_info.and_then(|b| u32_at(b, 8)).unwrap_or(0) as usize;

    let mut source_files = Vec::new();
    if let Some(b) = get(".dbg.files") {
        for i in 0..num_files.min(b.len() / 8) {
            let n = u32_at(b, i * 8 + 4).unwrap_or(0) as usize;
            source_files.push(cstr(&debug_names, n));
        }
    }

    let mut lines = BTreeMap::new();
    if version != 0x0200 {
        if let Some(b) = get(".dbg.lines") {
            for i in 0..num_lines.min(b.len() / 8) {
                let addr = u32_at(b, i * 8).unwrap_or(0) / 4;
                let line = u32_at(b, i * 8 + 4).unwrap_or(0);
                lines.entry(addr).or_insert(line);
            }
        }
    } else if let Some((_, _, rows)) = sec.get(".dbg.method_lines").and_then(|&(o, s)| rtti_rows(&image, (o, s))) {
        // v2：相对行号，需要结合 .dbg.methods 的 line_start
        if let Some((_, _, mrows)) = sec.get(".dbg.methods").and_then(|&(o, s)| rtti_rows(&image, (o, s))) {
            for (mi, mr) in mrows.iter().enumerate() {
                let first_line = u32_at(mr, 8).unwrap_or(0) as usize;
                let line_start = u32_at(mr, 12).unwrap_or(0);
                let m = methods.get(mi);
                let (mstart, mend) = m.map(|x| (x.start, x.end)).unwrap_or((0, 0));
                for lr in rows.iter().skip(first_line) {
                    if lr.len() < 4 { continue; }
                    let rel_addr = u16::from_le_bytes([lr[0], lr[1]]) as u32;
                    let rel_line = u16::from_le_bytes([lr[2], lr[3]]) as u32;
                    let addr = mstart + rel_addr / 4;
                    if addr >= mstart && addr <= mend {
                        lines.entry(addr).or_insert(line_start + rel_line);
                    }
                }
            }
        }
    }

    let mut globals = Vec::new();
    if let Some((_, _, rows)) = sec.get(".dbg.globals").and_then(|&(o, s)| rtti_rows(&image, (o, s))) {
        for r in rows {
            if r.len() < 21 { continue; }
            let v = SmxVar {
                address: i32_at(r, 0).unwrap_or(0),
                vclass: u8_at(r, 4).unwrap_or(0),
                vclass_label: vclass_label(u8_at(r, 4).unwrap_or(0)),
                name: cstr(&debug_names, u32_at(r, 5).unwrap_or(0) as usize),
                type_id: u32_at(r, 17).unwrap_or(0),
                start_pc: u32_at(r, 9).unwrap_or(0) / 4,
                end_pc: u32_at(r, 13).unwrap_or(0) / 4,
            };
            // 函数符号的地址是代码字节地址而非 .data 偏移；留在这里会让
            // `known_global_name` 把同地址的字符串常量误替换成函数名
            // （如 `strcmp(gamedir, OnPluginStart, 1)` 而非 `"cstrike"`），
            // 也会把全局字符串表的区间切碎。
            if is_func_symbol(&v) { continue; }
            globals.push(v);
        }
    }
    // 旧版 .dbg.symbols：`<addr i32, tagid i16, codestart u32, codeend u32, ident u8, vclass u8, dimcount u16, name u32>` + 维度
    let mut legacy_locals: Vec<(usize, SmxVar)> = Vec::new();
    if version == 0x0101 && get(".dbg.natives").is_none() {
        // 极少数 0x0101 文件用非紧凑结构，这里跳过（尺寸不同）；正常 modern 都是紧凑 22 字节。
    }
    if let Some(b) = get(".dbg.symbols") {
        let mut off = 0usize;
        while off + 22 <= b.len() && legacy_locals.len() < 50_000 {
            let addr = i32_at(b, off).unwrap_or(0);
            let codestart = u32_at(b, off + 6).unwrap_or(0) / 4;
            let codeend = u32_at(b, off + 10).unwrap_or(0) / 4;
            let ident = u8_at(b, off + 14).unwrap_or(0);
            let vclass = u8_at(b, off + 15).unwrap_or(0);
            let dimcount = u16_at(b, off + 16).unwrap_or(0) as usize;
            let name = cstr(&debug_names, u32_at(b, off + 18).unwrap_or(0) as usize);
            off += 22 + dimcount * 6;
            let v = SmxVar {
                address: addr,
                vclass,
                vclass_label: vclass_label(vclass),
                name,
                type_id: ident as u32,
                start_pc: codestart as u32,
                end_pc: codeend as u32,
            };
            if vclass == 0 || vclass == 2 {
                if !is_func_symbol(&v) { globals.push(v); }
            } else {
                legacy_locals.push((codestart as usize, v));
            }
        }
    }

    // .dbg.locals 按 .dbg.methods 分组
    let dbg_locals_rows: Vec<SmxVar> = sec
        .get(".dbg.locals")
        .and_then(|&(o, s)| rtti_rows(&image, (o, s)))
        .map(|(_, _, rows)| {
            rows.iter()
                .filter(|r| r.len() >= 21)
                .map(|r| SmxVar {
                    address: i32_at(r, 0).unwrap_or(0),
                    vclass: u8_at(r, 4).unwrap_or(0),
                    vclass_label: vclass_label(u8_at(r, 4).unwrap_or(0)),
                    name: cstr(&debug_names, u32_at(r, 5).unwrap_or(0) as usize),
                    type_id: u32_at(r, 17).unwrap_or(0),
                    start_pc: u32_at(r, 9).unwrap_or(0) / 4,
                    end_pc: u32_at(r, 13).unwrap_or(0) / 4,
                })
                .collect()
        })
        .unwrap_or_default();

    if let Some((_, _, rows)) = sec.get(".dbg.methods").and_then(|&(o, s)| rtti_rows(&image, (o, s))) {
        for (i, r) in rows.iter().enumerate() {
            let method_index = u32_at(r, 0).unwrap_or(0) as usize;
            let first_local = u32_at(r, 4).unwrap_or(0) as usize;
            let next_local = rows.get(i + 1).and_then(|nr| u32_at(nr, 4)).unwrap_or(u32::MAX) as usize;
            let line_start = if r.len() >= 16 { u32_at(r, 12).unwrap_or(0) } else { 0 };
            if let Some(m) = methods.get_mut(method_index) {
                if line_start > 0 { m.start_line = Some(line_start); }
                m.locals = dbg_locals_rows
                    .get(first_local..next_local.min(dbg_locals_rows.len()))
                    .unwrap_or(&[])
                    .to_vec();
            }
        }
    }
    if !legacy_locals.is_empty() {
        for m in &mut methods {
            if m.locals.is_empty() {
                let s = m.start as usize;
                let e = m.end as usize;
                m.locals = legacy_locals
                    .iter()
                    .filter(|(cs, _)| *cs >= s && *cs < e)
                    .map(|(_, v)| v.clone())
                    .collect();
            }
        }
    }

    // 函数内的 `static` 变量（`static const char prefixes[][] = {...}`）在 `.dbg.globals`
    // 里没有登记，只出现在 `.dbg.locals` 的 vclass=static 行。它们的初始化数据同样在
    // `.data` 段，反编译时既需要名字（`prefixes[i]` 而不是 `*(3428 + i*4)`），
    // 也需要在文件头输出全局字符串表。因此把地址 >=16 的 static 符号并进 globals。
    {
        let mut known: std::collections::BTreeSet<i32> = globals
            .iter()
            .filter(|g| g.address >= 16)
            .map(|g| g.address)
            .collect();
        let mut extra: Vec<SmxVar> = Vec::new();
        for m in &methods {
            for l in &m.locals {
                if l.vclass == 2 && l.address >= 16 && known.insert(l.address) {
                    let mut v = l.clone();
                    v.vclass_label = "static".into();
                    // 只保留静态变量本身作为全局符号，作用域不限制到方法内
                    v.start_pc = 0;
                    v.end_pc = u32::MAX;
                    extra.push(v);
                }
            }
        }
        if !extra.is_empty() {
            extra.sort_by_key(|v| v.address);
            globals.extend(extra);
        }
    }

    // myinfo 插件信息：pubvar "myinfo" 指向 data 段里的 5 个字符串指针
    // （官方 smx_struct_info 的 5 个字段：name / description / author / version / url）
    let mut plugin_info = Vec::new();
    if let Some(mi) = pubvars.iter().find(|p| p.name == "myinfo") {
        let addr = mi.address as usize;
        if addr + 20 <= data.len() {
            let labels = ["名称", "说明", "作者", "版本", "网址"];
            for (i, label) in labels.iter().enumerate() {
                let ptr = u32_at(&data, addr + i * 4).unwrap_or(0) as usize;
                let s = cstr(&data, ptr);
                if !s.is_empty() {
                    plugin_info.push(((*label).into(), s));
                }
            }
        }
    }
    if plugin_info.is_empty() {
        for (k, v) in [("标题", "plugin"), ("作者", "author"), ("版本", "version")] {
            if let Some(s) = strings.iter().find(|s| s.value.to_lowercase().contains(v)) {
                plugin_info.push((k.into(), s.value.clone()));
            }
        }
    }

    let has_rtti = sec.keys().any(|k| k.starts_with("rtti."));
    let header = SmxHeader {
        magic: "FFPS".into(),
        version,
        version_label: version_label(version),
        compression,
        disk_size,
        image_size,
        stringtab: stringtab as u32,
        dataoffs: dataoffs as u32,
        code_version,
        code_features,
        cell_size,
        code_flags,
        main,
        bytecode_cells: cells.len(),
        is_v2_code,
        has_rtti,
        has_legacy_debug: get(".dbg.symbols").is_some(),
    };

    let image = SmxImage {
        bytes: bytes.to_vec(),
        header: header.clone(),
        sections: sections.clone(),
        sec,
        names,
        debug_names,
        data,
        data_base: data_base as usize,
        cells,
        pubs: pubs.clone(),
        pubvars: pubvars.clone(),
        natives: natives.clone(),
        tags: tags.clone(),
        methods: methods.clone(),
        globals: globals.clone(),
        source_files: source_files.clone(),
        lines,
        strings: strings.clone(),
        string_at,
        enums: enums.clone(),
        classdefs: classdefs.clone(),
        file_name: file_name.clone(),
        rtti_data,
        enum_structs: enum_structs.clone(),
    };
    let analysis = SmxAnalysis {
        file_name,
        size: bytes.len() as u64,
        header,
        sections,
        source_files,
        plugin_info,
        strings,
        publics: pubs,
        natives,
        pubvars,
        tags,
        globals,
        enums,
        classdefs,
        methods,
        full_disassembly: String::new(),
        pseudo_source: String::new(),
        stats: SmxStats {
            sections: 0,
            publics: 0,
            natives: 0,
            pubvars: 0,
            methods: 0,
            strings: 0,
            source_lines: 0,
            instructions: 0,
        },
    };
    Ok((image, analysis))
}

fn type_char_name(c: u8) -> &'static str {
    match c {
        0x01 => "bool",
        0x05 => "int16",
        0x06 => "int",
        0x07 => "int64",
        0x08 => "intptr",
        0x09 => "int8",
        0x0c => "float",
        0x0d => "double",
        0x0e => "char",
        0x10 => "any",
        0x70 => "void",
        _ => "int",
    }
}

/// 解码一个 SMX 类型签名（`rtti.data` 里的 <type> 字节序列，或 4 字节内联 type_id）。
/// 返回解码后的类型与消耗的字节数。只建模 enum struct 数组初始化需要的部分：
/// 标量 / 定长数组 / 动态数组 / 命名 enum struct，其余归为 `Other`。
fn decode_type_signature(blob: &[u8], pos: usize) -> Option<(RttType, usize)> {
    let mut p = pos;
    loop {
        match blob.get(p)? {
            0x73 => p += 1, // kConst
            0x72 => p += 1, // kByRef
            0x61 => p += 1, // kClosureSlots 前缀等指示字节
            _ => break,
        }
    }
    let t = *blob.get(p)?;
    p += 1;
    match t {
        0x01 | 0x05 | 0x06 | 0x07 | 0x08 | 0x09 | 0x0c | 0x0d | 0x0e | 0x10 | 0x11 | 0x12 | 0x70 => {
            Some((RttType::Scalar(t), p - pos))
        }
        0x30 | 0x34 => {
            // kFixedArray / kFlatArray: leb128 长度 + 元素类型
            let mut size: u32 = 0;
            let mut shift = 0;
            let mut q = p;
            loop {
                let b = *blob.get(q)?;
                q += 1;
                size |= ((b & 0x7f) as u32) << shift;
                if b & 0x80 == 0 {
                    break;
                }
                shift += 7;
                if shift >= 32 {
                    return None;
                }
            }
            let (inner, used) = decode_type_signature(blob, q)?;
            Some((RttType::FixedArray(size, Box::new(inner)), q + used - pos))
        }
        0x31 => {
            let (inner, used) = decode_type_signature(blob, p)?;
            Some((RttType::Array(Box::new(inner)), p + used - pos))
        }
        0x46 | 0x45 => {
            // kEnumStruct / kClassDef: leb128 索引
            let mut idx: u32 = 0;
            let mut shift = 0;
            let mut q = p;
            loop {
                let b = *blob.get(q)?;
                q += 1;
                idx |= ((b & 0x7f) as u32) << shift;
                if b & 0x80 == 0 {
                    break;
                }
                shift += 7;
                if shift >= 32 {
                    return None;
                }
            }
            Some((RttType::EnumStruct(idx), q - pos))
        }
        _ => Some((RttType::Other, p - pos)),
    }
}

/// type_id 的编码：低 4 位是 kind，高 28 位是 payload。
/// kind=0 表示类型签名内联在 payload 的 4 个字节里；kind=1 表示 payload 是 `rtti.data` 偏移。
pub fn decode_type_id(type_id: u32, rtti_data: &[u8], depth: u8) -> Option<RttType> {
    if depth > 8 {
        return None;
    }
    let kind = type_id & 0xf;
    let payload = (type_id >> 4) & 0x0fff_ffff;
    if kind == 0 {
        let bytes = [
            (payload & 0xff) as u8,
            ((payload >> 8) & 0xff) as u8,
            ((payload >> 16) & 0xff) as u8,
            ((payload >> 24) & 0xff) as u8,
        ];
        let (ty, _) = decode_type_signature(&bytes, 0)?;
        Some(ty)
    } else if kind == 1 {
        let (ty, _) = decode_type_signature(rtti_data, payload as usize)?;
        Some(ty)
    } else {
        None
    }
}

// ===== 全局数组初始化式（.data 段多级指针表递归展开） =====
//
// 形如 `static char names[][2][] = {{"a","b"}, ...}` 的全局字符串表不会出现在
// 指令流里，只存在于 .data 段的指针表中：外层是一组指向各行的指针（等间距递增），
// 行内是一组指向字符串常量的指针。反编译若只按「指令流引用的字符串地址」还原，
// 这些全局表里的字符串就会整段丢失；因此这里按指针结构递归展开并输出声明。

#[derive(Debug, Clone)]
enum GNode {
    /// 一行字符串常量
    Leaf(Vec<String>),
    /// 指向多行的指针表
    Rows(Vec<GNode>),
}

impl GNode {
    fn leaf_count(&self, non_empty: &mut usize) -> usize {
        match self {
            GNode::Leaf(v) => {
                *non_empty += v.iter().filter(|s| !s.is_empty()).count();
                v.len()
            }
            GNode::Rows(rows) => rows.iter().map(|r| r.leaf_count(non_empty)).sum(),
        }
    }
    /// 数组维度：一行字符串是 `char x[N][]`（下标 + 字符两层），
    /// Rows 每多一层再追加一个下标维度，如 `char x[][2][]` 共 3 维。
    fn dims(&self) -> usize {
        match self {
            GNode::Leaf(_) => 2,
            GNode::Rows(rows) => 1 + rows.first().map(|r| r.dims()).unwrap_or(2),
        }
    }
}

struct GlobalTableParser<'a> {
    data: &'a [u8],
    budget: usize,
    cache: std::collections::HashMap<usize, Option<String>>,
    /// 已被具名全局变量消耗掉的指针单元地址（避免匿名表重复输出同一段数据）
    used: std::collections::HashSet<usize>,
}

fn is_text_byte(c: u8) -> bool {
    (0x20..0x7f).contains(&c) || matches!(c, 1..=7 | 9 | 10 | 13) || c >= 0x80
}

impl<'a> GlobalTableParser<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            budget: 20_000,
            cache: std::collections::HashMap::new(),
            used: std::collections::HashSet::new(),
        }
    }

    fn mark_cells(&mut self, addr: usize, n: usize) {
        for i in 0..n {
            self.mark_range(addr + i * 4, 4);
        }
    }

    /// 把一段字节标记为「已被具名全局变量消耗」，匿名表扫描时会跳过这些单元。
    fn mark_range(&mut self, addr: usize, len: usize) {
        for i in 0..len {
            self.used.insert(addr + i);
        }
    }

    /// 从 `addr` 抽取一个 NUL 结尾的字符串（要求是字符串起点：前一字节不是可见文本）。
    fn text_at(&mut self, addr: usize) -> Option<String> {
        if let Some(c) = self.cache.get(&addr) {
            return c.clone();
        }
        let res = self.text_at_inner(addr);
        self.cache.insert(addr, res.clone());
        res
    }

    /// 已知地址就是一个全局变量的起始位置时使用：不再检查前一字节。
    /// 例：`0.3f`（`9a 99 99 3e`）的尾字节 `>` 是可打印字节，紧贴后面的
    /// "CPistol" 常量，普通起点判定会把它拒掉。
    fn text_at_known_start(&mut self, addr: usize) -> Option<String> {
        let d = self.data;
        if addr < 16 || addr >= d.len() {
            return None;
        }
        self.text_at_inner_unchecked(addr)
    }

    fn text_at_inner(&mut self, addr: usize) -> Option<String> {
        let d = self.data;
        if addr < 16 || addr >= d.len() {
            return None;
        }
        if addr > 0 && is_text_byte(d[addr - 1]) {
            return None;
        }
        self.text_at_inner_unchecked(addr)
    }

    fn text_at_inner_unchecked(&mut self, addr: usize) -> Option<String> {
        let d = self.data;
        if !is_text_byte(d[addr]) {
            return None;
        }
        let end = d[addr..(addr + 512).min(d.len())].iter().position(|&c| c == 0)? + addr;
        let raw = &d[addr..end];
        if !raw.iter().all(|&c| is_text_byte(c)) {
            return None;
        }
        let s = decode_text(raw);
        // 纯空白串不能一律拒绝：`char g_sSpaces[128] = "   …   ";`（对齐填充）
        // 在 .data 里就是一串空格，是合法的全局初始化式。只拒绝空串与过短的
        // 空白片段（1~3 个空白多半是对齐填充噪音）。
        if s.contains('\u{fffd}') {
            return None;
        }
        if s.trim().is_empty() && s.len() < 4 {
            return None;
        }
        Some(s)
    }

    /// 单元值 `v` 是否是一个指向字符串常量的指针。
    fn str_val(&mut self, v: u32) -> Option<String> {
        let addr = v as usize;
        let d = self.data;
        if addr < 16 || addr >= d.len() {
            return None;
        }
        // 指向 4 字节全零单元的指针表示空字符串（`""`，如 L4D2WeaponWorldModel[0]）
        if d[addr] == 0 {
            return if addr % 4 == 0 { Some(String::new()) } else { None };
        }
        let s = self.text_at(addr)?;
        // 该地址前 4 字节若是「指向字符串的指针」，说明这里是表头而不是字符串起点
        // （否则会把行指针的低位字节误读成 `"h!"` 之类的伪字符串）。
        if let Some(w) = u32_at(d, addr) {
            if w != v && self.str_val(w).is_some() {
                return None;
            }
        }
        Some(s)
    }

    fn cell(&self, off: usize) -> Option<u32> {
        if off + 4 > self.data.len() {
            return None;
        }
        u32_at(self.data, off + 0)
    }

    fn parse_leaf(&mut self, addr: usize, cells: usize) -> Option<GNode> {
        if cells < 1 || cells > 256 {
            return None;
        }
        let mut vals = Vec::with_capacity(cells);
        for i in 0..cells {
            if self.budget == 0 {
                return None;
            }
            let v = self.cell(addr + i * 4)?;
            let s = self.str_val(v)?;
            vals.push(s);
            self.budget -= 1;
        }
        self.mark_cells(addr, cells);
        Some(GNode::Leaf(vals))
    }

    fn parse_table(&mut self, addr: usize, cells: usize, depth: u8) -> Option<GNode> {
        if cells < 2 || self.budget == 0 {
            return None;
        }
        let ncells = cells.min(512);
        // 1a) 「行指针表」的精确判定：外层是 n 个指向行的指针，表本身紧接行数据
        //     （p0 = addr + n*4），每行等宽 w 个字符串指针。
        //     多层数组（weapons_name_standard[][2][]）布局即是：外层表 | 行数组 | 字符串池。
        if let Some(first) = self.cell(addr) {
            let first = first as usize;
            if first > addr && (first - addr) % 4 == 0 {
                let n_outer = (first - addr) / 4;
                if (2..=512).contains(&n_outer) {
                    // 行宽按列数算：常见 2~8 列，但像 g_sWeaponName[MAX_SLOT][17]
                    // 这样一行十几个字符串的武器/道具表很常见。上限给到 128 列；
                    // 以前只试到 8 列，这类表会落到 1b 回退，而 1b 会把紧挨表尾的
                    // 第一行首元素也当成行指针收集进来，整张具名表解析失败，
                    // 随后匿名扫描又把它切成乱码字符串。
                    for w in 2usize..=128 {
                        let row_bytes = w * 4;
                        let mut all_match = true;
                        for i in 0..n_outer {
                            match self.cell(addr + i * 4) {
                                Some(v) if v as usize == first + i * row_bytes => {}
                                _ => {
                                    all_match = false;
                                    break;
                                }
                            }
                        }
                        if !all_match {
                            continue;
                        }
                        let mut rows = Vec::with_capacity(n_outer);
                        let mut ok = true;
                        for i in 0..n_outer {
                            match self.parse_leaf(first + i * row_bytes, w) {
                                Some(node) => rows.push(node),
                                None => {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        if ok && rows.len() >= 2 {
                            let mut ne = 0usize;
                            let total: usize = rows.iter().map(|r| r.leaf_count(&mut ne)).sum();
                            if total >= 2 && ne >= 2 {
                                return Some(GNode::Rows(rows));
                            }
                        }
                    }
                }
            }
        }
        // 1b) 回退：外层行指针等间距递增（行数据不在表后紧邻时）
        let mut ptrs: Vec<usize> = Vec::new();
        let mut stride: Option<usize> = None;
        for i in 0..ncells {
            let Some(v) = self.cell(addr + i * 4) else { break };
            let v = v as usize;
            if v < 16 || v >= self.data.len() || v % 4 != 0 {
                break;
            }
            if let Some(&prev) = ptrs.last() {
                if v <= prev {
                    break;
                }
                let diff = v - prev;
                if diff > 256 || diff % 4 != 0 {
                    break;
                }
                match stride {
                    None => stride = Some(diff),
                    Some(s) if s == diff => {}
                    Some(_) => break,
                }
            }
            ptrs.push(v);
        }
        if ptrs.len() >= 2 {
            if let Some(s) = stride {
                let w = s / 4;
                if (2..=64).contains(&w) {
                    let mut rows = Vec::with_capacity(ptrs.len());
                    let mut ok = true;
                    for &t in &ptrs {
                        let node = match self.parse_leaf(t, w) {
                            Some(n) => Some(n),
                            None if depth > 0 => self.parse_table(t, w, depth - 1),
                            None => None,
                        };
                        match node {
                            Some(n) => rows.push(n),
                            None => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok && rows.len() >= 2 {
                        let mut ne = 0usize;
                        let total: usize = rows.iter().map(|r| r.leaf_count(&mut ne)).sum();
                        if total >= 2 && ne >= 2 {
                            return Some(GNode::Rows(rows));
                        }
                    }
                }
            }
        }
        // 2) 扁平字符串指针数组
        let mut vals = Vec::new();
        for i in 0..ncells.min(1024) {
            if self.budget == 0 {
                break;
            }
            let Some(v) = self.cell(addr + i * 4) else { break };
            match self.str_val(v) {
                Some(s) => {
                    vals.push(s);
                    self.budget -= 1;
                }
                None => break,
            }
        }
        if vals.len() >= 2 && vals.iter().filter(|s| !s.is_empty()).count() >= 2 {
            return Some(GNode::Leaf(vals));
        }
        None
    }
}

fn escape_sp(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn render_gnode(node: &GNode, depth: usize, out: &mut String) {
    match node {
        GNode::Leaf(vals) => {
            out.push('{');
            for (i, s) in vals.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push('"');
                out.push_str(&escape_sp(s));
                out.push('"');
            }
            out.push('}');
        }
        GNode::Rows(rows) => {
            out.push_str("{\n");
            let pad = "    ".repeat(depth + 1);
            for (i, r) in rows.iter().enumerate() {
                out.push_str(&pad);
                render_gnode(r, depth + 1, out);
                if i + 1 < rows.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&"    ".repeat(depth));
            out.push('}');
        }
    }
}

/// 从数据段地址读取一个字段的源码字面量形态（enum struct 数组初始化用）。
fn field_repr(image: &SmxImage, off: usize, ty: &RttType, elem_end: usize) -> Option<String> {
    match ty {
        RttType::Scalar(0x0e) => {
            // 单 char
            let b = *image.data.get(off)?;
            Some(format!("\"{}\"", escape_sp(&(b as char).to_string())))
        }
        RttType::FixedArray(len, inner) => match &**inner {
            // `char name[32]` 在结构体里是内联的 N 字节字符串（不是指针）
            RttType::Scalar(0x0e) => {
                let len = *len as usize;
                if len == 0 {
                    return None;
                }
                let end = off
                    .checked_add(len)?
                    .min(elem_end)
                    .min(image.data.len());
                let raw = image.data.get(off..end)?;
                let nul = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
                let s = decode_text(&raw[..nul]);
                if s.contains('\u{fffd}') {
                    return None;
                }
                Some(format!("\"{}\"", escape_sp(&s)))
            }
            _ => None,
        },
        RttType::Scalar(0x06) | RttType::Scalar(0x09) | RttType::Scalar(0x05) | RttType::Scalar(0x08) => {
            Some(format!("{}", i32_at(&image.data, off)?))
        }
        RttType::Scalar(0x01) => {
            let v = i32_at(&image.data, off)?;
            Some(if v != 0 { "true".into() } else { "false".into() })
        }
        RttType::Scalar(0x0c) => {
            let u = u32_at(&image.data, off)?;
            let s = format!("{}", f32::from_bits(u));
            // SourcePawn 不认 C 的 `0f` / `1f` 后缀（E001），整值补 `.0`
            Some(if s.contains('.') || s.contains('e') || s.contains('E') { s } else { format!("{s}.0") })
        }
        _ => None,
    }
}

/// 还原 `ColorInfo g_Colors[] = { {"- Green", 0, 255, 0}, ... }` 这类
/// enum struct 全局数组：.data 里是内联布局（不是指针表），
/// 每个元素按 RTTI 的字段偏移与类型逐个解码。
fn render_enum_struct_array(
    image: &SmxImage,
    name: &str,
    start: usize,
    end: usize,
    n: usize,
    def: &EnumStructDef,
) -> Option<String> {
    let stride = def.size_cells as usize * 4;
    if stride == 0 || n == 0 || n > 1024 || def.fields.is_empty() {
        return None;
    }
    let limit = end.min(image.data.len());
    let avail = limit.saturating_sub(start);
    let n = n.min(avail / stride);
    if n == 0 {
        return None;
    }
    let mut rows: Vec<String> = Vec::with_capacity(n);
    let mut informative = 0usize;
    for i in 0..n {
        let base = start + i * stride;
        let elem_end = base + stride;
        let mut parts: Vec<String> = Vec::with_capacity(def.fields.len());
        for f in &def.fields {
            let off = base + f.offset_cells as usize * 4;
            if off >= elem_end || off >= limit {
                parts.push("0".into());
                continue;
            }
            let v = field_repr(image, off, &f.ty, elem_end).unwrap_or_else(|| "0".into());
            if v != "0" && v != "\"\"" && v != "false" {
                informative += 1;
            }
            parts.push(v);
        }
        rows.push(format!("{{{}}}", parts.join(", ")));
    }
    if informative == 0 {
        return None;
    }
    let mut out = String::new();
    out.push_str(&format!("{} {}[] = {{\n", def.name, name));
    for r in &rows {
        out.push_str("    ");
        out.push_str(r);
        out.push_str(",\n");
    }
    out.push_str("};\n");
    Some(out)
}

/// 还原 `public Extension:__ext_xxx = { name = ..., file = ..., autoload = ..., required = ... }`
/// 扩展依赖结构：`.data` 里是 4 个 cell（name 串地址 / file 串地址 / autoload / required）。
/// 可选扩展（如 `__ext_voice` / `voicehook.ext`）在源码里显式声明，若丢弃则这些字符串
/// 既不出现在输出里，也丢了插件对扩展的依赖关系。
/// 把编译器自动生成的 `__ext_*` / `__pl_*` 声明整段转成注释：
/// 这些符号由 spcomp 按 `#include` 自动生成，照抄成 `public Extension:...` 会触发
/// E021 重复定义；转成注释后字符串仍留在伪源码里，可被搜索与覆盖率统计命中。
fn comment_lines(s: &str) -> String {
    s.lines()
        .map(|l| if l.trim().is_empty() { "//".to_string() } else { format!("// {l}") })
        .collect::<Vec<_>>()
        .join("\n")
}

fn extension_declarations(image: &SmxImage) -> String {
    let data = &image.data;
    if data.len() < 16 {
        return String::new();
    }
    let mut out = String::new();
    for g in &image.globals {
        if !g.name.starts_with("__ext_") || g.name == "__ext_core" {
            continue;
        }
        let a = g.address as usize;
        if a < 16 || a + 16 > data.len() {
            continue;
        }
        let name_ptr = u32_at(data, a).unwrap_or(0) as usize;
        let file_ptr = u32_at(data, a + 4).unwrap_or(0) as usize;
        if name_ptr < 16 || file_ptr < 16 || name_ptr >= data.len() || file_ptr >= data.len() {
            continue;
        }
        // 两个指针都必须指向可打印文本，否则这不是 Extension 结构
        let nm = cstr(data, name_ptr);
        let fl = cstr(data, file_ptr);
        if nm.is_empty()
            || fl.is_empty()
            || !nm.chars().all(|c| (0x20..0x7f).contains(&(c as u32)))
            || !fl.chars().all(|c| (0x20..0x7f).contains(&(c as u32)))
        {
            continue;
        }
        let autoload = i32_at(data, a + 8).unwrap_or(0);
        let required = i32_at(data, a + 12).unwrap_or(0);
        out.push_str(&format!(
            "public Extension:{} = \n{{\n\tname = \"{}\",\n\tfile = \"{}\",\n\tautoload = {},\n\trequired = {},\n}}\n",
            g.name,
            escape_sp(&nm),
            escape_sp(&fl),
            autoload,
            required
        ));
    }
    if out.is_empty() {
        return String::new();
    }
    format!("// ---- 扩展依赖（.data 中的 Extension 结构） ----\n{}\n", comment_lines(&out))
}

/// 还原 `public SharedPlugin:__pl_xxx = { name = ..., file = ..., required = ... }`
/// 插件依赖结构：源码里 `#undef REQUIRE_PLUGIN #include <adminmenu>` 后编译器会
/// 在 `.data` 生成 4 个 cell（name 串地址 / file 串地址 / required / 预留）。
/// 名字以 `__pl_` 开头的全局被 `global_declarations` 当成编译器内部符号跳过，
/// 若不单独还原，`"adminmenu"`、`"adminmenu.smx"` 这类字符串就彻底丢失。
fn plugin_dependency_declarations(image: &SmxImage) -> String {
    let data = &image.data;
    if data.len() < 16 {
        return String::new();
    }
    let mut out = String::new();
    for g in &image.globals {
        if !g.name.starts_with("__pl_") {
            continue;
        }
        let a = g.address as usize;
        if a < 16 || a + 16 > data.len() {
            continue;
        }
        let name_ptr = u32_at(data, a).unwrap_or(0) as usize;
        let file_ptr = u32_at(data, a + 4).unwrap_or(0) as usize;
        if name_ptr < 16 || file_ptr < 16 || name_ptr >= data.len() || file_ptr >= data.len() {
            continue;
        }
        let nm = cstr(data, name_ptr);
        let fl = cstr(data, file_ptr);
        if nm.is_empty()
            || fl.is_empty()
            || !nm.chars().all(|c| (0x20..0x7f).contains(&(c as u32)))
            || !fl.chars().all(|c| (0x20..0x7f).contains(&(c as u32)))
        {
            continue;
        }
        let required = i32_at(data, a + 8).unwrap_or(0);
        out.push_str(&format!(
            "public SharedPlugin:{} = \n{{\n\tname = \"{}\",\n\tfile = \"{}\",\n\trequired = {},\n}}\n",
            g.name,
            escape_sp(&nm),
            escape_sp(&fl),
            required
        ));
    }
    if out.is_empty() {
        return String::new();
    }
    format!("// ---- 插件依赖（.data 中的 SharedPlugin 结构） ----\n{}\n", comment_lines(&out))
}

/// `.dbg.globals` 里混入了函数符号：其 `address` 是代码字节地址（= `start_pc * 4`），
/// `type_id` 为函数 tag 9，并非 `.data` 段偏移。若当成全局变量，会让
/// `known_global_name` 把同地址的字符串常量误替换成函数名（如 `"cstrike"` 变成
/// `OnPluginStart`），并干扰全局字符串表的区间划分。
fn is_func_symbol(g: &SmxVar) -> bool {
    g.type_id == 9 && g.start_pc > 0 && g.address as u32 == g.start_pc * 4
}

/// 还原 .data 段里全局字符串表的初始化式，产出 `static const char NAME[] = {...};` 文本。
pub fn global_declarations(image: &SmxImage) -> String {
    if image.data.is_empty() || image.globals.is_empty() {
        return String::new();
    }
    let mut globs: Vec<(i32, String, u32)> = image
        .globals
        .iter()
        .filter(|g| g.address >= 16 && !g.name.is_empty() && !is_func_symbol(g))
        .map(|g| (g.address, g.name.clone(), g.type_id))
        .collect();
    globs.sort_by_key(|g| g.0);
    globs.dedup_by_key(|g| g.0);
    let mut parser = GlobalTableParser::new(&image.data);
    // myinfo pubvar 的 5 个指针单元被 plugin_info 消耗（进文件头 myinfo 结构）
    for p in &image.pubvars {
        if p.name == "myinfo" && p.address >= 16 {
            parser.mark_range(p.address as usize, 20);
        }
    }
    // __ext_* / __pl_* 结构体本身（name/file 两指针 + autoload/required）由对应
    // 声明函数输出；只标记这 16 字节，否则同一指针会被匿名表当普通字符串表重复输出。
    for g in &image.globals {
        if (g.name.starts_with("__ext_") || g.name.starts_with("__pl_")) && g.address >= 16 {
            parser.mark_range(g.address as usize, 16);
        }
    }
    let mut out = String::new();
    let ext = format!(
        "{}{}",
        extension_declarations(image),
        plugin_dependency_declarations(image)
    );
    let mut emitted = 0usize;
    for i in 0..globs.len() {
        let (addr, name, type_id) = &globs[i];
        if name.starts_with("__") || name == "myinfo" || name == "cellmin" {
            continue;
        }
        let start = *addr as usize;
        let end = if i + 1 < globs.len() {
            globs[i + 1].0 as usize
        } else {
            image.data.len()
        };
        if end <= start || end > image.data.len() {
            continue;
        }
        // 短全局（区间 ≤ 8 字节）放不下指针表，只可能是内联字符数组本体：
        // `static const char PISTOLNETCLASS[] = "CPistol";`（恰 8 字节，含 NUL）。
        if end - start <= 8 {
            if let Some(s) = parser.text_at_known_start(start) {
                let n = s.as_bytes().len();
                let clean = s.chars().all(|c| c >= ' ' || matches!(c, '\t' | '\r' | '\n'));
                if clean && n >= 2 && n + 1 <= end - start {
                    out.push_str(&format!(
                        "static const char {}[] = \"{}\";\n",
                        name,
                        escape_sp(&s)
                    ));
                    emitted += 1;
                }
            }
            continue;
        }
        // 先试 enum struct 数组（内联布局，按 RTTI 类型还原）
        if !image.enum_structs.is_empty() {
            let ty = decode_type_id(*type_id, &image.rtti_data, 0);
            if let Some(RttType::FixedArray(n, inner)) = ty {
                if let RttType::EnumStruct(idx) = *inner {
                    if let Some(def) = image.enum_structs.get(idx as usize) {
                        if let Some(text) = render_enum_struct_array(image, name, start, end, n as usize, def) {
                            out.push_str(&text);
                            emitted += 1;
                            continue;
                        }
                    }
                }
            }
        }
        let cells = (end - start) / 4;
        parser.budget = 20_000;
        let Some(node) = parser.parse_table(start, cells, 1) else {
            // 内联字符数组全局：`char g_State[16] = "missing";`
            // .data 里就是字符串本体（不是指针），指令流只引用变量名，
            // 不输出初始化式的话这个字符串就整个丢了。
            // 用 text_at_known_start：`static const char hexchars[] = "0123…"` 前面
            // 紧挨着随机字节（如 0xc6，is_text_byte 为真）时前字节检查会误拒。
            if let Some(s) = parser.text_at_known_start(start) {
                let n = s.as_bytes().len();
                let clean = s.chars().all(|c| c >= ' ' || matches!(c, '\t' | '\r' | '\n'));
                if clean && n >= 2 && start + n + 1 <= end.min(image.data.len()) {
                    out.push_str(&format!(
                        "static const char {}[] = \"{}\";\n",
                        name,
                        escape_sp(&s)
                    ));
                    emitted += 1;
                    continue;
                }
            }
            // 单元素字符串表 `char X[][] = { "str" };`：指针表只有一个项，
            // parse_table 的扁平数组分支要求至少 2 项，会整张表漏掉。
            // 这里兜底：首 cell 是指向合法字符串的指针就还原成 1×1 表。
            if cells >= 1 {
                if let Some(v) = u32_at(&image.data, start) {
                    if let Some(s) = parser.str_val(v) {
                        if !s.is_empty() {
                            out.push_str(&format!(
                                "static const char {}[][] = {{\"{}\"}};\n",
                                name,
                                escape_sp(&s)
                            ));
                            emitted += 1;
                        }
                    }
                }
            }
            continue;
        };
        let mut ne = 0usize;
        let total = node.leaf_count(&mut ne);
        if total < 2 || ne < 2 {
            continue;
        }
        let dims = node.dims();
        out.push_str(&format!(
            "static const char {}{} = ",
            name,
            "[]".repeat(dims.max(1))
        ));
        render_gnode(&node, 0, &mut out);
        out.push_str(";\n");
        emitted += 1;
    }
    let anon = anonymous_string_tables(image, &parser.used);
    if emitted == 0 && anon.is_empty() {
        return ext;
    }
    format!(
        "{ext}// ---- 全局字符串表（由 .data 段指针表还原的初始化式） ----\n{out}\n{anon}"
    )
}

/// 由 `.dbg.globals` 的 RTTI type_id 还原全局变量声明（含定长数组维度）。
fn rtti_global_decl(name: &str, type_id: u32, image: &SmxImage) -> Option<String> {
    let mut suffix = String::new();
    let mut cur = decode_type_id(type_id, &image.rtti_data, 0)?;
    loop {
        match cur {
            RttType::Scalar(c) => {
                let base = match c {
                    0x01 => "bool",
                    0x06 => "int",
                    0x0c => "float",
                    0x0e => "char",
                    0x42 => "Handle",
                    _ => return None,
                };
                return Some(format!("{base} {name}{suffix}"));
            }
            RttType::FixedArray(n, inner) => {
                if n == 0 || n > 4096 {
                    return None;
                }
                suffix.push_str(&format!("[{n}]"));
                cur = *inner;
            }
            RttType::Array(inner) => {
                suffix.push_str("[]");
                cur = *inner;
            }
            RttType::EnumStruct(idx) => {
                let s = image.enum_structs.get(idx as usize)?;
                return Some(format!("{} {name}{suffix}", s.name));
            }
            RttType::Other => return None,
        }
    }
}

/// 给伪源码里引用、却没被字符串表段声明的具名全局补声明（否则 E017）。
/// `.dbg.globals` 中的标量/句柄/普通数组全局在 `global_declarations` 里不会输出，
/// 而字节码的 `load.pri` / `stor.pri` 直接引用它们的名字，回编译必然缺符号。
fn missing_global_declarations(image: &SmxImage, globals_src: &str, body: &str) -> String {
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut tok = String::new();
    for c in body.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            tok.push(c);
        } else if !tok.is_empty() {
            used.insert(std::mem::take(&mut tok));
        }
    }
    if !tok.is_empty() {
        used.insert(tok);
    }
    // 从 methodmap native 名推导「成员 -> 所属 methodmap」：`ConVar.BoolValue.get` → BoolValue: ConVar
    let mut member_types: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for n in &image.natives {
        let parts: Vec<&str> = n.split('.').collect();
        if parts.len() >= 2 && includes::METHODMAP_TYPES.contains(&parts[0]) {
            member_types.entry(parts[1]).or_insert(parts[0]);
        }
    }
    // 具名 pubvar 与 .dbg.globals 都是源码里的全局符号；后者中的字符串表已由
    // global_declarations 输出，这里只补标量/句柄/普通数组。三个内建 pubvar
    // 由 sourcemod 头文件声明，不能再定义一次。
    let builtin_pubvars = ["MaxClients", "NULL_STRING", "NULL_VECTOR"];
    let mut rtti_types: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    for g in &image.globals {
        if !is_func_symbol(g) && !g.name.is_empty() {
            rtti_types.entry(g.name.as_str()).or_insert(g.type_id);
        }
    }
    let mut names: Vec<&str> = image
        .globals
        .iter()
        .filter(|g| !is_func_symbol(g))
        .map(|g| g.name.as_str())
        .chain(image.pubvars.iter().map(|p| p.name.as_str()))
        .collect();
    names.sort_unstable();
    names.dedup();
    let mut out = String::new();
    for name in names {
        if name.is_empty()
            || name.starts_with("__")
            || name == "myinfo"
            || name == "cellmin"
            || builtin_pubvars.contains(&name)
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || name.chars().next().map_or(true, |c| c.is_ascii_digit())
            || !used.contains(name)
        {
            continue;
        }
        // 已在字符串表段声明过（跳过，避免重复定义 E021）
        if globals_src.lines().any(|l| {
            let t = l.trim_start();
            (t.starts_with("static ") || t.starts_with("int ") || t.starts_with("char "))
                && (t.contains(&format!("{name}[")) || t.contains(&format!("{name} =")))
        }) {
            continue;
        }
        let decl = if let Some(&tid) = rtti_types.get(name) {
            if let Some(d) = rtti_global_decl(name, tid, image) {
                d
            } else {
                fallback_global_decl(name, body, &member_types)
            }
        } else {
            fallback_global_decl(name, body, &member_types)
        };
        out.push_str(&decl);
        out.push_str(";\n");
    }
    if out.is_empty() {
        String::new()
    } else {
        format!("// ---- 标量/句柄全局声明 ----\n{out}\n")
    }
}

fn fallback_global_decl(
    name: &str,
    body: &str,
    member_types: &std::collections::HashMap<&str, &str>,
) -> String {
    if body.contains(&format!("{name}[")) {
        let is_str = name.starts_with("g_s")
            || name.starts_with("s_")
            || name.contains("name")
            || name.contains("path")
            || name.contains("str");
        if is_str {
            format!("char {name}[1024]")
        } else {
            format!("int {name}[1024]")
        }
    } else {
        let mut mapped = None;
        for (member, mtype) in member_types {
            if body.contains(&format!("{name}.{member}")) {
                mapped = Some(*mtype);
                break;
            }
        }
        match mapped {
            Some(t) => format!("{t} {name}"),
            None => format!("int {name}"),
        }
    }
}

/// 匿名（无调试符号）的字符串指针表：编译器会做死代码消除，未在代码中被引用的
/// 全局 `char x[N][] = {...}` 在 `.dbg.globals` 里完全没有符号，`.data` 里只
/// 剩一张「连续指针 → NUL 结尾字符串」的匿名表（define.sp 的 52 条字符串全是
/// 这种，fireworks_01…、29 条武器模型路径…）。`global_declarations` 只能基于
/// 具名全局变量工作，这里扫描未被具名全局覆盖的指针单元，把连续的指针串还原成
/// `static const char __anon_N[] = {...};`。
fn anonymous_string_tables(image: &SmxImage, used: &std::collections::HashSet<usize>) -> String {
    let d = &image.data;
    let n = d.len();
    if n < 32 {
        return String::new();
    }
    let smap = &image.string_at;
    // 指针目标必须是「真正的字符串起点」：前字节为 NUL（紧接上一串的终止符）。
    let good = |a: usize| -> Option<String> {
        if a < 16 || a >= n {
            return None;
        }
        // 空字符串表项：`""` 在 .data 里指向字符串池里的 NUL 字节（前后都是 0），
        // string_at 不登记空串，直接按地址认。`g_sTeamName = {"Spectator","",…}`
        // 这类带空串的表如果不认，连续指针串会在空串处被腰斩，前半截单独成表被
        // 长度阈值丢弃，后半截又拆成多张碎表。
        if d[a] == 0 && a > 0 && d[a - 1] == 0 {
            return Some(String::new());
        }
        let s = smap.get(&(a as u32))?;
        if s.starts_with('\u{e000}') {
            return None; // 二进制签名串不是指针表项
        }
        if a > 0 && d[a - 1] != 0 {
            return None;
        }
        if s.chars().any(|c| (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r')) {
            return None;
        }
        Some(s.clone())
    };
    let mut out = String::new();
    let mut idx = 0usize;
    let mut i = 16usize;
    while i + 8 <= n {
        let mut vals: Vec<String> = Vec::new();
        let mut long_cnt = 0usize;
        let mut a = i;
        while a + 4 <= n {
            if used.contains(&a) {
                break;
            }
            let Some(v) = u32_at(d, a) else { break };
            let Some(s) = good(v as usize) else { break };
            // 1~2 字符的串（"35"、"80"、"1" 之类物品表数值、短名）不能作为表头，
            // 否则指针低位字节凑出的碎片会被当成新表；但一旦已确认这是指针表
            // （前面已有 ≥3 字符的正常串），表中间的短串必须照单全收，否则
            // `{"item_pills","35","item_first_aid"}` 会在 "35" 处断成两截，
            // 短串后面的那半张表只剩单条而被整体丢掉。
            if s.len() < 3 {
                if vals.is_empty() || long_cnt == 0 {
                    break;
                }
            } else {
                long_cnt += 1;
            }
            vals.push(s);
            a += 4;
        }
        if vals.len() >= 2 && long_cnt >= 1 {
            idx += 1;
            out.push_str(&format!("static const char __anon_{idx}[][] = \n{{\n"));
            for (k, s) in vals.iter().enumerate() {
                out.push_str(&format!(
                    "    \"{}\"{}\n",
                    escape_sp(s),
                    if k + 1 < vals.len() { "," } else { "" }
                ));
            }
            out.push_str("};\n");
            i = a;
        } else {
            i += 4;
        }
    }
    if out.is_empty() {
        return String::new();
    }
    format!("// ---- 未命名全局字符串表（.data 段匿名指针表还原） ----\n{out}\n")
}

/// 调试符号里的变量名可能是 SourcePawn 保留字（`this`、`int` 等），
/// 直接输出 `int this` / `int int` / `return int` 会触发 E001。
/// 仅替换字符串字面量之外的代码 token，保证声明与引用同步改名且不改动任何字符串常量。
fn sanitize_reserved_idents(src: &str) -> String {
    const RESERVED: &[&str] = &[
        "this", "int", "float", "bool", "char", "void", "Handle", "new", "delete",
        "return", "if", "else", "for", "while", "switch", "case", "default", "break",
        "continue", "const", "static", "public", "stock", "native", "sizeof", "view_as",
        "true", "false", "null", "operator", "enum", "struct", "methodmap", "property",
    ];
    const TYPE_KW: &[&str] = &["int", "float", "bool", "char", "void", "Handle", "String", "Float"];
    // 按 Unicode 字符扫描，绝不能逐字节 push，否则 UTF-8 多字节字符串会被破坏
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut in_str = false;
    let mut escape = false;
    let mut prev_word = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            prev_word.clear();
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            // 调试符号可能真的叫 `int` / `float` 等保留字。声明处的类型关键字要保留，
            // 而表达式位置（`int++`、`return int`、`int = 5`）必须改名，否则 E001。
            let next_sig = chars[i..].iter().copied().find(|c| !c.is_ascii_whitespace());
            let expr_use = matches!(next_sig, Some('+' | '-' | '=' | '[' | '.' | ')' | ',' | ';'))
                && !(TYPE_KW.contains(&word.as_str()) && matches!(next_sig, Some('[' | ')')))
                && !matches!(word.as_str(), "return" | "if" | "else" | "for" | "while" | "switch"
                    | "case" | "default" | "break" | "continue" | "true" | "false" | "null");
            let rename = word == "this"
                || (RESERVED.contains(&word.as_str())
                    && (TYPE_KW.contains(&prev_word.as_str()) || prev_word == "return" || expr_use));
            if rename {
                out.push_str(&word);
                out.push_str("_arg");
                prev_word.clear();
            } else {
                out.push_str(&word);
                prev_word = word;
            }
            continue;
        }
        out.push(c);
        if !c.is_ascii_whitespace() {
            prev_word.clear();
        }
        i += 1;
    }
    out
}

/// 由 `SmxImage` 补全反汇编、伪源码与统计，产出最终分析结果。
pub(crate) fn finish(image: &SmxImage, mut analysis: SmxAnalysis) -> SmxAnalysis {
    let dis = disasm::disassemble(image);
    let pseudo = decompile::decompile(image, &dis);

    // 将每个函数的反汇编和伪源码挂到对应方法上
    for m in &mut analysis.methods {
        let key = m.start;
        if let Some(text) = dis.by_method.get(&key) {
            m.disassembly = text.clone();
        }
        if let Some(text) = pseudo.by_method.get(&key) {
            m.pseudo_code = text.clone();
        }
        if let Some(n) = pseudo.notes_by_method.get(&key) {
            m.notes = n.clone();
        }
    }
    analysis.full_disassembly = dis.full;
    // #pragma / #include 等预处理指令不保存在 SMX 中，按实际引用的 natives 反推必要 include；
    // myinfo 同样由加载器直接读 .data，不出现在指令流中。两者一并补回顶部，
    // 使「完整 SP」视图与导出的 .sp 具备可用的 SourcePawn 文件头。
    let mut full = String::new();
    full.push_str("#pragma semicolon 1\n");
    // 反编译器会还原 `public Extension:__ext_xxx = {...}` 等旧式声明，
    // 若强行要求 newdecls required 会与自身输出冲突（E147）。optional 同时
    // 允许新旧两种声明，是唯一能容纳还原结果的设置。
    full.push_str("#pragma newdecls optional\n");
    let incs = includes::infer_includes(&analysis.natives);
    for inc in &incs {
        if inc == "adminmenu" {
            full.push_str("#undef REQUIRE_PLUGIN\n");
        }
        full.push_str(&format!("#include <{inc}>\n"));
    }
    full.push('\n');
    if analysis.plugin_info.len() >= 2 {
        let mut lines = Vec::new();
        for (label, value) in &analysis.plugin_info {
            let key = match label.as_str() {
                "名称" | "标题" => "name",
                "说明" => "description",
                "作者" => "author",
                "版本" => "version",
                "网址" => "url",
                _ => continue,
            };
            let escaped = if let Some(body) = value.strip_prefix('\u{e002}') {
                body.to_string()
            } else if let Some(body) = value.strip_prefix('\u{e000}') {
                body.chars().map(|c| format!("\\x{:02x}", (c as u32) & 0xff)).collect()
            } else {
                value.replace('\\', "\\\\").replace('"', "\\\"")
            };
            lines.push(format!("    {key} = \"{escaped}\","));
        }
        if lines.len() >= 2 {
            full.push_str("public Plugin myinfo = {\n");
            full.push_str(&lines.join("\n"));
            full.push_str("\n};\n\n");
        }
    }
    // 全局字符串表（.data 指针表）在指令流之外，单独还原成初始化式输出
    let globals_src = global_declarations(image);
    if !globals_src.is_empty() {
        full.push_str(&globals_src);
    }
    let body = sanitize_reserved_idents(&pseudo.full);
    let extra_decls = missing_global_declarations(image, &globals_src, &body);
    if !extra_decls.is_empty() {
        full.push_str(&extra_decls);
    }
    full.push_str(&body);
    analysis.pseudo_source = full;
    analysis.stats = SmxStats {
        sections: analysis.sections.len(),
        publics: analysis.publics.len(),
        natives: analysis.natives.len(),
        pubvars: analysis.pubvars.len(),
        methods: analysis.methods.len(),
        strings: analysis.strings.len(),
        source_lines: image.lines.len(),
        instructions: dis.instruction_count,
    };
    analysis
}
