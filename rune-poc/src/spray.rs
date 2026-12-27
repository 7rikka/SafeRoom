//! 喷漆制作：图片 → VTF + VMT → VPK。
//!
//! VTF 头部结构与 VTFLib 默认行为对齐（7.1 为 64 字节头，7.2+ 为 80 字节头，
//! 7.3/7.4 追加资源目录；缩略图固定 DXT1 且边长 ≤16；mip 链最小级在前、mip0 在最后）。

use std::fs;
use std::path::{Path, PathBuf};

pub const L4D2_SPRAY_LIMIT: usize = 512 * 1024;

const VTF_SIGNATURE: &[u8; 4] = b"VTF\0";
const VTF_HEADER_SIZE: u32 = 80;
const VTF_HEADER_SIZE_V71: u32 = 64;
const FORMAT_RGBA8888: u32 = 0;
const FORMAT_BGR888: u32 = 3;
const FORMAT_BGRA8888: u32 = 12;
const FORMAT_DXT1: u32 = 13;
const FORMAT_DXT1_ONEBITALPHA: u32 = 20;
const FORMAT_DXT5: u32 = 15;
const FLAG_EIGHT_BIT_ALPHA: u32 = 0x2000;
const FLAG_ONE_BIT_ALPHA: u32 = 0x1000;
const FLAG_NO_MIP: u32 = 0x0100;
const FLAG_NO_LOD: u32 = 0x0200;
const RSRC_TAG_IMAGE: u32 = 0x30;
const RSRC_TAG_LOW_RES: u32 = 0x01;
const BLOCK: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Dxt1,
    Dxt1OneBitAlpha,
    Dxt5,
    Bgra8888,
    Rgba8888,
    Bgr888,
}

