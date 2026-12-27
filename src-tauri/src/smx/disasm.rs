//! SourcePawn v1 / v2 字节码反汇编，带源码行号、局部变量名、native 名与字符串注释。

use std::collections::BTreeMap;

use super::opcodes::{lookup_v1, lookup_v2, OperandKind, OpInfo};
use super::SmxImage;

#[derive(Debug, Clone)]
pub struct Instr {
    pub addr: u32,
    pub cells: usize,
    pub op: u32,
    pub name: &'static str,
    pub kind: OperandKind,
    pub args: Vec<i32>,
    pub operand: String,
    pub line: Option<u32>,
    pub comment: String,
}

pub struct DisasmResult {
    pub instrs: Vec<Instr>,
    pub full: String,
    pub by_method: BTreeMap<u32, String>,
    pub instruction_count: usize,
}

fn format_operand(args: &[i32], info: &OpInfo, image: &SmxImage, m_idx: Option<usize>) -> (String, String) {
    let mut text = String::new();
    let mut comment = String::new();
    match info.kind {
        OperandKind::None => {}
        OperandKind::Imm => {
            if let Some(&v) = args.first() {
                let u = v as u32;
                if u >= 16 {
                    if let Some(s) = image.string_at.get(&u) {
                        text = format!("\"{}\"", escape(s));
                        comment = format!("0x{u:x} · 字符串常量");
                    } else {
                        text = format!("{v}");
                    }
                } else {
                    text = format!("{v}");
                }
            }
        }
        OperandKind::CodeAddr => {
            if let Some(&v) = args.first() {
                // 跳转/调用操作数是字节偏移，指令地址与 methods.start/end 是 cell 地址
                let cell = image.header.cell_size.max(1) as u32;
                let t = (v as u32) / cell;
                text = format!("L{t:04}");
                if let Some(m) = image.methods.iter().find(|m| m.start == t) {
                    comment = m.name.clone();
                }
            }
        }
        OperandKind::Native => {
            if let Some(&v) = args.first() {
                let idx = v as usize;
                text = format!("{idx}");
                if let Some(n) = image.natives.get(idx) {
                    comment = n.clone();
                }
            }
        }
        OperandKind::NativeArgc => {
            if let Some(&v) = args.first() {
                let idx = v as usize;
                text = format!("{idx}");
                if let Some(n) = image.natives.get(idx) {
                    comment = format!("{n}({} 参数)", args.get(1).copied().unwrap_or(0));
                }
            }
        }
        OperandKind::DataAddr => {
            if let Some(&v) = args.first() {
                let u = v as u32;
                if u < 16 {
                    text = format!("0x{u:x}");
                } else if let Some(s) = image.string_at.get(&u) {
                    text = format!("0x{u:x}");
                    comment = format!("\"{}\"", escape(s));
                } else if let Some(g) = image.globals.iter().find(|g| g.address == v) {
                    text = format!("0x{u:x}");
                    comment = format!("全局 {}", g.name);
                } else {
                    text = format!("0x{u:x}");
                }
            }
        }
        OperandKind::StackAddr => {
            if let Some(&v) = args.first() {
                text = format!("{v}");
                if let Some(m_idx) = m_idx {
                    if let Some(m) = image.methods.get(m_idx) {
                        if let Some(l) = m.locals.iter().find(|l| l.address == v) {
                            comment = format!("{} ({})", l.name, l.vclass_label);
                        }
                    }
                }
            }
        }
        OperandKind::TwoImm => {
            text = args.iter().map(|v| format!("{v}")).collect::<Vec<_>>().join(", ");
            if let Some(&a) = args.first() {
                if let Some(s) = image.string_at.get(&(a as u32)) {
                    comment = format!("\"{}\"", escape(s));
                }
            }
        }
        OperandKind::CaseTable => {
            // 官方布局（vm/legacy/pcode-reader.h::OP_CASETBL）：
            //   opcode, ncases, default 字节偏移, 随后 ncases 对 (case 值, 目标字节偏移)。
            let n = args.first().copied().unwrap_or(0).max(0) as usize;
            let cell = image.header.cell_size.max(1) as u32;
            let pairs: Vec<String> = (0..n)
                .filter_map(|i| {
                    let val = *args.get(2 + i * 2)?;
                    let tgt = *args.get(3 + i * 2)?;
                    Some(format!("{val} => L{:04}", (tgt as u32) / cell))
                })
                .collect();
            let default = args
                .get(1)
                .map(|&v| format!("L{:04}", (v as u32) / cell))
                .unwrap_or_default();
            text = format!("{n} default {default} [{}]", pairs.join(", "));
        }
        OperandKind::Raw => {
            text = args
                .iter()
                .map(|v| {
                    let u = *v as u32;
                    if u >= 16 {
                        if let Some(s) = image.string_at.get(&u) {
                            return format!("\"{}\"", escape(s));
                        }
                    }
                    format!("{v}")
                })
                .collect::<Vec<_>>()
                .join(", ");
        }
    }
    (text, comment)
}

