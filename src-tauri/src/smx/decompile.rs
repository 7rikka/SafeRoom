//! 从 SourcePawn v1 栈机字节码还原近似 `.sp` 伪源码。
//!
//! 目标是「可读、可搜索、可辅助分析」，不是保证可重新编译：
//! 1. 以基本块 + 抽象栈模拟每个块，恢复赋值、调用、条件跳转与返回语句；
//! 2. 结合 `.dbg.locals` / `.natives` / `.data` 字符串表恢复函数签名、局部变量名、native 名、字面量；
//! 3. 所有基本块都输出，跳转目标必带标签；对「跳过一段连续块」的前向条件跳转折叠成 `if (!cond) { ... }`，
//!    无法规则化的分支保留 `goto Lxxxx`，保证不丢代码。
//!
//! 指令语义依据 AlliedModders `sourcepawn/vm/legacy/interpreter.cpp`：
//! - `stor.i` / `strb.i`：`*ALT = PRI`（ALT 是目的地址，PRI 是值）
//! - `jzer/jnz/jeq/...`：比较 `PRI op ALT`（`jzer` / `jnz` 只测 PRI）
//! - `sysreq.n`：native 下标 a0、参数个数 a1，参数已压栈，返回值在 PRI
//! - `call`：目标地址 a0，参数个数取目标方法的 `param_count`，返回值在 PRI

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::disasm::{DisasmResult, Instr};
use super::{SmxImage, SmxMethod, SmxVar};

#[derive(Default)]
pub struct DecompileResult {
    pub full: String,
    pub by_method: BTreeMap<u32, String>,
    pub notes_by_method: BTreeMap<u32, Vec<String>>,
}

#[derive(Clone, Debug)]
struct State {
    stack: Vec<String>,
    pri: String,
    alt: String,
    /// PRI 里是否是刚完成的调用表达式（区别于比较/算术表达式），
    /// 用于决定未被消费的调用要补发成独立语句，而条件值不能清空。
    pri_call: bool,
}

impl State {
    fn new() -> Self {
        Self { stack: Vec::new(), pri: String::new(), alt: String::new(), pri_call: false }
    }
    fn pop(&mut self) -> String {
        self.stack.pop().unwrap_or_default()
    }
    fn push(&mut self, e: String) {
        if self.stack.len() < 64 {
            self.stack.push(e);
        }
    }
}

fn lit(v: i32, image: &SmxImage) -> String {
    let u = v as u32;
    // 2 的幂小整数常作为 sizeof / 数组长度（如 char error[256] -> 256），
    // 即使 data 段恰好有同地址的字符串也不要误判成字符串指针。
    let likely_size = v > 0 && v <= 4096 && (v as u32).is_power_of_two();
    if u >= 16 && !likely_size {
        if let Some(s) = image.string_at.get(&u) {
            return format!("\"{}\"", sanitize(s));
        }
    }
    // SourcePawn 用 32 位位模式传递 float 常量（如 1.0 -> 0x3f800000）
    if matches!(u, 0x3f80_0000 | 0x4000_0000 | 0x4040_0000 | 0x4080_0000) {
        let f = f32::from_bits(u);
        return format!("{f:.1}f /*{u:#x}*/");
    }
    if v.abs() < 100_000 {
        format!("{v}")
    } else {
        format!("0x{u:x}")
    }
}

fn sanitize(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '\n' => vec!['\\', 'n'],
            '\r' => vec!['\\', 'r'],
            '\t' => vec!['\\', 't'],
            '"' => vec!['\\', '"'],
            c if (c as u32) < 0x20 => vec![' ', ' '],
            c => vec![c],
        })
        .take(160)
        .collect()
}

fn cap(s: String) -> String {
    if s.len() > 200 {
        format!("{}…", &s[..196])
    } else {
        s
    }
}

fn bin(op: &str, a: &str, b: &str) -> String {
    if a.is_empty() || b.is_empty() || a.contains("/*undef*/") || b.contains("/*undef*/") {
        return "/*undef*/".into();
    }
    cap(format!("({a} {op} {b})"))
}