impl PixelFormat {
    pub fn from_key(s: &str) -> Option<Self> {
        Some(match s {
            "dxt1" => Self::Dxt1,
            "dxt1a" => Self::Dxt1OneBitAlpha,
            "dxt5" => Self::Dxt5,
            "bgra8888" => Self::Bgra8888,
            "rgba8888" => Self::Rgba8888,
            "bgr888" => Self::Bgr888,
            _ => return None,
        })
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Dxt1 => "dxt1",
            Self::Dxt1OneBitAlpha => "dxt1a",
            Self::Dxt5 => "dxt5",
            Self::Bgra8888 => "bgra8888",
            Self::Rgba8888 => "rgba8888",
            Self::Bgr888 => "bgr888",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Dxt1 => "DXT1",
            Self::Dxt1OneBitAlpha => "DXT1 单比特透明",
            Self::Dxt5 => "DXT5",
            Self::Bgra8888 => "BGRA8888",
            Self::Rgba8888 => "RGBA8888",
            Self::Bgr888 => "BGR888",
        }
    }
    fn code(self) -> u32 {
        match self {
            Self::Dxt1 => FORMAT_DXT1,
            Self::Dxt1OneBitAlpha => FORMAT_DXT1_ONEBITALPHA,
            Self::Dxt5 => FORMAT_DXT5,
            Self::Bgra8888 => FORMAT_BGRA8888,
            Self::Rgba8888 => FORMAT_RGBA8888,
            Self::Bgr888 => FORMAT_BGR888,
        }
    }
    pub fn is_compressed(self) -> bool {
        matches!(self, Self::Dxt1 | Self::Dxt1OneBitAlpha | Self::Dxt5)
    }
    fn block_bytes(self) -> usize {
        if self == Self::Dxt5 {
            16
        } else {
            8
        }
    }
    fn bytes_per_pixel(self) -> usize {
        if self == Self::Bgr888 {
            3
        } else {
            4
        }
    }
    pub fn level_bytes(self, w: usize, h: usize) -> usize {
        if self.is_compressed() {
            let bw = w.div_ceil(BLOCK);
            let bh = h.div_ceil(BLOCK);
            bw * bh * self.block_bytes()
        } else {
            w * h * self.bytes_per_pixel()
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum VtfVersion {
    V71,
    V72,
    V73,
    V74,
}

impl VtfVersion {
    pub fn from_key(s: &str) -> Option<Self> {
        Some(match s {
            "7.1" => Self::V71,
            "7.2" | "" => Self::V72,
            "7.3" => Self::V73,
            "7.4" => Self::V74,
            _ => return None,
        })
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::V71 => "7.1",
            Self::V72 => "7.2",
            Self::V73 => "7.3",
            Self::V74 => "7.4",
        }
    }
    fn minor(self) -> u32 {
        match self {
            Self::V71 => 1,
            Self::V72 => 2,
            Self::V73 => 3,
            Self::V74 => 4,
        }
    }
    fn has_resource_dir(self) -> bool {
        matches!(self, Self::V73 | Self::V74)
    }
    fn header_size(self, num_resources: u32) -> u32 {
        match self {
            Self::V71 => VTF_HEADER_SIZE_V71,
            Self::V72 => VTF_HEADER_SIZE,
            Self::V73 | Self::V74 => VTF_HEADER_SIZE + 8 * num_resources,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Cover,
    Contain,
    Stretch,
}

impl Fit {
    pub fn from_key(s: &str) -> Self {
        match s {
            "contain" => Self::Contain,
            "stretch" => Self::Stretch,
            _ => Self::Cover,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Contain => "contain",
            Self::Stretch => "stretch",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Cover => "裁剪铺满",
            Self::Contain => "完整留边",
            Self::Stretch => "拉伸变形",
        }
    }
}

#[derive(Clone)]
pub struct Source {
    pub path: String,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

pub struct SprayOpts {
    pub name: String,
    pub title: String,
    pub author: String,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub version: VtfVersion,
    pub mipmaps: bool,
    pub shader: String,
    pub translucent: bool,
    pub ignore_z: bool,
    pub fit: Fit,
    pub write_vmt: bool,
    pub cover: bool,
    /// 动图喷漆：多帧 VTF + AnimatedTexture 代理 VMT（与主线 `SprayOptions.animated` 对齐）
    pub animated: bool,
    /// 动画帧率（fps），仅 animated && frames.len() > 1 时写入 VMT
    pub frame_rate: u32,
    /// 动图帧像素（每项都是 width×height×4 RGBA）；空则用单张 `Source`
    pub frames: Vec<Vec<u8>>,
    pub out_path: PathBuf,
}

pub struct Built {
    pub vtf: Vec<u8>,
    pub vmt: String,
    pub manifest: String,
    pub addoninfo: String,
    pub cover: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

pub struct SprayOutput {
    pub path: String,
    pub bytes: usize,
    pub entries: usize,
    pub vtf_bytes: usize,
    pub warnings: Vec<String>,
}

pub fn sanitize_name(raw: &str) -> Result<String, String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('_').to_string();
    if cleaned.is_empty() {
        return Err("贴图名不能为空，只能用英文、数字、下划线".to_string());
    }
    if cleaned.len() > 48 {
        return Err("贴图名太长（最多 48 个字符）".to_string());
    }
    Ok(cleaned)
}

pub fn load_image(path: &Path) -> Result<Source, String> {
    if !path.is_file() {
        return Err(format!("找不到图片文件：{}", path.display()));
    }
    let reader = image::ImageReader::open(path)
        .map_err(|e| format!("打不开图片：{e}"))?
        .with_guessed_format()
        .map_err(|e| format!("无法判断图片格式：{e}"))?;
    let img = reader
        .decode()
        .map_err(|e| format!("图片解码失败：{e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    if w == 0 || h == 0 {
        return Err("图片尺寸为 0".into());
    }
    Ok(Source {
        path: path.display().to_string(),
        w,
        h,
        rgba: rgba.into_raw(),
    })
}

/// 把源图按 `fit` 适配到目标尺寸，输出 `w*h*4` RGBA
pub fn fit_source(src: &Source, tw: u32, th: u32, fit: Fit) -> Vec<u8> {
    let sw = src.w as usize;
    let sh = src.h as usize;
    let tw = tw as usize;
    let th = th as usize;
    let src_img = image::RgbaImage::from_raw(src.w, src.h, src.rgba.clone()).unwrap();

    let out = match fit {
        Fit::Stretch => {
            image::imageops::resize(&src_img, tw as u32, th as u32, image::imageops::FilterType::Triangle)
        }
        Fit::Cover => {
            let sx = tw as f64 / sw as f64;
            let sy = th as f64 / sh as f64;
            let scale = sx.max(sy);
            let rw = ((sw as f64 * scale).round() as u32).max(tw as u32);
            let rh = ((sh as f64 * scale).round() as u32).max(th as u32);
            let resized = image::imageops::resize(&src_img, rw, rh, image::imageops::FilterType::Triangle);
            let ox = (rw as i64 - tw as i64) / 2;
            let oy = (rh as i64 - th as i64) / 2;
            image::imageops::crop_imm(&resized, ox.max(0) as u32, oy.max(0) as u32, tw as u32, th as u32)
                .to_image()
        }
        Fit::Contain => {
            let mut canvas = image::RgbaImage::from_pixel(tw as u32, th as u32, image::Rgba([0, 0, 0, 0]));
            let sx = tw as f64 / sw as f64;
            let sy = th as f64 / sh as f64;
            let scale = sx.min(sy);
            let rw = ((sw as f64 * scale).round() as u32).max(1);
            let rh = ((sh as f64 * scale).round() as u32).max(1);
            let resized = image::imageops::resize(&src_img, rw, rh, image::imageops::FilterType::Triangle);
            let ox = (tw as i64 - rw as i64) / 2;
            let oy = (th as i64 - rh as i64) / 2;
            image::imageops::replace(&mut canvas, &resized, ox, oy);
            canvas
        }
    };
    out.into_raw()
}

fn encode_cover(src: &Source) -> Option<Vec<u8>> {
    // 封面：256x256 居中裁剪的 JPEG
    let rgba = fit_source(src, 256, 256, Fit::Cover);
    let img = image::RgbaImage::from_raw(256, 256, rgba)?;
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 86);
    enc.encode_image(&rgb).ok()?;
    Some(out)
}

/// 社区「高清喷漆」尺寸（1020×1020）的放行条件（与主线 `spray.rs::non_pot_allowed` 一致）。
///
/// 1020×1020 = 255×255 个 DXT1 块 = 520200 B，加 80 字节头仍在 512 KB 以下；
/// 非 2 的幂没法逐级减半，所以只允许 DXT1 / DXT1 单比特透明 + 无 mipmap。
fn non_pot_allowed(w: usize, h: usize, format: PixelFormat, mipmaps: bool) -> bool {
    matches!(format, PixelFormat::Dxt1 | PixelFormat::Dxt1OneBitAlpha)
        && !mipmaps
        && w % BLOCK == 0
        && h % BLOCK == 0
        && w * h <= 1024 * 1024
}

pub fn check_dimensions(w: usize, h: usize, format: PixelFormat, mipmaps: bool) -> Result<(), String> {
    if w == 0 || h == 0 {
        return Err("图片尺寸为 0".into());
    }
    if w > 4096 || h > 4096 {
        return Err(format!("VTF 单边最大 4096px（现在是 {w}x{h}）"));
    }
    let is_pot = w.is_power_of_two() && h.is_power_of_two();
    if !is_pot && !non_pot_allowed(w, h, format, mipmaps) {
        return Err(format!(
            "VTF 要求宽高都是 2 的幂（现在是 {w}x{h}）。\
             非 2 的幂只有高清喷漆尺寸（如 1020×1020）能用，且必须同时满足：\
             DXT1、关闭 mipmap、宽高是 4 的倍数、不超过 1024×1024 像素"
        ));
    }
    if format.is_compressed() && (w % BLOCK != 0 || h % BLOCK != 0) {
        return Err(format!("DXT 压缩要求宽高是 4 的倍数（现在是 {w}x{h}），请选 ≥64 的尺寸"));
    }
    let _ = mipmaps;
    Ok(())
}

pub fn vtf_size_estimate(
    width: u32,
    height: u32,
    frame_count: u32,
    format: PixelFormat,
    mipmaps: bool,
    version: VtfVersion,
) -> usize {
    let num_res = if version.has_resource_dir() { 2 } else { 0 };
    let header = version.header_size(num_res) as usize;
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return header;
    }
    // 单帧的 mip 链体积：帧数只乘这一份，缩略图是整张贴图共用一张
    let mut per_frame = format.level_bytes(w, h);
    if mipmaps {
        let mip_count = (w.max(h).ilog2() as usize) + 1;
        for m in 1..mip_count {
            per_frame += format.level_bytes((w >> m).max(1), (h >> m).max(1));
        }
    }
    let (mut tw, mut th) = (w, h);
    while tw > 16 || th > 16 {
        tw = (tw / 2).max(1);
        th = (th / 2).max(1);
    }
    let thumb = PixelFormat::Dxt1.level_bytes(tw, th);
    header + per_frame * frame_count.max(1) as usize + thumb
}

/// 512 KB 上限内能塞下多少帧（与主线 `budgetFrames()` 同口径，留 128 字节给头）。
pub fn budget_frames(
    width: u32,
    height: u32,
    format: PixelFormat,
    mipmaps: bool,
    version: VtfVersion,
) -> usize {
    // 单帧 mip 链数据 = 单帧总估计 - 头 - 共用缩略图
    let num_res = if version.has_resource_dir() { 2 } else { 0 };
    let header = version.header_size(num_res) as usize;
    let (mut tw, mut th) = (width as usize, height as usize);
    while tw > 16 || th > 16 {
        tw = (tw / 2).max(1);
        th = (th / 2).max(1);
    }
    let thumb = PixelFormat::Dxt1.level_bytes(tw, th);
    let per = vtf_size_estimate(width, height, 1, format, mipmaps, version)
        .saturating_sub(header + thumb);
    if per == 0 {
        return 1;
    }
    ((L4D2_SPRAY_LIMIT - 128) / per).max(1)
}

/// 2x2 盒式降采样
fn downsample(rgba: &[u8], w: usize, h: usize) -> (usize, usize, Vec<u8>) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0u32; 4];
            let mut cnt = 0u32;
            for dy in 0..2 {
                let sy = (y * 2 + dy).min(h - 1);
                for dx in 0..2 {
                    let sx = (x * 2 + dx).min(w - 1);
                    let i = (sy * w + sx) * 4;
                    for c in 0..4 {
                        acc[c] += rgba[i + c] as u32;
                    }
                    cnt += 1;
                }
            }
            let o = (y * nw + x) * 4;
            for c in 0..4 {
                out[o + c] = ((acc[c] + cnt / 2) / cnt) as u8;
            }
        }
    }
    (nw, nh, out)
}

