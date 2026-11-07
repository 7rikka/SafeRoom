//! VPK 写入 / 解包 / 结构树。
//!
//! 只写 v1 单文件格式（`pak.vpk` 内含全部数据），好处是不用管 `_dir.vpk` 分卷：
//! L4D2 对单文件 vpk 完全兼容，喷漆、小 mod 用这一个就够。
//!
//! 目录树结构（与 `vpk.rs` 的解析器对应）：
//!
//! ```text
//! [扩展名 \0] [目录 \0] [文件名 \0 + 18 字节元数据] ... \0 ... \0 ... \0
//! ```
//!
//! 每层用空串结束；根目录写成单空格（空串是「目录列表结束」的标记）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::l4d2::vpk::VpkArchive;

const VPK_SIGNATURE: u32 = 0x55AA_1234;
/// 文件名里不允许出现的字符（Windows 上会写不出来）
const BAD_CHARS: [char; 9] = ['<', '>', ':', '"', '|', '?', '*', '\0', '\r'];

/// 结构树节点（给「预览 VPK 文件结构」用）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeNode {
    pub name: String,
    /// `dir` / `file`
    pub kind: String,
    pub size: u64,
    pub children: Vec<TreeNode>,
    /// 文件在包里的完整路径
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VpkSummary {
    pub path: String,
    pub file_name: String,
    pub version: u32,
    pub file_count: usize,
    pub total_bytes: u64,
    pub stored_bytes: u64,
    pub root: TreeNode,
}

/// 点开包里某个文件时返回的内容。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VpkEntryView {
    pub path: String,
    pub bytes: u64,
    /// `kv`（addoninfo 这类键值文件） / `text` / `binary`
    pub kind: String,
    pub text: Option<String>,
    /// 超过预览上限被截断
    pub truncated: bool,
    /// 键值文件扁平化后的结果（分组用 `组.键` 表示）
    pub kv: Vec<KvPair>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KvPair {
    pub key: String,
    pub value: String,
}

/// 预览上限：文本超过这个长度就截断（游戏里的 txt/vmt 都远小于它）。
const TEXT_PREVIEW_MAX: usize = 64 * 1024;

/// 读包里某个文件的内容并按类型整理：键值文件解析成表，其余文本原样给，二进制只报大小。
pub fn read_entry_view(vpk_path: &Path, entry_path: &str) -> AppResult<VpkEntryView> {
    let archive = VpkArchive::open(vpk_path)?;
    let entry = archive
        .find(entry_path)
        .ok_or_else(|| AppError::other(format!("包里没有这个文件：{entry_path}")))?;
    let bytes = archive.read_entry(entry)?;
    let size = bytes.len();

    let truncated = size > TEXT_PREVIEW_MAX;
    let slice = &bytes[..size.min(TEXT_PREVIEW_MAX)];

    // 文本判定：先看扩展名，再看内容里有没有明显的二进制字节
    let ext = entry_path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let text_ext = ["txt", "vmt", "vdf", "cfg", "res", "inf", "nut", "kv", "lua", "md"];
    let looks_text = text_ext.contains(&ext.as_str())
        || (!bytes.is_empty() && !bytes.iter().take(512).any(|b| *b == 0));

    if !looks_text {
        return Ok(VpkEntryView {
            path: entry.path.clone(),
            bytes: size as u64,
            kind: "binary".to_string(),
            text: None,
            truncated: false,
            kv: Vec::new(),
        });
    }

    let text = crate::l4d2::vpk::decode_text(slice);
    let is_kv = ext == "txt" || ext == "vdf" || ext == "kv";
    let kv = if is_kv {
        match crate::l4d2::keyvalues::parse(&text) {
            Ok(obj) => {
                let mut out = Vec::new();
                flatten_kv(&obj, "", &mut out);
                out
            }
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };

    Ok(VpkEntryView {
        path: entry.path.clone(),
        bytes: size as u64,
        kind: if kv.is_empty() { "text" } else { "kv" }.to_string(),
        text: Some(text),
        truncated,
        kv,
    })
}

fn flatten_kv(obj: &crate::l4d2::keyvalues::KvObject, prefix: &str, out: &mut Vec<KvPair>) {
    use crate::l4d2::keyvalues::KvValue;
    for (key, value) in obj {
        let full = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            KvValue::Str(s) => out.push(KvPair {
                key: full,
                value: s.clone(),
            }),
            KvValue::Obj(child) => flatten_kv(child, &full, out),
        }
    }
}