fn un(op: &str, a: &str) -> String {
    if a.is_empty() || a.contains("/*undef*/") {
        return "/*undef*/".into();
    }
    cap(format!("{op}({a})"))
}

fn local_name(image: &SmxImage, method_idx: usize, addr: i32) -> String {
    if let Some(m) = image.methods.get(method_idx) {
        if let Some(v) = m.locals.iter().find(|v| v.address == addr && !v.name.is_empty()) {
            return v.name.clone();
        }
    }
    if addr < 0 {
        format!("stack_{}", -addr)
    } else {
        format!("arg_{addr}")
    }
}

fn global_name(image: &SmxImage, addr: i32) -> String {
    if let Some(v) = image.globals.iter().find(|v| v.address == addr && !v.name.is_empty()) {
        return v.name.clone();
    }
    if let Some(p) = image.pubvars.iter().find(|p| p.address as i32 == addr) {
        return p.name.clone();
    }
    if addr >= 16 {
        if let Some(s) = image.string_at.get(&(addr as u32)) {
            return format!("\"{}\"", sanitize(s));
        }
    }
    format!("g_0x{:x}", addr as u32)
}

fn native_name(image: &SmxImage, idx: i32) -> String {
    image
        .natives
        .get(idx as usize)
        .cloned()
        .unwrap_or_else(|| format!("native_{idx}"))
}

fn clean_method_name(name: &str) -> String {
    // `.3488.SQLite_UseDatabase` 这类内部入口名，保留最后一段可读名
    name.rsplit('.').next().unwrap_or(name).to_string()
}

fn method_name(image: &SmxImage, addr: u32) -> String {
    image
        .methods
        .iter()
        .find(|m| m.start == addr)
        .map(|m| clean_method_name(&m.name))
        .unwrap_or_else(|| format!("sub_{addr:04}"))
}

fn guess_type(v: &SmxVar) -> &'static str {
    // rtti 的 type_id 是类型表偏移；0x10 / 0x60 在 SourcePawn 1.11/1.12 里常见为 bool / int。
    match v.type_id {
        16 => "bool",
        96 => "int",
        _ => "int",
    }
}