fn compute_image_reflectivity(rgba: &[u8], w: usize, h: usize) -> [f32; 3] {
    let mut table = [0.0f32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        *slot = (i as f32 / 255.0).powf(2.2);
    }
    let mut sums = [0.0f32; 3];
    let row_inv = 1.0f32 / w as f32;
    for y in 0..h {
        let mut row = [0.0f32; 3];
        for x in 0..w {
            let i = (y * w + x) * 4;
            row[0] += table[rgba[i] as usize];
            row[1] += table[rgba[i + 1] as usize];
            row[2] += table[rgba[i + 2] as usize];
        }
        sums[0] += row[0] * row_inv;
        sums[1] += row[1] * row_inv;
        sums[2] += row[2] * row_inv;
    }
    let col_inv = 1.0f32 / h as f32;
    [sums[0] * col_inv, sums[1] * col_inv, sums[2] * col_inv]
}

fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) >> 3) << 11) | (((g as u16) >> 2) << 5) | ((b as u16) >> 3)
}

fn expand565(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 0x1f) as u8;
    let g = ((c >> 5) & 0x3f) as u8;
    let b = (c & 0x1f) as u8;
    [
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    ]
}

fn color_dist(a: [u8; 3], b: [u8; 3]) -> u32 {
    let dr = a[0] as i32 - b[0] as i32;
    let dg = a[1] as i32 - b[1] as i32;
    let db = a[2] as i32 - b[2] as i32;
    (dr * dr + dg * dg + db * db) as u32
}

fn encode_bc1(block: &[[u8; 4]; 16]) -> [u8; 8] {
    let mut min = [255u8; 3];
    let mut max = [0u8; 3];
    for px in block {
        for c in 0..3 {
            min[c] = min[c].min(px[c]);
            max[c] = max[c].max(px[c]);
        }
    }
    let mut c0 = rgb565(max[0], max[1], max[2]);
    let mut c1 = rgb565(min[0], min[1], min[2]);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let e0 = expand565(c0);
    let e1 = expand565(c1);
    let mut pal = [[0u8; 3]; 4];
    pal[0] = e0;
    pal[1] = e1;
    for c in 0..3 {
        pal[2][c] = ((2 * e0[c] as u32 + e1[c] as u32) / 3) as u8;
        pal[3][c] = ((e0[c] as u32 + 2 * e1[c] as u32) / 3) as u8;
    }
    let mut idx = 0u32;
    for (i, px) in block.iter().enumerate() {
        let p = [px[0], px[1], px[2]];
        let mut best = 0usize;
        let mut bd = u32::MAX;
        for (k, pc) in pal.iter().enumerate() {
            let d = color_dist(p, *pc);
            if d < bd {
                bd = d;
                best = k;
            }
        }
        idx |= (best as u32) << (i * 2);
    }
    let mut out = [0u8; 8];
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..8].copy_from_slice(&idx.to_le_bytes());
    out
}

