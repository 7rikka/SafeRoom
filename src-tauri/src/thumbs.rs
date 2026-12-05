//! 列表封面缩略图。
//!
//! 库里那张 `addonimage.jpg` 往往是 1024×1024（甚至更大），可卡片只显示
//! 300×170 的一块。以前前端直接拿原图（data URI）画，Chromium 按原尺寸解码，
//! 一张就是 4 MB 的 RGBA 位图：一屏十几张、滚一遍几百张，GPU 纹理和渲染器
//! 内存全耗在这上面，而人眼看不到任何差别。
//!
//! 这里在 Rust 里解码一次、缩到 480×270、压成 JPEG，落盘缓存。之后前端只解码
//! 这块小图（约 0.5 MB），代价是一张图多一次 30–60 ms 的后台编码——只在第一次，
//! 命中缓存后就是一次 `stat`。
//!
//! 出两种口径（见 [`Fit`]）：`Cover` 中心裁成 16:9 铺满格子，是默认；`Full`
//! 保比例缩进 480×270，一个像素不裁。设置里选了「完整显示」就必须用后者 ——
//! 裁切发生在写盘时，CSS 的 `contain` 面对一张已经裁过的图什么也救不回来。
//!
//! 缓存键里带了原图的路径、大小和 mtime，外加口径后缀：换了封面（`cover_fetch`
//! 补图、用户手工替换）自然生成新文件，两种口径也不会互相命中。旧的那份留着
//! 也只是一次性垃圾，不做清理。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::imageops::FilterType;

use crate::AppResult;

/// 卡片比例是 16:9（见 `ModCard.vue` 的 `.thumb`），按这个尺寸出图，
/// 2x 屏下也不会糊：最大显示宽度约 300px。
const THUMB_W: u32 = 480;
const THUMB_H: u32 = 270;
const QUALITY: u8 = 80;

/// 出图口径。
///
/// `Cover`：中心裁成 16:9，卡片默认用它 —— 裁在 CPU 上做一次，省掉每张图在
/// GPU 上再裁一次，也省内存。`Full`：保比例缩进 480×270，不裁，交给 CSS 的
/// `object-fit: contain` 摆中间。两种口径分开缓存，切设置不互相污染。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Cover,
    Full,
}

impl Fit {
    /// 命令层传进来的 `full` 布尔：没传 / false 一律按默认的裁切口径
    pub fn from_flag(full: Option<bool>) -> Self {
        if full.unwrap_or(false) {
            Fit::Full
        } else {
            Fit::Cover
        }
    }

    /// 缓存文件名后缀（`Cover` 留空，沿用原有文件名，老缓存在改设置后照样命中）
    fn suffix(self) -> &'static str {
        match self {
            Fit::Cover => "",
            Fit::Full => "-full",
        }
    }
}

/// 缓存目录：`<app_cache_dir>/thumbs`
pub fn cache_dir(app: &tauri::AppHandle) -> PathBuf {
    use tauri::Manager;

    app.path()
        .app_cache_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("thumbs")
}

/// 封面文件的指纹：规范化后的路径 + 字节数 + mtime 纳秒。
///
/// **路径必须先 `canonicalize`**：缓存键里拼的是路径字符串，而 Windows 上
/// `D:\mod\a.jpg` 和 `\\?\D:\mod\a.jpg` 是两个不同的键。命令层拿到的路径是
/// `resolve_inside` 里 canonicalize 过的，巡检那边是自己拼的 —— 不统一，同一张
/// 图就会算出两个键，巡检会把正在用的缓存当成野的删掉（踩过）。
///
/// 空文件 / 读不到都算「没有指纹」——这种封面压不出缩略图，也不该在缓存里
/// 有对应项。`ensure` 和巡检（[`live_keys`]）必须走这同一个函数。
fn fingerprint(cover: &Path) -> Option<(PathBuf, u64, u128)> {
    let canonical = cover
        .canonicalize()
        .unwrap_or_else(|_| cover.to_path_buf());
    let meta = std::fs::metadata(&canonical).ok()?;
    if meta.len() == 0 {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((canonical, meta.len(), mtime))
}

/// 取（必要时生成）某张封面的缩略图，返回它的绝对路径。
///
/// 返回 `None` 表示这张封面压不出来：文件读不到、格式不认识、写盘失败。
/// 调用方应当退回原图，而不是让卡片空着。
pub fn ensure(dir: &Path, cover: &Path, fit: Fit) -> Option<PathBuf> {
    let (cover, len, mtime) = fingerprint(cover)?;

    let out = dir.join(format!("{}{}.jpg", cache_key(&cover, len, mtime), fit.suffix()));
    // 命中：key 里已经带了原图的 mtime + 大小 + 口径，文件在就说明是最新的
    if std::fs::metadata(&out).map(|m| m.len() > 0).unwrap_or(false) {
        return Some(out);
    }

    if std::fs::create_dir_all(dir).is_err() {
        return None;
    }

    let img = image::open(&cover).ok()?;
    let thumb = match fit {
        Fit::Cover => to_cover(img),
        Fit::Full => to_full(img),
    };
    // 先写临时文件再 rename：半截文件会被下次请求当成缓存命中，成了永久坏图
    let tmp = out.with_extension("jpg.tmp");
    {
        let file = std::fs::File::create(&tmp).ok()?;
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(file, QUALITY);
        if encoder.encode_image(&thumb).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return None;
        }
    }
    if std::fs::rename(&tmp, &out).is_err() {
        let _ = std::fs::remove_file(&tmp);
        // 可能别的线程刚好写完同名文件，能用就直接用
        return std::fs::metadata(&out)
            .map(|m| m.len() > 0)
            .unwrap_or(false)
            .then_some(out);
    }
    Some(out)
}