/// 单条指令的抽象执行；返回可选的语句（赋值/调用/条件）。
fn step(
    ins: &Instr,
    st: &mut State,
    image: &SmxImage,
    method_idx: usize,
    stmt_out: &mut Option<String>,
    notes: &mut BTreeSet<String>,
) {
    let a0 = ins.args.first().copied().unwrap_or(0);
    let a1 = ins.args.get(1).copied().unwrap_or(0);
    st.pri_call = false;

    match ins.name {
        "none" | "nop" | "break" | "proc" | "endproc" | "halt" | "bounds"
        | "stack" | "heap" | "heap.save" | "heap.restore" | "trk.push.c" | "trk.pop"
        | "stradjust.pri" | "swap.pri" | "swap.alt" | "casetbl" | "switch" => {}

        "const.pri" => st.pri = lit(a0, image),
        "const.alt" => st.alt = lit(a0, image),
        "const" => {
            st.pri = lit(a0, image);
            st.alt = lit(a1, image);
        }
        "const.s" => {
            st.push(lit(a0, image));
            st.push(lit(a1, image));
        }
        "zero.pri" => st.pri = "0".into(),
        "zero.alt" => st.alt = "0".into(),
        "zero" | "zero.s" => st.push("0".into()),

        "load.s.pri" | "lref.s.pri" => {
            let name = local_name(image, method_idx, a0);
            st.pri = if ins.name.starts_with("lref") { format!("(*{name})") } else { name };
        }
        "load.s.alt" | "lref.s.alt" => {
            let name = local_name(image, method_idx, a0);
            st.alt = if ins.name.starts_with("lref") { format!("(*{name})") } else { name };
        }
        "load.pri" => st.pri = global_name(image, a0),
        "load.alt" => st.alt = global_name(image, a0),
        "load.i" => st.pri = un("*", &st.pri),
        "lodb.i" => st.pri = un("*(char*)", &st.pri),
        "load.both" => {
            st.pri = un("*", &global_name(image, a0));
            st.alt = un("*", &global_name(image, a1));
        }
        "load.s.both" => {
            st.pri = un("*", &local_name(image, method_idx, a0));
            st.alt = un("*", &local_name(image, method_idx, a1));
        }
        "addr.pri" | "addr.alt" => {
            let e = format!("&{}", global_name(image, a0));
            if ins.name.ends_with("pri") { st.pri = e } else { st.alt = e }
        }

        // stor.* 只写内存，不清空 PRI/ALT 寄存器；保留寄存器值供紧随其后的
        // jzer/jnz 生成条件（典型 `rs = SQL_Query(...); if (rs) ...`）。
        "stor.s.pri" | "stor.s.alt" => {
            let name = local_name(image, method_idx, a0);
            let val = if ins.name.ends_with("pri") { st.pri.clone() } else { st.alt.clone() };
            if !val.is_empty() {
                *stmt_out = Some(format!("{name} = {val};"));
            }
        }
        "stor.s.c" => {
            *stmt_out = Some(format!("{} = {};", local_name(image, method_idx, a0), lit(a1, image)));
        }
        "stor.pri" | "stor.alt" => {
            let name = global_name(image, a0);
            let val = if ins.name.ends_with("pri") { st.pri.clone() } else { st.alt.clone() };
            if !val.is_empty() {
                *stmt_out = Some(format!("{name} = {val};"));
            }
        }
        // interpreter.cpp: visitSTOR_I => setCellValue(ALT, PRI)
        "stor.i" => {
            let p = std::mem::take(&mut st.alt);
            let v = if st.pri.is_empty() { st.pop() } else { std::mem::take(&mut st.pri) };
            if !p.is_empty() && !v.is_empty() && !p.starts_with('0')
                && !p.contains("/*undef*/") && !v.contains("/*undef*/") && !v.contains("undef")
            {
                *stmt_out = Some(format!("*({p}) = {v};"));
            } else {
                *stmt_out = Some("/* 间接写内存（栈状态缺失） */".into());
            }
        }
        "strb.i" => {
            let p = std::mem::take(&mut st.alt);
            let v = if st.pri.is_empty() { st.pop() } else { std::mem::take(&mut st.pri) };
            if !p.is_empty() && !v.is_empty() && !p.contains("/*undef*/")
                && !v.contains("/*undef*/") && !v.contains("undef")
            {
                *stmt_out = Some(format!("*((char*)({p})) = {v};"));
            } else {
                *stmt_out = Some("/* 写字节（栈状态缺失） */".into());
            }
        }
        // visitSREF_S(destoffs, src): *(*(frame+destoffs)) = regs_[src]
        "sref.s.pri" | "sref.s.alt" => {
            let name = local_name(image, method_idx, a0);
            let val = if ins.name.ends_with("pri") { std::mem::take(&mut st.pri) } else { std::mem::take(&mut st.alt) };
            *stmt_out = Some(if val.is_empty() {
                format!("{name}[0] = /*undef*/;")
            } else {
                format!("{name}[0] = {val};")
            });
        }
        "inc.s" | "dec.s" => {
            let name = local_name(image, method_idx, a0);
            let op = if ins.name.starts_with("inc") { "++" } else { "--" };
            *stmt_out = Some(format!("{name}{op};"));
        }
        "inc.pri" => st.pri = bin("+", &st.pri, "1"),
        "dec.pri" => st.pri = bin("-", &st.pri, "1"),
        "inc.alt" => st.alt = bin("+", &st.alt, "1"),
        "dec.alt" => st.alt = bin("-", &st.alt, "1"),
        "inc.i" | "dec.i" => {
            let p = std::mem::take(&mut st.pri);
            let op = if ins.name.starts_with("inc") { "++" } else { "--" };
            *stmt_out = Some(format!("(*({p})){op};"));
        }

        "push.c" | "push.i.i64" => st.push(lit(a0, image)),
        "push" => st.push(global_name(image, a0)),
        "push.s" => st.push(local_name(image, method_idx, a0)),
        "push.pri" => { let v = st.pri.clone(); st.push(v); }
        "push.alt" => { let v = st.alt.clone(); st.push(v); }
        "push.adr" => st.push(format!("&{}", local_name(image, method_idx, a0))),
        "pop.pri" => st.pri = st.pop(),
        "pop.alt" => st.alt = st.pop(),

        "move.pri" => st.pri = st.alt.clone(),
        "move.alt" => st.alt = st.pri.clone(),
        "xchg" => std::mem::swap(&mut st.pri, &mut st.alt),
        // interpreter.cpp: visitIDXADDR => PRI = ALT + PRI*4; visitLIDX => PRI = *(ALT + PRI*4)
        "idxaddr" => st.pri = bin("+", &st.alt, &bin("*", &st.pri, "4")),
        "lidx" => st.pri = un("*", &bin("+", &st.alt, &bin("*", &st.pri, "4"))),

        "add" => st.pri = bin("+", &st.pri, &st.alt),
        "sub" => st.pri = bin("-", &st.pri, &st.alt),
        "sub.alt" => st.pri = bin("-", &st.alt, &st.pri),
        "smul" => st.pri = bin("*", &st.pri, &st.alt),
        "sdiv" | "sdiv.alt" | "sdiv.alt.i32" => st.pri = bin("/", &st.pri, &st.alt),
        "smod.i32" => st.pri = bin("%", &st.pri, &st.alt),
        "and" => st.pri = bin("&", &st.pri, &st.alt),
        "or" => st.pri = bin("|", &st.pri, &st.alt),
        "xor" => st.pri = bin("^", &st.pri, &st.alt),
        "shl" => st.pri = bin("<<", &st.pri, &st.alt),
        "shr" | "sshr" => st.pri = bin(">>", &st.pri, &st.alt),
        "add.c" => st.pri = bin("+", &st.pri, &lit(a0, image)),
        "smul.c" => st.pri = bin("*", &st.pri, &lit(a0, image)),
        "shl.c.pri" => st.pri = bin("<<", &st.pri, &lit(a0, image)),
        "shl.c.alt" => st.alt = bin("<<", &st.alt, &lit(a0, image)),
        "eq" => st.pri = bin("==", &st.pri, &st.alt),
        "neq" => st.pri = bin("!=", &st.pri, &st.alt),
        "sless" => st.pri = bin("<", &st.pri, &st.alt),
        "sleq" => st.pri = bin("<=", &st.pri, &st.alt),
        "sgrtr" => st.pri = bin(">", &st.pri, &st.alt),
        "sgeq" => st.pri = bin(">=", &st.pri, &st.alt),
        "eq.c.pri" => st.pri = bin("==", &st.pri, &lit(a0, image)),
        "eq.c.alt" => st.alt = bin("==", &st.alt, &lit(a0, image)),
        "not" => st.pri = un("!", &st.pri),
        "neg" => st.pri = un("-", &st.pri),
        "invert" => st.pri = un("~", &st.pri),
        "add.f32" => st.pri = bin("+", &st.pri, &st.alt),
        "sub_alt.f32" => st.alt = bin("-", &st.pri, &st.alt),
        "mul.f32" => st.pri = bin("*", &st.pri, &st.alt),
        "div.alt.f32" => st.pri = bin("/", &st.pri, &st.alt),
        "eq.f32" => st.pri = bin("==", &st.pri, &st.alt),
        "neq.f32" => st.pri = bin("!=", &st.pri, &st.alt),
        "less.f32" => st.pri = bin("<", &st.pri, &st.alt),
        "leq.f32" => st.pri = bin("<=", &st.pri, &st.alt),
        "grtr.f32" => st.pri = bin(">", &st.pri, &st.alt),
        "geq.f32" => st.pri = bin(">=", &st.pri, &st.alt),

        "sysreq.n" => {
            // SourcePawn 按源码参数逆序压栈，栈顶先弹出即第一个参数（不再 reverse）。
            // 形如 `Database.Query` 的 methodcall native，第一个参数是 receiver 句柄，
            // 还原成 `g_hDatabase.Query(...)` 更贴近原始 .sp 语法。
            let argc = a1.max(0).min(32) as usize;
            let mut args = Vec::with_capacity(argc);
            for _ in 0..argc {
                let v = st.pop();
                args.push(if v.is_empty() || v.contains("/*undef*/") { "/*?*/".into() } else { v });
            }
            let name = native_name(image, a0);
            let call = if let Some((_, method)) = name.rsplit_once('.') {
                if !args.is_empty() {
                    let receiver = args.remove(0);
                    format!("{receiver}.{method}({})", args.join(", "))
                } else {
                    format!("{name}()")
                }
            } else {
                format!("{name}({})", args.join(", "))
            };
            st.pri = call;
            st.pri_call = true;
        }
        "sysreq.c" => {
            let name = native_name(image, a0);
            st.pri = format!("{name}(/*stack args*/)");
            st.pri_call = true;
            notes.insert("sysreq.c 旧式 native 调用，参数需人工核对".into());
        }
        "call" => {
            let cell = image.header.cell_size.max(1) as u32;
            let target = (a0 as u32) / cell;
            let argc = image.methods.iter().find(|m| m.start == target).map(|m| m.param_count as usize).unwrap_or(0).min(32);
            let mut args = Vec::with_capacity(argc);
            for _ in 0..argc {
                let v = st.pop();
                args.push(if v.is_empty() || v.contains("/*undef*/") { "/*?*/".into() } else { v });
            }
            st.pri = format!("{}({})", method_name(image, target), args.join(", "));
            st.pri_call = true;
        }
        "genarray" | "genarray.z" => {
            st.pri = "new /*array*/".into();
            notes.insert("genarray 动态数组，维度需人工核对".into());
        }

        // 多操作数 push：pushN.{c,s,adr,空} 的 N 与后缀由操作码决定
        s if s.starts_with("push2.") || s.starts_with("push3.") || s.starts_with("push4.") || s.starts_with("push5.") || (s.starts_with("push") && s.len() == 6 && s[4..].chars().all(|c| c.is_ascii_digit())) => {
            let n = s.chars().nth(4).and_then(|c| c.to_digit(10)).unwrap_or(2) as usize;
            let suffix = s.split('.').nth(1).unwrap_or("");
            for (i, &v) in ins.args.iter().take(n).enumerate() {
                let e = match suffix {
                    "c" => lit(v, image),
                    "s" => local_name(image, method_idx, v),
                    "adr" => format!("&{}", local_name(image, method_idx, v)),
                    _ => global_name(image, v),
                };
                if i == 0 { st.alt = e.clone(); }
                st.push(e);
            }
        }

        "retn" => {
            let v = std::mem::take(&mut st.pri);
            *stmt_out = Some(if v.is_empty() || v == "0" { "return;".into() } else { format!("return {v};") });
        }
        _ => {
            notes.insert(format!("未建模指令 {} (0x{:02x})", ins.name, ins.op));
        }
    }
}