fn encode_bc3(block: &[[u8; 4]; 16]) -> [u8; 16] {
    let mut a_min = 255u8;
    let mut a_max = 0u8;
    for px in block {
        a_min = a_min.min(px[3]);
        a_max = a_max.max(px[3]);
    }
    let mut out = [0u8; 16];
    out[0] = a_max;
    out[1] = a_min;
    let mut pal = [0u8; 8];
    pal[0] = a_max;
    pal[1] = a_min;
    if a_max > a_min {
        for i in 2..8 {
            let v = ((8 - i) as u32 * a_max as u32 + (i - 1) as u32 * a_min as u32 + 3) / 7;
            pal[i] = v as u8;
        }
    } else {
        for slot in pal.iter_mut().skip(2) {
            *slot = a_min;
        }
    }
    let mut bits = 0u64;
    for (i, px) in block.iter().enumerate() {
        let mut best = 0usize;
        let mut bd = u32::MAX;
        for (k, v) in pal.iter().enumerate() {
            let d = (*v as i32 - px[3] as i32).unsigned_abs();
            if d < bd {
                bd = d;
                best = k;
            }
        }
        bits |= (best as u64) << (i * 3);
    }
    for i in 0..6 {
        out[2 + i] = ((bits >> (i * 8)) & 0xff) as u8;
    }
    let color = encode_bc1(block);
    out[8..16].copy_from_slice(&color);
    out
}

fn pad_tail<T: Copy>(items: &mut [T], filled: usize, width: usize) {
    let mut i = filled;
    let w = width;
    if w > i && w - i > i {
        pad_tail(items, i, w >> 1);
        i = w >> 1;
    }
    let pad = w - i;
    if pad > 0 {
        let head: Vec<T> = items[..pad].to_vec();
        items[i..i + pad].copy_from_slice(&head);
    }
}

fn write_level(out: &mut Vec<u8>, rgba: &[u8], w: usize, h: usize, format: PixelFormat) {
    if format.is_compressed() {
        for by in (0..h).step_by(BLOCK) {
            for bx in (0..w).step_by(BLOCK) {
                let bw = BLOCK.min(w - bx);
                let bh = BLOCK.min(h - by);
                let mut rows = [[[0u8; 4]; BLOCK]; BLOCK];
                for (dy, row) in rows.iter_mut().enumerate().take(bh) {
                    for (dx, cell) in row.iter_mut().enumerate().take(bw) {
                        let i = ((by + dy) * w + bx + dx) * 4;
                        *cell = [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]];
                    }
                    pad_tail(row, bw, BLOCK);
                }
                pad_tail(&mut rows, bh, BLOCK);
                let block: [[u8; 4]; 16] = std::array::from_fn(|i| rows[i / 4][i % 4]);
                if format == PixelFormat::Dxt5 {
                    out.extend_from_slice(&encode_bc3(&block));
                } else {
                    out.extend_from_slice(&encode_bc1(&block));
                }
            }
        }
        return;
    }
    match format {
        PixelFormat::Bgra8888 => {
            for px in rgba.chunks_exact(4) {
                out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        }
        PixelFormat::Rgba8888 => out.extend_from_slice(rgba),
        PixelFormat::Bgr888 => {
            for px in rgba.chunks_exact(4) {
                out.extend_from_slice(&[px[2], px[1], px[0]]);
            }
        }
        _ => unreachable!(),
    }
}

pub fn build_vtf(
    width: u32,
    height: u32,
    rgba: &[u8],
    format: PixelFormat,
    mipmaps: bool,
    version: VtfVersion,
) -> Result<Vec<u8>, String> {
    build_vtf_frames(width, height, &[rgba], format, mipmaps, version)
}

