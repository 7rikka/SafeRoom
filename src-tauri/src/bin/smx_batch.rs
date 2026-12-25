//! SMX 批量离线反编译（开发与回归用，不打包进安装包）。
//!
//! 用法：
//!   SmxBatch <输入目录或单个 .smx> <输出目录> [并发数]
//!
//! 对每个 `.smx` 调用 `smx::analyze`，在输出目录写：
//! - `<stem>.json`：解析结果的核心字段（header/stats/methods/strings/globals/natives/pluginInfo）
//! - `<stem>.sp`：反编译生成的伪源码
//! - 汇总 `summary.json`：每个样本的成功/失败与统计
//!
//! 设计目的：语料库批量验证时绕开 GUI 与 CDP，纯 Rust 侧直接跑，
//! 便于「编译 → 反编译 → 对比 → 改代码」的快速迭代。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p
            .extension()
            .and_then(|s| s.to_str())
            .map_or(false, |s| s.eq_ignore_ascii_case("smx"))
        {
            out.push(p);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("用法: SmxBatch <输入目录或.smx> <输出目录> [并发数]");
        std::process::exit(2);
    }
    let input = PathBuf::from(&args[0]);
    let out_dir = PathBuf::from(&args[1]);
    let workers: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get().min(8))
                .unwrap_or(4)
        });
    let _ = std::fs::create_dir_all(&out_dir);

    let mut files = Vec::new();
    if input.is_dir() {
        collect(&input, &mut files);
    } else if input.is_file() {
        files.push(input.clone());
    }
    files.sort();
    println!("待处理 {} 个 .smx，并发 {}", files.len(), workers);

    let queue = Arc::new(std::sync::Mutex::new(files));
    let done = Arc::new(AtomicUsize::new(0));
    let results = Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    let out_dir = Arc::new(out_dir);

    std::thread::scope(|s| {
        for _ in 0..workers.max(1) {
            let queue = queue.clone();
            let done = done.clone();
            let results = results.clone();
            let out_dir = out_dir.clone();
            s.spawn(move || loop {
                let path = { queue.lock().unwrap().pop() };
                let Some(path) = path else { break };
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("unknown")
                    .to_string();
                let label = path.to_string_lossy().into_owned();
                let bytes = match std::fs::read(&path) {
                    Ok(b) => b,
                    Err(e) => {
                        results.lock().unwrap().push(serde_json::json!({
                            "file": label, "ok": false, "error": format!("读取失败: {e}")
                        }));
                        continue;
                    }
                };
                // 单个样本 panic 不能拖垮整批：捕获后记录为失败（语料库回归需要看到全貌）
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    saferoom_lib::smx::analyze(&bytes, &label)
                }));
                let analysis = match outcome {
                    Ok(r) => r,
                    Err(_) => Err("panic".to_string()),
                };
                match analysis {
                    Ok(a) => {
                        let _ = std::fs::write(out_dir.join(format!("{stem}.sp")), &a.pseudo_source);
                        let meta = serde_json::json!({
                            "file": label,
                            "ok": true,
                            "header": a.header,
                            "stats": a.stats,
                            "pluginInfo": a.plugin_info,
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
                            "publics": a.publics,
                            "natives": a.natives,
                            "pubvars": a.pubvars,
                            "globals": a.globals,
                            "strings": a.strings,
                            "sourceFiles": a.source_files,
                            "enums": a.enums,
                            "classdefs": a.classdefs,
                            "pseudoLen": a.pseudo_source.len(),
                        });
                        let _ = std::fs::write(
                            out_dir.join(format!("{stem}.json")),
                            serde_json::to_string(&meta).unwrap_or_default(),
                        );
                        results.lock().unwrap().push(serde_json::json!({
                            "file": label, "ok": true, "stem": stem,
                            "methods": a.stats.methods,
                            "instructions": a.stats.instructions,
                            "pseudoLen": a.pseudo_source.len(),
                            "pluginInfo": !a.plugin_info.is_empty(),
                        }));
                    }
                    Err(e) => {
                        results.lock().unwrap().push(serde_json::json!({
                            "file": label, "ok": false, "error": e
                        }));
                    }
                }
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                if n % 20 == 0 {
                    println!("进度 {n}");
                }
            });
        }
    });

    let results = results.lock().unwrap();
    let ok = results.iter().filter(|r| r["ok"] == true).count();
    let _ = std::fs::write(
        out_dir.join("summary.json"),
        serde_json::to_string_pretty(&*results).unwrap_or_default(),
    );
    println!("完成：成功 {ok} / {}", results.len());
}
