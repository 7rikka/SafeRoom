//! 只读 SMX（SourceMod / SourcePawn 插件二进制）解析、反汇编与近似反编译。
//!
//! 格式依据 AlliedModders `sourcepawn/include/smx/` 官方头文件：
//! - `smx-headers.h`：容器头、段表、`.code` / `.data` 头、版本常量
//! - `smx-v1-opcodes.h` / `smx-v2-opcodes.h`：两代指令集
//! - `smx-legacy-debuginfo.h` / `smx-typeinfo.h`：调试与 RTTI 表
//!
//! 版本是三维的：容器 `version`（0x0101/0x0102/…/0x0200）、字节码 `codeversion`
//! （9~14 + features 位）、以及实际存在的段（v1 旧调试表 vs RTTI 调试表）。
//! 这里按「实际段 + codeversion」分派，不硬套单一版本号。

mod decompile;
mod includes;
mod disasm;
mod opcodes;
mod parser;

use serde::Serialize;

pub use parser::{analyze, SmxImage};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmxSection {
    pub name: String,
    pub data_offset: u32,
    pub size: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmxHeader {
    pub magic: String,
    pub version: u16,
    pub version_label: String,
    pub compression: u8,
    pub disk_size: u32,
    pub image_size: u32,
    pub stringtab: u32,
    pub dataoffs: u32,
    pub code_version: u8,
    pub code_features: u32,
    pub cell_size: u8,
    pub code_flags: u16,
    pub main: u32,
    pub bytecode_cells: usize,
    pub is_v2_code: bool,
    pub has_rtti: bool,
    pub has_legacy_debug: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmxPublic {
    pub name: String,
    pub address: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmxVar {
    pub name: String,
    pub address: i32,
    pub vclass: u8,
    pub vclass_label: String,
    pub type_id: u32,
    /// `.dbg.locals` 里的作用域可见区间（pc 范围，单位 cell 指令地址）。
    /// 同一个栈槽会被不同作用域复用（`for (int i …)` 的 i 与循环后的 z 都在 -12），
    /// 必须按 pc 选名字，否则还原出的变量名会张冠李戴。
    pub start_pc: u32,
    pub end_pc: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmxMethod {
    pub index: usize,
    pub name: String,
    pub public_name: Option<String>,
    pub start: u32,
    pub end: u32,
    pub signature_offset: u32,
    pub return_type: String,
    pub param_count: u8,
    pub is_public: bool,
    pub start_line: Option<u32>,
    pub locals: Vec<SmxVar>,
    /// 反汇编行（带源码行号与符号注释）
    pub disassembly: String,
    /// 近似 SourcePawn 伪源码
    pub pseudo_code: String,
    /// 还原时的提示（例如不可达/不支持的指令）
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmxStats {
    pub sections: usize,
    pub publics: usize,
    pub natives: usize,
    pub pubvars: usize,
    pub methods: usize,
    pub strings: usize,
    pub source_lines: usize,
    pub instructions: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmxAnalysis {
    pub file_name: String,
    pub size: u64,
    pub header: SmxHeader,
    pub sections: Vec<SmxSection>,
    pub source_files: Vec<String>,
    /// 插件标题 / 作者 / 版本 / 说明（从 .data 的 myinfo 字符串与名称表提取）
    pub plugin_info: Vec<(String, String)>,
    /// .data 段里提取出的可读字符串（用于还原字符串常量）
    pub strings: Vec<SmxDataString>,
    pub publics: Vec<SmxPublic>,
    pub natives: Vec<String>,
    pub pubvars: Vec<SmxPublic>,
    pub tags: Vec<(u32, String)>,
    pub globals: Vec<SmxVar>,
    pub enums: Vec<String>,
    pub classdefs: Vec<String>,
    pub methods: Vec<SmxMethod>,
    /// 整份字节码的完整反汇编（用于全局搜索）
    pub full_disassembly: String,
    /// 整份插件的近似 .sp 伪源码（可直接导出）
    pub pseudo_source: String,
    pub stats: SmxStats,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmxDataString {
    pub address: u32,
    pub value: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 本机真实样本回归：容器头、段表、zlib 解压、函数表与反汇编都要能跑通。
    #[test]
    fn parse_real_plugins() {
        let samples = [
            "D:/Downloads/l4d2_survivorai_trigger_v3.0.smx",
            "D:/Downloads/left4dhooks/sourcemod/plugins/left4dhooks.smx",
        ];
        for path in samples {
            let Ok(bytes) = std::fs::read(path) else { continue };
            let a = analyze(&bytes, path).expect("解析失败");
            assert_eq!(a.header.version, 0x0102);
            assert!(a.header.compression <= 1);
            assert!(!a.methods.is_empty(), "{path} 没有函数");
            assert!(!a.natives.is_empty(), "{path} 没有 natives");
            assert!(!a.full_disassembly.is_empty(), "{path} 反汇编为空");
            assert!(!a.pseudo_source.is_empty(), "{path} 伪源码为空");
            assert!(a.pseudo_source.contains("#pragma semicolon 1"), "{path} 缺少文件头");
            assert!(a.pseudo_source.contains("#include <sourcemod>"), "{path} 缺少 sourcemod include");
            if !a.plugin_info.is_empty() {
                assert!(a.pseudo_source.contains("public Plugin myinfo = {"), "{path} 缺少 myinfo");
            }
            assert!(a.stats.instructions > 0);
        }
    }

    /// 语料库批量回归：`SMX_CORPUS=D:/smx-corpus cargo test --lib smx::tests::corpus_batch -- --ignored --nocapture`
    /// 读取 `<corpus>/work/smx/*.smx`，逐个反编译，写 `<corpus>/work/analysis/<stem>.sp`。
    #[test]
    #[ignore]
    fn corpus_batch() {
        let root = std::env::var("SMX_CORPUS").unwrap_or_else(|_| "D:/smx-corpus".to_string());
        let smx_dir = std::path::PathBuf::from(&root).join("work").join("smx");
        let out_dir = std::path::PathBuf::from(&root).join("work").join("analysis");
        let Ok(rd) = std::fs::read_dir(&smx_dir) else {
            eprintln!("跳过：找不到语料目录 {}", smx_dir.display());
            return;
        };
        let _ = std::fs::create_dir_all(&out_dir);
        let mut files: Vec<std::path::PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()).map_or(false, |s| s.eq_ignore_ascii_case("smx")))
            .collect();
        files.sort();
        if files.is_empty() {
            eprintln!("跳过：{} 下没有 .smx", smx_dir.display());
            return;
        }
        let (mut ok, mut fail, mut bytes_out) = (0usize, 0usize, 0usize);
        for path in &files {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("unknown").to_string();
            let label = path.to_string_lossy().into_owned();
            let Ok(bytes) = std::fs::read(path) else { fail += 1; continue };
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                analyze(&bytes, &label)
            }));
            match outcome {
                Ok(Ok(a)) => {
                    let _ = std::fs::write(out_dir.join(format!("{stem}.sp")), &a.pseudo_source);
                    let meta = serde_json::json!({
                        "file": label,
                        "ok": true,
                        "methods": a.methods.iter().map(|m| serde_json::json!({
                            "name": m.name,
                            "publicName": m.public_name,
                            "isPublic": m.is_public,
                            "start": m.start,
                            "end": m.end,
                            "paramCount": m.param_count,
                            "returnType": m.return_type,
                            "locals": m.locals.iter().map(|v| serde_json::json!({
                                "name": v.name, "address": v.address,
                                "vclass": v.vclass_label, "type": v.type_id,
                            })).collect::<Vec<_>>(),
                            "notes": m.notes,
                            "disasm": m.disassembly,
                            "pseudo": m.pseudo_code,
                        })).collect::<Vec<_>>(),
                    });
                    let _ = std::fs::write(
                        out_dir.join(format!("{stem}.json")),
                        serde_json::to_string(&meta).unwrap_or_default(),
                    );
                    bytes_out += a.pseudo_source.len();
                    ok += 1;
                }
                _ => fail += 1,
            }
        }
        println!("SmxBatch: 成功 {ok} / {}，失败 {fail}，伪源码总字节 {bytes_out}", files.len());
        assert_eq!(fail, 0, "有样本反编译失败");
    }

    /// 单文件调试：`SMX_ONE=<path> cargo test --lib smx::tests::decompile_one -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn decompile_one() {
        let Ok(path) = std::env::var("SMX_ONE") else {
            eprintln!("未设置 SMX_ONE");
            return;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            eprintln!("读取失败 {path}");
            return;
        };
        match analyze(&bytes, &path) {
            Ok(a) => println!("{}\n{}", a.pseudo_source, a.full_disassembly),
            Err(e) => eprintln!("解析失败: {e}"),
        }
    }

    #[test]
    fn reject_invalid_magic() {
        assert!(analyze(b"not an smx", "bad.smx").is_err());
    }
}