/// 多帧 VTF：`frames` 每项都是 `width*height*4` 的 RGBA，帧顺序即播放顺序。
/// 单帧就是 `build_vtf`；多帧时头部 `frames` 字段写帧数，图像数据按
/// 「最小 mip → mip0，每级内按帧排列」写入，与主线 `build_vtf_with_frames` 一致。
pub fn build_vtf_frames(
    width: u32,
    height: u32,
    frames: &[&[u8]],
    format: PixelFormat,
    mipmaps: bool,
    version: VtfVersion,
) -> Result<Vec<u8>, String> {
    let w = width as usize;
    let h = height as usize;
    check_dimensions(w, h, format, mipmaps)?;
    if frames.is_empty() {
        return Err("至少需要一帧图像".into());
    }
    if frames.len() > u16::MAX as usize {
        return Err(format!("帧数太多：VTF 头部最多 {} 帧", u16::MAX));
    }
    if !(w.is_power_of_two() && h.is_power_of_two()) {
        let est = vtf_size_estimate(width, height, frames.len() as u32, format, false, version);
        if est > L4D2_SPRAY_LIMIT {
            return Err(format!(
                "高清尺寸 {w}x{h} 成品 {} KB，超过 L4D2 喷漆的 512 KB 上限，游戏不会加载",
                est.div_ceil(1024)
            ));
        }
    }
    for (i, f) in frames.iter().enumerate() {
        if f.len() != w * h * 4 {
            return Err(format!(
                "第 {} 帧像素数据长度不对：期望 {}，收到 {}",
                i,
                w * h * 4,
                f.len()
            ));
        }
    }
    let mip_count: usize = if mipmaps {
        (w.max(h).ilog2() as usize) + 1
    } else {
        1
    };

    // 逐帧 mip 链：mip0 在最前
    let mut frame_chains: Vec<Vec<(usize, usize, Vec<u8>)>> = Vec::with_capacity(frames.len());
    for f in frames {
        let mut chain: Vec<(usize, usize, Vec<u8>)> = Vec::with_capacity(mip_count);
        chain.push((w, h, f.to_vec()));
        for _ in 1..mip_count {
            let (pw, ph, prev) = chain.last().unwrap();
            let (nw, nh, next) = downsample(prev, *pw, *ph);
            chain.push((nw, nh, next));
        }
        frame_chains.push(chain);
    }

    // 缩略图：逐次减半到 ≤16，固定 DXT1（整张贴图共用第一帧的缩略图）
    let (thumb_w, thumb_h) = {
        let (mut tw, mut th) = (w, h);
        while tw > 16 || th > 16 {
            tw = (tw / 2).max(1);
            th = (th / 2).max(1);
        }
        (tw, th)
    };
    let thumb_src = match frame_chains[0]
        .iter()
        .find(|(lw, lh, _)| *lw == thumb_w && *lh == thumb_h)
    {
        Some((_, _, px)) => px.clone(),
        None => {
            let (mut cw, mut ch, mut cur) = (w, h, frames[0].to_vec());
            while cw > thumb_w || ch > thumb_h {
                let (nw, nh, next) = downsample(&cur, cw, ch);
                cw = nw;
                ch = nh;
                cur = next;
            }
            cur
        }
    };
    let mut thumb_data = Vec::new();
    write_level(&mut thumb_data, &thumb_src, thumb_w, thumb_h, PixelFormat::Dxt1);

    let mut flags = match format {
        PixelFormat::Dxt5 | PixelFormat::Bgra8888 | PixelFormat::Rgba8888 => FLAG_EIGHT_BIT_ALPHA,
        PixelFormat::Dxt1OneBitAlpha => FLAG_ONE_BIT_ALPHA,
        PixelFormat::Dxt1 | PixelFormat::Bgr888 => 0,
    };
    if !mipmaps {
        flags |= FLAG_NO_MIP | FLAG_NO_LOD;
    }
    let mut reflectivity = [0.0f32; 3];
    for f in frames {
        let [rx, ry, rz] = compute_image_reflectivity(f, w, h);
        reflectivity[0] += rx;
        reflectivity[1] += ry;
        reflectivity[2] += rz;
    }
    let inv = 1.0f32 / frames.len() as f32;
    for v in &mut reflectivity {
        *v *= inv;
    }

    let has_thumb = true;
    let num_resources: u32 = if version.has_resource_dir() {
        if has_thumb {
            2
        } else {
            1
        }
    } else {
        0
    };
    let header_size = version.header_size(num_resources);
    let image_off = header_size as usize + thumb_data.len();

    let mut out = Vec::with_capacity(image_off + w * h * 4 * frames.len());
    out.extend_from_slice(VTF_SIGNATURE);
    out.extend_from_slice(&7u32.to_le_bytes());
    out.extend_from_slice(&version.minor().to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&(width as u16).to_le_bytes());
    out.extend_from_slice(&(height as u16).to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(frames.len() as u16).to_le_bytes()); // frames
    out.extend_from_slice(&0u16.to_le_bytes()); // first frame
    out.extend_from_slice(&[0u8; 4]); // padding0
    for value in reflectivity {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&[0u8; 4]); // padding1
    out.extend_from_slice(&1.0f32.to_le_bytes()); // bumpScale
    out.extend_from_slice(&format.code().to_le_bytes());
    out.push(mip_count as u8);
    out.extend_from_slice(&FORMAT_DXT1.to_le_bytes()); // lowResFormat
    out.push(thumb_w as u8);
    out.push(thumb_h as u8);
    if version != VtfVersion::V71 {
        out.extend_from_slice(&1u16.to_le_bytes()); // depth
        out.extend_from_slice(&[0u8; 3]); // padding2
        out.extend_from_slice(&num_resources.to_le_bytes());
        out.extend_from_slice(&[0u8; 8]); // padding3
    } else {
        out.push(0);
    }
    if version.has_resource_dir() {
        if has_thumb {
            out.extend_from_slice(&RSRC_TAG_LOW_RES.to_le_bytes());
            out.extend_from_slice(&header_size.to_le_bytes());
        }
        out.extend_from_slice(&RSRC_TAG_IMAGE.to_le_bytes());
        out.extend_from_slice(&(image_off as u32).to_le_bytes());
    }
    debug_assert_eq!(out.len(), header_size as usize);
    out.extend_from_slice(&thumb_data);
    for level in (0..mip_count).rev() {
        for chain in &frame_chains {
            let (lw, lh, pixels) = &chain[level];
            write_level(&mut out, pixels, *lw, *lh, format);
        }
    }
    Ok(out)
}