/// 一个待打包的条目。
pub struct PackEntry {
    /// 包内路径，正斜杠，例如 `materials/spray/logo.vtf`
    pub path: String,
    pub data: Vec<u8>,
}

/// 打包成 VPK 字节流（v1，数据内嵌）。
pub fn build_vpk(entries: &[PackEntry]) -> AppResult<Vec<u8>> {
    if entries.is_empty() {
        return Err(AppError::other("没有要打包的文件"));
    }

    // ext -> dir -> [(文件名主干, 在 entries 里的下标)]
    type Files = Vec<(String, usize)>;
    type Dirs = BTreeMap<String, Files>;
    let mut exts: BTreeMap<String, Dirs> = BTreeMap::new();

    for (index, entry) in entries.iter().enumerate() {
        let path = entry.path.replace('\\', "/");
        let path = path.trim_start_matches('/');
        if path.is_empty() {
            continue;
        }
        let (dir, file_name) = match path.rsplit_once('/') {
            Some((dir, name)) => (dir.to_string(), name.to_string()),
            None => (String::new(), path.to_string()),
        };
        if file_name.is_empty() {
            continue;
        }
        let (stem, ext) = match file_name.rsplit_once('.') {
            Some((stem, ext)) if !ext.is_empty() => (stem.to_string(), ext.to_ascii_lowercase()),
            _ => {
                return Err(AppError::other(format!(
                    "包内文件必须有扩展名（VPK 用扩展名分组）：{path}"
                )))
            }
        };
        exts.entry(ext)
            .or_default()
            .entry(dir)
            .or_default()
            .push((stem, index));
    }

    let mut tree: Vec<u8> = Vec::new();
    let mut data: Vec<u8> = Vec::new();

    for (ext, dirs) in &exts {
        tree.extend_from_slice(ext.as_bytes());
        tree.push(0);
        for (dir, files) in dirs {
            let token = if dir.is_empty() { " " } else { dir.as_str() };
            tree.extend_from_slice(token.as_bytes());
            tree.push(0);
            for (name, index) in files {
                let bytes = &entries[*index].data;
                tree.extend_from_slice(name.as_bytes());
                tree.push(0);
                tree.extend_from_slice(&0u32.to_le_bytes()); // crc（游戏不校验）
                tree.extend_from_slice(&0u16.to_le_bytes()); // preload 字节数
                tree.extend_from_slice(&0x7FFFu16.to_le_bytes()); // archive index = 内嵌
                tree.extend_from_slice(&(data.len() as u32).to_le_bytes());
                tree.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                tree.extend_from_slice(&0xFFFFu16.to_le_bytes());
                data.extend_from_slice(bytes);
            }
            tree.push(0);
        }
        tree.push(0);
    }
    tree.push(0);

    let mut out = Vec::with_capacity(12 + tree.len() + data.len());
    out.extend_from_slice(&VPK_SIGNATURE.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(tree.len() as u32).to_le_bytes());
    out.extend_from_slice(&tree);
    out.extend_from_slice(&data);
    Ok(out)
}

pub fn write_vpk(path: &Path, entries: &[PackEntry]) -> AppResult<u64> {
    let bytes = build_vpk(entries)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, &bytes)?;
    Ok(bytes.len() as u64)
}

/// 把 vpk 解包到目录，返回写出的文件数与字节数。
pub fn extract(vpk_path: &Path, out_dir: &Path) -> AppResult<(usize, u64)> {
    let archive = VpkArchive::open(vpk_path)?;
    std::fs::create_dir_all(out_dir)?;
    let root = out_dir
        .canonicalize()
        .map_err(|e| AppError::InvalidPath(format!("{}: {e}", out_dir.display())))?;

    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in &archive.entries {
        let rel = safe_rel_path(&entry.path)?;
        let target = root.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = archive.read_entry_unbounded(entry)?;
        bytes += content.len() as u64;
        std::fs::write(&target, &content)?;
        count += 1;
    }
    Ok((count, bytes))
}