/// 中心裁成 16:9，再缩到固定尺寸。
///
/// 不按宽高比留白：卡片默认是 `object-fit: cover`，留白部分反正会被裁掉，
/// 不如自己裁好，省掉每张图在 GPU 上多一次裁切。
fn to_cover(img: image::DynamicImage) -> image::RgbImage {
    let rgb = to_rgb(img);

    let (w, h) = rgb.dimensions();
    let target = THUMB_W as f32 / THUMB_H as f32;
    let (cw, ch) = if w as f32 / h as f32 > target {
        ((h as f32 * target) as u32, h)
    } else {
        (w, (w as f32 / target) as u32)
    };
    let x = (w - cw) / 2;
    let y = (h - ch) / 2;
    let cropped = image::imageops::crop_imm(&rgb, x, y, cw.max(1), ch.max(1)).to_image();
    image::imageops::resize(&cropped, THUMB_W, THUMB_H, FilterType::Triangle)
}

/// 保比例缩进 480×270 以内，一个像素都不裁。
///
/// 只缩不放：比框还小的封面保持原尺寸，交给浏览器放大 —— 这里再插值一遍只是
/// 多一道损失，解码成本也不会因为源图变大而变高。
fn to_full(img: image::DynamicImage) -> image::RgbImage {
    let rgb = to_rgb(img);
    let (w, h) = rgb.dimensions();
    let scale = (THUMB_W as f32 / w as f32).min(THUMB_H as f32 / h as f32);
    if !(scale < 1.0) {
        return rgb;
    }
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    image::imageops::resize(&rgb, nw, nh, FilterType::Triangle)
}

/// RGBA → RGB。
///
/// 带透明度的封面（PNG logo）压 JPEG 会把透明区变黑，先铺一层白底。
fn to_rgb(img: image::DynamicImage) -> image::RgbImage {
    let rgba = img.to_rgba8();
    if rgba.pixels().all(|p| p[3] == 255) {
        return image::DynamicImage::ImageRgba8(rgba).to_rgb8();
    }
    let (w, h) = rgba.dimensions();
    let mut flat = image::RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let a = px[3] as u32;
        let mix = |c: u8| -> u8 { ((c as u32 * a + 255 * (255 - a)) / 255) as u8 };
        flat.put_pixel(x, y, image::Rgb([mix(px[0]), mix(px[1]), mix(px[2])]));
    }
    flat
}