/// 条件跳转的伪代码条件表达式（按官方 visitJcmp：PRI op ALT）。
fn branch_cond(ins: &Instr, st: &State, _image: &SmxImage) -> String {
    match ins.name {
        "jzer" | "jnz" => {
            let c = if st.pri.is_empty() { "/*cond*/".into() } else { st.pri.clone() };
            if ins.name == "jnz" { c } else { format!("!({c})") }
        }
        "jeq" | "jneq" | "jsless" | "jsleq" | "jsgrtr" | "jsgeq" => {
            let op = match ins.name {
                "jeq" => "==", "jneq" => "!=", "jsless" => "<",
                "jsleq" => "<=", "jsgrtr" => ">", _ => ">=",
            };
            let lhs = if st.pri.is_empty() { "/*pri*/".into() } else { st.pri.clone() };
            let rhs = if st.alt.is_empty() { "/*alt*/".into() } else { st.alt.clone() };
            bin(op, &lhs, &rhs)
        }
        _ => String::new(),
    }
}

fn is_jump(name: &str) -> bool {
    matches!(
        name,
        "jump" | "jzer" | "jnz" | "jeq" | "jneq" | "jsless" | "jsleq" | "jsgrtr" | "jsgeq"
    )
}

/// 下一条指令是否会消费 PRI 中刚算出的调用返回值；
/// 若不消费，则这次 native/子程序调用应作为独立语句立刻输出，否则会整条丢失。
fn consumes_pri(name: &str) -> bool {
    matches!(
        name,
        "stor.pri" | "stor.i" | "strb.i" | "sref.s.pri" | "push.pri"
        | "pop.alt" | "move.pri" | "move.alt" | "xchg" | "retn"
        | "jzer" | "jnz" | "jeq" | "jneq" | "jsless" | "jsleq" | "jsgrtr" | "jsgeq"
        | "add" | "sub" | "smul" | "sdiv" | "sdiv.alt" | "sdiv.alt.i32" | "smod.i32"
        | "and" | "or" | "xor" | "shl" | "shr" | "sshr"
        | "add.c" | "smul.c" | "shl.c.pri" | "eq" | "neq" | "sless" | "sleq"
        | "sgrtr" | "sgeq" | "eq.c.pri" | "not" | "neg" | "invert" | "lidx"
        | "inc.pri" | "dec.pri" | "idxaddr"
        | "add.f32" | "sub_alt.f32" | "mul.f32" | "div.alt.f32"
        | "eq.f32" | "neq.f32" | "less.f32" | "leq.f32" | "grtr.f32" | "geq.f32"
    )
}

