//! 软链接子程序（SafeRoomLink）。
//!
//! 为什么单独开一个可执行文件：Windows 建符号链接要「创建符号链接」权限，
//! 主程序有时得提权才能建；把这件小事隔离出来，主程序就不必整体提权。
//!
//! 安全上把它当成「只会建软链接的一根管子」来防：
//!   1. **不接命令行参数**，唯一输入是 stdin 上的一段 JSON——参数列表会出现在
//!      进程列表和系统日志里，也容易被别的程序拼出来调用；
//!   2. **只认一个 op**（`symlink`），其它任何取值直接拒绝退出，不做「删文件」
//!      「改权限」「执行命令」之类的扩展——这正是防滥用的关键；
//!   3. 目标目录（`addons`）由主程序指定，每个 `dst` 规范化后必须**正好**落在
//!      它的下一层，且文件名不能再带路径分隔符；`..`、绝对路径、子目录一律拒绝；
//!   4. 数量封顶，先全部校验再动手，校验不过则一个都不建（避免半成品）。
//!
//! 输出：每建好一个就往 stdout 打一行 JSON（`{"type":"ok","done":1,"total":N}`），
//! 主程序据此把进度显示到界面上。批量时某一条建失败不影响其余 —— 失败的那条打
//! `{"type":"item-error","index":i,"message":...}`，最后再打一行汇总
//! `{"type":"done","done":S,"total":N,"failed":F}`。
//! 退出码：0 全部成功，2 请求非法，3 有条目失败（其余已建好）。
//!
//! 请求本身**一次可以带一整批**（`items` 数组）：主程序装一整份清单时只启动
//! 一次子进程，而不是每个文件启动一次。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_ITEMS: usize = 4000;
const VERSION: u32 = 1;

#[derive(serde::Deserialize)]
struct Request {
    version: u32,
    op: String,
    /// 允许落地的目录（主程序里的 addons 目录，已规范化）
    addons: String,
    items: Vec<Item>,
}

#[derive(serde::Deserialize)]
struct Item {
    src: String,
    dst: String,
}

fn main() {
    let mut raw = String::new();
    if std::io::stdin().read_to_string(&mut raw).is_err() {
        fail(2, "读不到请求内容");
    }
    let request: Request = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(err) => fail(2, &format!("请求不是合法的 JSON：{err}")),
    };

    // 唯一的白名单入口：认不出的一律拒绝
    if request.version != VERSION {
        fail(2, &format!("不支持的协议版本 {}", request.version));
    }
    if request.op != "symlink" {
        fail(2, &format!("拒绝执行：只允许 symlink，收到 {}", request.op));
    }
    if request.items.is_empty() {
        fail(2, "没有要创建的条目");
    }
    if request.items.len() > MAX_ITEMS {
        fail(2, &format!("一次最多 {} 条", MAX_ITEMS));
    }

    let addons = canonical_dir(&request.addons).unwrap_or_else(|err| fail(2, &err));

    // 先整体校验，任何一条不合法就一个都不建
    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(request.items.len());
    for item in &request.items {
        match check(&addons, item) {
            Ok(pair) => pairs.push(pair),
            Err(err) => fail(2, &err),
        }
    }

    let total = pairs.len();
    let mut failed: Vec<(usize, String)> = Vec::new();
    for (index, (src, dst)) in pairs.iter().enumerate() {
        match link(src, dst) {
            Ok(()) => {
                let line = serde_json::json!({ "type": "ok", "done": index + 1, "total": total });
                println!("{line}");
                let _ = std::io::stdout().flush();
            }
            Err(err) => {
                // 一条失败不该让整批白干：记下来，剩下的继续建
                let message = format!("{} → {} 失败：{err}", src.display(), dst.display());
                let line = serde_json::json!({
                    "type": "item-error",
                    "index": index,
                    "message": message,
                });
                println!("{line}");
                let _ = std::io::stdout().flush();
                failed.push((index, message));
            }
        }
    }

    // 汇总：主程序据此知道哪些成功了、哪些要自己回退复制
    let done = total - failed.len();
    let summary = serde_json::json!({
        "type": "done",
        "done": done,
        "total": total,
        "failed": failed.len(),
    });
    println!("{summary}");
    let _ = std::io::stdout().flush();

    if !failed.is_empty() {
        let _ = std::io::stderr().write_all(
            format!("{} 条链接失败", failed.len()).as_bytes(),
        );
        std::process::exit(3);
    }
}

/// 校验一条请求，返回（源文件, 目标路径）的绝对路径。
fn check(addons: &Path, item: &Item) -> Result<(PathBuf, PathBuf), String> {
    let src = PathBuf::from(&item.src);
    if !src.is_absolute() {
        return Err(format!("源路径必须是绝对路径：{}", item.src));
    }
    let src = src
        .canonicalize()
        .map_err(|err| format!("源文件不可用（{}）：{err}", item.src))?;
    if !src.is_file() {
        return Err(format!("源不是文件：{}", src.display()));
    }

    let dst = PathBuf::from(&item.dst);
    if !dst.is_absolute() {
        return Err(format!("目标路径必须是绝对路径：{}", item.dst));
    }
    // 文件名单独取出来校验：任何分隔符 / `..` 都不许出现在这里
    let name = dst
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("目标没有合法文件名：{}", item.dst))?;
    if name.contains('\\') || name.contains('/') || name == "." || name == ".." {
        return Err(format!("目标文件名不合法：{name}"));
    }

    let parent = dst
        .parent()
        .ok_or_else(|| format!("目标没有父目录：{}", item.dst))?
        .canonicalize()
        .map_err(|err| format!("目标目录不可用：{err}"))?;
    if parent != addons {
        return Err(format!(
            "拒绝越界写入：{} 不在允许的目录 {} 里",
            dst.display(),
            addons.display()
        ));
    }

    let dst = parent.join(name);
    if dst.symlink_metadata().is_ok() {
        return Err(format!("目标已存在，不覆盖：{}", dst.display()));
    }
    Ok((src, dst))
}

fn link(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(src, dst)
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(src, dst)
    }
}

fn canonical_dir(raw: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return Err(format!("目录必须是绝对路径：{raw}"));
    }
    let path = path
        .canonicalize()
        .map_err(|err| format!("目录不可用（{raw}）：{err}"))?;
    if !path.is_dir() {
        return Err(format!("不是目录：{}", path.display()));
    }
    Ok(path)
}

fn fail(code: i32, message: &str) -> ! {
    let line = serde_json::json!({ "type": "error", "message": message });
    println!("{line}");
    let _ = std::io::stderr().write_all(message.as_bytes());
    std::process::exit(code);
}