/// 缓存键：路径 + 文件大小 + mtime，取 SHA-256 前 12 字节。
///
/// 用 sha2 而不是 `DefaultHasher`：后者不保证跨 Rust 版本稳定，升级工具链会
/// 让整库缩略图全部重算一遍。
fn cache_key(cover: &Path, len: u64, mtime: u128) -> String {
    use sha2::{Digest, Sha256};

    let mut hash = Sha256::new();
    hash.update(cover.to_string_lossy().as_bytes());
    hash.update(len.to_le_bytes());
    hash.update(mtime.to_le_bytes());
    hash.finalize()
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 给命令层用的一步到位版本：从 MOD 目录定位封面 → 出缩略图。
pub fn for_mod(dir: &Path, mod_path: &Path, fit: Fit) -> AppResult<Option<PathBuf>> {
    let meta = crate::l4d2::addons::read_folder_meta(mod_path);
    let Some(cover) = crate::l4d2::addons::cover_path_with(mod_path, meta.as_ref()) else {
        return Ok(None);
    };
    Ok(ensure(dir, &cover, fit))
}

/* ---------- 巡检：清掉无效和不再需要的缓存 ---------- */

/// 缓存键的长度：`cache_key` 取 SHA-256 前 12 字节，每字节两位十六进制
const KEY_LEN: usize = 24;

/// 半成品文件的宽限期。
///
/// `.tmp` 是「先写临时文件再 rename」的那一半，正常情况只存在几十毫秒。留十分钟
/// 是给「正好在巡检那一秒有人在编码」留的余量——宁可这一轮少删一个，也不能把
/// 正在写的文件从编码器底下抽走。
const TMP_GRACE: Duration = Duration::from_secs(600);

/// 巡检结果：删了多少、省了多少，进日志用。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SweepReport {
    /// 编码中断留下的 `.tmp`
    pub stale_tmp: usize,
    /// 文件名不合规（不是 24 位十六进制键 + `.jpg`）
    pub unknown: usize,
    /// 源封面已经没了 / 改过了，键对不上任何现存封面
    pub orphan: usize,
    /// 内容坏了：空文件、或不是 JPEG
    pub broken: usize,
    /// `-full` 变体，但当前没有任何位置选「完整显示」
    pub unused_full: usize,
    /// 留着继续用的
    pub kept: usize,
    /// 释放的字节数
    pub freed: u64,
}

impl SweepReport {
    pub fn removed(&self) -> usize {
        self.stale_tmp + self.unknown + self.orphan + self.broken + self.unused_full
    }

    /// 一行进日志的摘要；一个都没删时不写日志（避免每次启动刷一条废话）
    pub fn summary(&self) -> String {
        format!(
            "清了 {} 个缩略图缓存（{:.1} MB）：半成品 {}、认不出 {}、源图已变 {}、文件损坏 {}、不需要的不裁版 {}；保留 {} 个",
            self.removed(),
            self.freed as f64 / 1048576.0,
            self.stale_tmp,
            self.unknown,
            self.orphan,
            self.broken,
            self.unused_full,
            self.kept,
        )
    }
}

/// 现存封面在缓存里对应的键（不含 `-full` 后缀）。
///
/// 只读每个 MOD 的 `meta.json` 和封面文件的大小 / mtime，不解码图片；几千个
/// MOD 也就一次扫库的量级。之所以要「现算」而不是记一份清单：键里带了源封面的
/// mtime，用户换一张封面图，旧缓存立刻就该算野的——清单做不到这一点。
///
/// 键必须经 [`fingerprint`] 算，和 `ensure` 走同一条路：路径写法不一样（带不带
/// `\\?\` 前缀）就会算出不同的键，巡检会把活文件当野的删掉。
pub fn live_keys(mods_dirs: &[PathBuf]) -> HashSet<String> {
    let mut keys = HashSet::new();
    for dir in mods_dirs {
        for (_rel, vpk) in crate::l4d2::addons::list_vpks(dir) {
            let meta = crate::l4d2::addons::read_folder_meta(&vpk);
            let Some(cover) = crate::l4d2::addons::cover_path_with(&vpk, meta.as_ref()) else {
                continue;
            };
            if let Some((path, len, mtime)) = fingerprint(&cover) {
                keys.insert(cache_key(&path, len, mtime));
            }
        }
    }
    keys
}

/// 巡检缓存目录：清掉无效的（半成品、认不出的名字、坏文件）和不再需要的
/// （源封面已变 / 已删、以及没人会再读的 `-full` 变体）。
///
/// `keep_full`：还有位置在选「完整显示」时就别动 `-full` 那一份。缩略图是按
/// 需生成的，清掉不会出错，只是下次看的时候要重新编码一次。
///
/// 三条纪律：
/// - **一律进回收站**（`trash::delete_all`），不做硬删除。缓存再小也是文件，
///   误判一次还能捞回来；删不掉（被占用、没有回收站）就留着，下次巡检再试。
/// - 只动自己生成的那两类文件：`.jpg` 和 `.jpg.tmp`。别的文件（用户误放进来的、
///   以后版本加的新格式）一律不碰——巡检不该有「顺手删点别的」的自由。
/// - 只动**直接躺在缓存目录里**的普通文件：符号链接、目录、子目录里的东西都跳过，
///   免得顺着链接删到缓存目录以外。
pub fn sweep(dir: &Path, keep: &HashSet<String>, keep_full: bool) -> SweepReport {
    sweep_with(dir, keep, keep_full, TMP_GRACE, &trash_batch)
}