fn is_call_expr(s: &str) -> bool {
    s.ends_with(')') && s.contains('(') && !s.starts_with("/*") && !s.contains("/*undef*/")
}

fn label(addr: u32) -> String {
    format!("L{addr:04}")
}

#[derive(Clone)]
struct OutLine {
    text: String,
    is_label: bool,
}

fn emit_header(m: &SmxMethod, image: &SmxImage) -> String {
    let mut out = String::new();
    out.push_str(&format!("// 近似反编译自 {} · {} ({}..{})\n", image.file_name, m.name, m.start, m.end));
    let pub_tag = if m.is_public { "public " } else { "" };
    let ret = if m.return_type.is_empty() { "void" } else { m.return_type.as_str() };
    let mut args: Vec<&SmxVar> = m.locals.iter().filter(|v| v.vclass_label == "arg").collect();
    args.sort_by_key(|v| v.address);
    let arg_str = args.iter().map(|v| format!("{} {}", guess_type(v), v.name)).collect::<Vec<_>>().join(", ");
    out.push_str(&format!("{pub_tag}{ret} {}({arg_str})\n{{\n", clean_method_name(&m.name)));

    // 局部变量按栈地址降序（-4, -8, -12…）即源码声明顺序
    let mut locals: Vec<&SmxVar> = m.locals.iter().filter(|v| v.vclass_label == "local").collect();
    locals.sort_by(|a, b| b.address.cmp(&a.address));
    let mut seen = BTreeSet::new();
    for v in locals {
        if !seen.insert(v.name.clone()) || v.name.starts_with("__") || v.name.starts_with("unnamed") {
            continue;
        }
        out.push_str(&format!("    {} {};\n", guess_type(v), v.name));
    }
    out
}

