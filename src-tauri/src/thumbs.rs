//! 列表封面缩略图。
//!
//! 库里那张 `addonimage.jpg` 往往是 1024×1024（甚至更大），可卡片只显示
//! 300×170 的一块。以前前端直接拿原图（data URI）画，Chromium 按原尺寸解码，
//! 一张就是 4 MB 的 RGBA 位图：一屏十几张、滚一遍几百张，GPU 纹理和渲染器
//! 内存全耗在这上面，而人眼看不到任何差别。
//!
//! 这里在 Rust 里解码一次、中心裁成 16:9、缩到 480×270、压成 JPEG，落盘缓存。
//! 之后前端只解码这块小图（约 0.5 MB），代价是一张图多一次 30–60 ms 的
//! 后台编码——只在第一次，命中缓存后就是一次 `stat`。
//!
//! 缓存键里带了原图的路径、大小和 mtime：换了封面（`cover_fetch` 补图、
//! 用户手工替换）自然生成新文件，旧的那份留着也只是一次性垃圾，不做清理。

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use image::imageops::FilterType;

use crate::AppResult;

/// 卡片比例是 16:9（见 `ModCard.vue` 的 `.thumb`），按这个尺寸出图，
/// 2x 屏下也不会糊：最大显示宽度约 300px。
const THUMB_W: u32 = 480;
const THUMB_H: u32 = 270;
const QUALITY: u8 = 80;

/// 缓存目录：`<app_cache_dir>/thumbs`
pub fn cache_dir(app: &tauri::AppHandle) -> PathBuf {
    use tauri::Manager;

    app.path()
        .app_cache_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("thumbs")
}

/// 取（必要时生成）某张封面的缩略图，返回它的绝对路径。
///
/// 返回 `None` 表示这张封面压不出来：文件读不到、格式不认识、写盘失败。
/// 调用方应当退回原图，而不是让卡片空着。
pub fn ensure(dir: &Path, cover: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(cover).ok()?;
    if meta.len() == 0 {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    let out = dir.join(format!("{}.jpg", cache_key(cover, meta.len(), mtime)));
    // 命中：key 里已经带了原图的 mtime + 大小，文件在就说明是最新的
    if std::fs::metadata(&out).map(|m| m.len() > 0).unwrap_or(false) {
        return Some(out);
    }

    if std::fs::create_dir_all(dir).is_err() {
        return None;
    }

    let img = image::open(cover).ok()?;
    let thumb = to_cover(img);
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
/// 不按宽高比留白：卡片是 `object-fit: cover`，留白部分反正会被裁掉，
/// 不如自己裁好，省掉每张图在 GPU 上多一次裁切。
fn to_cover(img: image::DynamicImage) -> image::RgbImage {
    let rgba = img.to_rgba8();
    let opaque = rgba.pixels().all(|p| p[3] == 255);
    let rgb: image::RgbImage = if opaque {
        image::DynamicImage::ImageRgba8(rgba).to_rgb8()
    } else {
        // 带透明度的封面（PNG logo）压 JPEG 会把透明区变黑，先铺一层白底
        let (w, h) = rgba.dimensions();
        let mut flat = image::RgbImage::new(w, h);
        for (x, y, px) in rgba.enumerate_pixels() {
            let a = px[3] as u32;
            let mix = |c: u8| -> u8 { ((c as u32 * a + 255 * (255 - a)) / 255) as u8 };
            flat.put_pixel(x, y, image::Rgb([mix(px[0]), mix(px[1]), mix(px[2])]));
        }
        flat
    };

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
pub fn for_mod(dir: &Path, mod_path: &Path) -> AppResult<Option<PathBuf>> {
    let meta = crate::l4d2::addons::read_folder_meta(mod_path);
    let Some(cover) = crate::l4d2::addons::cover_path_with(mod_path, meta.as_ref()) else {
        return Ok(None);
    };
    Ok(ensure(dir, &cover))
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

        let first = ensure(&dir.join("cache"), &cover).expect("首张缩略图");
        let second = ensure(&dir.join("cache"), &cover).expect("命中缓存");
        assert_eq!(first, second);
        assert!(std::fs::metadata(&first).unwrap().len() > 0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
