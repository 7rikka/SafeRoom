//! 清单分享码的二维码生成与识别（对应主线 `ModListsDialog.vue` 的 qrcode-generator / jsQR）。
//!
//! 生成用 `qrcode`（容错 M，太长退到 L），白底 + 四周静区，保存成 PNG 给手机扫；
//! 识别用 `rqrr`，图片先缩到 1024 以内并转灰度，避免手机大截图解码卡顿。

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use qrcode::QrCode;

/// 把分享码画成 220px 以上、白底带静区的 PNG
pub fn render_png(code: &str) -> Result<Vec<u8>, String> {
    let qr = QrCode::new(code)
        .or_else(|_| QrCode::with_error_correction_level(code, qrcode::EcLevel::M))
        .map_err(|e| format!("分享码太长，一屏二维码放不下：{e}"))?;
    let img = qr
        .render::<Rgb<u8>>()
        .quiet_zone(true)
        .min_dimensions(220, 220)
        .light_color(Rgb([255, 255, 255]))
        .dark_color(Rgb([20, 20, 20]))
        .build();
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(img)
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| format!("二维码渲染失败：{e}"))?;
    Ok(out.into_inner())
}

/// 从 PNG / JPG 图片里识别分享码
pub fn decode_image(bytes: &[u8]) -> Result<String, String> {
    let img = image::load_from_memory(bytes).map_err(|_| "这张图打不开，换一张清晰、没裁切的试试".to_owned())?;
    let mut img = img;
    let (w, h) = (img.width(), img.height());
    let longest = w.max(h);
    if longest > 1024 {
        let scale = 1024.0 / longest as f32;
        img = img.resize((w as f32 * scale) as u32, (h as f32 * scale) as u32, image::imageops::FilterType::Triangle);
    }
    let gray = img.to_luma8();
    let (gw, gh) = (gray.width() as usize, gray.height() as usize);
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(gw, gh, |x, y| {
        gray.get_pixel(x as u32, y as u32)[0]
    });
    for grid in prepared.detect_grids() {
        if let Ok((_, text)) = grid.decode() {
            return Ok(text);
        }
    }
    Err("这张图里没认出二维码，换一张清晰、没裁切的试试".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_roundtrip() {
        let code = "SR1:hello-qr-test";
        let png = render_png(code).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert_eq!(decode_image(&png).unwrap(), code);
    }
}