/// 统计有多少条语句跳转到该标签；只有唯一引用时才能删除/折叠标签，
/// 否则会让其它 `goto Lx` 变成悬空引用。
fn goto_refs(lines: &[OutLine], target: &str) -> usize {
    let needle = format!("goto {target}");
    lines.iter().filter(|l| l.text.contains(&needle)).count()
}

/// 把「if (cond) goto Lx; <连续无标签语句> Lx:」折叠成 `if (!cond) { ... }`。
/// 只做等价改写，不删任何语句；无法安全折叠的分支保留 goto + 标签。
fn fold_branches(lines: Vec<OutLine>) -> Vec<OutLine> {
    let mut lines = lines;
    for _ in 0..8 {
        let mut changed = false;
        // 先去掉 `if (...) goto Lx; Lx:` 这类空跳转（目标就是紧邻的下一条）
        let mut i = 0;
        while i + 1 < lines.len() {
            let text = lines[i].text.trim().to_string();
            if let Some(target) = text.strip_prefix("if (").and_then(|s| s.rsplit_once(") goto ")).map(|(_, t)| t.trim_end_matches(';')) {
                if lines[i + 1].is_label && lines[i + 1].text == format!("{target}:")
                    && goto_refs(&lines, target) == 1
                {
                    lines.remove(i);
                    changed = true;
                    continue;
                }
            }
            i += 1;
        }
        let mut i = 0;
        while i < lines.len() {
            let text = lines[i].text.trim().to_string();
            if let Some(rest) = text.strip_prefix("if (") {
                if let Some((cond, tail)) = rest.rsplit_once(") goto ") {
                    let target = tail.trim_end_matches(';');
                    if let Some(end) = lines.iter().position(|l| l.is_label && l.text == format!("{target}:")) {
                        if end > i + 1 && end - i <= 40
                            && !lines[i + 1..end].iter().any(|l| l.is_label)
                            && goto_refs(&lines, target) == 1
                        {
                            let inv = cond.strip_prefix("!(")
                                .and_then(|s| s.strip_suffix(')'))
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| format!("!({cond})"));
                            let mut block = vec![OutLine { text: format!("if ({inv}) {{"), is_label: false }];
                            for l in &lines[i + 1..end] {
                                block.push(OutLine { text: format!("    {}", l.text), is_label: false });
                            }
                            block.push(OutLine { text: "}".into(), is_label: false });
                            lines.splice(i..=end, block);
                            changed = true;
                            continue;
                        }
                    }
                }
            }
            i += 1;
        }
        if !changed {
            break;
        }
    }
    lines
}