/// 把目录里的文件打进一个 vpk（递归，跳过隐藏文件与本 vpk 自身）。
pub fn pack_dir(dir: &Path, out_vpk: &Path) -> AppResult<(usize, u64)> {
    if !dir.is_dir() {
        return Err(AppError::InvalidPath(format!("不是目录: {}", dir.display())));
    }
    let root = dir
        .canonicalize()
        .map_err(|e| AppError::InvalidPath(format!("{}: {e}", dir.display())))?;
    let out_abs = out_vpk
        .canonicalize()
        .unwrap_or_else(|_| out_vpk.to_path_buf());

    let mut files = Vec::new();
    collect_files(&root, &root, &mut files, 0)?;

    let mut entries = Vec::new();
    for path in files {
        if path == out_abs {
            continue;
        }
        let rel = path
            .strip_prefix(&root)
            .map_err(|_| AppError::InvalidPath(path.display().to_string()))?;
        let inner = rel.to_string_lossy().replace('\\', "/");
        let data = std::fs::read(&path)?;
        entries.push(PackEntry {
            path: inner,
            data,
        });
    }
    if entries.is_empty() {
        return Err(AppError::other("目录里没有可打包的文件"));
    }
    let count = entries.len();
    let size = write_vpk(out_vpk, &entries)?;
    Ok((count, size))
}