/// 一批文件进回收站（Windows 走 IFileOperation，一次调用处理整批）
fn trash_batch(paths: &[PathBuf]) -> Result<(), String> {
    trash::delete_all(paths).map_err(|e| e.to_string())
}

fn sweep_with(
    dir: &Path,
    keep: &HashSet<String>,
    keep_full: bool,
    tmp_grace: Duration,
    trash: &dyn Fn(&[PathBuf]) -> Result<(), String>,
) -> SweepReport {
    let mut report = SweepReport::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return report;
    };
    let now = SystemTime::now();

    // 收集完再删：边遍历边删在 Windows 上会拿到一堆「文件被占用」，而且
    // read_dir 的结果顺序不确定，先删后判会把同一轮的判断搅乱。
    let mut doomed: Vec<(PathBuf, usize)> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        // symlink_metadata：不跟随链接。link_metadata().is_file() 对符号链接是
        // false，正好把「链到别处的文件」挡在外面——remove/回收站只对链接本身生效，
        // 但没必要在这种目录里出现的东西上赌一把。
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        // 再确认一次「就在这个目录里」：read_dir 给的路径理论上都在，但这是删除
        // 操作，多一行判断比事后解释便宜。
        if path.parent() != Some(dir) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };

        if name.ends_with(".tmp") {
            let age = meta
                .modified()
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .unwrap_or(tmp_grace);
            if age >= tmp_grace {
                doomed.push((path, 0));
            } else {
                report.kept += 1;
            }
            continue;
        }

        if !name.ends_with(".jpg") {
            // 不是我们写的文件，留着
            continue;
        }

        let stem = &name[..name.len() - 4];
        let (base, is_full) = match stem.strip_suffix("-full") {
            Some(rest) => (rest, true),
            None => (stem, false),
        };

        let verdict = if !is_key(base) {
            1
        } else if !keep.contains(base) {
            2
        } else if is_full && !keep_full {
            3
        } else if meta.len() == 0 || !starts_with_jpeg(&path) {
            4
        } else {
            report.kept += 1;
            continue;
        };
        doomed.push((path, verdict));
    }

    if doomed.is_empty() {
        return report;
    }

    let paths: Vec<PathBuf> = doomed.iter().map(|(p, _)| p.clone()).collect();
    let sizes: Vec<u64> = doomed
        .iter()
        .map(|(p, _)| std::fs::symlink_metadata(p).map(|m| m.len()).unwrap_or(0))
        .collect();

    // 一批送回收站。失败就一个都不算删掉——绝不退回硬删除。
    if let Err(err) = trash(&paths) {
        crate::logs::warn("thumbs", format!("移入回收站失败，本轮不清理：{err}"));
        report.kept += paths.len();
        return report;
    }

    for ((path, verdict), size) in doomed.into_iter().zip(sizes) {
        // 以「文件是不是真的不在了」为准，而不是信整批调用的返回值：可能整批成功
        // 但个别文件被占用没走成，那种要留着。
        if std::fs::symlink_metadata(&path).is_ok() {
            report.kept += 1;
            continue;
        }
        report.freed += size;
        match verdict {
            0 => report.stale_tmp += 1,
            1 => report.unknown += 1,
            2 => report.orphan += 1,
            3 => report.unused_full += 1,
            _ => report.broken += 1,
        }
    }

    report
}