fn escape_kv(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn build_vmt(opts: &SprayOpts, name: &str) -> String {
    let shader = match opts.shader.as_str() {
        "DecalModulate" => "DecalModulate",
        "LightmappedGeneric" => "LightmappedGeneric",
        _ => "UnlitGeneric",
    };
    let mut out = format!("\"{shader}\"\n{{\n");
    out.push_str(&format!("\t\"$basetexture\" \"vgui/logos/{name}\"\n"));
    if opts.translucent {
        out.push_str("\t\"$translucent\" \"1\"\n");
        out.push_str("\t\"$vertexalpha\" \"1\"\n");
        out.push_str("\t\"$vertexcolor\" \"1\"\n");
        out.push_str("\t\"$alpha\" \"1\"\n");
    }
    if opts.ignore_z {
        out.push_str("\t\"$ignorez\" \"1\"\n");
    }
    if shader == "UnlitGeneric" {
        out.push_str("\t\"$nolod\" \"1\"\n");
    }
    if opts.animated && opts.frames.len() > 1 {
        let rate = if opts.frame_rate == 0 { 10 } else { opts.frame_rate };
        out.push_str("\t\"Proxies\"\n\t{\n");
        out.push_str("\t\t\"AnimatedTexture\"\n\t\t{\n");
        out.push_str("\t\t\t\"animatedTextureVar\" \"$basetexture\"\n");
        out.push_str("\t\t\t\"animatedTextureFrameNumVar\" \"$frame\"\n");
        out.push_str(&format!("\t\t\t\"animatedTextureFrameRate\" \"{rate}\"\n"));
        out.push_str("\t\t}\n\t}\n");
    }
    out.push_str("}\n");
    out
}

pub fn build_manifest(label: &str, name: &str) -> String {
    format!(
        "sprays_manifest\n{{\n\n        \"{}\"\t\t        \"{name}.vtf\"\n\n}}\n",
        escape_kv(label)
    )
}

pub fn build_addoninfo(title: &str, author: &str) -> String {
    format!(
        "\"AddonInfo\"\n{{\n\t\"addonTitle\" \"{}\"\n\t\"addonAuthor\" \"{}\"\n\t\"addonVersion\" \"1.0\"\n\t\"addonTag\" \"Spray\"\n\t\"addonDesc\" \"由安全屋 SafeRoom 喷漆工具生成\"\n}}\n",
        escape_kv(title),
        escape_kv(author),
    )
}

pub fn build(src: &Source, opts: &SprayOpts) -> Result<Built, String> {
    let name = sanitize_name(&opts.name)?;
    check_dimensions(
        opts.width as usize,
        opts.height as usize,
        opts.format,
        opts.mipmaps,
    )?;
    let owned: Vec<Vec<u8>>;
    let frames: Vec<&[u8]> = if !opts.frames.is_empty() {
        opts.frames.iter().map(|f| f.as_slice()).collect()
    } else {
        owned = vec![fit_source(src, opts.width, opts.height, opts.fit)];
        owned.iter().map(|f| f.as_slice()).collect()
    };
    let vtf = build_vtf_frames(
        opts.width,
        opts.height,
        &frames,
        opts.format,
        opts.mipmaps,
        opts.version,
    )?;
    let vmt = build_vmt(opts, &name);
    let label = if opts.title.trim().is_empty() {
        name.clone()
    } else {
        opts.title.trim().to_string()
    };
    let manifest = build_manifest(&label, &name);
    let title = if opts.title.trim().is_empty() {
        name.clone()
    } else {
        opts.title.trim().to_string()
    };
    let author = if opts.author.trim().is_empty() {
        "安全屋 SafeRoom".to_string()
    } else {
        opts.author.trim().to_string()
    };
    let addoninfo = build_addoninfo(&title, &author);
    let cover = if opts.cover {
        encode_cover(src)
    } else {
        None
    };
    Ok(Built {
        vtf,
        vmt,
        manifest,
        addoninfo,
        cover,
        width: opts.width,
        height: opts.height,
    })
}

pub fn pack_entries(built: &Built, opts: &SprayOpts) -> Result<Vec<(String, Vec<u8>)>, String> {
    let name = sanitize_name(&opts.name)?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    entries.push((format!("materials/vgui/logos/{name}.vtf"), built.vtf.clone()));
    if opts.write_vmt {
        entries.push((
            format!("materials/vgui/logos/{name}.vmt"),
            built.vmt.clone().into_bytes(),
        ));
    }
    entries.push((
        "scripts/sprays_manifest.txt".to_string(),
        built.manifest.clone().into_bytes(),
    ));
    entries.push(("addoninfo.txt".to_string(), built.addoninfo.clone().into_bytes()));
    if let Some(cover) = &built.cover {
        entries.push(("addonimage.jpg".to_string(), cover.clone()));
    }
    Ok(entries)
}

pub fn write_vpk(built: &Built, opts: &SprayOpts) -> Result<SprayOutput, String> {
    let entries = pack_entries(built, opts)?;
    let out_path = &opts.out_path;
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("创建输出目录失败 {}：{e}", parent.display()))?;
        }
    }
    crate::vpk::pack(out_path, &entries)?;
    let bytes = fs::metadata(out_path).map(|m| m.len() as usize).unwrap_or(0);
    Ok(SprayOutput {
        path: out_path.display().to_string(),
        bytes,
        entries: entries.len(),
        vtf_bytes: built.vtf.len(),
        warnings: warnings_for(built, opts),
    })
}

pub fn write_files(built: &Built, opts: &SprayOpts, dir: &Path) -> Result<SprayOutput, String> {
    let name = sanitize_name(&opts.name)?;
    fs::create_dir_all(dir).map_err(|e| format!("创建导出目录失败 {}：{e}", dir.display()))?;
    let mut total = 0usize;
    let vtf_path = dir.join(format!("{name}.vtf"));
    fs::write(&vtf_path, &built.vtf).map_err(|e| format!("写入 VTF 失败：{e}"))?;
    total += built.vtf.len();
    let mut entries = 1usize;
    if opts.write_vmt {
        let vmt_path = dir.join(format!("{name}.vmt"));
        fs::write(&vmt_path, built.vmt.as_bytes()).map_err(|e| format!("写入 VMT 失败：{e}"))?;
        total += built.vmt.len();
        entries += 1;
    }
    Ok(SprayOutput {
        path: dir.display().to_string(),
        bytes: total,
        entries,
        vtf_bytes: built.vtf.len(),
        warnings: warnings_for(built, opts),
    })
}

fn warnings_for(built: &Built, opts: &SprayOpts) -> Vec<String> {
    let mut out = Vec::new();
    if built.vtf.len() > L4D2_SPRAY_LIMIT {
        out.push(format!(
            "VTF 有 {} KB，超过 L4D2 喷漆上限 512 KB，游戏可能不加载；建议改用 DXT1/DXT5 压缩或降低尺寸",
            built.vtf.len() / 1024
        ));
    }
    if !opts.write_vmt {
        out.push("未生成 VMT：包里只有贴图，游戏不会自动加载这张喷漆".to_owned());
    }
    if opts.animated && opts.frames.len() > 1 {
        out.push("动图属实验性功能：L4D2 的 decal 贴图对多帧支持有限，若游戏里只显示第一帧属正常现象".to_owned());
    }
    out
}

// ---------------------------------------------------------------------------
// 动图抽帧（GIF / WebP / APNG），对齐主线 ToolboxView.vue 的 ImageDecoder 路径

/// 抽帧方式：自动按预算均分，或手动指定起始帧 / 帧数 / 步进。
#[derive(Clone, Copy, Debug)]
pub enum ExtractMode {
    Auto { max_frames: usize },
    Manual { start: usize, count: usize, step: usize },
}

