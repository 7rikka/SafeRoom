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
use super::includes::{
    infer_includes, CALLBACK_ARGS, PUBLIC_PROTOTYPES, STOCK_FUNCTIONS, STOCK_OWNERS,
};
use super::parser::{decode_type_id, RttType};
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
    /// 下一个堆临时槽编号（`heap` 每条分配一块，写进 ALT）。
    heap_next: u32,
    /// 堆临时槽编号 → 当前内容表达式。编译器把默认参数（如
    /// `SQL_EscapeString(..., &written=0)`、`GetTime(bigStamp[2]={0,0})`）
    /// 和局部数组初始化放在堆临时槽里，展开为
    /// `zero.pri; heap 4; stor.i; move.pri; push.pri`。
    /// 只要记住每个槽的值，就能把这串模板还原成实参本身。
    heap_vals: BTreeMap<u32, String>,
    /// `heap.save` / `heap.restore` 嵌套：记录各层保存时的 heap_next。
    heap_scopes: Vec<u32>,
    /// 最近一条 `push.c N` 的值：`call` 前的参数个数标记。
    /// 变参函数（`void LogVoteAction(int client, int fmt, ...)`）的 `param_count`
    /// 含变参槽，但实际调用可能只传 2 个实参，这时真实个数以 `push.c N` 为准。
    pending_argc: Option<usize>,
    /// 待落到语句的局部数组声明：`heap N; push.alt; initarray.alt …` 的初值
    /// 要等 `initarray` 才完整，先记下变量名，在 `initarray` 处落成语句。
    pending_decl: Option<String>,
}

impl State {
    fn new() -> Self {
        Self {
            stack: Vec::new(),
            pri: String::new(),
            alt: String::new(),
            pri_call: false,
            heap_next: 0,
            heap_vals: BTreeMap::new(),
            heap_scopes: Vec::new(),
            pending_argc: None,
            pending_decl: None,
        }
    }
    /// 取值：如果表达式是堆临时槽地址 token，替换成槽里记下的当前值。
    fn value_of(&self, e: &str) -> String {
        if let Some(id) = heap_id_of(e) {
            return self.heap_vals.get(&id).cloned().unwrap_or_else(|| "0".into());
        }
        e.to_string()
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

/// `__heap_N` 形式的堆临时槽地址 token → 槽编号。
fn heap_id_of(e: &str) -> Option<u32> {
    e.trim().strip_prefix("__heap_").and_then(|s| s.parse::<u32>().ok())
}

/// 1.12 编译器（code version 13，legacy stack）在 `#pragma newdecls required` 的
/// 函数体里把函数级局部变量编成「压栈占槽」：`int x = expr;` → `…; push.pri; break`，
/// 槽位就是运行时栈深度（-4、-8、-12…）。`.dbg.locals` 只登记带词法作用域的
/// 嵌套块符号，函数级变量往往整条缺失，于是反编译时表达式读不到名字、初始化语句
/// 也整段丢失。这里用指令的抽象栈深度把每条声明 push 的槽位算出来，
/// 对 `.dbg.locals` 里没有的槽补一个有序命名（`local_1`、`local_2`…），
/// 作用域从声明后的地址开始、到同槽被下一次声明复用（或函数结束）为止。
#[derive(Default, Clone, Debug)]
struct Implicits {
    /// (栈槽偏移, 名称, start_pc, end_pc)
    entries: Vec<(i32, String, u32, u32)>,
}

impl Implicits {
    fn name_at(&self, addr: i32, pc: u32) -> Option<&str> {
        if addr >= 0 {
            return None;
        }
        if let Some((_, n, _, _)) = self
            .entries
            .iter()
            .find(|(a, _, s, e)| *a == addr && *s <= pc && pc < *e)
        {
            return Some(n.as_str());
        }
        // pc 落在范围外时取最后一个已开始的同槽声明
        self.entries
            .iter()
            .filter(|(a, _, s, _)| *a == addr && *s <= pc)
            .next_back()
            .map(|(_, n, _, _)| n.as_str())
    }
}

/// 一条指令对 legacy 运行时栈深度的净影响（以 cell 计）。
fn stack_delta(ins: &Instr, next_name: &str, prev: Option<&Instr>) -> i32 {
    let a0 = ins.args.first().copied().unwrap_or(0);
    let a1 = ins.args.get(1).copied().unwrap_or(0);
    match ins.name {
        "push.i.i64" => 0,
        "push.c" => {
            if next_name == "call" {
                0
            } else {
                1
            }
        }
        n if n.starts_with("push") => {
            // push2..push5 一次压多个 cell
            if n.len() > 4 && n.as_bytes()[4].is_ascii_digit() {
                (n.as_bytes()[4] - b'0') as i32
            } else {
                1
            }
        }
        "pop.pri" | "pop.alt" => -1,
        "genarray" | "genarray.z" => 1 - a0.max(0),
        "sysreq.n" => -a1.max(0),
        "call" => match prev {
            Some(p) if p.name == "push.c" => -p.args.first().copied().unwrap_or(0).max(0),
            _ => 0,
        },
        "stack" => {
            if a0 > 0 {
                -(a0 / 4)
            } else if a0 < 0 {
                (-a0) / 4
            } else {
                0
            }
        }
        _ => 0,
    }
}

/// 该地址是否正好是某个全局变量/公开变量的起点（数组基址）。
/// 编译全局数组时用 `const.pri <地址>` 取基址，而数据段同一位置往往是一张
/// 指针表，`string_at` 可能把表头两个字节误当成短字符串（像 `"Xj"`），
/// 所以命名要优先于「猜测字符串」。
fn known_global_name(image: &SmxImage, addr: i32) -> Option<String> {
    if let Some(v) = image.globals.iter().find(|v| v.address == addr && !v.name.is_empty()) {
        return Some(v.name.clone());
    }
    if let Some(p) = image.pubvars.iter().find(|p| p.address as i32 == addr && !p.name.is_empty()) {
        return Some(p.name.clone());
    }
    None
}

fn lit(v: i32, image: &SmxImage) -> String {
    let u = v as u32;
    // 全局变量/数组基址优先：`const.pri <addr>` 不只是取字符串常量，
    // 取全局数组地址时同一个地址也可能落在数据段的短字节串上。
    if u >= 16 {
        if let Some(name) = known_global_name(image, v) {
            return name;
        }
    }
    // 2 的幂小整数常作为 sizeof / 数组长度（如 char error[256] -> 256），
    // 即使 data 段恰好有同地址的字符串也不要误判成字符串指针。
    // 但像 4096 这样的地址也可能真是字符串常量（FindConVar("survivor_max_incapacitated_count")、
    // CreateConVar(..., "1", "Enable or Disable")）：命中「文本样」字符串时以字符串为准。
    // 判定放宽到「含空格 或 ≥8 字符的标识符样串」：`Enable or Disable`（含空格）算文本，
    // 而指针表字节误读出的 `"p/"`、`"8q"` 这类短碎片仍按整数处理。
    let looks_text = image.string_at.get(&(v as u32)).map_or(false, |s| {
        if s.starts_with('\u{e000}') {
            return true; // 二进制签名串
        }
        let alpha_num = |c: char| c.is_ascii_alphanumeric() || c == '_';
        s.contains(' ')
            || s.contains('%')
            || (s.len() >= 8 && s.chars().all(alpha_num))
            // `"!activator"`（首字符非标识符字符）与 `"m_iAmmo"`/`"m_iName"`
            // （带下划线的标识符样串）也是真实字符串常量，地址恰为 2 的幂时
            // 不能被当成 sizeof/标志位整数。
            || (s.len() >= 4 && !s.starts_with(alpha_num))
            || (s.len() >= 6 && s.contains('_') && s.chars().all(|c| alpha_num(c) || c == '.'))
    });
    let likely_size =
        v > 0 && v <= 4096 && (v as u32).is_power_of_two() && !looks_text;
    if u >= 16 && !likely_size {
        if let Some(s) = image.string_at.get(&u) {
            return format!("\"{}\"", sanitize(s));
        }
    }
    // SourcePawn 用 32 位位模式传递 float 常量（如 1.0 -> 0x3f800000）。
    // 注意 SourcePawn 不接受 C 的 `1.0f` 后缀（E001），必须写成 `1.0`。
    if matches!(u, 0x3f80_0000 | 0x4000_0000 | 0x4040_0000 | 0x4080_0000) {
        let f = f32::from_bits(u);
        return format!("{f:.1} /*{u:#x}*/");
    }
    // 用 i64 判绝对值：v == i32::MIN（0x80000000，常见于位掩码常量）时
    // v.abs() 会在 debug 构建下直接 panic，release 下也仍是负数。
    if (v as i64).abs() < 100_000 {
        format!("{v}")
    } else {
        format!("0x{u:x}")
    }
}

fn sanitize(s: &str) -> String {
    // 非 UTF-8 / 非 GBK 字节已在 parser::decode_text 里转义为 `\xNN`，
    // 这里只去掉 U+E002 标记、原样输出（不可再转义反斜杠）。
    if let Some(body) = s.strip_prefix('\u{e002}') {
        return body.to_string();
    }
    // 二进制签名串（如 `PrepSDKCall_SetSignature` 的 `"\xA1\x3C..."`）以
    // U+E000 私有区字符作前缀标记，逐字节转义成 \xNN 才与原始 .sp 字面量一致。
    if let Some(body) = s.strip_prefix('\u{e000}') {
        let mut out = String::with_capacity(body.len() * 4);
        for c in body.chars() {
            out.push_str(&format!("\\x{:02x}", (c as u32) & 0xff));
        }
        return out;
    }
    s.chars()
        .flat_map(|c| match c {
            '\n' => vec!['\\', 'n'],
            '\r' => vec!['\\', 'r'],
            '\t' => vec!['\\', 't'],
            '"' => vec!['\\', '"'],
            // 字符串里本来就含反斜杠时必须转义成 \\：否则 `\x55\x8B…`（VDF 签名 /
            // `\"<left4dead2>\%s\"` 路径这类数据段里的字面文本）重新编译会被当成
            // 字节转义，语义直接变了。
            '\\' => vec!['\\', '\\'],
            // 聊天颜色控制码在 SourcePawn 源码里就是 "\x07FFD700..." 这种转义写法，
            // 还原成 \xNN 才与原始 .sp 字面量一致（此前被替换成两个空格，字符串直接报废）。
            c if (c as u32) < 0x20 => {
                format!("\\x{:02x}", c as u32).chars().collect()
            }
            c => vec![c],
        })
        .collect()
}

/// `initarray.<reg> data_addr, iv_size, data_copy, data_fill, fill_value` 的语义还原：
/// 把数据段里的初始值（字符串常量 / cell 列表）与零填充合并成一个初始化式。
/// 形如：
/// - `char s[80];` → `{0}`（只做零填充）
/// - `char s[] = "hello"` → `"hello"`
/// - `int a[3] = {4, 5, 6}` → `{4, 5, 6}`
/// 嵌套字符串数组（`char s[][][] = {{"k", "v"}, …}`）的初始化数据是若干层
/// 指针表：前 `iv` 个 cell 是表区（表项为相对基址的字节偏移，指向表区 → 子表，
/// 指向载荷区 → 字符串/标量），随后 `copy` 个 cell 是载荷区（字符串字节）。
/// 这里按递归结构还原成嵌套的 `{{…}, {…}}` 初始化式；结构不符返回 None。
fn nested_init_repr(image: &SmxImage, base: usize, iv: usize, copy: usize) -> Option<String> {
    if iv == 0 || copy == 0 || iv > 4096 || copy > 4096 {
        return None;
    }
    let total = (iv + copy).checked_mul(4)?;
    let bytes = image.data.get(base..base + total)?;
    let cell = |idx: usize| -> Option<i64> {
        let p = idx.checked_mul(4)?;
        let b = bytes.get(p..p + 4)?;
        Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64)
    };
    // 所有指向表区的表项都是子表起点；加上外层表 0，排序后即可定出每张表的跨度
    let mut starts: Vec<usize> = vec![0];
    for i in 0..iv {
        let v = cell(i)?;
        if v >= 0 && v % 4 == 0 && ((v / 4) as usize) < iv {
            starts.push((v / 4) as usize);
        }
    }
    starts.sort_unstable();
    starts.dedup();
    fn render(
        bytes: &[u8],
        image: &SmxImage,
        iv: usize,
        copy: usize,
        starts: &[usize],
        start: usize,
        depth: usize,
        count: &mut usize,
    ) -> Option<String> {
        if depth > 6 {
            return None;
        }
        let end = starts.iter().copied().filter(|&s| s > start).min().unwrap_or(iv);
        let mut items: Vec<String> = Vec::new();
        for idx in start..end {
            *count += 1;
            if *count > 64 {
                items.push("…".into());
                break;
            }
            let p = idx * 4;
            let b = bytes.get(p..p + 4)?;
            let v = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            if v < 0 || v % 4 != 0 {
                return None;
            }
            let t = (v as usize) / 4;
            if t < iv {
                if !starts.contains(&t) {
                    return None;
                }
                items.push(render(bytes, image, iv, copy, starts, t, depth + 1, count)?);
            } else if t < iv + copy {
                // 载荷区：优先按 NUL 结尾的可打印字符串还原，否则退回落成常量
                let leaf_start = t * 4;
                let mut s: Option<String> = None;
                if let Some(rest) = bytes.get(leaf_start..) {
                    if let Some(nul) = rest.iter().position(|&b| b == 0) {
                        let raw = &rest[..nul];
                        if !raw.is_empty()
                            && raw.iter().all(|&c| (0x20..0x7f).contains(&c) || c == b'\t' || (0x01..=0x07).contains(&c))
                        {
                            if let Ok(txt) = std::str::from_utf8(raw) {
                                if !txt.contains('\u{fffd}') {
                                    s = Some(format!("\"{}\"", sanitize(txt)));
                                }
                            }
                        }
                    }
                }
                items.push(s.unwrap_or_else(|| lit(v, image)));
            } else {
                return None;
            }
        }
        Some(format!("{{{}}}", items.join(", ")))
    }
    let mut count = 0usize;
    render(bytes, image, iv, copy, &starts, 0, 0, &mut count)
}

fn array_init_repr(
    image: &SmxImage,
    data_addr: i32,
    iv_size: usize,
    copy: usize,
    fill: usize,
    fill_value: i32,
) -> String {
    let base = data_addr as u32;
    // 嵌套字符串数组（指针表初始化）
    if iv_size > 0 && fill == 0 {
        if let Some(repr) = nested_init_repr(image, base as usize, iv_size, copy) {
            return repr;
        }
    }
    // 字符串常量初始化（copy 个 cell 来自数据段里的字符串）
    if let Some(s) = image.string_at.get(&base) {
        // `char buf[256] = "logs/events.log";` 会编成
        // `initarray.alt base, 0, 4, 60, 0`：copy 是字符串占的 cell 数（含 NUL 补齐），
        // fill 是剩下的零填充（fill_value 恒为 0）。只要串长 ≤ copy*4 就该退回字面量，
        // 否则会被当成 4 个整数 cell 打印成 `{0x73676f6c, …}`。
        let fits_copy = copy > 0 && s.len() + 1 <= copy * 4;
        if iv_size == 0 && (fill == 0 || (fill_value == 0 && fits_copy)) {
            return format!("\"{}\"", sanitize(s));
        }
    }
    let mut cells: Vec<String> = Vec::new();
    if copy > 0 {
        let off = base as usize;
        for i in 0..copy.min(64) {
            let p = off + i * 4;
            if let Some(b) = image.data.get(p..p + 4) {
                let v = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                cells.push(lit(v, image));
            } else {
                cells.push("0".into());
            }
        }
    }
    if fill > 0 {
        let existing = if cells.is_empty() { 0 } else { copy.min(64) };
        cells.resize(existing + fill.min(64), lit(fill_value, image));
    }
    if cells.is_empty() {
        return "{}".into();
    }
    if cells.iter().all(|c| c == "0") {
        return "{0}".into();
    }
    // 只保留前若干项，避免把超长初始化式写进伪源码
    let n = cells.len();
    let shown: Vec<String> = cells.iter().take(16).cloned().collect();
    if n > shown.len() {
        format!("{{{}, …}}", shown.join(", "))
    } else {
        format!("{{{}}}", shown.join(", "))
    }
}

fn cap(s: String) -> String {
    if s.len() <= 200 {
        return s;
    }
    let mut cut = 196;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    // 超长字面量（尤其 U+E000 前缀的二进制签名串，已逐字节转成 \xNN）
    // 不能从中间截断，否则会留下 `\xf` / `\x` 这种不完整转义。
    let prefix = &s[..cut];
    if let Some(pos) = prefix.rfind("\\x") {
        let esc = &prefix[pos..];
        if esc.len() != 4 || !esc.as_bytes()[2..4].iter().all(|b| b.is_ascii_hexdigit()) {
            cut = pos;
        }
    }
    format!("{}…", &s[..cut])
}

/// 尾部默认实参裁剪：编译器会把「声明了默认值的参数」按实参压栈调用，
/// 即便调用点没写这些参数。默认数组参数（`char buf[]=""`）在字节码里是
/// `heap N; initarray.alt ...; move.pri; push.pri`，解出来就是 `{0}`/`{}`；
/// 尾部一连串这种「零数组 + 零值」参数按源码语义应缺省，删掉还原成 `GetTime()`。
/// 旧式 SourcePawn 的按引用传参在调用点不写 `&`（由编译器插入），
/// 变参（`any ...`）与 `bool &out` 形参在字节码里都变成 `addr.pri <槽>`。
/// 反编译时 `&` 前缀还原回实参本身，源码形态才是 `FormatEx(buf, 256, "%T", key, client, n)`。
/// 只处理「简单实参」：`&ident`、`&ident[...]`、`&"字面量"`，复杂表达式保持原样。
fn strip_ref_arg(a: &str) -> String {
    // `(&fPos + fPos[0])` 是数组出参的地址表达式，源码里直接传 `fPos` 即可，
    // 否则 spcomp 报 E029（invalid expression）。
    if let Some(inner) = a.strip_prefix("(&").and_then(|s| s.strip_suffix(')')) {
        let base = inner.split('+').next().unwrap_or("").trim();
        if valid_ident(base) {
            return base.to_string();
        }
    }
    let Some(rest) = a.strip_prefix('&') else { return a.to_string() };
    if rest.is_empty() {
        return a.to_string();
    }
    let simple = rest.starts_with('"')
        || rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '[' || c == ']')
            && rest.chars().next().map_or(false, |c| c.is_ascii_alphabetic() || c == '_');
    if simple {
        rest.to_string()
    } else {
        a.to_string()
    }
}

