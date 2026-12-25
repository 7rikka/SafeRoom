//! SMX 容器与元数据解析（只读，带边界检查）。

use std::collections::BTreeMap;

use flate2::read::ZlibDecoder;
use std::io::Read;

use super::*;

const MAGIC: u32 = 0x5350_4646; // "FFPS"
const MAX_IMAGE: usize = 128 * 1024 * 1024;
const MAX_STRINGS: usize = 8000;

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
/// 先严格按 UTF-8 解，失败再用 GBK 回退，避免出现 `������AI` 这类乱码。
fn decode_text(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::GBK.decode(b).0.into_owned(),
    }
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

fn extract_strings(data: &[u8], base: u32) -> (Vec<SmxDataString>, BTreeMap<u32, String>) {
    let mut out = Vec::new();
    let mut map = BTreeMap::new();
    let mut i = 0usize;
    let printable = |c: u8| (c >= 0x20 && c != 0x7f) || c == b'\t' || c == b'\r' || c == b'\n';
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
        let len = i - start;
        if len >= 4 && len <= 512 {
            let s = decode_text(&data[start..i]);
            // GBK 解码失败（随机二进制字节）会产生替换字符，把它们滤掉免得污染字符串表
            if !s.contains('\u{fffd}') {
                let addr = base.wrapping_add(start as u32);
                // 0..15 是 NULL / 布尔 / 小枚举常量的常见取值；.data 偏移 0 往往是
                // 编译器版本元数据字符串，绝不能让整数 0 被解析成字符串指针。
                if addr >= 16 {
                    map.entry(addr).or_insert_with(|| s.clone());
                }
                out.push(SmxDataString { address: addr, value: s });
            }
        }
        i += 1;
    }
    (out, map)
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
    let (strings, string_at) = extract_strings(&data, 0);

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
            globals.push(SmxVar {
                address: i32_at(r, 0).unwrap_or(0),
                vclass: u8_at(r, 4).unwrap_or(0),
                vclass_label: vclass_label(u8_at(r, 4).unwrap_or(0)),
                name: cstr(&debug_names, u32_at(r, 5).unwrap_or(0) as usize),
                type_id: u32_at(r, 17).unwrap_or(0),
            });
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
            };
            if vclass == 0 || vclass == 2 {
                globals.push(v);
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

    // myinfo 插件信息：pubvar "myinfo" 指向 data 段里的 4 个字符串指针
    let mut plugin_info = Vec::new();
    if let Some(mi) = pubvars.iter().find(|p| p.name == "myinfo") {
        let addr = mi.address as usize;
        if addr + 16 <= data.len() {
            // myinfo 的 4 个字符串指针顺序实测为：名称、说明、作者、版本
            let labels = ["名称", "说明", "作者", "版本"];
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
    full.push_str("#pragma newdecls required\n");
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
                _ => continue,
            };
            let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
            lines.push(format!("    {key} = \"{escaped}\","));
        }
        if lines.len() >= 2 {
            full.push_str("public Plugin myinfo = {\n");
            full.push_str(&lines.join("\n"));
            full.push_str("\n};\n\n");
        }
    }
    full.push_str(&pseudo.full);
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