/// 对每个方法做基本块划分 → 抽象解释 → 完整输出 → 有限结构化。
fn decompile_method(
    instrs: &[Instr],
    method_idx: usize,
    image: &SmxImage,
    notes: &mut Vec<String>,
) -> String {
    let m = &image.methods[method_idx];
    let pos_of: BTreeMap<u32, usize> = instrs.iter().enumerate().map(|(i, x)| (x.addr, i)).collect();
    let mut leaders = BTreeSet::new();
    leaders.insert(m.start);
    for (pos, ins) in instrs.iter().enumerate() {
        if ins.addr < m.start || ins.addr >= m.end {
            continue;
        }
        if is_jump(&ins.name) || ins.name == "retn" || ins.name == "halt" {
            if ins.name != "retn" && ins.name != "halt" {
                let cell = image.header.cell_size.max(1) as u32;
                let target = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
                if target >= m.start && target < m.end {
                    leaders.insert(target);
                }
            }
            if let Some(next) = instrs.get(pos + 1) {
                if next.addr >= m.start && next.addr < m.end {
                    leaders.insert(next.addr);
                }
            }
        }
    }
    let leader_list: Vec<u32> = leaders.iter().copied().collect();
    let block_end: BTreeMap<u32, u32> = leader_list
        .iter()
        .enumerate()
        .map(|(i, &a)| (a, leader_list.get(i + 1).copied().unwrap_or(m.end)))
        .collect();

    let mut states: BTreeMap<u32, State> = BTreeMap::new();
    states.insert(m.start, State::new());
    let mut queue = VecDeque::new();
    queue.push_back(m.start);
    let mut stmts_by_block: BTreeMap<u32, Vec<OutLine>> = BTreeMap::new();
    let mut target_addrs = BTreeSet::new();
    let mut note_set = BTreeSet::new();
    let mut visits: BTreeMap<u32, u8> = BTreeMap::new();

    while let Some(addr) = queue.pop_front() {
        let visit = visits.entry(addr).or_insert(0);
        if *visit >= 4 {
            continue;
        }
        *visit += 1;
        let Some(&start_pos) = pos_of.get(&addr) else { continue };
        let end = block_end.get(&addr).copied().unwrap_or(m.end);
        let mut cur = states.get(&addr).cloned().unwrap_or_else(State::new);
        let mut out = Vec::new();
        let mut pos = start_pos;
        while pos < instrs.len() && instrs[pos].addr < end {
            let ins = &instrs[pos];
            let mut stmt = None;
            step(ins, &mut cur, image, method_idx, &mut stmt, &mut note_set);
            if let Some(s) = stmt {
                out.push(OutLine { text: s, is_label: false });
            } else if cur.pri_call && is_call_expr(&cur.pri) {
                // 调用结果没有被下一条指令消费（典型 void native / 子程序调用），
                // 必须在这里落成语句，否则整条调用消失；条件/算术表达式不在此列。
                let next_consumes = instrs.get(pos + 1)
                    .filter(|n| n.addr < end)
                    .map_or(false, |n| consumes_pri(&n.name));
                if !next_consumes {
                    out.push(OutLine { text: format!("{};", cur.pri), is_label: false });
                    cur.pri.clear();
                    cur.pri_call = false;
                }
            }
            if is_jump(&ins.name) {
                let cell = image.header.cell_size.max(1) as u32;
                let target = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
                if ins.name == "jump" {
                    if target >= m.start && target < m.end {
                        out.push(OutLine { text: format!("goto {};", label(target)), is_label: false });
                        target_addrs.insert(target);
                        states.entry(target).or_insert_with(|| cur.clone());
                        queue.push_back(target);
                    } else {
                        out.push(OutLine { text: "/* 跳转到方法外 */".into(), is_label: false });
                    }
                    break;
                }
                let cond = branch_cond(ins, &cur, image);
                out.push(OutLine { text: format!("if ({cond}) goto {};", label(target)), is_label: false });
                if target >= m.start && target < m.end {
                    target_addrs.insert(target);
                    states.entry(target).or_insert_with(|| cur.clone());
                    queue.push_back(target);
                }
                let next = ins.addr + ins.cells as u32;
                if next >= m.start && next < m.end {
                    states.entry(next).or_insert_with(|| cur.clone());
                    queue.push_back(next);
                }
                break;
            }
            if ins.name == "retn" || ins.name == "halt" {
                break;
            }
            pos += 1;
        }
        stmts_by_block.insert(addr, out);
    }

    // 所有基本块按地址升序展开，目标块必带标签，绝不因「块内无语句」而丢代码
    let mut flat: Vec<OutLine> = Vec::new();
    for &addr in &leader_list {
        if target_addrs.contains(&addr) {
            flat.push(OutLine { text: format!("{}:", label(addr)), is_label: true });
        }
        if let Some(block) = stmts_by_block.get(&addr) {
            flat.extend(block.iter().cloned());
        }
    }
    let flat = fold_branches(flat);

    for n in note_set {
        if notes.len() < 6 {
            notes.push(n);
        }
    }

    let mut out = emit_header(m, image);
    for l in flat {
        out.push_str(&format!("    {}\n", l.text));
    }
    out.push_str("}\n");
    out
}

pub fn decompile(image: &SmxImage, dis: &DisasmResult) -> DecompileResult {
    let mut res = DecompileResult::default();
    let by_addr: BTreeMap<u32, usize> = dis.instrs.iter().enumerate().map(|(i, x)| (x.addr, i)).collect();

    for (mi, m) in image.methods.iter().enumerate() {
        let Some(&first) = by_addr.get(&m.start) else { continue };
        let mut last = first;
        while last + 1 < dis.instrs.len() && dis.instrs[last + 1].addr < m.end {
            last += 1;
        }
        let slice = &dis.instrs[first..=last];
        let mut notes = Vec::new();
        let code = if image.header.is_v2_code {
            notes.push("v2 类型化栈字节码：仅提供反汇编，暂不做伪源码还原".into());
            format!("// v2 字节码函数 {} (0x{:04}..0x{:04})\n// 请使用上方反汇编视图查看\n", m.name, m.start, m.end)
        } else {
            decompile_method(slice, mi, image, &mut notes)
        };
        res.by_method.insert(m.start, code.clone());
        res.notes_by_method.insert(m.start, notes);
        res.full.push_str(&code);
        res.full.push('\n');
    }
    res
}
