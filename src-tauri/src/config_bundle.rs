//! 配置备份包：把配置目录里的几份 JSON 打成一个 zip，或者反过来从 zip 里还原。
//!
//! 只认 [`ENTRIES`] 里那六份文件——导入的是外部 zip，不能让它决定往磁盘哪儿写。
//! 打出来的是普通 zip（deflate），用系统自带的解压工具也能直接看。

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use serde::Serialize;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{AppError, AppResult};

/// 单份文件的上限：这些 JSON 最多几 MB，超了基本就是拿压缩包当搬运工，直接拒绝。
const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;

/// 白名单：文件名、标题、说明。顺序就是界面上列出来的顺序。
pub const ENTRIES: &[(&str, &str, &str)] = &[
    (
        "settings.json",
        "设置",
        "外观与皮肤、字号、库列表、代理、下载参数、启动参数——换机器时最要紧的就是这一份",
    ),
    (
        "downloads.json",
        "下载记录",
        "排队中和已完成的工坊任务。恢复后不用重新订阅一遍，历史也还在",
    ),
    (
        "favorites.json",
        "工坊收藏",
        "收藏时抄下的标题、封面与订阅数快照，和库无关。换机器不带上就得重新翻工坊",
    ),
    (
        "author-cache.json",
        "作者昵称缓存",
        "作者 SteamID64 → 昵称。丢了也能用，只是要重新去工坊网页抓一遍",
    ),
    (
        "cdn-ips.json",
        "CDN 优选 IP",
        "上次测速挑出来的下载节点。丢了会在下次下载前重新测速",
    ),
    (
        "netstat.json",
        "流量统计",
        "按日累计的下载流量。纯记录，不影响任何功能",
    ),
];