impl ExtractMode {
    pub fn into_budget(self, budget: usize) -> Self {
        match self {
            Self::Auto { max_frames } => Self::Auto {
                max_frames: max_frames.min(budget).max(1),
            },
            other => other,
        }
    }
}

pub struct DecodedFrames {
    /// 已按目标尺寸和缩放方式适配好的帧（每项 w×h×4 RGBA）
    pub frames: Vec<Source>,
    pub source_frames: usize,
    pub source_fps: u32,
    pub skipped: usize,
}

/// 与主线 `isAnimatedFile` 对齐：扩展名命中即认为可能是动图（APNG 常被报成 image/png）
pub fn is_animated_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".gif") || lower.ends_with(".webp") || lower.ends_with(".apng") || lower.ends_with(".avif")
}

pub fn choose_indices(total: usize, mode: ExtractMode, budget: usize) -> Vec<usize> {
    if total == 0 {
        return Vec::new();
    }
    match mode {
        ExtractMode::Manual { start, count, step } => {
            let mut out = Vec::new();
            let mut i = start;
            let step = step.max(1);
            while out.len() < count && i < total {
                out.push(i);
                i += step;
            }
            out
        }
        ExtractMode::Auto { max_frames } => {
            let cap = max_frames.min(budget).min(total).max(1);
            (0..cap)
                .map(|k| {
                    if cap == 1 {
                        0
                    } else {
                        ((k as f64 * (total - 1) as f64) / (cap - 1) as f64).round() as usize
                    }
                })
                .collect()
        }
    }
}

/// 按显示时长中位数推算源帧率（与主线 VideoFrame.duration 中位数一致）
fn median_fps(durations_ms: &[f64]) -> u32 {
    if durations_ms.is_empty() {
        return 0;
    }
    let mut sorted = durations_ms.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let mid = sorted[sorted.len() / 2];
    if mid <= 0.0 {
        return 0;
    }
    (1000.0 / mid).round().clamp(1.0, 60.0) as u32
}

const MAX_DECODE_FRAMES: usize = 600;

/// 读取 GIF / WebP / APNG 并按 `mode` 抽帧，输出已适配到 `tw×th` 的 RGBA 帧。
pub fn extract_animated(
    path: &Path,
    mode: ExtractMode,
    tw: u32,
    th: u32,
    fit: Fit,
    budget: usize,
) -> Result<DecodedFrames, String> {
    use image::AnimationDecoder;

    let bytes = fs::read(path).map_err(|e| format!("读取动图失败：{e}"))?;
    let mut all: Vec<(image::RgbaImage, Option<f64>)> = Vec::new();

    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&bytes))
            .map_err(|e| format!("打开 GIF 失败：{e}"))?;
        for fr in dec.into_frames().take(MAX_DECODE_FRAMES) {
            match fr {
                Ok(f) => {
                    let (n, d) = f.delay().numer_denom_ms();
                    let ms = if d > 0 { Some(n as f64 / d as f64) } else { None };
                    all.push((f.into_buffer(), ms));
                }
                Err(_) => continue,
            }
        }
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let dec = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(&bytes))
            .map_err(|e| format!("打开 WebP 失败：{e}"))?;
        for fr in dec.into_frames().take(MAX_DECODE_FRAMES) {
            match fr {
                Ok(f) => {
                    let (n, d) = f.delay().numer_denom_ms();
                    let ms = if d > 0 { Some(n as f64 / d as f64) } else { None };
                    all.push((f.into_buffer(), ms));
                }
                Err(_) => continue,
            }
        }
    } else if bytes.len() >= 8 && bytes[0] == 0x89 && &bytes[1..4] == b"PNG" {
        all = decode_apng(&bytes)?;
    } else {
        return Err("不是支持的动图（GIF / WebP / APNG）".into());
    }

    let total = all.len();
    if total == 0 {
        return Err("动图里没有可用的帧".into());
    }
    let idxs = choose_indices(total, mode, budget);
    let path_str = path.display().to_string();
    let mut frames = Vec::with_capacity(idxs.len());
    let mut durations = Vec::new();
    let mut skipped = 0usize;
    for idx in idxs {
        if let Some((img, ms)) = all.get(idx) {
            if let Some(v) = ms {
                if *v > 0.0 {
                    durations.push(*v);
                }
            }
            let src = Source {
                path: path_str.clone(),
                w: img.width(),
                h: img.height(),
                rgba: img.as_raw().clone(),
            };
            frames.push(Source {
                path: path_str.clone(),
                w: tw,
                h: th,
                rgba: fit_source(&src, tw, th, fit),
            });
        } else {
            skipped += 1;
        }
    }
    Ok(DecodedFrames {
        frames,
        source_frames: total,
        source_fps: median_fps(&durations),
        skipped,
    })
}

fn png_to_rgba8(buf: &[u8], color: png::ColorType, w: usize, h: usize) -> image::RgbaImage {
    use png::ColorType;
    let mut out = image::RgbaImage::new(w as u32, h as u32);
    match color {
        ColorType::Rgba => {
            for (i, px) in out.pixels_mut().enumerate() {
                let j = i * 4;
                if j + 3 < buf.len() {
                    *px = image::Rgba([buf[j], buf[j + 1], buf[j + 2], buf[j + 3]]);
                }
            }
        }
        ColorType::Rgb => {
            for (i, px) in out.pixels_mut().enumerate() {
                let j = i * 3;
                if j + 2 < buf.len() {
                    *px = image::Rgba([buf[j], buf[j + 1], buf[j + 2], 255]);
                }
            }
        }
        ColorType::GrayscaleAlpha => {
            for (i, px) in out.pixels_mut().enumerate() {
                let j = i * 2;
                if j + 1 < buf.len() {
                    *px = image::Rgba([buf[j], buf[j], buf[j], buf[j + 1]]);
                }
            }
        }
        ColorType::Grayscale => {
            for (i, px) in out.pixels_mut().enumerate() {
                if i < buf.len() {
                    *px = image::Rgba([buf[i], buf[i], buf[i], 255]);
                }
            }
        }
        _ => {}
    }
    out
}