/// 把回调型形参里的整数（其实是代码 cell 地址）还原成函数名。
/// legacy 编译器把 `CreateTimer(1.0, TimerCallback)` 的回调地址直接 `push.c <addr>`，
/// 反编译若照抄成整数，spcomp 会报 E450（no viable conversion from "int" to "typeset"）。
fn restore_callback_args(args: &mut [String], callee: &str, image: &SmxImage) {
    let Some((_, slots)) = CALLBACK_ARGS.iter().find(|(n, _)| *n == callee) else { return };
    for &idx in slots.iter() {
        let Some(a) = args.get_mut(idx as usize) else { continue };
        let s = a.trim().split_whitespace().next().unwrap_or("");
        let Ok(v) = s.parse::<u32>() else { continue };
        // spcomp 1.12 的回调编码是函数 ID = 2 * method_index + 1（按方法名排序的
        // `rtti.methods` 下标）；少数旧产物直接用 cell 地址。
        let m = if v % 2 == 1 {
            image.methods.get((v / 2) as usize)
        } else {
            None
        }
        .or_else(|| image.methods.iter().find(|m| m.start == v));
        let Some(m) = m else { continue };
        if m.name.starts_with("operator") || m.name.starts_with("__") {
            continue;
        }
        *a = safe_method_name(&m.name, m.start);
    }
}

fn trim_default_args(args: &mut Vec<String>) {
    // 从最靠后的 `{0}`/`{}` 开始裁：它及其后连续的零值都是默认值占位。
    // 纯数值尾部（如 `ForcePlayerSuicide(client, 0)`）不能动，可能是真实实参。
    // 例外：`GetMenuItem(menu, param2, menucmd, 256)` 的源码只剩 4 个实参，
    // 后面 default 的 `{}`、`0`、`0` 也要一并裁掉。
    let Some(pos) = args.iter().rposition(|a| a == "{0}" || a == "{}") else {
        return;
    };
    if args[pos + 1..].iter().all(|a| a == "0" || a == "{0}" || a == "{}") {
        args.truncate(pos);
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

/// 把 `(base + 偏移)` 形式的指针算术还原成数组下标写法。
///
/// legacy 编译器访问数组元素会生成 `load.s.pri base; add.c 4; load.i`（cell 数组
/// 偏移 = 下标*4）或 `load.s.pri base; push.pri; load.s.pri idx; bounds N; pop.alt;
/// idxaddr; load.i`（`*(base + (idx * 4))`）。直接保留指针算术虽然语义没错，但
/// 可读性差、也不利于和原 .sp 比对（原版是 `arr[1]`、`buf[i]`）。
///
/// - cell 访问：`*(base + k)` / `*(base + (i * 4))` → `base[k / 4]` / `base[i]`
/// - 字节访问：`*(char*)(base + k)` → `base[k]`（`\`*(char*)\`` 只做 byte 读取）
/// 只处理「基址是简单标识符/下标、偏移是常量或 `i * 4`」的形态，其余保持原样，
/// 避免把真正的指针运算误改成下标。
fn deref_index(expr: &str, image: &SmxImage) -> Option<String> {
    // 剥掉外层多余括号与可选 `(char*)` 前缀
    let mut inner = expr.trim();
    let mut byte = false;
    while let Some(rest) = inner.strip_prefix("(char*)") {
        byte = true;
        inner = rest.trim();
    }
    inner = strip_outer_parens(inner);
    // 两个常量相加是取全局地址：`const.pri 7964; add.c 8; load.i` → 全局名
    if let Some((a, b)) = inner.split_once(" + ") {
        if let (Ok(x), Ok(y)) = (a.trim().parse::<i64>(), b.trim().parse::<i64>()) {
            let addr = x + y;
            if addr >= 16 {
                if let Some(g) = known_global_name(image, addr as i32) {
                    return Some(g);
                }
            }
        }
    }
    let is_ident = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '[' || c == ']')
            && !s.chars().next().map_or(true, |c| c.is_ascii_digit())
    };
    let Some((base, off)) = inner.split_once(" + ") else {
        // 裸指针解引用 `*(arr)` / `*(&arr)` → `arr[0]`
        let bare = inner.trim_start_matches('&').trim();
        return if is_ident(bare) { Some(format!("{bare}[0]")) } else { None };
    };
    let base = base.trim().trim_start_matches('&').trim();
    let off = off.trim();
    // 常量在前：`*((4 + this_arg))` → `this_arg[1]`（反过来仍按常规处理）
    if !is_ident(base) {
        let swapped = strip_outer_parens(off);
        if is_ident(swapped) {
            if let Ok(v) = base.parse::<i64>() {
                if byte || v % 4 == 0 {
                    let idx = if byte { v } else { v / 4 };
                    return Some(format!("{swapped}[{idx}]"));
                }
            }
        }
        return None;
    }
    let off_clean = strip_outer_parens(off);
    let index = if let Ok(v) = off.parse::<i64>() {
        // 常量偏移：cell 访问按 4 字节换算，字节访问直接用
        if byte {
            v.to_string()
        } else {
            if v % 4 != 0 {
                return None;
            }
            (v / 4).to_string()
        }
    } else if let Some(sym) = off_clean.strip_suffix(" * 4") {
        // `*(base + (i * 4))` 这类 idxaddr 结果：cell 下标就是 i；
        // 复合下标如 `(1 + j) * 4` / `(client * 11) * 4` 同样可还原成 `base[1 + j]`。
        let s = sym.trim();
        if s.is_empty() || s.contains("/*undef*/") {
            return None;
        }
        s.to_string()
    } else if byte {
        // 字节访问的符号偏移本来就是下标形态：`buf[i]`
        off_clean.to_string()
    } else {
        return None;
    };
    Some(format!("{base}[{index}]"))
}

/// 剥掉所有真正包住整个表达式的外层括号（支持嵌套如 `((a + b))`）。
fn strip_outer_parens(mut s: &str) -> &str {
    loop {
        let t = s.trim();
        if !t.starts_with('(') || !t.ends_with(')') {
            break;
        }
        let mut depth = 0i32;
        let mut wraps_all = false;
        for (i, c) in t.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        wraps_all = i + 1 == t.len();
                        break;
                    }
                    if depth < 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        if !wraps_all {
            break;
        }
        s = &t[1..t.len() - 1];
    }
    s.trim()
}

/// 把 `&x` / `(*x)` / `*(x)` 这类 C 形态左值还原成 SourcePawn 变量名 `x`。
fn lvalue_of(s: &str) -> String {
    let mut t = s.trim();
    loop {
        let before = t;
        if let Some(rest) = t.strip_prefix('&') {
            t = rest.trim();
        }
        if let Some(rest) = t.strip_prefix("(*") {
            if let Some(inner) = rest.strip_suffix(')') {
                if paren_balanced(inner) {
                    t = inner.trim();
                }
            }
        }
        if let Some(rest) = t.strip_prefix("*(") {
            if let Some(inner) = rest.strip_suffix(')') {
                if paren_balanced(inner) {
                    let bare = strip_outer_parens(inner).trim_start_matches('&').trim();
                    if !bare.is_empty()
                        && bare.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        t = bare;
                    }
                }
            }
        }
        if let Some(rest) = t.strip_prefix("*(char*)(") {
            if let Some(inner) = rest.strip_suffix(')') {
                if paren_balanced(inner) {
                    let bare = strip_outer_parens(inner).trim_start_matches('&').trim();
                    if !bare.is_empty()
                        && bare.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '[' || c == ']')
                    {
                        t = bare;
                    }
                }
            }
        }
        if t == before {
            break;
        }
    }
    t.to_string()
}