fn known(name: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    ENTRIES.iter().find(|(file, _, _)| *file == name)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleFile {
    pub name: String,
    pub title: String,
    pub note: String,
    /// 本地是否存在（不存在也给出来，让人知道「这项没东西可导」）
    pub exists: bool,
    pub size: u64,
    pub mtime: u64,
}

fn describe(dir: &Path, name: &str, title: &str, note: &str) -> BundleFile {
    let meta = std::fs::metadata(dir.join(name)).ok();
    BundleFile {
        name: name.to_string(),
        title: title.to_string(),
        note: note.to_string(),
        exists: meta.is_some(),
        size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
        mtime: meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
    }
}

/// 列出可导出的六份文件（本地现状）。
pub fn list(dir: &Path) -> Vec<BundleFile> {
    ENTRIES
        .iter()
        .map(|(name, title, note)| describe(dir, name, title, note))
        .collect()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub path: String,
    pub count: usize,
    pub bytes: u64,
    /// 勾了但本地没有的（界面上会提示「没有可导出的内容」）
    pub missing: Vec<String>,
}

/// 把选中的几份文件打成 zip。
pub fn export(dir: &Path, items: &[String], dest: &Path) -> AppResult<ExportReport> {
    if items.is_empty() {
        return Err(AppError::other("至少选一项要导出的内容"));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let file = File::create(dest)?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);

    let mut count = 0usize;
    let mut missing = Vec::new();
    for name in items {
        let Some(_) = known(name) else { continue };
        let source = dir.join(name);
        if !source.is_file() {
            missing.push(name.clone());
            continue;
        }
        let mut input = File::open(&source)?;
        zip.start_file(name.as_str(), options)
            .map_err(|e| AppError::other(format!("写入压缩包失败: {e}")))?;
        std::io::copy(&mut input, &mut zip)?;
        count += 1;
    }

    zip.finish()
        .map_err(|e| AppError::other(format!("压缩包收尾失败: {e}")))?;

    if count == 0 {
        // 一个都没写进去就别留个空壳让人以为成功了
        let _ = std::fs::remove_file(dest);
        return Err(AppError::other("选中的内容在本机都还没有，没什么可导出的"));
    }

    Ok(ExportReport {
        path: dest.display().to_string(),
        count,
        bytes: std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0),
        missing,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectReport {
    pub path: String,
    /// 包里认得的条目
    pub entries: Vec<BundleFile>,
    /// 包里认不得的条目（多半是用户自己塞进去的，导入时忽略）
    pub others: Vec<String>,
}

/// 打开一个 zip 看看里面有哪些能认的内容（不落盘）。
pub fn inspect(path: &Path) -> AppResult<InspectReport> {
    let file = File::open(path)?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| AppError::other(format!("不是有效的 zip 文件: {e}")))?;

    let mut entries = Vec::new();
    let mut others = Vec::new();
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else { continue };
        // zip 9 起 `name()` 返回 Result（条目名可能不是合法 UTF-8 / 用了别的编码），
        // 读不出名字的条目直接跳过，和「打不开这个条目」一样处理。
        let Ok(name) = entry.name().map(|n| n.to_string()) else {
            continue;
        };
        // 有些工具会在包里多套一层目录，取最后一段比较稳妥
        let leaf = name.rsplit('/').next().unwrap_or(&name).to_string();
        if entry.is_dir() {
            continue;
        }
        match known(&leaf) {
            Some((file, title, note)) => entries.push(BundleFile {
                name: file.to_string(),
                title: title.to_string(),
                note: note.to_string(),
                exists: true,
                size: entry.size(),
                mtime: 0,
            }),
            None => others.push(name),
        }
    }

    Ok(InspectReport {
        path: path.display().to_string(),
        entries,
        others,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub restored: Vec<String>,
    pub missing: Vec<String>,
    /// 被覆盖的旧文件备份成了 `<名字>.bak`
    pub backup: Vec<String>,
}

/// 从 zip 还原选中的几份文件；覆盖前先把旧文件留一份 `.bak`。
pub fn import(dir: &Path, zip_path: &Path, items: &[String]) -> AppResult<ImportReport> {
    if items.is_empty() {
        return Err(AppError::other("至少选一项要导入的内容"));
    }
    let file = File::open(zip_path)?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| AppError::other(format!("不是有效的 zip 文件: {e}")))?;

    // 先把要用的都读进内存并验一遍 JSON：写到一半发现某份是坏的就晚了
    let mut payload: Vec<(String, Vec<u8>)> = Vec::new();
    let mut missing = Vec::new();

    for name in items {
        if known(name).is_none() {
            continue;
        }
        let mut found: Option<Vec<u8>> = None;
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| AppError::other(format!("读取压缩包失败: {e}")))?;
            if entry.is_dir() {
                continue;
            }
            let entry_name = entry
                .name()
                .map(|n| n.to_string())
                .map_err(|e| AppError::other(format!("压缩包里有个条目名读不出来：{e}")))?;
            let leaf = entry_name.rsplit('/').next().unwrap_or(&entry_name);
            if leaf != name {
                continue;
            }
            if entry.size() > MAX_ENTRY_BYTES {
                return Err(AppError::other(format!(
                    "压缩包里的 {name} 太大了（超过 64 MB），不当配置文件处理"
                )));
            }
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry
                .read_to_end(&mut buf)
                .map_err(|e| AppError::other(format!("解压 {name} 失败: {e}")))?;
            found = Some(buf);
            break;
        }

        match found {
            Some(bytes) => {
                let text = std::str::from_utf8(&bytes)
                    .map_err(|_| AppError::other(format!("{name} 不是 UTF-8 文本，已中止导入")))?;
                serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
                    .map_err(|e| AppError::other(format!("{name} 不是合法 JSON，已中止导入: {e}")))?;
                payload.push((name.clone(), bytes));
            }
            None => missing.push(name.clone()),
        }
    }

    if payload.is_empty() {
        return Err(AppError::other("这个压缩包里没有选中的内容"));
    }

    std::fs::create_dir_all(dir)?;
    let mut restored = Vec::new();
    let mut backup = Vec::new();
    for (name, bytes) in payload {
        let target = dir.join(&name);
        if target.is_file() {
            let bak = dir.join(format!("{name}.bak"));
            std::fs::copy(&target, &bak)?;
            backup.push(name.clone());
        }
        write_atomic(&target, &bytes)?;
        restored.push(name);
    }

    Ok(ImportReport {
        restored,
        missing,
        backup,
    })
}