/// APNG：`png` crate 的 `next_frame` 给的是原始子帧，需要按 fcTL 的 blend/dispose 合成。
fn decode_apng(bytes: &[u8]) -> Result<Vec<(image::RgbaImage, Option<f64>)>, String> {
    use png::{BlendOp, DisposeOp};
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| format!("解析 APNG 失败：{e}"))?;
    let (w, h) = (reader.info().width as usize, reader.info().height as usize);
    let num_frames = reader
        .info()
        .animation_control
        .map(|a| a.num_frames as usize)
        .unwrap_or(0);
    if num_frames == 0 {
        return Err("这个 PNG 没有动画帧".into());
    }
    let num_frames = num_frames.min(MAX_DECODE_FRAMES);
    let mut canvas = image::RgbaImage::new(w as u32, h as u32);
    let mut out = Vec::with_capacity(num_frames);
    for _ in 0..num_frames {
        let fc = match reader.next_frame_info() {
            Ok(fc) => *fc,
            Err(_) => break,
        };
        let need = reader.output_buffer_size().unwrap_or(0);
        let mut buf = vec![0u8; need];
        let Ok(out_info) = reader.next_frame(&mut buf) else {
            break;
        };
        let color = reader.info().color_type;
        let used = &buf[..out_info.buffer_size()];
        let sub = png_to_rgba8(used, color, fc.width as usize, fc.height as usize);
        let before = canvas.clone();
        let ox = fc.x_offset as i64;
        let oy = fc.y_offset as i64;
        for y in 0..sub.height() as i64 {
            for x in 0..sub.width() as i64 {
                let dx = ox + x;
                let dy = oy + y;
                if dx < 0 || dy < 0 || dx >= w as i64 || dy >= h as i64 {
                    continue;
                }
                let sp = sub.get_pixel(x as u32, y as u32).0;
                let dp = canvas.get_pixel_mut(dx as u32, dy as u32);
                match fc.blend_op {
                    BlendOp::Source => *dp = image::Rgba(sp),
                    BlendOp::Over => {
                        let a = sp[3] as f32 / 255.0;
                        if a >= 1.0 {
                            *dp = image::Rgba(sp);
                        } else if a > 0.0 {
                            let inv = 1.0 - a;
                            dp.0 = [
                                (sp[0] as f32 * a + dp.0[0] as f32 * inv) as u8,
                                (sp[1] as f32 * a + dp.0[1] as f32 * inv) as u8,
                                (sp[2] as f32 * a + dp.0[2] as f32 * inv) as u8,
                                (sp[3] as f32 + dp.0[3] as f32 * inv).min(255.0) as u8,
                            ];
                        }
                    }
                }
            }
        }
        out.push((canvas.clone(), apng_delay_ms(&fc)));
        match fc.dispose_op {
            DisposeOp::None => {}
            DisposeOp::Background => {
                for y in 0..sub.height() as i64 {
                    for x in 0..sub.width() as i64 {
                        let dx = ox + x;
                        let dy = oy + y;
                        if dx >= 0 && dy >= 0 && dx < w as i64 && dy < h as i64 {
                            *canvas.get_pixel_mut(dx as u32, dy as u32) = image::Rgba([0, 0, 0, 0]);
                        }
                    }
                }
            }
            DisposeOp::Previous => canvas = before,
        }
    }
    Ok(out)
}

fn apng_delay_ms(fc: &png::FrameControl) -> Option<f64> {
    if fc.delay_den > 0 {
        Some(fc.delay_num as f64 * 1000.0 / fc.delay_den as f64)
    } else if fc.delay_num > 0 {
        Some(fc.delay_num as f64 * 10.0)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_frame_vtf_header_and_size() {
        let f1 = vec![255u8; 16 * 16 * 4];
        let f2 = vec![0u8; 16 * 16 * 4];
        let vtf = build_vtf_frames(
            16,
            16,
            &[&f1, &f2],
            PixelFormat::Dxt5,
            true,
            VtfVersion::V72,
        )
        .unwrap();
        assert_eq!(&vtf[0..4], b"VTF\0");
        assert_eq!(u16::from_le_bytes([vtf[24], vtf[25]]), 2);
        assert_eq!(
            vtf.len(),
            vtf_size_estimate(16, 16, 2, PixelFormat::Dxt5, true, VtfVersion::V72)
        );
        let one = build_vtf(16, 16, &f1, PixelFormat::Dxt5, true, VtfVersion::V72).unwrap();
        assert_eq!(u16::from_le_bytes([one[24], one[25]]), 1);
        assert_eq!(
            vtf.len() - one.len(),
            vtf_size_estimate(16, 16, 2, PixelFormat::Dxt5, true, VtfVersion::V72)
                - vtf_size_estimate(16, 16, 1, PixelFormat::Dxt5, true, VtfVersion::V72)
        );
    }

    #[test]
    fn budget_respects_l4d2_limit() {
        let budget = budget_frames(256, 256, PixelFormat::Dxt5, true, VtfVersion::V72);
        assert!(budget >= 1);
        assert!(
            vtf_size_estimate(256, 256, budget as u32, PixelFormat::Dxt5, true, VtfVersion::V72)
                <= L4D2_SPRAY_LIMIT
        );
        assert!(
            vtf_size_estimate(
                256,
                256,
                (budget + 1) as u32,
                PixelFormat::Dxt5,
                true,
                VtfVersion::V72
            ) > L4D2_SPRAY_LIMIT
        );
    }

    #[test]
    fn choose_indices_auto_and_manual() {
        assert_eq!(
            choose_indices(10, ExtractMode::Auto { max_frames: 4 }, 10),
            vec![0, 3, 6, 9]
        );
        assert_eq!(
            choose_indices(
                10,
                ExtractMode::Manual {
                    start: 2,
                    count: 3,
                    step: 3
                },
                10
            ),
            vec![2, 5, 8]
        );
    }
}