/// 键的形状：24 位小写十六进制
fn is_key(s: &str) -> bool {
    s.len() == KEY_LEN && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// 只读两个字节：JPEG 的 SOI 标记
fn starts_with_jpeg(path: &Path) -> bool {
    use std::io::Read;

    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic).is_ok() && magic == [0xFF, 0xD8]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一张非 16:9 的图应该被中心裁成 480×270，且四角不是留白
    #[test]
    fn cover_crop_hits_exact_size() {
        let img = image::RgbImage::from_fn(400, 400, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let out = to_cover(image::DynamicImage::ImageRgb8(img));
        assert_eq!(out.dimensions(), (THUMB_W, THUMB_H));
    }

    /// 同一份封面两次调用应当命中同一个缓存文件
    #[test]
    fn ensure_reuses_cache_file() {
        let dir = std::env::temp_dir().join("saferoom-thumb-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cover = dir.join("cover.png");
        image::RgbImage::from_fn(640, 360, |x, _| image::Rgb([x as u8, 40, 90]))
            .save(&cover)
            .unwrap();

        let cache = dir.join("cache");
        let first = ensure(&cache, &cover, Fit::Cover).expect("首张缩略图");
        let second = ensure(&cache, &cover, Fit::Cover).expect("命中缓存");
        assert_eq!(first, second);
        assert!(std::fs::metadata(&first).unwrap().len() > 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 「完整显示」的变体：保比例，长边不超过 480×270 的框，且不裁 —— 4:3 的图
    /// 出来必须是 360×270，而不是被压成 480×270。
    #[test]
    fn full_variant_keeps_aspect() {
        let img = image::RgbImage::from_fn(800, 600, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let out = to_full(image::DynamicImage::ImageRgb8(img));
        assert_eq!(out.dimensions(), (360, 270));
    }

    /// 两种口径必须落在不同文件上，否则切设置会画出上一次的那份
    #[test]
    fn cover_and_full_cache_are_separate() {
        let dir = std::env::temp_dir().join("saferoom-thumb-fit-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cover = dir.join("cover.png");
        image::RgbImage::from_fn(400, 400, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        })
        .save(&cover)
        .unwrap();

        let cache = dir.join("cache");
        let cropped = ensure(&cache, &cover, Fit::Cover).expect("裁切口径");
        let full = ensure(&cache, &cover, Fit::Full).expect("不裁口径");
        assert_ne!(cropped, full);
        assert!(full.file_name().unwrap().to_string_lossy().contains("-full"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /* ---------- 巡检 ---------- */

    /// 单测里的「回收站」：记下被送走的文件，然后才从磁盘上拿掉。
    ///
    /// 真跑 `trash::delete_all` 会把测试垃圾塞进开发机的回收站，而且每次测试都塞；
    /// 这里替身既避免污染，又能断言「没有任何文件是绕过回收站直接消失的」。
    fn fake_trash(
        sink: std::rc::Rc<std::cell::RefCell<Vec<PathBuf>>>,
    ) -> impl Fn(&[PathBuf]) -> Result<(), String> {
        move |paths: &[PathBuf]| {
            for path in paths {
                sink.borrow_mut().push(path.clone());
                let _ = std::fs::remove_file(path);
            }
            Ok(())
        }
    }

    /// 造一个最小可用的库：`<root>/mod.vpk` + `addonimage.png`。
    ///
    /// `live_keys` 是按「扫库 → 找封面」的路子走的，只给一张裸图不算数，
    /// 得让封面挂在某个 vpk 旁边才认。
    fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("mod.vpk"), b"not a real vpk").unwrap();
        let cover = root.join("addonimage.png");
        image::RgbImage::from_fn(400, 400, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        })
        .save(&cover)
        .unwrap();
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        (root, cover, cache)
    }

    /// 源封面还在、键对得上的都留着；源图一改（键变了）旧的那份就成了野的
    #[test]
    fn sweep_keeps_live_and_drops_orphans() {
        let (root, cover, cache) = setup("saferoom-sweep-orphan");
        let sink = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let trash = fake_trash(sink.clone());

        let live = ensure(&cache, &cover, Fit::Cover).unwrap();
        let keys = live_keys(&[root.clone()]);

        let report = sweep_with(&cache, &keys, true, TMP_GRACE, &trash);
        assert_eq!(report.kept, 1);
        assert_eq!(report.removed(), 0);
        assert!(live.exists(), "源图还在，缓存不该被删");
        assert!(sink.borrow().is_empty(), "没什么可清的，就不该碰回收站");

        // 换成一张内容不同的封面：大小或 mtime 变了，键就变了
        std::thread::sleep(std::time::Duration::from_millis(20));
        image::RgbImage::from_fn(320, 320, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 200])
        })
        .save(&cover)
        .unwrap();
        let keys = live_keys(&[root.clone()]);
        let report = sweep_with(&cache, &keys, true, TMP_GRACE, &trash);
        assert_eq!(report.orphan, 1, "旧键不该再留着");
        assert!(!live.exists());
        assert!(report.freed > 0);
        assert_eq!(sink.borrow().as_slice(), [live.clone()], "要走回收站，不能硬删");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// 没有任何位置选「完整显示」时，`-full` 那份没人会读，清掉；裁切版留着
    #[test]
    fn sweep_drops_unused_full_variant() {
        let (root, cover, cache) = setup("saferoom-sweep-full");
        let sink = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let trash = fake_trash(sink.clone());

        let cropped = ensure(&cache, &cover, Fit::Cover).unwrap();
        let full = ensure(&cache, &cover, Fit::Full).unwrap();
        let keys = live_keys(&[root.clone()]);

        let report = sweep_with(&cache, &keys, true, TMP_GRACE, &trash);
        assert_eq!(report.kept, 2, "还有位置要完整显示，两份都留");
        assert!(sink.borrow().is_empty());

        let report = sweep_with(&cache, &keys, false, TMP_GRACE, &trash);
        assert_eq!(report.unused_full, 1);
        assert_eq!(report.kept, 1);
        assert!(cropped.exists());
        assert!(!full.exists());
        assert_eq!(sink.borrow().as_slice(), [full.clone()]);

        let _ = std::fs::remove_dir_all(&root);
    }

    /// 同一张封面用不同写法的路径传进来，必须落到同一个缓存文件上。
    ///
    /// 命令层传的是 `canonicalize` 过的路径（Windows 上带 `\\?\` 前缀），巡检那边
    /// 是现拼的原始路径。不先把路径规范化就算键，两边会算出两个键 —— 巡检会把
    /// 正在用的缓存当成野的删掉（这版之前踩过一次，实机上是整个目录被清空）。
    #[test]
    fn key_is_stable_across_path_forms() {
        let (root, cover, cache) = setup("saferoom-sweep-pathform");

        let raw = ensure(&cache, &cover, Fit::Cover).expect("原始路径");
        let canonical = std::fs::canonicalize(&cover).expect("规范路径");
        let via_canonical = ensure(&cache, &canonical, Fit::Cover).expect("规范路径");

        assert_eq!(raw, via_canonical);

        let _ = std::fs::remove_dir_all(&root);
    }

    /// 半成品、认不出的名字、坏文件都要清；宽限期内的 `.tmp` 不能动，
    /// 而且清掉的每一个都得走回收站
    #[test]
    fn sweep_drops_junk_but_spares_fresh_tmp() {
        let (root, cover, cache) = setup("saferoom-sweep-junk");
        let sink = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let trash = fake_trash(sink.clone());

        let live = ensure(&cache, &cover, Fit::Cover).unwrap();
        let keys = live_keys(&[root.clone()]);

        let fresh_tmp = cache.join(format!("{}.jpg.tmp", "a".repeat(KEY_LEN)));
        std::fs::write(&fresh_tmp, b"half").unwrap();

        let empty = cache.join(format!("{}.jpg", "b".repeat(KEY_LEN)));
        std::fs::write(&empty, b"").unwrap();

        let not_jpeg = cache.join(format!("{}.jpg", "c".repeat(KEY_LEN)));
        std::fs::write(&not_jpeg, b"not a jpeg at all").unwrap();

        let strange = cache.join("readme.txt");
        std::fs::write(&strange, b"hand written").unwrap();

        // 宽限期为零：原有的 `.tmp` 立刻算过期
        let mut keep = keys.clone();
        for name in ["b", "c"] {
            keep.insert(name.repeat(KEY_LEN));
        }
        let report = sweep_with(&cache, &keep, true, Duration::ZERO, &trash);

        assert_eq!(report.kept, 1, "只有正常那张留下");
        assert!(live.exists());
        assert!(report.stale_tmp >= 1, "过期的半成品要清");
        assert!(!fresh_tmp.exists());
        assert!(report.broken >= 2, "空文件和假 JPEG 都算坏");
        assert!(!empty.exists() && !not_jpeg.exists());
        assert!(strange.exists(), "不认识的文件不归巡检管");

        let touched = sink.borrow().clone();
        assert_eq!(touched.len(), report.removed(), "清掉几个就该送走几个");
        assert!(touched.contains(&fresh_tmp) && touched.contains(&empty));
        assert!(touched.contains(&not_jpeg));
        assert!(!touched.contains(&live) && !touched.contains(&strange));

        let _ = std::fs::remove_dir_all(&root);
    }
}