/// 先写临时文件再改名：写到一半断电也不会留下半份配置。
fn write_atomic(target: &Path, bytes: &[u8]) -> AppResult<()> {
    let tmp = target.with_extension("importing");
    {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每次跑用一个新的临时目录，跑完自己收干净
    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "saferoom-bundle-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trip_keeps_bytes_and_backs_up() {
        let work = scratch("roundtrip");
        let cfg = work.join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(cfg.join("settings.json"), r#"{"theme":"dark"}"#).unwrap();
        std::fs::write(cfg.join("netstat.json"), r#"{"days":[]}"#).unwrap();

        let zip_path = work.join("saferoom-config.zip");
        let report = export(&cfg, &["settings.json".into(), "downloads.json".into()], &zip_path).unwrap();
        assert_eq!(report.count, 1);
        assert_eq!(report.missing, vec!["downloads.json".to_string()]);
        assert!(zip_path.is_file());

        let inspected = inspect(&zip_path).unwrap();
        assert_eq!(inspected.entries.len(), 1);
        assert_eq!(inspected.entries[0].name, "settings.json");
        assert!(inspected.others.is_empty());

        // 目标目录里先放一份旧配置，导入后应该被覆盖且留了 .bak
        let target = work.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("settings.json"), r#"{"theme":"light"}"#).unwrap();
        let imported = import(&target, &zip_path, &["settings.json".into()]).unwrap();
        assert_eq!(imported.restored, vec!["settings.json".to_string()]);
        assert_eq!(imported.backup, vec!["settings.json".to_string()]);
        assert_eq!(
            std::fs::read_to_string(target.join("settings.json")).unwrap(),
            r#"{"theme":"dark"}"#
        );
        assert_eq!(
            std::fs::read_to_string(target.join("settings.json.bak")).unwrap(),
            r#"{"theme":"light"}"#
        );

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn favorites_travel_with_the_bundle() {
        let work = scratch("favorites");
        let cfg = work.join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(cfg.join("favorites.json"), r#"{"items":[{"id":"1"}]}"#).unwrap();

        let listed = list(&cfg);
        assert!(
            listed.iter().any(|f| f.name == "favorites.json" && f.exists),
            "收藏必须在可导出列表里"
        );

        let zip_path = work.join("favorites.zip");
        let report = export(&cfg, &["favorites.json".into()], &zip_path).unwrap();
        assert_eq!(report.count, 1);

        let target = work.join("target");
        let imported = import(&target, &zip_path, &["favorites.json".into()]).unwrap();
        assert_eq!(imported.restored, vec!["favorites.json".to_string()]);
        assert_eq!(
            std::fs::read_to_string(target.join("favorites.json")).unwrap(),
            r#"{"items":[{"id":"1"}]}"#
        );

        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn rejects_unknown_and_broken_entries() {
        let work = scratch("reject");
        let cfg = work.join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(cfg.join("settings.json"), "not json").unwrap();

        let zip_path = work.join("broken.zip");
        // 坏 JSON 的文件能进包（导出只搬字节），但导入要拦下来
        let report = export(&cfg, &["settings.json".into()], &zip_path).unwrap();
        assert_eq!(report.count, 1);
        let err = import(&work, &zip_path, &["settings.json".into()]).unwrap_err();
        assert!(err.to_string().contains("不是合法 JSON"));

        // 白名单之外的名字既不导出也不导入
        let empty = work.join("empty.zip");
        assert!(export(&cfg, &["evil.json".into()], &empty).is_err());

        let _ = std::fs::remove_dir_all(&work);
    }
}