/// 括号是否配平（去掉外层括号后用来判断括号是否真的包住整个表达式）。
fn paren_balanced(s: &str) -> bool {
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

/// 栈帧符号名。`pc` 用于在同槽位被多个作用域复用（`for (int i …)` 的 i 与
/// 循环后的 z 都在 -12）时选对名字：优先取 `.dbg.locals` 中覆盖 `pc` 的那条。
fn local_name_at(image: &SmxImage, method_idx: usize, addr: i32, pc: u32) -> String {
    if let Some(m) = image.methods.get(method_idx) {
        if let Some(v) = m.locals.iter().find(|v| {
            v.address == addr && !v.name.is_empty() && v.start_pc <= pc && pc < v.end_pc
        }) {
            return v.name.clone();
        }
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

/// 带隐式槽名称表的版本：`.dbg.locals` 查不到时先查隐式槽（函数级变量），
/// 再退回 `stack_N`。
///
/// 关键修正：`.dbg.locals` 查名时**必须要求调试符号的作用域覆盖当前 pc**。
/// 以前查不到覆盖 pc 的符号就回退到「同槽位的任意一条符号」（`.find(...)`），
/// 于是编译器复用的栈槽（典型如 `e699` 的 -4：`sName` 的作用域早已结束，
/// 运行期这里已经是另一个未登记进调试段的函数级变量）会被冠上过期名字，
/// 隐式槽因此被 `build_implicits` 的 `dbg_slots` 当成「已有名字」跳过，
/// 整段表达式求值静默消失。
fn local_name_ex(image: &SmxImage, method_idx: usize, addr: i32, pc: u32, imp: &Implicits) -> String {
    if let Some(m) = image.methods.get(method_idx) {
        // 1) 作用域覆盖 pc 的调试符号
        if let Some(v) = m.locals.iter().find(|v| {
            v.address == addr && !v.name.is_empty() && v.start_pc <= pc && pc < v.end_pc
        }) {
            return v.name.clone();
        }
    }
    // 2) 隐式字段（函数级局部槽）
    if addr < 0 {
        if let Some(x) = imp.name_at(addr, pc) {
            return x.to_string();
        }
    }
    // 3) 退回到同槽位的任意符号（保留原行为，供无作用域信息的旧调试格式）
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

fn local_name(image: &SmxImage, method_idx: usize, addr: i32) -> String {
    local_name_at(image, method_idx, addr, u32::MAX)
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

/// `addr.*` 的操作数可能是栈帧偏移而不是全局地址：负数一定是局部变量/栈槽，
/// 正数若命中本方法的参数或局部符号则是 `&var`，否则仍按全局数据地址处理。
fn addr_operand(image: &SmxImage, method_idx: usize, addr: i32, pc: u32, imp: &Implicits) -> String {
    if let Some(m) = image.methods.get(method_idx) {
        // 同槽位复用（`for (int i …)` 的 i 与循环后的 z 都在 -12）先按 pc 选作用域。
        if let Some(v) = m.locals.iter().find(|v| {
            v.address == addr && !v.name.is_empty() && v.start_pc <= pc && pc < v.end_pc
        }) {
            return v.name.clone();
        }
        if let Some(v) = m.locals.iter().find(|v| v.address == addr && !v.name.is_empty()) {
            return v.name.clone();
        }
    }
    if addr < 0 {
        if let Some(x) = imp.name_at(addr, pc) {
            return x.to_string();
        }
        return format!("stack_{}", -addr);
    }
    // 正数小偏移（栈帧里的参数槽，如 0xc = 第 1 个参数）在调试符号缺失时
    // 查不到名字，但显然不是全局数据地址；按 arg_N/栈槽命名，避免 `&g_0xc`。
    let is_known_global = image.globals.iter().any(|v| v.address == addr && !v.name.is_empty())
        || image.pubvars.iter().any(|p| p.address as i32 == addr)
        || image.string_at.contains_key(&(addr as u32));
    if !is_known_global && addr < 1024 {
        return local_name(image, method_idx, addr);
    }
    global_name(image, addr)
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

fn valid_ident(name: &str) -> bool {
    let mut cs = name.chars();
    match cs.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => cs.all(|c| c.is_ascii_alphanumeric() || c == '_'),
        _ => false,
    }
}

/// 老编译器会生成 `.2920.40000005+0` 这类非标识符函数名，直接输出会触发 E001；
/// 统一退化为 `sub_<起始地址>`，保证声明与调用点命名一致且合法。
fn safe_method_name(name: &str, addr: u32) -> String {
    let n = clean_method_name(name);
    if valid_ident(&n) { n } else { format!("sub_{addr:04}") }
}

fn method_name(image: &SmxImage, addr: u32) -> String {
    image
        .methods
        .iter()
        .find(|m| m.start == addr)
        .map(|m| safe_method_name(&m.name, m.start))
        .unwrap_or_else(|| format!("sub_{addr:04}"))
}

/// SourcePawn 的浮点运算符在编译器里是 `operator*(float,float)` 这样的方法，
/// 字节码层面就是一次 `call`。还原成中缀 `(a * b)` 才和原始 .sp 一致；
/// 单目重载（`operator!(float)`）还原成 `(!a)`。
fn operator_overload(fname: &str, args: &[String]) -> Option<String> {
    let rest = fname.strip_prefix("operator")?;
    let (op, sig) = rest.split_once('(')?;
    let sig = sig.trim_end_matches(')');
    let n = sig.split(',').filter(|s| !s.trim().is_empty()).count();
    if n == 1 && args.len() == 1 {
        return Some(format!("({op}{})", args[0]));
    }
    if n == 2 && args.len() == 2 {
        return Some(format!("({} {op} {})", args[0], args[1]));
    }
    None
}

fn guess_type(v: &SmxVar) -> &'static str {
    // rtti 的 type_id 是类型表偏移；0x10 / 0x60 在 SourcePawn 1.11/1.12 里常见为 bool / int。
    match v.type_id {
        16 => "bool",
        96 => "int",
        _ => "int",
    }
}

fn rtt_scalar_name(c: u8) -> &'static str {
    match c {
        0x01 => "bool",
        0x06 => "int",
        0x0c => "float",
        0x0e => "char",
        0x42 => "Handle",
        // 0x10 是 `any`：伪源码里用 int 更稳妥，避免 any 触发额外类型检查
        _ => "int",
    }
}

fn enum_struct_name(image: &SmxImage, idx: u32) -> String {
    image
        .enum_structs
        .get(idx as usize)
        .map(|e| e.name.clone())
        .unwrap_or_else(|| "int".into())
}

/// 由 `.dbg.locals` / `.dbg.globals` 的 RTTI type_id 还原声明类型。
/// 返回 `(基础类型, 数组后缀)`，例如 `("char", "[32]")`、`("float", "[3]")`、
/// `("char", "[]")`、`("CaseInfo", "")`。失败时退回 `guess_type`。
fn var_type_parts(v: &SmxVar, image: &SmxImage) -> (String, String) {
    let mut suffix = String::new();
    let mut cur = match decode_type_id(v.type_id, &image.rtti_data, 0) {
        Some(t) => t,
        None => return (guess_type(v).into(), String::new()),
    };
    loop {
        match cur {
            RttType::Scalar(c) => return (rtt_scalar_name(c).into(), suffix),
            RttType::FixedArray(n, inner) => {
                suffix.push_str(&format!("[{n}]"));
                cur = *inner;
            }
            RttType::Array(inner) => {
                suffix.push_str("[]");
                cur = *inner;
            }
            RttType::EnumStruct(idx) => return (enum_struct_name(image, idx), suffix),
            RttType::Other => return (guess_type(v).into(), suffix),
        }
    }
}

fn var_type_decl(v: &SmxVar, image: &SmxImage, name: &str) -> String {
    let (base, suffix) = var_type_parts(v, image);
    if suffix.starts_with('[') {
        // SourcePawn 定长数组：`char s[32]`、`float pos[3]`；动态数组形参：`char[] error`
        if suffix == "[]" {
            format!("{}[] {}", base, name)
        } else {
            format!("{} {}{}", base, name, suffix)
        }
    } else {
        format!("{} {}", base, name)
    }
}

/// 解析 forward 原型的形参列表为 `(类型前缀, 形参名)`。
/// 例如 `const char[] classname` → `("const char[]", "classname")`。
fn split_prototype_args(args: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let bytes: Vec<char> = args.chars().collect();
    for (i, &c) in bytes.iter().enumerate() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(split_prototype_arg(&bytes[start..i].iter().collect::<String>()));
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < bytes.len() {
        out.push(split_prototype_arg(&bytes[start..].iter().collect::<String>()));
    }
    out
}

/// 拆解单个 forward 形参：返回 `(类型前缀, 形参名)`。
/// `float vel[3]` → `("float", "vel[3]")`；`char[] error` → `("char[]", "error")`；
/// `const char[] classname` → `("const char[]", "classname")`；`int &level` → `("int", "&level")`。
fn split_prototype_arg(arg: &str) -> (String, String) {
    let t = arg.trim();
    if t == "..." {
        return ("...".into(), String::new());
    }
    // 名字前的类型前缀总是以空白或 `const ` 结束；`char[] error` 的 `[]` 在类型侧，
    // `float vel[3]` 的 `[3]` 在名字侧，靠最后一个空白拆分即可区分。
    if let Some(pos) = t.rfind(char::is_whitespace) {
        let ty = t[..pos].trim();
        let name = t[pos..].trim();
        if !ty.is_empty() && !name.is_empty() {
            return (ty.to_string(), name.to_string());
        }
    }
    (t.into(), String::new())
}

/// `int a[3]; a = {0};` / `float vel[3]; vel = {0};` 在 spcomp 里会因初始化式长度
/// 或元素类型不匹配报 E450，按 RTTI 定长数组的维度与元素类型补齐（只处理全零初始化，
/// 且总 cell 上限 4096）。char 单维数组零初始化用 `""`，float 用 `0.0`。
fn pad_array_init(stmt: String, types: &BTreeMap<String, (String, Vec<u32>)>) -> String {
    let Some((lhs, rhs)) = stmt.split_once(" = ") else { return stmt };
    let lhs = lhs.trim();
    let Some((base, dims)) = types.get(lhs) else { return stmt };
    if dims.is_empty() {
        return stmt;
    }
    let total: usize = dims.iter().map(|&d| d as usize).product();
    if total == 0 || total > 4096 {
        return stmt;
    }
    let r = rhs.trim().trim_end_matches(';').trim();
    if !r.starts_with('{') || !r.ends_with('}') {
        return stmt;
    }
    let inner = r[1..r.len() - 1].trim();
    if inner.contains('{') {
        return stmt;
    }
    let items: Vec<&str> = if inner.is_empty() {
        Vec::new()
    } else {
        inner.split(',').map(|s| s.trim()).collect()
    };
    if !items.iter().all(|s| matches!(*s, "0" | "0.0" | "")) {
        return stmt;
    }
    if base == "char" {
        if dims.len() == 1 {
            return format!("{lhs} = \"\";");
        }
        return stmt;
    }
    let zero = if base == "float" { "0.0" } else { "0" };
    let mut flat = vec![zero; total];
    for (i, it) in items.iter().enumerate().take(total) {
        if !it.is_empty() {
            flat[i] = it;
        }
    }
    fn render(flat: &[&str], dims: &[u32], pos: &mut usize) -> String {
        if dims.len() == 1 {
            let n = dims[0] as usize;
            let slice = &flat[*pos..(*pos + n).min(flat.len())];
            *pos += n;
            return format!("{{{}}}", slice.join(", "));
        }
        let n = dims[0] as usize;
        let mut parts = Vec::new();
        for _ in 0..n {
            parts.push(render(flat, &dims[1..], pos));
        }
        format!("{{{}}}", parts.join(", "))
    }
    let mut pos = 0;
    let init = render(&flat, dims, &mut pos);
    format!("{lhs} = {init};")
}

fn public_prototype(name: &str) -> Option<(&'static str, Vec<(String, String)>)> {
    PUBLIC_PROTOTYPES
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, ret, args)| (*ret, split_prototype_args(args)))
}

/// 单条指令的抽象执行；返回可选的语句（赋值/调用/条件）。
fn step(
    ins: &Instr,
    next: Option<&Instr>,
    st: &mut State,
    image: &SmxImage,
    method_idx: usize,
    stmt_out: &mut Option<String>,
    notes: &mut BTreeSet<String>,
    imp: &Implicits,
) {
    let next_name = next.map(|x| x.name).unwrap_or("");
    let a0 = ins.args.first().copied().unwrap_or(0);
    let a1 = ins.args.get(1).copied().unwrap_or(0);
    st.pri_call = false;

    match ins.name {
        "none" | "nop" | "break" | "proc" | "endproc" | "halt" | "bounds"
        | "trk.push.c" | "trk.pop"
        | "stradjust.pri" | "casetbl" | "switch" => {}

        // interpreter.cpp: visitSWAP(dest) => temp = dest; dest = popStack(); pushStack(temp)
        // 浮点运算符重载（`operator<`/`operator<=` 之类的组合条件）会用
        // `call; pop.alt; swap.alt; and` 把两个调用结果合并成 `&&`，
        // 若把 swap.alt 当空操作，`and` 读到的 ALT 是空的 → `/*undef*/`。
        "swap.alt" => {
            let old = std::mem::take(&mut st.alt);
            st.alt = st.pop();
            st.push(old);
        }
        "swap.pri" => {
            let old = std::mem::take(&mut st.pri);
            st.pri = st.pop();
            st.push(old);
        }

        // ---- 堆临时槽 ----
        // `heap N` 分配 N 字节，运行时把新地址写进 ALT（visitHEAP => heapAlloc(amount, &alt)）。
        // 编译器用它来放三类东西：
        //   1. 默认参数/变参临时值：`zero.pri; heap 4; stor.i; move.pri; push.pri`；
        //   2. 默认数组参数：`heap 8; initarray.alt data,0,0,2,0; move.pri; push.pri`；
        //   3. 局部数组本体：`heap 80; push.alt; initarray.alt data,0,0,20,0`（地址随后被
        //      压栈当局部槽，结束时 `stack 4` 弹出）。
        // 这里给每块内存编号 __heap_N，记住写入的值，后续实参就能还原成真实表达式。
        "heap" => {
            let id = st.heap_next;
            st.heap_next += 1;
            st.heap_vals.insert(id, String::new());
            let size = (a0.max(0) as usize) / 4;
            // 单 cell 槽留空等 stor.i 写值；更大的先按零填充数组记，
            // initarray.alt 随后会覆盖成具体初始化式。
            if size > 1 {
                st.heap_vals.insert(id, "{0}".into());
            }
            st.alt = format!("__heap_{id}");
        }
        "heap.save" => {
            st.heap_scopes.push(st.heap_next);
        }
        "heap.restore" => {
            if let Some(n) = st.heap_scopes.pop() {
                st.heap_next = n;
                let keep = st.heap_vals.split_off(&n);
                // keep 里是恢复点之后分配的临时槽，随堆回卷一起失效
                drop(keep);
            }
        }
        "initarray.pri" | "initarray.alt" => {
            // initarray.<reg> data_addr, iv_size, data_copy_size, data_fill_size, fill_value
            // （见 interpreter.cpp::visitINITARRAY -> PluginRuntime::initArray）
            let reg = if ins.name.ends_with("pri") { &st.pri } else { &st.alt };
            let data_addr = a0;
            let iv = a1.max(0) as usize;
            let copy = ins.args.get(2).copied().unwrap_or(0).max(0) as usize;
            let fill = ins.args.get(3).copied().unwrap_or(0).max(0) as usize;
            let fillv = ins.args.get(4).copied().unwrap_or(0);
            let repr = array_init_repr(image, data_addr, iv, copy, fill, fillv);
            if let Some(id) = heap_id_of(reg) {
                st.heap_vals.insert(id, repr);
            }
        }
        // `stack N`：运行时调整栈指针（正数回收 N 字节，负数预留），对应弹出/压入 N/4 个 cell。
        "stack" => {
            if a0 > 0 {
                for _ in 0..(a0 as usize / 4).min(st.stack.len()) {
                    st.stack.pop();
                }
            }
        }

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
            let name = local_name_ex(image, method_idx, a0, ins.addr, imp);
            // lref 取的是按引用传参的**值**：SourcePawn 的 `int &v` 形参在源码里
            // 直接写 `v` 即可，旧版输出 `(*v)` 会被 spcomp 判为非法指针解引用（E029）。
            // ALT 侧常作为 stor.i / movs 的目标地址，保留 `&name` 形态供后面化简。
            st.pri = name;
        }
        "load.s.alt" | "lref.s.alt" => {
            let name = local_name_ex(image, method_idx, a0, ins.addr, imp);
            st.alt = if ins.name.starts_with("lref") { format!("&{name}") } else { name };
        }
        "load.pri" => st.pri = global_name(image, a0),
        "load.alt" => st.alt = global_name(image, a0),
        // 解引用：优先还原成数组下标 `arr[i]`，识别不出再保留 `*addr` 形态
        "load.i" => {
            st.pri = match deref_index(&st.pri, image) {
                Some(v) => v,
                None => lvalue_of(&un("*", &st.pri)),
            }
        }
        "lodb.i" => {
            st.pri = match deref_index(&format!("(char*)({})", st.pri), image) {
                Some(v) => v,
                None => lvalue_of(&un("*(char*)", &st.pri)),
            }
        }
        "load.both" => {
            // load.both 直接把两个全局变量的值装入 PRI/ALT，不做解引用
            st.pri = global_name(image, a0);
            st.alt = global_name(image, a1);
        }
        "load.s.both" => {
            // load.s.both 直接把两个局部/参数槽的值装入 PRI/ALT，不做解引用
            st.pri = local_name_ex(image, method_idx, a0, ins.addr, imp);
            st.alt = local_name_ex(image, method_idx, a1, ins.addr, imp);
        }
        "addr.pri" | "addr.alt" => {
            // addr.* 的操作数可能是栈帧偏移（负数 = 局部变量，正数 = 参数/局部），
            // 例如 `&port`（-16）、varargs 把 `&client`（+12）当指针传入；
            // 只有不在本方法符号表里的地址才回退到全局数据地址。
            let e = format!("&{}", addr_operand(image, method_idx, a0, ins.addr, imp));
            if ins.name.ends_with("pri") { st.pri = e } else { st.alt = e }
        }

        // stor.* 只写内存，不清空 PRI/ALT 寄存器；保留寄存器值供紧随其后的
        // jzer/jnz 生成条件（典型 `rs = SQL_Query(...); if (rs) ...`）。
        "stor.s.pri" | "stor.s.alt" => {
            let name = local_name_ex(image, method_idx, a0, ins.addr, imp);
            let val = if ins.name.ends_with("pri") { st.pri.clone() } else { st.alt.clone() };
            // 局部数组声明：`heap 80; push.alt; initarray.alt ...; ... stor.s.alt/-4`
            // 把堆槽里的初始化式直接记到局部名上，不必打印 `arr = __heap_0`。
            let val = if let Some(id) = heap_id_of(&val) {
                st.heap_vals.get(&id).cloned().unwrap_or_default()
            } else {
                val
            };
            if !val.is_empty() && !val.starts_with("__heap_") {
                *stmt_out = Some(format!("{name} = {val};"));
            }
        }
        "stor.s.c" => {
            *stmt_out = Some(format!("{} = {};", local_name_ex(image, method_idx, a0, ins.addr, imp), lit(a1, image)));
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
            // visitSTOR_I => setCellValue(ALT, PRI)：只写内存，PRI/ALT 都保留。
            // `EndPrepSDKCall(); pop.alt; stor.i; jnz` 这类序列里，
            // 紧接着的 jnz 读的就是刚存进 PRI 的调用结果。
            let v = if st.pri.is_empty() { st.pop() } else { st.pri.clone() };
            // 写进堆临时槽：`zero.pri; heap 4; stor.i; move.pri; push.pri`
            // 是编译器给默认参数/临时值生成的槽位。把值记到槽里，
            // 后面的 `push` 直接还原成这个值，不要输出伪语句。
            // 注意 ALT 不清空（解释器里 stor.i 不修改 ALT），后续 move.pri 仍要用它。
            if let Some(id) = heap_id_of(&st.alt) {
                st.heap_vals.insert(id, if v.is_empty() { "0".into() } else { v });
            } else {
                let p = st.alt.clone();
                if !p.is_empty() && !v.is_empty() && !p.starts_with('0')
                    && !p.contains("/*undef*/") && !v.contains("/*undef*/") && !v.contains("undef")
                {
                    // 写数组元素：`*(base + k) = v` → `base[k] = v`
                    let lhs = match deref_index(&p, image) {
                        Some(x) => x,
                        None => lvalue_of(&format!("*({p})")),
                    };
                    *stmt_out = Some(format!("{lhs} = {v};"));
                } else {
                    *stmt_out = Some("/* 间接写内存（栈状态缺失） */".into());
                }
            }
        }
        "strb.i" => {
            // visitSTRB_I(width)：只按字节写 *ALT，两个寄存器都不改。
            let p = st.alt.clone();
            let v = if st.pri.is_empty() { st.pop() } else { st.pri.clone() };
            if !p.is_empty() && !v.is_empty() && !p.contains("/*undef*/")
                && !v.contains("/*undef*/") && !v.contains("undef")
            {
                // 字节写：`*((char*)(base + i)) = v` → `base[i] = v`
                let lhs = match deref_index(&format!("(char*)({p})"), image) {
                    Some(x) => x,
                    None => lvalue_of(&format!("*((char*)({p}))")),
                };
                *stmt_out = Some(format!("{lhs} = {v};"));
            } else {
                *stmt_out = Some("/* 写字节（栈状态缺失） */".into());
            }
        }
        // visitSREF_S(destoffs, src): *(*(frame+destoffs)) = regs_[src]
        "sref.s.pri" | "sref.s.alt" => {
            let name = local_name_ex(image, method_idx, a0, ins.addr, imp);
            let val = if ins.name.ends_with("pri") { std::mem::take(&mut st.pri) } else { std::mem::take(&mut st.alt) };
            let val = lvalue_of(&val);
            *stmt_out = Some(if val.is_empty() {
                format!("{name} = /*undef*/;")
            } else {
                format!("{name} = {val};")
            });
        }
        // 全局内存自增/自减：`inc <addr>` / `dec <addr>` 只改指定内存单元，
        // 不改 PRI/ALT。编译器常编成 `load.pri X; push.pri; inc X; pop.pri`
        // （表达式取旧值、副作用给 X++），漏掉它就会既丢语句又打出「未建模指令」。
        "inc" | "dec" => {
            let name = global_name(image, a0);
            let op = if ins.name == "inc" { "++" } else { "--" };
            *stmt_out = Some(format!("{name}{op};"));
        }
        "inc.s" | "dec.s" => {
            let name = local_name_ex(image, method_idx, a0, ins.addr, imp);
            let op = if ins.name.starts_with("inc") { "++" } else { "--" };
            *stmt_out = Some(format!("{name}{op};"));
        }
        "inc.pri" => st.pri = bin("+", &st.pri, "1"),
        "dec.pri" => st.pri = bin("-", &st.pri, "1"),
        "inc.alt" => st.alt = bin("+", &st.alt, "1"),
        "dec.alt" => st.alt = bin("-", &st.alt, "1"),
        "inc.i" | "dec.i" => {
            // interpreter.cpp: visitINC_I 只改 `*PRI`，PRI 本身保留（后续 `load.i` /
            // `ldb.i` 还要用同一个地址，如 `arr[i]++; x = arr[i];`）。
            let p = st.pri.clone();
            let op = if ins.name.starts_with("inc") { "++" } else { "--" };
            let lhs = match deref_index(&p, image) {
                Some(v) => v,
                None => lvalue_of(&format!("(*({p}))")),
            };
            *stmt_out = Some(format!("{lhs}{op};"));
        }

        // `push.c N` 有两种用途：
        //   1. 紧接 `call` 前的参数个数标记（`push.c 3; call`），不是实参，记进 pending_argc；
        //   2. 普通常量压栈（三元表达式 `cond ? 1 : 0` 的 `push.c 1; jump`、
        //      `int x;` 的 `push.c 0; break`），是真实的值。
        // 之前一律当 argc 标记，导致三元表达式的分支值丢失 → `if (/*cond*/)`。
        "push.c" => {
            if next_name == "call" {
                st.pending_argc = Some(a0.max(0) as usize);
            } else {
                st.push(lit(a0, image));
            }
        }
        "push.i.i64" => {}
        "push" => st.push(global_name(image, a0)),
        "push.s" => st.push(local_name_ex(image, method_idx, a0, ins.addr, imp)),
        // push 时若寄存器里是堆临时槽 token，压入槽里的当前值（默认参数/初始化式），
        // 而不是 `__heap_N` 这种内部名字。
        "push.pri" => { let v = st.value_of(&st.pri); st.push(v); }
        "push.alt" => { let v = st.value_of(&st.alt); st.push(v); }
        "push.adr" => st.push(format!("&{}", local_name_ex(image, method_idx, a0, ins.addr, imp))),
        "pop.pri" => st.pri = st.pop(),
        "pop.alt" => st.alt = st.pop(),

        // interpreter.cpp: visitMOVS —— 把 PRI 指向的 N 字节复制到 ALT 指向的位置。
        // 编译器用它来生成数组/字符串赋值：`load.s.pri dst; push.pri;
        // const.pri "str"; pop.alt; movs N`（N 是字节数），源码即 `dst = "str"`。
        "movs" => {
            let dst = lvalue_of(&st.value_of(&st.alt));
            let src = st.pri.clone();
            if !dst.is_empty() && !src.is_empty() && !dst.starts_with("__heap_") {
                *stmt_out = Some(format!("{dst} = {src};"));
            }
        }

        "move.pri" => st.pri = st.alt.clone(),
        "move.alt" => st.alt = st.pri.clone(),
        "xchg" => std::mem::swap(&mut st.pri, &mut st.alt),
        // interpreter.cpp: visitIDXADDR => PRI = ALT + PRI*4; visitLIDX => PRI = *(ALT + PRI*4)
        "idxaddr" => st.pri = bin("+", &st.alt, &bin("*", &st.pri, "4")),
        "lidx" => {
            let addr = bin("+", &st.alt, &bin("*", &st.pri, "4"));
            st.pri = match deref_index(&addr, image) {
                Some(v) => v,
                None => un("*", &addr),
            };
        }

        // 操作数方向：legacy 编译器先求左操作数压栈、再求右操作数放 PRI，然后
        // `pop.alt` 把左操作数装进 ALT，因此「不可交换」的指令里 ALT 才是左操作数：
        //   add/smul/and/or/xor: pri = pri op alt，但语义上是 `alt op pri`
        //     （见 interpreter.cpp::visitADD => pri += alt；ALT 是左边那个值）
        //   sub.alt: pri = alt - pri；sdiv.alt/sdiv.i32: pri = alt / pri；
        //   smod.i32: pri = alt % pri
        // 而 `< <= > >= << >>` 在发射指令前统一有一条 `xchg`（legacy-compiler
        // code-generator.cpp::EmitBinaryOp），交换后 PRI 才是左操作数，所以那几条
        // 维持 `pri op alt` 的顺序。
        "add" => st.pri = bin("+", &st.alt, &st.pri),
        "sub" => st.pri = bin("-", &st.pri, &st.alt),
        "sub.alt" => st.pri = bin("-", &st.alt, &st.pri),
        "smul" => st.pri = bin("*", &st.alt, &st.pri),
        // 除法/取模：visitSDIV 把商写进 PRI、把余数写进 ALT，所以 `a % b` 编成
        // `sdiv.alt; move.pri`（move.pri 取 ALT 里的余数）。这里必须同时更新 ALT，
        // 否则 `%` 会被还原成左边的操作数本身。
        "sdiv" => {
            let (l, r) = (st.pri.clone(), st.alt.clone());
            st.pri = bin("/", &l, &r);
            st.alt = bin("%", &l, &r);
        }
        "sdiv.alt" | "sdiv.alt.i32" | "sdiv.i32" => {
            let (l, r) = (st.alt.clone(), st.pri.clone());
            st.pri = bin("/", &l, &r);
            st.alt = bin("%", &l, &r);
        }
        "smod.i32" => {
            let (l, r) = (st.alt.clone(), st.pri.clone());
            st.pri = bin("%", &l, &r);
        }
        "and" => st.pri = bin("&", &st.alt, &st.pri),
        "or" => st.pri = bin("|", &st.alt, &st.pri),
        "xor" => st.pri = bin("^", &st.alt, &st.pri),
        "shl" => st.pri = bin("<<", &st.pri, &st.alt),
        "shr" | "sshr" => st.pri = bin(">>", &st.pri, &st.alt),
        "add.c" => st.pri = bin("+", &st.pri, &lit(a0, image)),
        "smul.c" => st.pri = bin("*", &st.pri, &lit(a0, image)),
        "shl.c.pri" => st.pri = bin("<<", &st.pri, &lit(a0, image)),
        "shl.c.alt" => st.alt = bin("<<", &st.alt, &lit(a0, image)),
        "eq" => st.pri = bin("==", &st.alt, &st.pri),
        "neq" => st.pri = bin("!=", &st.alt, &st.pri),
        "sless" => st.pri = bin("<", &st.pri, &st.alt),
        "sleq" => st.pri = bin("<=", &st.pri, &st.alt),
        "sgrtr" => st.pri = bin(">", &st.pri, &st.alt),
        "sgeq" => st.pri = bin(">=", &st.pri, &st.alt),
        "eq.c.pri" => st.pri = bin("==", &st.pri, &lit(a0, image)),
        "eq.c.alt" => st.alt = bin("==", &st.alt, &lit(a0, image)),
        "not" => st.pri = un("!", &st.pri),
        "neg" => st.pri = un("-", &st.pri),
        "invert" => st.pri = un("~", &st.pri),
        // 浮点：add.f32/mul.f32 可交换（PRI 与 ALT 任一顺序等价）；
        // sub_alt.f32 = ALT - PRI、div.alt.f32 = ALT / PRI、mod.alt.f32 = ALT % PRI
        // （interpreter.cpp::visitSUB_ALT_F32 / visitDIV_ALT_F32 / visitMOD_ALT_F32），
        // 比较类（less/leq/grtr/geq/eq/neq）按 PRI op ALT。
        "add.f32" => st.pri = bin("+", &st.pri, &st.alt),
        "sub_alt.f32" => st.pri = bin("-", &st.alt, &st.pri),
        "mul.f32" => st.pri = bin("*", &st.pri, &st.alt),
        "div.alt.f32" => st.pri = bin("/", &st.alt, &st.pri),
        "mod.alt.f32" => st.pri = bin("%", &st.alt, &st.pri),
        "eq.f32" => st.pri = bin("==", &st.pri, &st.alt),
        "neq.f32" => st.pri = bin("!=", &st.pri, &st.alt),
        "less.f32" => st.pri = bin("<", &st.pri, &st.alt),
        "leq.f32" => st.pri = bin("<=", &st.pri, &st.alt),
        "grtr.f32" => st.pri = bin(">", &st.pri, &st.alt),
        "geq.f32" => st.pri = bin(">=", &st.pri, &st.alt),
        "neg.f32" => st.pri = un("-", &st.pri),
        "test.f32" => st.pri = st.pri.clone(),
        "cvt.f32" => st.pri = format!("float({})", st.pri),

        "sysreq.n" => {
            // SourcePawn 按源码参数逆序压栈，栈顶先弹出即第一个参数（不再 reverse）。
            // 形如 `Database.Query` 的 methodcall native，第一个参数是 receiver 句柄，
            // 还原成 `g_hDatabase.Query(...)` 更贴近原始 .sp 语法。
            let argc = a1.max(0).min(32) as usize;
            let mut args = Vec::with_capacity(argc);
            for _ in 0..argc {
                let v = st.pop();
                let v = st.value_of(&v);
                args.push(if v.is_empty() || v.contains("/*undef*/") { "0 /*?*/".into() } else { v });
            }
            trim_default_args(&mut args);
            let name = native_name(image, a0);
            let callee_tail = name.rsplit_once('.').map(|(_, t)| t).unwrap_or(&name);
            restore_callback_args(&mut args, callee_tail, image);
            let call = if let Some((_, method)) = name.rsplit_once('.') {
                if !args.is_empty() {
                    // 接收者句柄是第一个参数，绝不能去掉 `&` 之外的引用形态（本身就不会是 &）
                    let receiver = lvalue_of(&args.remove(0));
                    let receiver = if receiver.contains("/*?*/") { "0".to_string() } else { receiver };
                    // `Handle.~Handle(x)` 是 `delete x` 的字节码形态；C++ 析构
                    // 语法在 SourcePawn 里非法（E001），还原成 `delete` 才合法。
                    if method.starts_with('~') {
                        format!("delete {receiver}")
                    } else if (method == "get" || method == "set") && name.matches('.').count() >= 2 {
                        // `ConVar.BoolValue.get` / `Menu.ExitButton.set` 是 methodmap 的
                        // 属性访问器 native，源码形态是 `x.BoolValue` / `x.ExitButton = v`，
                        // 不能照抄成 `x.get()`（E105/E017）。
                        let prop = name.rsplit_once('.').and_then(|(p, _)| p.rsplit_once('.')).map(|(_, p)| p).unwrap_or("");
                        let rest: Vec<String> = args.iter().map(|a| strip_ref_arg(a)).collect();
                        if method == "get" && rest.is_empty() {
                            format!("{receiver}.{prop}")
                        } else if method == "set" && rest.len() == 1 {
                            format!("{receiver}.{prop} = {}", rest[0])
                        } else {
                            format!("{receiver}.{method}({})", rest.join(", "))
                        }
                    } else {
                        let rest: Vec<String> = args.iter().map(|a| strip_ref_arg(a)).collect();
                        format!("{receiver}.{method}({})", rest.join(", "))
                    }
                } else {
                    format!("{name}()")
                }
            } else {
                let rendered: Vec<String> = args.iter().map(|a| strip_ref_arg(a)).collect();
                format!("{name}({})", rendered.join(", "))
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
            let declared = image
                .methods
                .iter()
                .find(|m| m.start == target)
                .map(|m| m.param_count as usize)
                .unwrap_or(0);
            // `push.c N` 紧贴在 call 之前给出真实实参个数；变参函数
            // （param_count 把 "..." 也算一格）必须用它，否则会多弹一个
            // 不存在的实参、把栈上的表达式错位成 `/*?*/`。
            let argc = match st.pending_argc.take() {
                Some(n) if n > 0 => n,
                _ => declared,
            }
            .min(32);
            let mut args = Vec::with_capacity(argc);
            for _ in 0..argc {
                let v = st.pop();
                let v = st.value_of(&v);
                args.push(if v.is_empty() || v.contains("/*undef*/") { "0 /*?*/".into() } else { v });
            }
            let fname = method_name(image, target);
            let raw_name = image
                .methods
                .iter()
                .find(|m| m.start == target)
                .map(|m| m.name.as_str())
                .unwrap_or("");
            trim_default_args(&mut args);
            restore_callback_args(&mut args, &fname, image);
            let rendered: Vec<String> = args.iter().map(|a| strip_ref_arg(a)).collect();
            // 运算符辅助函数的原始名字是 `operator*(float,float)`，经 safe_method_name
            // 后才变成 `sub_0872`；必须用原始名字匹配中缀，否则调用点会引用被略过
            // 的函数体而报 E017。
            st.pri = match operator_overload(raw_name, &rendered) {
                Some(infix) => infix,
                None => format!("{fname}({})", rendered.join(", ")),
            };
            st.pri_call = true;
        }
        "genarray" | "genarray.z" => {
            // `new T[a][b]` 把各维大小依次压栈（外维先压），genarray.z 弹出 dims 个
            // 尺寸并把数组地址留在 PRI。还原成 `new /*array*/[a][b]` 形态。
            let dims = a0.max(0) as usize;
            let mut parts: Vec<String> = Vec::new();
            for _ in 0..dims {
                let v = st.pop();
                let v = st.value_of(&v);
                parts.push(if v.is_empty() { "0 /*?*/".into() } else { v });
            }
            parts.reverse();
            st.pri = format!("new /*array*/[{}]", parts.join("]["));
            st.pri_call = true;
            notes.insert("genarray 动态数组，维度需人工核对".into());
        }

        // 多操作数 push：pushN.{c,s,adr,空} 的 N 与后缀由操作码决定
        s if s.starts_with("push2.") || s.starts_with("push3.") || s.starts_with("push4.") || s.starts_with("push5.") || (s.starts_with("push") && s.len() == 6 && s[4..].chars().all(|c| c.is_ascii_digit())) => {
            let n = s.chars().nth(4).and_then(|c| c.to_digit(10)).unwrap_or(2) as usize;
            let suffix = s.split('.').nth(1).unwrap_or("");
            // legacy `call` 的实参个数以栈上最后一个常量给出，spcomp 会把
            // `push.c <argc>` 合并进 `push3.c a, b, <argc>`；既然本条是紧接
            // `call` 的最后一条压栈指令，末位常量就只能是 argc（不会是真实
            // 实参，否则 argc 无处安放）。判定不看被调函数的声明形参个数：
            // 变参函数如 CPrintToChatAll 的 param_count 不含 "..." 后的实参，
            // 真实 argc 更大，按声明匹配会让 `call` 少弹/错弹实参，既把整批
            // 字符串参数丢掉，又会让后续 `pop.alt; stor.i` 错位成
            // `/* 间接写内存（栈状态缺失） */`。
            // 只看抽象栈深度也不可靠：跨调用保留的默认参数占位会让栈多出残留项。
            let call_argc = if next_name == "call" && suffix == "c" && n > 0 {
                let last = ins.args.get(n - 1).copied().unwrap_or(-1);
                if last >= (n as i32 - 1) && last <= 32 {
                    Some(last as usize)
                } else {
                    None
                }
            } else {
                None
            };
            let push_n = if call_argc.is_some() { n - 1 } else { n };
            for (i, &v) in ins.args.iter().take(push_n).enumerate() {
                let e = match suffix {
                    "c" => lit(v, image),
                    "s" => local_name_ex(image, method_idx, v, ins.addr, imp),
                    "adr" => format!("&{}", local_name_ex(image, method_idx, v, ins.addr, imp)),
                    _ => global_name(image, v),
                };
                if i == 0 { st.alt = e.clone(); }
                st.push(e);
            }
            if let Some(argc) = call_argc {
                st.pending_argc = Some(argc);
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

/// 把 `!x` 变成 `x`、把 `x` 变成 `!(x)`，供三元表达式还原正向条件。
fn invert_cond(cond: &str) -> String {
    if let Some(inner) = cond.strip_prefix("!(").and_then(|s| s.strip_suffix(')')) {
        if paren_balanced(inner) {
            return inner.to_string();
        }
    }
    format!("!({cond})")
}

/// 解析 `switch` 指向的 `casetbl`：返回 `(default 目标, [(case 值, 目标)])`。
/// `table_addr` 已是 cell 地址。`casetbl` 的 `args` 布局为
/// `[ncases, default_byte_off, (value, target_byte_off) * ncases]`，
/// 操作数统一是相对 code 段起始的**字节**偏移，需按 cell 大小换算。
fn switch_targets(instrs: &[Instr], table_addr: u32, cell: u32) -> (Option<u32>, Vec<(i32, u32)>) {
    let cell = cell.max(1);
    let Some(tbl) = instrs.iter().find(|x| x.addr == table_addr && x.name == "casetbl") else {
        return (None, Vec::new());
    };
    let n = tbl.args.first().copied().unwrap_or(0).max(0) as usize;
    let def = tbl.args.get(1).map(|&v| (v as u32) / cell);
    let mut cases = Vec::new();
    for i in 0..n {
        let (Some(&val), Some(&addr)) = (tbl.args.get(2 + i * 2), tbl.args.get(3 + i * 2)) else {
            break;
        };
        cases.push((val, (addr as u32) / cell));
    }
    (def, cases)
}

/// switch 的 case 值：可打印 ASCII 还原成字符字面量（源码里多写作 `case 'c'`）。
fn case_label(v: i32) -> String {
    if (0x20..0x7f).contains(&v) {
        let c = v as u8 as char;
        match c {
            '\'' => "'\\''".into(),
            '\\' => "'\\\\'".into(),
            c => format!("'{c}'"),
        }
    } else {
        format!("{v}")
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
        "stor.pri" | "stor.s.pri" | "stor.i" | "strb.i" | "sref.s.pri" | "push.pri"
        | "inc.i" | "dec.i"
        | "pop.alt" | "move.pri" | "move.alt" | "xchg" | "retn"
        | "jzer" | "jnz" | "jeq" | "jneq" | "jsless" | "jsleq" | "jsgrtr" | "jsgeq"
        | "add" | "sub" | "sub.alt" | "smul" | "sdiv" | "sdiv.alt" | "sdiv.alt.i32" | "smod.i32"
        | "and" | "or" | "xor" | "shl" | "shr" | "sshr"
        | "add.c" | "smul.c" | "shl.c.pri" | "eq" | "neq" | "sless" | "sleq"
        | "sgrtr" | "sgeq" | "eq.c.pri" | "not" | "neg" | "invert" | "lidx"
        | "inc.pri" | "dec.pri" | "idxaddr"
        | "swap.pri"
        | "add.f32" | "sub_alt.f32" | "mul.f32" | "div.alt.f32"
        | "eq.f32" | "neq.f32" | "less.f32" | "leq.f32" | "grtr.f32" | "geq.f32"
        | "switch"
    )
}

fn is_call_expr(s: &str) -> bool {
    s.ends_with(')') && s.contains('(') && !s.starts_with("/*") && !s.contains("/*undef*/")
}

/// 只写 ALT、完全不读写 PRI 的指令（`zero.alt` / `const.alt` / `load.alt` …）。
/// 它们夹在「调用」与「真正消费返回值的指令」之间是常见形态
/// （`StringMap.Size.get(); zero.alt; eq; jzer` 即 `if (Size() == 0)`），
/// 判断调用结果是否被消费时必须跳过它们，否则会把返回值清空成 `/*undef*/`。
///
/// 注意 `move.alt`（ALT = PRI）和 `inc.i`/`dec.i`（以 PRI 为地址写内存）都会**读** PRI，
/// 绝不能归到这里：否则 `strlen(s); move.alt; zero.pri; sub.alt; ...; strb.i` 里的
/// 调用返回值会被当成「无人消费」提前打印成独立语句并清空，导致后续 ALT 为空、
/// `strb.i` 退化成 `/* 写字节（栈状态缺失） */`。
fn alt_only(name: &str) -> bool {
    matches!(
        name,
        "zero.alt" | "const.alt" | "load.alt" | "addr.alt" | "load.s.alt" | "lref.s.alt"
            | "stor.alt" | "stor.s.alt" | "pop.alt" | "push.alt" | "sref.s.alt"
            | "inc.alt" | "dec.alt" | "shl.c.alt" | "eq.c.alt" | "swap.alt"
            | "none" | "nop" | "break" | "proc" | "endproc" | "heap" | "stack"
            | "inc" | "dec"
            // `bounds` 只做越界检查，PRI 原样保留（`bounds N; pop.alt; idxaddr` 这种
            // 数组下标序列里它夹在调用结果和真正消费 PRI 的指令之间）。
            | "bounds" | "heap.save" | "heap.restore" | "trk.push.c" | "trk.pop"
    )
}

/// 从 `pos+1` 开始向后看（跳过 alt-only 指令），判断 PRI 中的调用返回值是否会被消费。
fn pri_consumed_after(instrs: &[Instr], pos: usize, end: u32) -> bool {
    let mut i = pos + 1;
    let mut hops = 0;
    while i < instrs.len() && instrs[i].addr < end && hops < 8 {
        let n = instrs[i].name;
        if alt_only(n) {
            i += 1;
            hops += 1;
            continue;
        }
        return consumes_pri(n);
    }
    false
}

fn label(addr: u32) -> String {
    format!("L{addr:04}")
}

#[derive(Clone)]
struct OutLine {
    text: String,
    is_label: bool,
    /// 赋值语句 `lhs = rhs;` 的 rhs 表达式：供紧随其后的条件跳转去重。
    /// 编译器把 `x = f(); if (x)` 编成 `sysreq; pop.alt; stor.i; jnz`——
    /// `stor.i` 保留 PRI 时，条件会读到刚写进去的同一表达式，
    /// 于是 `EndPrepSDKCall()` 这种有副作用的调用会被打印两遍。
    rhs: String,
}

impl OutLine {
    fn new(text: String) -> Self {
        Self { text, is_label: false, rhs: String::new() }
    }
    /// 语句行；若是 `lhs = rhs;` 形式则记下 rhs，供后续条件去重。
    fn stmt(text: String) -> Self {
        let rhs = text
            .strip_suffix(';')
            .and_then(|t| t.split_once(" = "))
            .map(|(_, r)| r.to_string())
            .filter(|r| !r.is_empty() && !r.starts_with('*') && r.ends_with(')'))
            .unwrap_or_default();
        Self { text, is_label: false, rhs }
    }
}

/// 参数列表：public 回调优先匹配头文件 forward 原型（保证 E180/E181 签名一致），
/// 其余按 RTTI 还原类型，并用调试符号里的名字；符号缺失的参数按槽位补 `arg_N`。
fn render_params(
    m: &SmxMethod,
    args: &[&SmxVar],
    byref_offsets: &BTreeSet<i32>,
    image: &SmxImage,
    proto: Option<(&str, Vec<(String, String)>)>,
) -> String {
    let want = (m.param_count as usize).max(args.len());
    if want == 0 {
        return String::new();
    }
    // 符号表里可能带 "...": 变参占位，单独成项；不算进固定参数槽。
    let has_varargs = args.iter().any(|v| v.name == "...");
    let fixed: Vec<&&SmxVar> = args.iter().filter(|v| v.name != "...").collect();
    let fixed_want = if has_varargs { want.saturating_sub(1) } else { want };
    let mut parts: Vec<String> = Vec::new();
    for i in 0..fixed_want {
        let v = fixed.get(i).copied();
        let p = proto.as_ref().and_then(|(_, a)| a.get(i));
        let (pty, praw) = p.map(|(ty, n)| (ty.as_str(), n.as_str())).unwrap_or(("", ""));
        let pname = praw.split('[').next().unwrap_or("").trim_start_matches('&');
        let arr_suffix = praw.find('[').map(|k| &praw[k..]).unwrap_or("");
        let byref = v.map_or(false, |v| byref_offsets.contains(&v.address))
            || praw.starts_with('&')
            || pty.trim_end().ends_with('&');
        let name = match v.map(|v| v.name.as_str()).filter(|n| !n.is_empty() && valid_ident(n)) {
            Some(n) => n,
            None if !pname.is_empty() && valid_ident(pname) => pname,
            None => {
                // 栈帧约定：首个参数在 +12，之后每格 4 字节
                parts.push(format!("int arg_{}", 12 + i * 4));
                continue;
            }
        };
        if p.is_some() {
            let base = pty.trim().trim_end_matches('&').trim();
            if byref {
                parts.push(format!("{} &{}", base, name));
            } else if base.ends_with("[]") {
                parts.push(format!("{} {}", base, name));
            } else {
                parts.push(format!("{} {}{}", base, name, arr_suffix));
            }
        } else if let Some(v) = v {
            let (base, suffix) = var_type_parts(v, image);
            if byref {
                parts.push(format!("{} &{}", base, name));
            } else if suffix == "[]" {
                parts.push(format!("{}[] {}", base, name));
            } else {
                parts.push(format!("{} {}{}", base, name, suffix));
            }
        } else {
            parts.push(format!("int arg_{}", 12 + i * 4));
        }
    }
    if has_varargs || want > fixed_want {
        parts.push("...".into());
    }
    parts.join(", ")
}

fn emit_header(m: &SmxMethod, image: &SmxImage, imp: &Implicits, byref_offsets: &BTreeSet<i32>) -> String {
    let mut out = String::new();
    out.push_str(&format!("// 近似反编译自 {} · {} ({}..{})\n", image.file_name, m.name, m.start, m.end));
    let pub_tag = if m.is_public { "public " } else { "" };
    let proto = if m.is_public { public_prototype(&m.name) } else { None };
    let ret = proto.as_ref().map(|(r, _)| r.to_string()).unwrap_or_else(|| {
        if m.return_type.is_empty() { "void".into() } else { m.return_type.clone() }
    });
    let mut args: Vec<&SmxVar> = m.locals.iter().filter(|v| v.vclass_label == "arg").collect();
    args.sort_by_key(|v| v.address);
    // `.dbg.locals` 偶尔会漏记某个参数的符号（例如 GetRealClient 少了 client），
    // 这时签名会变成 `()`，而函数体里仍在用 arg_12。按 param_count 与栈帧约定
    // （首个参数在 +12，之后每 4 字节一个）补齐形参，保证签名和函数体一致。
    let arg_str = render_params(m, &args, byref_offsets, image, proto);
    out.push_str(&format!("{pub_tag}{ret} {}({arg_str})\n{{\n", safe_method_name(&m.name, m.start)));

    // 局部变量按栈地址降序（-4, -8, -12…）即源码声明顺序
    let mut locals: Vec<&SmxVar> = m.locals.iter().filter(|v| v.vclass_label == "local").collect();
    locals.sort_by(|a, b| b.address.cmp(&a.address));
    let mut seen = BTreeSet::new();
    for v in locals {
        if !seen.insert(v.name.clone()) || v.name.starts_with("__") || v.name.starts_with("unnamed") {
            continue;
        }
        out.push_str(&format!("    {};\n", var_type_decl(v, image, &v.name)));
    }
    // 隐式局部槽（`.dbg.locals` 缺失的函数级变量）按槽位从 -4 向下补声明
    let mut imp_names: Vec<(i32, String)> = imp
        .entries
        .iter()
        .map(|(a, n, _, _)| (*a, n.clone()))
        .collect();
    imp_names.sort_by(|x, y| y.0.cmp(&x.0));
    for (_, n) in imp_names {
        if seen.insert(n.clone()) {
            out.push_str(&format!("    int {n};\n"));
        }
    }
    out
}

/// 统计有多少条语句跳转到该标签；只有唯一引用时才能删除/折叠标签，
/// 否则会让其它 `goto Lx` 变成悬空引用。
/// 单行文本的花括号净变化（忽略字符串字面量里的 `{` / `}`）。
fn brace_delta(line: &str) -> i32 {
    let mut delta = 0;
    let mut in_str = false;
    let mut escape = false;
    for c in line.chars() {
        if in_str {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// 每行开始处的花括号嵌套深度。
fn line_depths(lines: &[OutLine]) -> Vec<i32> {
    let mut depths = Vec::with_capacity(lines.len());
    let mut d = 0;
    for l in lines {
        depths.push(d);
        d += brace_delta(&l.text);
    }
    depths
}

/// 解析 `if (cond) goto Lx;` 行，返回 `(cond, inv, target)`。
fn parse_if_goto(text: &str) -> Option<(&str, String, &str)> {
    let rest = text.trim().strip_prefix("if (")?;
    let (cond, tail) = rest.rsplit_once(") goto ")?;
    let target = tail.trim_end_matches(';');
    let inv = cond.strip_prefix("!(")
        .and_then(|s| s.strip_suffix(')'))
        .filter(|s| paren_balanced(s))
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("!({cond})"));
    Some((cond, inv, target))
}

/// 把「if (cond) goto Lx; <连续无标签语句> Lx:」折叠成 `if (!cond) { ... }`。
/// 只做等价改写，不删任何语句；无法安全折叠的分支保留 goto + 标签。
///
/// 关键约束：折叠范围必须**在同一花括号层级内**（`depths[end] == depths[i]`
/// 且中间不低于该层级）。否则会把外层 `if` 的闭合 `}` 吸进内层新块，
/// 造成 `if (enable) { }` 这类空块并打乱语句归属。
///
/// 每趟先一次性收集互不重叠的折叠区间，再单遍重建 Vec，避免逐次 splice
/// 造成 O(n²) 退化（大插件有上万行伪代码时曾直接卡死）。
fn fold_branches(lines: Vec<OutLine>) -> Vec<OutLine> {
    let mut lines = lines;
    for _ in 0..8 {
        let depths = line_depths(&lines);
        let mut label_at = std::collections::HashMap::<String, usize>::new();
        let mut label_prefix = Vec::with_capacity(lines.len() + 1);
        label_prefix.push(0usize);
        for (i, l) in lines.iter().enumerate() {
            if l.is_label {
                label_at.insert(l.text.trim().to_string(), i);
            }
            label_prefix.push(label_prefix[i] + if l.is_label { 1 } else { 0 });
        }
        let mut refs = std::collections::HashMap::<String, usize>::new();
        for l in &lines {
            if let Some(pos) = l.text.find("goto ") {
                let t = l.text[pos + 5..].trim().trim_end_matches(';');
                *refs.entry(t.to_string()).or_insert(0) += 1;
            }
        }
        enum Fold { Drop, Stmt(String), Block(String) }
        let mut ops: Vec<(usize, usize, Fold)> = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            if let Some((cond, inv, target)) = parse_if_goto(&lines[i].text) {
                let label = format!("{target}:");
                if i + 1 < lines.len() && lines[i + 1].is_label && lines[i + 1].text == label
                    && depths[i + 1] == depths[i] && refs.get(target).copied().unwrap_or(0) == 1
                {
                    // `if (...) goto Lnext; Lnext:` 控制流上是空跳转，可删；
                    // 但条件里若含调用（如 `if (strcmp(name, "left4dhooks", 1))`），
                    // 删掉整行会把调用与其字符串常量一起丢掉，须保留成独立调用语句。
                    let action = if is_call_expr(cond) {
                        Fold::Stmt(format!("{cond};"))
                    } else {
                        Fold::Drop
                    };
                    ops.push((i, i + 1, action));
                    i += 2;
                    continue;
                }
                if let Some(&end) = label_at.get(&label) {
                    let same_level = end > i + 1
                        && depths[end] == depths[i]
                        && depths[i + 1..end].iter().all(|&d| d >= depths[i]);
                    if end > i + 1 && end - i <= 40 && same_level
                        && label_prefix[end] == label_prefix[i + 1]
                        && refs.get(target).copied().unwrap_or(0) == 1
                    {
                        ops.push((i, end, Fold::Block(inv)));
                        i = end + 1;
                        continue;
                    }
                }
            }
            // `if (cond) { goto Lx; } Lx:`（条件成立与不成立都到同一处）纯空跳转
            if i + 3 < lines.len()
                && lines[i].text.trim().starts_with("if (") && lines[i].text.trim().ends_with(") {")
                && lines[i + 2].text.trim() == "}"
                && lines[i + 1].text.trim().starts_with("goto ")
                && lines[i + 3].is_label
                && depths[i + 3] == depths[i]
            {
                let target = lines[i + 1].text.trim().trim_start_matches("goto ").trim_end_matches(';');
                let cond = lines[i].text.trim().strip_prefix("if (")
                    .and_then(|s| s.strip_suffix(") {"))
                    .unwrap_or("");
                if lines[i + 3].text == format!("{target}:")
                    && refs.get(target).copied().unwrap_or(0) == 1
                    && !is_call_expr(cond)
                {
                    ops.push((i, i + 3, Fold::Drop));
                    i += 4;
                    continue;
                }
            }
            i += 1;
        }
        if ops.is_empty() {
            break;
        }
        let mut rebuilt = Vec::with_capacity(lines.len());
        let mut k = 0;
        for (s, e, action) in ops {
            rebuilt.extend_from_slice(&lines[k..s]);
            match action {
                Fold::Drop => {}
                Fold::Stmt(text) => rebuilt.push(OutLine::new(text)),
                Fold::Block(inv) => {
                    rebuilt.push(OutLine::new(format!("if ({inv}) {{")));
                    for l in &lines[s + 1..e] {
                        rebuilt.push(OutLine::new(format!("    {}", l.text)));
                    }
                    rebuilt.push(OutLine::new("}".into()));
                }
            }
            k = e + 1;
        }
        rebuilt.extend_from_slice(&lines[k..]);
        lines = rebuilt;
    }
    lines
}

/// SourcePawn 1.12 不再支持 `goto` / 标签（E029）。对无法结构化折叠的 CFG，
/// 把整个函数体降级成 `while (__sr_pc != 0) { switch (__sr_pc) { case k: if (1) { ... } } }`：
/// 每条 `goto Lx` 变为 `__sr_pc = <id>; continue;`，块末自然落空则补跳到下一个 case。
/// `case` 后用 `if (1) { ... }` 包装，既满足 spcomp「case 后只能跟一条语句」（E002），
/// 又让 `continue` 作用于外层 `while`，语义与原来的顺序落空 + 无条件跳转完全等价。
fn lower_goto(lines: Vec<OutLine>) -> Vec<OutLine> {
    if !lines.iter().any(|l| l.is_label || l.text.contains("goto ")) {
        return lines;
    }
    let is_label_text = |t: &str| t.ends_with(':') && t.starts_with('L') && t[1..].chars().all(|c| c.is_ascii_digit());
    // 标签按出现顺序编号，1 留给入口块（第一个标签之前的语句）
    let mut ids = std::collections::HashMap::<String, usize>::new();
    for l in &lines {
        let t = l.text.trim();
        if l.is_label || is_label_text(t) {
            let name = t.trim_end_matches(':').to_string();
            if !ids.contains_key(&name) {
                let id = ids.len() + 2;
                ids.insert(name, id);
            }
        }
    }
    // 目标缺失时保持原样，避免生成悬空跳转
    for l in &lines {
        if let Some(pos) = l.text.find("goto ") {
            let target = l.text[pos + 5..].trim().trim_end_matches(';').trim();
            if !ids.contains_key(target) {
                return lines;
            }
        }
    }
    let mut pc = String::from("__sr_pc");
    while lines.iter().any(|l| l.text.contains(&pc)) {
        pc.push('_');
    }
    let mut out = Vec::with_capacity(lines.len() + 20);
    out.push(OutLine::new(format!("    int {pc} = 1;")));
    out.push(OutLine::new(format!("    while ({pc} != 0) {{")));
    out.push(OutLine::new(format!("        switch ({pc}) {{")));
    let mut last = String::new();
    let mut case_id = 1usize;
    out.push(OutLine::new(format!("            case {case_id}: if (1) {{")));
    for l in &lines {
        let t = l.text.trim();
        if l.is_label || is_label_text(t) {
            let name = t.trim_end_matches(':');
            let next_id = ids.get(name).copied().unwrap_or(0);
            let tail = last.trim();
            if !(tail.ends_with("continue;") || tail.ends_with("return;")) {
                out.push(OutLine::new(format!("                {pc} = {next_id}; continue;")));
            }
            out.push(OutLine::new("            }".into()));
            case_id = next_id;
            out.push(OutLine::new(format!("            case {case_id}: if (1) {{")));
            last.clear();
            continue;
        }
        let emitted = if let Some(rest) = t.strip_prefix("goto ") {
            let target = rest.trim().trim_end_matches(';').trim();
            format!("                {pc} = {}; continue;", ids.get(target).copied().unwrap_or(0))
        } else if let Some((head, rest)) = t.rsplit_once(") goto ") {
            let target = rest.trim().trim_end_matches(';').trim();
            format!("                {head}) {{ {pc} = {}; continue; }}", ids.get(target).copied().unwrap_or(0))
        } else if let Some((head, rest)) = t.rsplit_once(": goto ") {
            let target = rest.trim().trim_end_matches(';').trim();
            format!("                {head}: if (1) {{ {pc} = {}; continue; }}", ids.get(target).copied().unwrap_or(0))
        } else {
            format!("                {}", l.text)
        };
        if !t.is_empty() {
            last = emitted.clone();
        }
        out.push(OutLine::new(emitted));
    }
    let tail = last.trim();
    if !(tail.ends_with("continue;") || tail.ends_with("return;")) {
        out.push(OutLine::new(format!("                {pc} = 0; continue;")));
    }
    out.push(OutLine::new("            }".into()));
    out.push(OutLine::new("        }".into()));
    out.push(OutLine::new("    }".into()));
    out
}

/// 推导隐式局部槽并把它们塞进 `decl_map`（供初始化语句输出）。
/// 步骤：
/// 1. 按 CFG 计算每条指令执行前的运行时栈深度（cell 数），`stack_delta` 给出
///    各指令的净效应（push +1 / pop -1 / sysreq -argc / call -push.c 的 argc /
///    stack N -N/4 / genarray 1-N）；
/// 2. `push*` 后面紧跟 `break` 或 `initarray` 且 `.dbg.locals` 没有该槽的符号时，
///    它就是一个函数级局部变量的声明存储：槽 -4*(depth+1)；
/// 3. 给每个隐式槽取 `local_N`（从 1 递增，不与已存在的局部名冲突），
///    作用域从声明指令之后开始到同槽被下一次声明覆盖（或方法结束）；
/// 4. 返回 Implicits，同时把这些声明写进 `decl_map`，从而输出
///    `local_N = expr;` / `local_N = {...};` 初始化语句；
/// 5. 之后 `load.s.pri -16` 之类的引用会通过 `local_name_ex` 拿到 `local_N`。
fn build_implicits(instrs: &[Instr], m: &SmxMethod, cell: u32, decl_map: &mut BTreeMap<u32, String>) -> Implicits {
    let mut imp = Implicits::default();
    let n = instrs.len();
    if n == 0 {
        return imp;
    }
    let pos_of: BTreeMap<u32, usize> = instrs.iter().enumerate().map(|(i, x)| (x.addr, i)).collect();
    // 后继表
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, ins) in instrs.iter().enumerate() {
        if ins.name == "retn" || ins.name == "halt" || ins.name == "endproc" {
            continue;
        }
        if ins.name == "jump" {
            let t = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
            if let Some(&j) = pos_of.get(&t) {
                succ[i].push(j);
            }
            continue;
        }
        if is_jump(&ins.name) {
            let t = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
            if let Some(&j) = pos_of.get(&t) {
                succ[i].push(j);
            }
            if i + 1 < n {
                succ[i].push(i + 1);
            }
            continue;
        }
        if ins.name == "switch" {
            if i + 1 < n {
                succ[i].push(i + 1);
            }
            let table_addr = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
            let (def, cases) = switch_targets(instrs, table_addr, cell);
            for t in def.into_iter().chain(cases.into_iter().map(|(_, t)| t)) {
                if let Some(&j) = pos_of.get(&t) {
                    if !succ[i].contains(&j) {
                        succ[i].push(j);
                    }
                }
            }
            continue;
        }
        // casetbl 本身是数据，跳过（不产生后继；由 switch 直接连到目标）
        if ins.name == "casetbl" {
            continue;
        }
        if i + 1 < n {
            succ[i].push(i + 1);
        }
    }
    let mut depth: Vec<Option<i32>> = vec![None; n];
    depth[0] = Some(0);
    let mut queue = VecDeque::new();
    queue.push_back(0usize);
    while let Some(i) = queue.pop_front() {
        let d = depth[i].unwrap();
        let nxt = instrs.get(i + 1).map(|x| x.name).unwrap_or("");
        let prev = if i > 0 { Some(&instrs[i - 1]) } else { None };
        let nd = d + stack_delta(&instrs[i], nxt, prev);
        for &s in &succ[i] {
            if depth[s].is_none() {
                depth[s] = Some(nd);
                queue.push_back(s);
            }
        }
    }

    let taken_names: BTreeSet<String> = m.locals.iter().map(|v| v.name.clone()).collect();
    // 调试段里登记过的槽：只有当符号的作用域真的覆盖到声明点附近时才算「已命名」。
    // 编译器会复用栈槽（`sName` 结束后同槽给另一个函数级变量），后者的初始化
    // push 不在 `.dbg.locals` 里；若把同槽的过期符号当作已有名字，隐式声明会被跳过。
    let named_at = |slot: i32, pc: u32| -> bool {
        m.locals.iter().any(|v| {
            v.address == slot
                && !v.name.is_empty()
                && (v.start_pc <= pc && pc < v.end_pc
                    // 变量的初始化指令（数组 heap/initarray、标量 push）在作用域
                    // start_pc 之前几条指令，也算「这条声明已有调试符号」。
                    || (pc < v.start_pc && v.start_pc <= pc + 12))
        })
    };
    // 槽位 → 引用计数，仅保留被 load.s*/stor.s* 等访问过的槽
    let mut referenced: BTreeSet<i32> = BTreeSet::new();
    for ins in instrs {
        let is_local_ref = ins.name.starts_with("load.s")
            || ins.name.starts_with("stor.s")
            || ins.name.starts_with("lref.s")
            || ins.name.starts_with("sref.s")
            || matches!(ins.name, "inc.s" | "dec.s" | "push.s" | "push.adr")
            || (ins.name.starts_with("push") && ins.name.ends_with(".s"))
            || ins.name.ends_with(".adr")
            // 取局部变量地址（变参/出参）：`addr.pri -16` 只有这一处访问，
            // 但也算引用了该槽，否则该局部变量不会被命名，输出成 `stack_16`。
            || matches!(ins.name, "addr.pri" | "addr.alt");
        if is_local_ref {
            if let Some(&a) = ins.args.first() {
                if a < 0 {
                    referenced.insert(a);
                }
            }
        }
    }
    let mut next_id = 1usize;
    let declare = |imp: &mut Implicits,
                       decl_map: &mut BTreeMap<u32, String>,
                       next_id: &mut usize,
                       slot: i32,
                       decl_addr: u32,
                       start: u32| {
        if named_at(slot, decl_addr) || !referenced.contains(&slot) {
            return;
        }
        // 同槽位在作用域结束后被再次声明（编译器复用栈槽）：把旧条目的作用域
        // 截断到新声明处，再追加新条目。仅当两次声明挨得极近（同一初始化的
        // 多条 push）才视为重复申报直接返回。
        if let Some((_, _, prev_start, _)) =
            imp.entries.iter().find(|(a, _, _, _)| *a == slot)
        {
            if *prev_start <= decl_addr && decl_addr - *prev_start < 8 {
                return;
            }
        }
        let mut name = String::new();
        while name.is_empty() {
            let cand = format!("local_{}", *next_id);
            *next_id += 1;
            if !taken_names.contains(&cand)
                && !imp.entries.iter().any(|(_, x, _, _)| *x == cand)
            {
                name = cand;
            }
        }
        let end = m.end.saturating_add(1);
        for e in imp.entries.iter_mut() {
            if e.0 == slot && e.3 == m.end.saturating_add(1) {
                e.3 = start;
            }
        }
        imp.entries.push((slot, name.clone(), start, end));
        decl_map.entry(decl_addr).or_insert(name);
    };
    for (i, ins) in instrs.iter().enumerate() {
        let nm = ins.name;
        let nxt = instrs.get(i + 1).map(|x| x.name).unwrap_or("");
        if (nm == "genarray" || nm == "genarray.z") && nxt == "break" {
            let Some(d) = depth[i] else { continue };
            let delta = stack_delta(ins, nxt, if i > 0 { Some(&instrs[i - 1]) } else { None });
            let after = d + delta;
            if after > 0 {
                let start = instrs.get(i + 1).map(|x| x.addr).unwrap_or(m.end);
                declare(&mut imp, decl_map, &mut next_id, -4 * after, ins.addr, start);
            }
            continue;
        }
        if nm == "push.i.i64" || !nm.starts_with("push") {
            continue;
        }
        if nm == "push.c" && nxt == "call" {
            continue;
        }
        let is_break_init = nxt == "break" || nxt.starts_with("initarray");
        // `for (int i = 1; …)` 的循环变量不在 `.dbg.locals` 里时编成
        // `push.c 1; load.s.pri -16; …`：push 之后紧跟读取同一槽的指令。
        let is_loop_init = !is_break_init
            && instrs.get(i + 1).map_or(false, |nx| {
                (nx.name.starts_with("load.s") || nx.name.starts_with("stor.s"))
                    && nx.args.first().map_or(false, |&a| a == -4 * (depth.get(i).copied().flatten().unwrap_or(0) + 1))
            });
        if !(is_break_init || is_loop_init) {
            continue;
        }
        let Some(d) = depth[i] else { continue };
        let k = if nm.len() > 4 && nm.as_bytes()[4].is_ascii_digit() {
            (nm.as_bytes()[4] - b'0') as i32
        } else {
            1
        };
        for j in 0..k {
            let slot = -4 * (d + j + 1);
            let start = instrs.get(i + 1).map(|x| x.addr).unwrap_or(m.end);
            declare(&mut imp, decl_map, &mut next_id, slot, ins.addr, start);
        }
    }
    // 按 start 排序便于 name_at 的"最后一个已开始"查找
    imp.entries.sort_by_key(|(_, _, s, _)| *s);
    imp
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
        if ins.name == "switch" {
            // switch 的操作数不是跳转目标，而是 casetbl 的地址；
            // 真正的分支目标是表里每个 case 目标与 default，全部必须成为基本块入口，
            // 否则这些块永远不会被加入遍历队列，整段分支代码直接丢失。
            let cell = image.header.cell_size.max(1) as u32;
            let table_addr = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
            let (def, cases) = switch_targets(instrs, table_addr, cell);
            for t in def.into_iter().chain(cases.into_iter().map(|(_, t)| t)) {
                if t >= m.start && t < m.end {
                    leaders.insert(t);
                }
            }
            if let Some(next) = instrs.get(pos + 1) {
                if next.addr >= m.start && next.addr < m.end {
                    leaders.insert(next.addr);
                }
            }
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

    // 1.12 编译器（code version 13，legacy stack）把局部变量的初始化编成栈上的
    // 「声明存储」：`int x = f();` → `… sysreq.n; push.pri; break`，槽位就是
    // 栈帧偏移 -4、-8…，后面读取用 `load.s.pri -4`。`.dbg.locals` 里每条局部
    // 符号的 `start_pc` 恰好等于这条 push 的**下一条指令地址**，据此把
    // push 指令映射到变量名，还原出 `x = f();` 这样的赋值语句。
    // 定长数组局部变量的维度与元素类型，用于补齐 `a = {0};` 这类长度/类型不足的初始化式
    let mut local_array_types: BTreeMap<String, (String, Vec<u32>)> = BTreeMap::new();
    for v in &m.locals {
        if v.vclass_label != "local" || v.name.is_empty() {
            continue;
        }
        let mut ty = match decode_type_id(v.type_id, &image.rtti_data, 0) {
            Some(t) => t,
            None => continue,
        };
        let mut dims = Vec::new();
        loop {
            match ty {
                RttType::FixedArray(n, inner) => {
                    dims.push(n);
                    ty = *inner;
                }
                RttType::Scalar(c) => {
                    if !dims.is_empty() {
                        local_array_types.insert(
                            v.name.clone(),
                            (rtt_scalar_name(c).to_string(), dims),
                        );
                    }
                    break;
                }
                _ => break,
            }
        }
    }
    let mut decl_map: BTreeMap<u32, String> = BTreeMap::new();
    for v in &m.locals {
        if v.address >= 0 || v.name.is_empty() || v.start_pc == 0 {
            continue;
        }
        let Some(&pi) = pos_of.get(&v.start_pc) else { continue };
        if pi == 0 {
            continue;
        }
        let prev = &instrs[pi - 1];
        if prev.addr + prev.cells as u32 != v.start_pc {
            continue;
        }
        if prev.name.starts_with("push") && prev.name != "push.adr" {
            decl_map.entry(prev.addr).or_insert_with(|| v.name.clone());
        } else if prev.name.starts_with("initarray") && pi >= 2 && instrs[pi - 2].name == "push.alt" {
            // 局部数组：`heap N; push.alt; initarray.alt …`，值由 initarray 决定
            decl_map.entry(instrs[pi - 2].addr).or_insert_with(|| v.name.clone());
        }
    }

    // 隐式局部槽：`.dbg.locals` 缺失的函数级局部变量（`#pragma newdecls` 下
    // `int x = expr;` 编成 `push.pri; break` 占一个运行时栈槽）。用 CFG 上的
    // 抽象栈深度算出每条声明 push 落进哪个槽，和 `.dbg.locals` 里已有的槽叠加
    // 互补：没有调试符号的槽分配 `local_N` 名字，并把 `load.s.pri -16` 这类引用
    // 从 `stack_16` 还原成变量名；同时生成 `local_N = expr;` 初始化语句。
    let imp = build_implicits(instrs, m, image.header.cell_size.max(1) as u32, &mut decl_map);

    let mut states: BTreeMap<u32, State> = BTreeMap::new();
    states.insert(m.start, State::new());
    let mut queue = VecDeque::new();
    queue.push_back(m.start);
    // 有些编译器产物在入口处放了一条无条件 `return`（如被 #if 裁掉的旧实现），
    // 随后的实际代码从 CFG 上看不可达；只从 m.start 遍历会把整个函数体丢光。
    // 把其余基本块排在入口块之后兜底入队，可达块仍先由正常 CFG 遍历拿到正确状态。
    for &a in &leader_list {
        if a != m.start {
            queue.push_back(a);
        }
    }
    let mut stmts_by_block: BTreeMap<u32, Vec<OutLine>> = BTreeMap::new();
    let mut target_addrs = BTreeSet::new();
    let mut note_set = BTreeSet::new();
    let mut visits: BTreeMap<u32, u8> = BTreeMap::new();

    // 单值分支块：块内只有「把纯值装进 PRI」的指令（load.s.pri / load.pri /
    // const.pri / addr.pri / zero.pri），最后 `jump` 或自然落空。
    // 返回 (PRI 的值表达式, 出口目标地址)。出现任何有副作用或分支的指令返回 None。
    // 嵌套三元（`a ? b : c ? d : e`）的 then/else 块本身又是条件块，这里递归展开：
    // 用 step 模拟出条件表达式，再分别求两个子块的值（合并点必须一致）。
    // 单值分支块递归求值：块内只允许「纯表达式」指令（加载/常量/算术/逻辑/取元素），
    // 先用 step 模拟出条件，遇到 jzer/jnz 就把它当成三元分支（嵌套情形递归），
    // 否则取 PRI 作为块的值。任何产生语句或有副作用的指令（call/sysreq/stor/push/
    // heap/initarray…）一律拒绝，避免把带语句的分支误折进三元表达式而丢代码。
    fn single_pri_rec(
        instrs: &[Instr],
        m: &SmxMethod,
        method_idx: usize,
        image: &SmxImage,
        imp: &Implicits,
        pos_of: &BTreeMap<u32, usize>,
        block_end: &BTreeMap<u32, u32>,
        start: u32,
        depth: u32,
    ) -> Option<(String, u32)> {
        if depth > 3 {
            return None;
        }
        let cell = image.header.cell_size.max(1) as u32;
        let end = *block_end.get(&start)?;
        let mut pos = *pos_of.get(&start)?;
        let mut cur = State::new();
        let mut note_set = BTreeSet::new();
        while pos < instrs.len() && instrs[pos].addr < end {
            let ins = &instrs[pos];
            if ins.name == "sysreq.n" || ins.name == "call" {
                // 块内只允许「返回值参与比较/条件」的调用（`GetConVarInt(...) == -1 ? … : …`）：
                // 向后跳过只写 ALT 的指令，若第一条真正用到 PRI 的不是比较/条件跳转，
                // 说明这是一条独立调用语句（LogToFile/PrintToChat…），不能折进三元。
                let mut k = pos + 1;
                // 调用之后块就结束了（返回值作为本分支的值被 `jump` 带去汇合点，
                // 或直接 `retn`）：这时调用值本身就是分支结果，不能当成独立调用语句。
                let mut ok = true;
                while k < instrs.len() && instrs[k].addr < end {
                    let n = instrs[k].name;
                    if alt_only(n) {
                        k += 1;
                        continue;
                    }
                    ok = matches!(
                        n,
                        "eq" | "neq" | "sless" | "sleq" | "sgrtr" | "sgeq" | "jzer" | "jnz"
                            | "eq.f32" | "neq.f32" | "less.f32" | "leq.f32" | "grtr.f32" | "geq.f32"
                            | "jeq" | "jneq" | "jsless" | "jsleq" | "jsgrtr" | "jsgeq"
                            | "eq.c.pri" | "add" | "sub" | "sub.alt" | "smul" | "and" | "or"
                            // 调用结果直接作为分支值/返回值离开本块
                            | "jump" | "retn"
                    );
                    break;
                }
                if !ok {
                    return None;
                }
            }
            if ins.name == "jump" {
                if cur.pri.is_empty() {
                    return None;
                }
                let t = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
                return Some((cur.pri.clone(), t));
            }
            if ins.name == "jzer" || ins.name == "jnz" {
                let cond = branch_cond(ins, &cur, image);
                if cond.is_empty() || cond.contains("/*") {
                    return None;
                }
                let target = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
                let next = ins.addr + ins.cells as u32;
                let (then_addr, else_addr, cond_true) = if ins.name == "jnz" {
                    (target, next, cond)
                } else {
                    (next, target, invert_cond(&cond))
                };
                let (vf, mf) = single_pri_rec(instrs, m, method_idx, image, imp, pos_of, block_end, then_addr, depth + 1)?;
                let (vt, mt) = single_pri_rec(instrs, m, method_idx, image, imp, pos_of, block_end, else_addr, depth + 1)?;
                if mf != mt {
                    return None;
                }
                let expr = format!("({cond_true} ? {vf} : {vt})");
                // 汇合块可能只是 `jump Lnext`（中间跳板），PRI 会原样带过去；
                // 顺着无条件跳转链找到真正消费 PRI 的块，把合并点报到那里，
                // 这样外层三元才能看到两个分支汇合到同一地址并完整折叠。
                // 若汇合块直接覆写 PRI（addr.pri / const.pri），三元值连同分支里的
                // 调用与字符串会被静默丢弃，必须拒绝折叠、退回普通 if/goto 块。
                let mut cur_addr = mf;
                let mut hops = 0;
                let mut merge_head = String::new();
                while hops < 4 {
                    let Some(&i) = pos_of.get(&cur_addr) else { return None };
                    let Some(head) = instrs[i..].iter().find(|x| !alt_only(&x.name)) else { return None };
                    merge_head = head.name.to_string();
                    if merge_head != "jump" {
                        break;
                    }
                    cur_addr = (head.args.first().copied().unwrap_or(0) as u32)
                        / image.header.cell_size.max(1) as u32;
                    hops += 1;
                }
                if consumes_pri(&merge_head) || matches!(merge_head.as_str(), "endproc") {
                    return Some((expr, cur_addr));
                }
                // 汇合块第一条有效指令不消费 PRI（例如 addr.pri / const.pri 直接覆写
                // PRI），续算会把三元表达式连同分支里的调用/字符串一起丢掉，宁可拒绝
                // 折叠，退回普通的 if/goto 块输出。
                return None;
            }
            let pure = matches!(
                ins.name,
                "load.s.pri" | "load.pri" | "const.pri" | "const.alt" | "addr.pri" | "zero.pri"
                    | "load.i" | "lodb.i" | "load.s.alt" | "zero.alt" | "load.alt" | "pop.alt"
                    | "add" | "sub" | "sub.alt" | "smul" | "sdiv" | "sdiv.alt" | "and" | "or"
                    | "xor" | "shl" | "shr" | "sshr" | "not" | "neg" | "invert"
                    | "eq" | "neq" | "sless" | "sleq" | "sgrtr" | "sgeq"
                    | "add.c" | "smul.c" | "shl.c.pri" | "eq.c.pri" | "lidx" | "idxaddr"
                    | "inc.pri" | "dec.pri" | "move.pri" | "move.alt" | "xchg" | "swap.pri"
                    // 比较/乘法等二元表达式会先把左操作数 `push.pri` 再求右操作数
                    // （`load.s.pri -32; push.pri; zero.pri; pop.alt; xchg; sleq`），
                    // 只是表达式求值的一部分，不产生语句，可安全放进纯表达式块。
                    | "push.pri" | "push.alt" | "push.s" | "push.c" | "pop.pri"
                    | "bounds" | "break" | "nop" | "none" | "proc"
                    // 条件表达式里含 native/子程序调用（如 `GetConVarInt(...) == -1 ? ... : ...`）：
                    // step 对它们只把调用表达式写进 PRI、不产生语句，折叠进三元不会丢代码。
                    // 调用带默认参数时，编译器给每个缺省实参生成
                    // `zero.pri; heap 4; stor.i; move.pri; push.pri` 的堆临时槽序列，
                    // 这串指令只把 0 写进 `__heap_N`、不产生语句，必须一并放行，
                    // 否则 `FindSendPropInfo("CTerrorPlayer", "m_bSurvivorGlowEnabled")`
                    // 这类带默认参数调用的分支会整块求值失败，三元被拆成
                    // `if (cond) { goto Lmerge; }` 并丢掉 then 分支。
                    | "sysreq.n" | "call"
                    | "heap" | "heap.save" | "heap.restore" | "stack" | "stor.i"
            );
            if !pure {
                return None;
            }
            let mut stmt = None;
            step(ins, instrs.get(pos + 1), &mut cur, image, method_idx, &mut stmt, &mut note_set, imp);
            if stmt.is_some() {
                return None;
            }
            pos += 1;
        }
        if cur.pri.is_empty() {
            return None;
        }
        let _ = &m;
        Some((cur.pri.clone(), end))
    }
    let single_pri_block = |start: u32| -> Option<(String, u32)> {
        single_pri_rec(instrs, m, method_idx, image, &imp, &pos_of, &block_end, start, 0)
    };
    // 三元折叠的前提：汇合块的第一条有效指令必须消费 PRI。若汇合块直接覆写 PRI
    // （典型 `addr.pri; push.pri; ... LogAction(...)`），把 `cond ? f() : g()` 装进
    // PRI 后会在汇合块被静默覆盖，两个分支的调用与字符串常量全部消失。
    // 这类 `if (cond) { f(); } else { g(); }` 必须保留普通分支输出。
    let merge_consumes_pri = |mut addr: u32| -> bool {
        let cell = image.header.cell_size.max(1) as u32;
        for _ in 0..4 {
            let Some(&i) = pos_of.get(&addr) else { return false };
            if i == 0 {
                return false;
            }
            let Some(head) = instrs[i..].iter().find(|x| !alt_only(&x.name)) else { return false };
            if head.name == "jump" {
                addr = (head.args.first().copied().unwrap_or(0) as u32) / cell;
                continue;
            }
            return consumes_pri(&head.name);
        }
        false
    };
    // 折叠三元后，两个值块的标签不再输出；若函数里还有别的分支从表达式区间
    // 之外跳进值块，那个标签就不能吞掉（否则出现悬空 goto / 丢块）。
    // 表达式内部（条件跳转自身与嵌套短路分支）对值块的引用会随折叠一起消失，
    // 不算外部引用。区间 [span_start, merge) 内除当前条件跳转以外的跳转都属于嵌套。
    // 预先按跳转目标建索引，避免每做一次三元折叠都全方法扫描一遍指令
    // （大插件里单方法上万条指令时原来会退化成 O(n²)、耗时数分钟）。
    let cell = image.header.cell_size.max(1) as u32;
    let mut jumps_to: std::collections::BTreeMap<u32, Vec<u32>> = std::collections::BTreeMap::new();
    for x in instrs {
        if is_jump(&x.name) {
            let t = (x.args.first().copied().unwrap_or(0) as u32) / cell;
            jumps_to.entry(t).or_default().push(x.addr);
        }
    }
    let has_external_ref = |target_addr: u32, branch_addr: u32, span_start: u32, merge: u32| -> bool {
        jumps_to.get(&target_addr).map_or(false, |srcs| {
            srcs.iter().any(|&a| a != branch_addr && !(a >= span_start && a < merge))
        })
    };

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
        let mut ended = false;
        while pos < instrs.len() && instrs[pos].addr < end {
            let ins = &instrs[pos];
            let _next_name = instrs.get(pos + 1).map(|x| x.name).unwrap_or("");
            let mut stmt = None;
            // 跳转/switch/casetbl 由本循环专门处理（branch_cond / switch_targets），
            // 不需要再丢给 step 产生「未建模指令」噪声；casetbl 本身是跳转表数据。
            if !is_jump(&ins.name) && !matches!(ins.name, "switch" | "casetbl") {
                step(ins, instrs.get(pos + 1), &mut cur, image, method_idx, &mut stmt, &mut note_set, &imp);
            }
            // 声明存储：`… push.pri; break` 把刚算好的表达式存进栈帧局部槽。
            // 普通 push 只是压参数/中间值，只有命中 `.dbg.locals` 的 start_pc
            // （也就是紧接下一条指令是 break 的那条）才是变量声明。
            if let Some(vname) = decl_map.get(&ins.addr) {
                if ins.name == "genarray" || ins.name == "genarray.z" {
                    // 动态数组声明：值在 step() 里已经算成 `new /*array*/[...]` 留在 PRI
                    let val = cur.value_of(&cur.pri);
                    if !val.is_empty() {
                        stmt = Some(format!("{} = {};", vname, val));
                    }
                } else if ins.name == "push.alt" {
                    // 局部数组：`heap N; push.alt; initarray.alt data,…; break`
                    // 初值要等 initarray 才算得出来，先记下名字，到 initarray 处落语句。
                    // 这个 push 就是局部槽占位（槽 -4 等），弹掉以保持表达式栈平衡。
                    cur.pop();
                    cur.pending_decl = Some(vname.clone());
                } else if ins.name == "push.c" {
                    // `int x;` / `int a = 1;` 走 `push.c N; break`
                    cur.pending_argc = None;
                    let v = ins.args.first().copied().unwrap_or(0);
                    cur.pop();
                    stmt = Some(format!("{} = {};", vname, lit(v, image)));
                } else if ins.name.starts_with("push") {
                    let val = cur.pop();
                    let val = cur.value_of(&val);
                    if !val.is_empty() && !val.contains("/*undef*/") {
                        stmt = Some(format!("{} = {};", vname, val));
                    }
                }
            }
            // initarray 之后把挂起的数组声明落成语句
            if ins.name.starts_with("initarray") {
                if let Some(vname) = cur.pending_decl.take() {
                    if let Some(id) = heap_id_of(&cur.alt) {
                        if let Some(repr) = cur.heap_vals.get(&id).cloned() {
                            if !repr.is_empty() {
                                out.push(OutLine::stmt(format!("{vname} = {repr};")));
                            }
                        }
                    }
                }
            }
            if let Some(s) = stmt {
                out.push(OutLine::stmt(pad_array_init(s, &local_array_types)));
            } else if cur.pri_call && is_call_expr(&cur.pri) {
                // 调用结果没有被下一条指令消费（典型 void native / 子程序调用），
                // 必须在这里落成语句，否则整条调用消失；条件/算术表达式不在此列。
                // 注意用方法结束地址而不是块结束地址：块自然落空时，
                // 紧随块末的指令（下一基本块的头一条）才是真正消费 PRI 的指令。
                // 若按块尾截断，`GetAdminFlag(...); L3286: zero.alt; eq; jzer`
                // 这种跨块序列会被误判为「返回值没人要」，调用提前清空 → `/*undef*/`。
                // 条件跳转本身消费 PRI（jzer/jnz 直接用它做判断），不能把
                // 上一次调用的结果再当成「无人消费」打印成独立语句并清空，
                // 否则紧接着的 branch_cond 只会得到 `/*cond*/`。
                let next_consumes = is_jump(&ins.name) || pri_consumed_after(instrs, pos, m.end);
                if !next_consumes {
                    out.push(OutLine::new(format!("{};", cur.pri)));
                    cur.pri.clear();
                    cur.pri_call = false;
                }
            }
            if ins.name == "switch" {
                // `switch` 依据 PRI 匹配 casetbl：命中 case 跳目标地址，否则跳 default。
                // 输出成完整的 `switch (expr) { case …: goto Lx; default: goto Ly; }`，
                // 并把每个目标块排进遍历队列与标签集合，保证分支代码不丢。
                let cell = image.header.cell_size.max(1) as u32;
                let table_addr = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
                let (def, cases) = switch_targets(instrs, table_addr, cell);
                let expr = cur.value_of(&cur.pri);
                // `/*pri*/` 会让 spcomp 直接报 E029；回退成合法常量表达式，
                // 并在注释里标记需要人工核对 switch 表达式。
                let expr = if expr.is_empty() || expr.contains("/*undef*/") {
                    out.push(OutLine::new("// switch 表达式缺失，暂以 0 占位".into()));
                    "0".to_string()
                } else {
                    expr
                };
                out.push(OutLine::new(format!("switch ({expr}) {{")));
                for (val, t) in &cases {
                    out.push(OutLine::new(format!("    case {}: goto {};", case_label(*val), label(*t))));
                    target_addrs.insert(*t);
                    states.entry(*t).or_insert_with(|| cur.clone());
                    queue.push_back(*t);
                }
                if let Some(t) = def {
                    out.push(OutLine::new(format!("    default: goto {};", label(t))));
                    target_addrs.insert(t);
                    states.entry(t).or_insert_with(|| cur.clone());
                    queue.push_back(t);
                }
                out.push(OutLine::new("}".into()));
                ended = true;
                break;
            }
            if is_jump(&ins.name) {
                let cell = image.header.cell_size.max(1) as u32;
                let target = (ins.args.first().copied().unwrap_or(0) as u32) / cell;
                if ins.name == "jump" {
                    if target >= m.start && target < m.end {
                        out.push(OutLine::new(format!("goto {};", label(target))));
                        target_addrs.insert(target);
                        states.entry(target).or_insert_with(|| cur.clone());
                        queue.push_back(target);
                    } else {
                        out.push(OutLine::new("/* 跳转到方法外 */".into()));
                    }
                    ended = true;
                    break;
                }
                let mut cond = branch_cond(ins, &cur, image);
                // `x = f(); if (x)` 编成 `sysreq; pop.alt; stor.i; jnz`。
                // stor.i 保留 PRI 后，条件里读到的还是 f() 这个调用表达式；
                // 若上一行语句正是把它赋给了某个左值，就改引用左值，
                // 否则有副作用的调用会被打印两遍。
                if let Some(prev) = out.last() {
                    if !prev.rhs.is_empty() && cond.contains(&prev.rhs) {
                        let lhs = prev.text.strip_suffix(';').and_then(|t| t.split_once(" = ")).map(|(l, _)| l.trim());
                        if let Some(lhs) = lhs {
                            cond = cond.replace(&prev.rhs, lhs);
                        }
                    }
                }
                // 三元表达式：`cond ? A : B` 编译成
                //   <cond>; jzer Lelse; <A 装 PRI>; jump Lmerge; Lelse: <B 装 PRI>; Lmerge: …
                // 两个值块各自只装一个纯值、且汇合到同一地址时，合成一个三元表达式，
                // 并把合并后的 PRI 状态交给汇合块。不这样做的话，先遍历到的分支状态
                // 会占住汇合点，另一个分支的值整段丢失（`Kick wrong password` 就是这样丢的）。
                let next_addr = ins.addr + ins.cells as u32;
                // `branch_cond` 返回的是「跳转成立」时的条件：对 jnz 跳转目标即 then 块，
                // 对 jzer 跳转目标是 else 块（条件取反才是 then 的条件）。
                let jnz_like = ins.name == "jnz";
                let (then_addr, else_addr, cond_true) = if jnz_like {
                    (target, next_addr, cond.clone())
                } else {
                    (next_addr, target, invert_cond(&cond))
                };
                if then_addr >= m.start && then_addr < m.end
                    && else_addr >= m.start && else_addr < m.end
                    && then_addr != else_addr
                {
                    if let (Some((vf, mf)), Some((vt, mt))) = (single_pri_block(then_addr), single_pri_block(else_addr)) {
                        let span_start = then_addr.min(else_addr);
                        if mf == mt && mf >= m.start && mf < m.end && mf != else_addr
                            && merge_consumes_pri(mf)
                            && !has_external_ref(else_addr, ins.addr, span_start, mf)
                            && !has_external_ref(then_addr, ins.addr, span_start, mf)
                        {
                            let expr = format!("({cond_true} ? {vf} : {vt})");
                            let mut merged = cur.clone();
                            merged.pri = expr;
                            merged.pri_call = false;
                            merged.pending_decl = None;
                            states.entry(mf).or_insert(merged.clone());
                            queue.push_back(mf);
                            ended = true;
                            break;
                        }
                    }
                }
                out.push(OutLine { text: format!("if ({cond}) goto {};", label(target)), is_label: false, rhs: String::new() });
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
                ended = true;
                break;
            }
            if ins.name == "retn" || ins.name == "halt" {
                ended = true;
                break;
            }
            pos += 1;
        }
        // 块自然落空（没有 jump/retn 结束）：把当前状态传给下一个基本块。
        // 典型是三元表达式 `cond ? a() : b()` 的两条分支在汇合点合流——
        // 之前汇合块拿的是空状态，push.pri 时 PRI 为空就成了 `/*?*/`。
        if !ended {
            let next = end;
            if next >= m.start && next < m.end && next != addr {
                let better = match states.get(&next) {
                    None => true,
                    Some(old) => old.pri.is_empty() && !cur.pri.is_empty(),
                };
                if better {
                    states.insert(next, cur.clone());
                    queue.push_back(next);
                }
            }
        }
        stmts_by_block.insert(addr, out);
    }

    // 所有基本块按地址升序展开，目标块必带标签，绝不因「块内无语句」而丢代码
    let mut flat: Vec<OutLine> = Vec::new();
    for &addr in &leader_list {
        if target_addrs.contains(&addr) {
            flat.push(OutLine { text: format!("{}:", label(addr)), is_label: true, rhs: String::new() });
        }
        if let Some(block) = stmts_by_block.get(&addr) {
            flat.extend(block.iter().cloned());
        }
    }
    let flat = lower_goto(fold_branches(flat));

    for n in note_set {
        if notes.len() < 6 {
            notes.push(n);
        }
    }

    // 按引用传参的参数槽：lref/sref 只在正数栈槽（+12 起）上工作
    let mut byref_offsets = BTreeSet::new();
    for ins in instrs {
        if matches!(ins.name, "lref.s.pri" | "lref.s.alt" | "sref.s.pri" | "sref.s.alt") {
            if let Some(&a0) = ins.args.first() {
                if a0 > 0 {
                    byref_offsets.insert(a0);
                }
            }
        }
    }
    let mut out = emit_header(m, image, &imp, &byref_offsets);
    for l in flat {
        out.push_str(&format!("    {}\n", l.text));
    }
    out.push_str("}\n");
    out
}

pub fn decompile(image: &SmxImage, dis: &DisasmResult) -> DecompileResult {
    let mut res = DecompileResult::default();
    let by_addr: BTreeMap<u32, usize> = dis.instrs.iter().enumerate().map(|(i, x)| (x.addr, i)).collect();

    let incs = infer_includes(&image.natives);
    let native_names: BTreeSet<&str> = image.natives.iter().map(|s| s.as_str()).collect();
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
        // `__ext_*_SetNTVOptional` / `__pl_*_SetNTVOptional` 是 spcomp 为
        // 每个#include 的扩展自动生成的引导函数，不属于插件源码；它们内部调用
        // `MarkNativeAsOptional(<裸 native 编号>)`，既与标准头文件重复定义，
        // 又不是合法 SourcePawn 实参。导出完整 .sp 时略过，单函数视图保留。
        let is_extension_bootstrap = (m.name.starts_with("__ext_") || m.name.starts_with("__pl_"))
            && m.name.ends_with("_SetNTVOptional");
        // `operator*(float,float)` 这类浮点运算符重载是编译期辅助函数，调用点
        // 已由 operator_overload 折成中缀表达式；把声明照抄出来会形成非法函数名
        // （E001 / E437）。
        let is_operator_helper = m.name.starts_with("operator");
        res.by_method.insert(m.start, code.clone());
        res.notes_by_method.insert(m.start, notes);
        // spcomp 会把被调用的 stock 函数整段编进 .smx；再次输出同名函数体会与
        // #include 的 stock 定义重复（E021）。完整 .sp 里把它转成注释保留字符串
        // 与代码线索，调用点仍由头文件中的 stock 实现解析；单函数视图保持原样。
        let emitted_name = safe_method_name(&m.name, m.start);
        // 只有「确实来自已 #include 头文件的 stock」或「与 native 重名的旧式 wrapper」
        // 才转注释；第三方 stock（inc_all 有但生成的 .sp 未 include）必须保留函数体，
        // 否则调用点会报 E017。
        let is_header_stock = (STOCK_FUNCTIONS.contains(&emitted_name.as_str())
            && STOCK_OWNERS.iter().any(|(fn_name, inc)| {
                *fn_name == emitted_name && incs.iter().any(|i| i == inc)
            }))
            || native_names.contains(&emitted_name.as_str())
            || native_names
                .iter()
                .any(|n| n.rsplit_once('.').map_or(false, |(_, tail)| tail == emitted_name));
        if !is_extension_bootstrap && !is_operator_helper {
            if is_header_stock {
                for line in code.lines() {
                    res.full.push_str("// ");
                    res.full.push_str(line);
                    res.full.push('\n');
                }
            } else {
                res.full.push_str(&code);
            }
            res.full.push('\n');
        }
    }
    res
}