fn escape(s: &str) -> String {
    if let Some(body) = s.strip_prefix('\u{e002}') {
        return body.chars().take(120).collect();
    }
    if let Some(body) = s.strip_prefix('\u{e000}') {
        return body.chars()
            .take(30)
            .map(|c| format!("\\x{:02x}", (c as u32) & 0xff))
            .collect::<String>();
    }
    s.chars()
        .flat_map(|c| match c {
            '\\' => vec!['\\', '\\'],
            '\n' => vec!['\\', 'n'],
            '\r' => vec!['\\', 'r'],
            '\t' => vec!['\\', 't'],
            '"' => vec!['\\', '"'],
            // 控制字符输出成真正的 `\xNN` 转义：以前只写了反斜杠和 x，
            // 所有控制字节都变成没有十六进制位的 `\x`，反汇编里无法分辨
            // 颜色码 `\x03`/`\x04`/`\x05` 与 `\n` 等，也无法和伪源码对照。
            c if (c as u32) < 0x20 => format!("\\x{:02x}", c as u32).chars().collect(),
            c => vec![c],
        })
        .take(120)
        .collect()
}

pub fn disassemble(image: &SmxImage) -> DisasmResult {
    let cells = &image.cells;
    let v2 = image.header.is_v2_code;
    let mut instrs = Vec::new();
    let mut addr = 0usize;

    while addr < cells.len() {
        let op = cells[addr] as u32;
        let info = if v2 { lookup_v2(op) } else { lookup_v1(op) };
        let (name, size, kind) = match info {
            Some(i) => {
                let sz = if i.cells < 0 {
                    // casetbl 布局：opcode(1) + count(1) + count 个 (case, target) 对 + default target(1)
                    // 即 3 + 2*count。此前写成 1 + 2*n*2（n=5 时 21，实际 13），
                    // 一条 casetbl 就让后面所有方法整体错位（反汇编 `??` 与漏定义）。
                    let n = cells.get(addr + 1).copied().unwrap_or(0).max(0) as usize;
                    (3 + 2 * n).min(4096)
                } else {
                    (i.cells as usize).max(1)
                };
                (i.name, sz, i.kind)
            }
            None => (
                "??",
                1,
                OperandKind::None,
            ),
        };
        let size = size.min(cells.len() - addr);
        let op_info = OpInfo { code: op, name, cells: size as i32, kind };
        let args = cells[addr + 1..addr + size].to_vec();
        let m_idx = image
            .methods
            .iter()
            .position(|m| (addr as u32) >= m.start && (addr as u32) < m.end);
        let (operand, comment) = format_operand(&args, &op_info, image, m_idx);
        instrs.push(Instr {
            addr: addr as u32,
            cells: size,
            op,
            name,
            kind,
            args,
            operand,
            line: image.lines.get(&(addr as u32)).copied(),
            comment,
        });
        addr += size;
    }

    let mut full = String::new();
    full.push_str(&format!("; {} · SourcePawn 反汇编\n", image.file_name));
    full.push_str(&format!(
        "; 容器 {} / 字节码 v{} / features 0x{:x} / {} 条指令\n\n",
        image.header.version_label, image.header.code_version, image.header.code_features, instrs.len()
    ));
    let mut by_method: BTreeMap<u32, String> = BTreeMap::new();

    // 按方法地址排序后分段输出；rtti.methods 的行序并非地址序，直接线性推进会把
    // 大量指令误归到「方法外代码」（如 0x0872/0x1600 之后的方法全部丢失分段）。
    let mut sorted_methods: Vec<&super::SmxMethod> = image.methods.iter().collect();
    sorted_methods.sort_by_key(|m| m.start);
    let mut method_idx = 0usize;
    let mut outside = String::new();
    for ins in &instrs {
        while method_idx < sorted_methods.len() && ins.addr >= sorted_methods[method_idx].end {
            method_idx += 1;
        }
        let in_method = sorted_methods
            .get(method_idx)
            .copied()
            .filter(|m| ins.addr >= m.start && ins.addr < m.end);
        let line = format_instr(ins);
        match in_method {
            Some(m) => {
                let entry = by_method.entry(m.start).or_insert_with(|| {
                    let pub_tag = if m.is_public { " [public]" } else { "" };
                    format!("; ---- {} ({}..{}){pub_tag} ----\n", m.name, m.start, m.end)
                });
                if let Some(ln) = ins.line {
                    entry.push_str(&format!("; line {ln}\n"));
                }
                entry.push_str(&line);
                entry.push('\n');
            }
            None => {
                if let Some(ln) = ins.line {
                    outside.push_str(&format!("; line {ln}\n"));
                }
                outside.push_str(&line);
                outside.push('\n');
            }
        }
    }
    if !outside.is_empty() {
        full.push_str("; ---- 初始化 / 方法外代码 ----\n");
        full.push_str(&outside);
        full.push('\n');
    }
    for m in &image.methods {
        if let Some(text) = by_method.get(&m.start) {
            full.push_str(text);
            full.push('\n');
        }
    }

    DisasmResult {
        instruction_count: instrs.len(),
        instrs,
        full,
        by_method,
    }
}

fn format_instr(ins: &Instr) -> String {
    let mut s = format!("{:05}:  {:12}", ins.addr, ins.name);
    if !ins.operand.is_empty() {
        s.push(' ');
        s.push_str(&ins.operand);
    }
    if !ins.comment.is_empty() {
        s.push_str(&format!("   ; {}", ins.comment));
    }
    s
}