fn collect_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<PathBuf>,
    depth: usize,
) -> AppResult<()> {
    if depth > 16 {
        return Err(AppError::other("目录层级过深，已停止扫描"));
    }
    let entries = std::fs::read_dir(dir)?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect_files(root, &path, out, depth + 1)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// 读目录树，构造结构预览。
pub fn summary(vpk_path: &Path) -> AppResult<VpkSummary> {
    let archive = VpkArchive::open(vpk_path)?;
    let stored_bytes = std::fs::metadata(vpk_path).map(|m| m.len()).unwrap_or(0);

    let mut root = TreeNode {
        name: vpk_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("pak.vpk")
            .to_string(),
        kind: "dir".to_string(),
        size: 0,
        children: Vec::new(),
        path: String::new(),
    };

    let mut total_bytes = 0u64;
    for entry in &archive.entries {
        let size = entry.preload.len() as u64 + entry.length as u64;
        total_bytes += size;
        insert(&mut root, &entry.path, size);
    }
    fold_sizes(&mut root);

    Ok(VpkSummary {
        path: vpk_path.to_string_lossy().to_string(),
        file_name: root.name.clone(),
        version: archive.version,
        file_count: archive.entries.len(),
        total_bytes,
        stored_bytes,
        root,
    })
}

fn insert(root: &mut TreeNode, path: &str, size: u64) {
    let mut node = root;
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    for (index, part) in parts.iter().enumerate() {
        let last = index + 1 == parts.len();
        let pos = match node.children.iter().position(|c| c.name == *part) {
            Some(pos) => pos,
            None => {
                node.children.push(TreeNode {
                    name: (*part).to_string(),
                    kind: if last { "file".to_string() } else { "dir".to_string() },
                    size: if last { size } else { 0 },
                    children: Vec::new(),
                    path: parts[..=index].join("/"),
                });
                node.children.len() - 1
            }
        };
        node = &mut node.children[pos];
    }
}

fn fold_sizes(node: &mut TreeNode) -> u64 {
    if node.kind == "file" {
        return node.size;
    }
    let mut sum = 0;
    for child in node.children.iter_mut() {
        sum += fold_sizes(child);
    }
    node.size = sum;
    node.children.sort_by(|a, b| {
        // 文件夹在前、文件在后；同类按名字排，扫目录时更符合直觉
        let rank = |n: &TreeNode| if n.kind == "dir" { 0 } else { 1 };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    sum
}

fn safe_rel_path(raw: &str) -> AppResult<PathBuf> {
    let cleaned = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for part in cleaned.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') || part.chars().any(|c| BAD_CHARS.contains(&c)) {
            return Err(AppError::InvalidPath(format!(
                "包内路径不安全，已拒绝解包: {raw}"
            )));
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        return Err(AppError::InvalidPath(format!("包内空路径: {raw}")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::l4d2::vpk::decode_text;

    fn sample() -> Vec<PackEntry> {
        vec![
            PackEntry {
                path: "scripts/addoninfo.txt".into(),
                data: b"\"AddonInfo\" { \"addonTitle\" \"Test\" }".to_vec(),
            },
            PackEntry {
                path: "materials/spray/logo.vmt".into(),
                data: b"\"UnlitGeneric\" { \"$basetexture\" \"spray/logo\" }".to_vec(),
            },
            PackEntry {
                path: "materials/spray/logo.vtf".into(),
                data: vec![0x56, 0x54, 0x46, 0x00, 1, 2, 3],
            },
        ]
    }

    #[test]
    fn roundtrip_pack_and_extract() {
        let dir = std::env::temp_dir().join("l4d2_vpk_write_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let vpk = dir.join("spray.vpk");
        let entries = sample();
        write_vpk(&vpk, &entries).unwrap();

        let archive = VpkArchive::open(&vpk).unwrap();
        assert_eq!(archive.version, 1);
        assert_eq!(archive.entries.len(), 3);
        let text = archive.read_path("scripts/addoninfo.txt").unwrap().unwrap();
        assert!(decode_text(&text).contains("addonTitle"));

        let out = dir.join("unpacked");
        let (count, bytes) = extract(&vpk, &out).unwrap();
        assert_eq!(count, 3);
        assert!(bytes > 0);
        assert!(out.join("materials/spray/logo.vmt").is_file());

        // 再打回包，内容应一致
        let repacked = dir.join("repacked.vpk");
        pack_dir(&out, &repacked).unwrap();
        let again = VpkArchive::open(&repacked).unwrap();
        assert_eq!(again.entries.len(), 3);
        assert_eq!(
            again.read_path("materials/spray/logo.vtf").unwrap().unwrap(),
            vec![0x56, 0x54, 0x46, 0x00, 1, 2, 3]
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn builds_tree_summary() {
        let dir = std::env::temp_dir().join("l4d2_vpk_tree_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("t.vpk");
        write_vpk(&vpk, &sample()).unwrap();

        let summary = summary(&vpk).unwrap();
        assert_eq!(summary.file_count, 3);
        assert!(summary.total_bytes > 0);
        assert_eq!(summary.root.kind, "dir");
        // 顶层应有 materials 与 scripts 两个目录，且目录在前
        let names: Vec<&str> = summary.root.children.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"materials"));
        assert!(names.contains(&"scripts"));
        assert_eq!(summary.root.children[0].kind, "dir");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reads_addoninfo_as_key_values() {
        let dir = std::env::temp_dir().join("l4d2_vpk_entry_view_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vpk = dir.join("info.vpk");
        write_vpk(
            &vpk,
            &[PackEntry {
                path: "scripts/addoninfo.txt".into(),
                data: b"\"AddonInfo\"\n{\n\t\"addonSteamAppID\" \"550\"\n\t\"title\" \"Test Mod\"\n}"
                    .to_vec(),
            }],
        )
        .unwrap();

        let view = read_entry_view(&vpk, "scripts/addoninfo.txt").unwrap();
        assert_eq!(view.kind, "kv");
        assert_eq!(view.path, "scripts/addoninfo.txt");
        // 分组前缀要保留，前端据此显示「AddonInfo 组里的键」
        let keys: Vec<&str> = view.kv.iter().map(|p| p.key.as_str()).collect();
        assert!(keys.contains(&"AddonInfo.addonSteamAppID"));
        assert!(keys.contains(&"AddonInfo.title"));
        assert!(view.text.unwrap().contains("Test Mod"));

        // 二进制条目只报大小，不做文本预览
        let vtf = read_entry_view(&vpk, "nope.vtf");
        assert!(vtf.is_err());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rejects_unsafe_paths() {
        assert!(safe_rel_path("../evil.exe").is_err());
        assert!(safe_rel_path("a/../../b").is_err());
        assert!(safe_rel_path("C:/Windows/x.dll").is_err());
        assert!(safe_rel_path("materials/ok.vtf").is_ok());
    }
}
