//! 喷漆（spray）制作：RGBA 像素 → VTF + VMT → 打成 VPK 放进库。
//!
//! 为什么不解析 PNG/JPG：解码图片是另一件事，前端 `<canvas>` 本来就拿得到
//! RGBA 像素，直接传 `w*h*4` 字节过来最省事，也避免为此引入图片解码依赖。
//!
//! VTF 头基础长度 80 字节。7.2 版数据紧随其后；7.3/7.4 版在 80 字节基础头之后
//! 追加一个 8 字节的「资源目录」条目（tag=0x30 主图像数据），把图像数据段显式
//! 标出来，`headerSize` 字段相应变成 88。像素按「最小 mip 在前、mip0 在最后」排列。
//! 动图（多帧）时，布局为 mip-major / frame-minor：先某一个 mip 层级的所有帧，
//! 再下一个 mip 层级，依此类推。

use crate::error::{AppError, AppResult};
use crate::l4d2::vpk_write::{write_vpk, PackEntry};

const VTF_SIGNATURE: &[u8; 4] = b"VTF\0";
/// VTF 7.2 的头部长度
const VTF_HEADER_SIZE: u32 = 80;
const IMAGE_FORMAT_RGBA8888: u32 = 0;
const IMAGE_FORMAT_BGR888: u32 = 3;
const IMAGE_FORMAT_BGRA8888: u32 = 12;
/// GPU 块压缩格式（VTF 的 imageFormat 枚举值，跨引擎分支稳定）
const IMAGE_FORMAT_DXT1: u32 = 13;
const IMAGE_FORMAT_DXT5: u32 = 15;
/// TEXTUREFLAGS_EIGHTBITALPHA
const FLAG_EIGHT_BIT_ALPHA: u32 = 0x2000;
/// TEXTUREFLAGS_ONEBITALPHA
const FLAG_ONE_BIT_ALPHA: u32 = 0x1000;
/// VTF 规范：宽高为 2 的幂， Source 引擎分支常规上限 4096
const MAX_VTF_SIZE: usize = 4096;
/// 块压缩按 4x4 编码，宽高必须是 4 的倍数
const BLOCK_SIZE: usize = 4;
/// 7.3+ 资源目录里「主图像数据」资源的 tag（3 字节，小端 u24）
const RSRC_TAG_IMAGE: [u8; 3] = [0x30, 0x00, 0x00];
/// L4D2 喷漆 VTF 的实际上限（超出游戏不会加载）；UI 用它给警告
pub const L4D2_SPRAY_LIMIT: usize = 512 * 1024;

/// VTF 文件格式版本。
///
/// - 7.2：Source 早期分支（含 L4D2）最稳妥的选择，80 字节头 + 数据紧随其后。
/// - 7.3/7.4：Source 2013+ 工具链期望的写法，80 字节基础头之后追加 8 字节
///   「资源目录」条目（一条主图像数据，tag=0x30），`headerSize` 字段变成 88。
///
/// 7.3 与 7.4 结构完全相同，只是 minor 号不同（7.4 加了对更新的像素格式支持，
/// 我们用的 DXT1/DXT5/BGRA/BGR 在两者里都能写）。默认 7.2，因为喷漆这条路
/// 在所有分支上都吃 7.2，而部分老引擎读不懂带资源目录的 7.3+。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VtfVersion {
    #[default]
    V7_2,
    V7_3,
    V7_4,
}

impl VtfVersion {
    /// 解析前端传来的字符串（`"7.2"` / `"7.3"` / `"7.4"`，空串走默认 7.2）
    pub fn parse(raw: &str) -> AppResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "7.2" | "72" | "v7.2" => Ok(Self::V7_2),
            "7.3" | "73" | "v7.3" => Ok(Self::V7_3),
            "7.4" | "74" | "v7.4" => Ok(Self::V7_4),
            other => Err(AppError::other(format!(
                "不支持的 VTF 版本：{other}（可选 7.2 / 7.3 / 7.4）"
            ))),
        }
    }

    pub fn major(self) -> u32 {
        7
    }

    pub fn minor(self) -> u32 {
        match self {
            Self::V7_2 => 2,
            Self::V7_3 => 3,
            Self::V7_4 => 4,
        }
    }

    /// 7.3+ 在 80 字节基础头之后写资源目录（我们只写一条主图像数据，8 字节）
    pub fn has_resource_dir(self) -> bool {
        matches!(self, Self::V7_3 | Self::V7_4)
    }

    /// 完整头大小（基础 80 + 资源目录），写进 VTF 的 headerSize 字段
    pub fn header_size(self) -> u32 {
        if self.has_resource_dir() {
            VTF_HEADER_SIZE + 8
        } else {
            VTF_HEADER_SIZE
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bgra8888,
    Bgr888,
    Rgba8888,
    /// BC1，8 字节/4x4 块，不带 8-bit 通道（适合不透明喷漆）
    Dxt1,
    /// BC3，16 字节/4x4 块，带插值 alpha（适合透明喷漆）
    Dxt5,
}

impl PixelFormat {
    pub fn parse(raw: &str) -> AppResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "bgra8888" => Ok(Self::Bgra8888),
            "bgr888" => Ok(Self::Bgr888),
            "rgba8888" => Ok(Self::Rgba8888),
            "dxt1" | "bc1" => Ok(Self::Dxt1),
            "dxt5" | "bc3" => Ok(Self::Dxt5),
            other => Err(AppError::other(format!("不支持的像素格式: {other}"))),
        }
    }

    fn code(self) -> u32 {
        match self {
            Self::Bgra8888 => IMAGE_FORMAT_BGRA8888,
            Self::Bgr888 => IMAGE_FORMAT_BGR888,
            Self::Rgba8888 => IMAGE_FORMAT_RGBA8888,
            Self::Dxt1 => IMAGE_FORMAT_DXT1,
            Self::Dxt5 => IMAGE_FORMAT_DXT5,
        }
    }

    fn has_alpha(self) -> bool {
        !matches!(self, Self::Bgr888 | Self::Dxt1)
    }

    fn is_compressed(self) -> bool {
        matches!(self, Self::Dxt1 | Self::Dxt5)
    }

    /// 每个 4x4 块的字节数（DXT1=8，DXT5=16）
    fn block_bytes(self) -> usize {
        match self {
            Self::Dxt1 => 8,
            Self::Dxt5 => 16,
            _ => 0,
        }
    }

    /// 未压缩格式的每像素字节数（写进 VTF 的实际字节数，不是前端 RGBA 的 4）
    fn bytes_per_pixel(self) -> usize {
        if self.has_alpha() {
            4
        } else {
            3
        }
    }

    /// 某个 mip 层级占多少字节
    fn level_bytes(self, w: usize, h: usize) -> usize {
        if self.is_compressed() {
            let bw = (w + BLOCK_SIZE - 1) / BLOCK_SIZE;
            let bh = (h + BLOCK_SIZE - 1) / BLOCK_SIZE;
            bw * bh * self.block_bytes()
        } else {
            w * h * self.bytes_per_pixel()
        }
    }

    /// 块压缩格式的 mip 链最小到 4x4（更小仍要按整块存，没意义）
    fn min_mip(self) -> usize {
        if self.is_compressed() {
            BLOCK_SIZE
        } else {
            1
        }
    }
}

#[derive(Debug, Clone)]
pub struct SprayOptions {
    /// 文件/贴图名（只用 ASCII，避免 vmt 路径出问题）
    pub name: String,
    /// 显示名（写进 addoninfo.txt）
    pub title: String,
    pub author: String,
    pub format: PixelFormat,
    /// VTF 文件格式版本（7.2 / 7.3 / 7.4）
    pub version: VtfVersion,
    pub mipmaps: bool,
    /// UnlitGeneric / DecalModulate / LightmappedGeneric
    pub shader: String,
    /// 带 `$translucent` `$vertexalpha`
    pub translucent: bool,
    /// `$ignorez`：穿透显示
    pub ignore_z: bool,
    /// 动图喷漆：VMT 追加 AnimatedTexture 代理块
    pub animated: bool,
    /// 帧率（fps），仅 animated 生效
    pub frame_rate: u32,
    /// 可选封面（`addonimage.jpg` 的原始 JPEG 字节），由前端 canvas 编码后传来。
    /// 只有打进 VPK 才有意义（L4D2 的 addons 列表、本工具的 MOD 卡片都读它）。
    pub cover: Option<Vec<u8>>,
    /// 是否生成材质文件 `.vmt`。
    ///
    /// 关掉只输出 `.vtf`：适合已经有一份手写/共用的 VMT，只想换贴图的人。
    /// 代价是包里没有材质定义，游戏不会自己加载这张喷漆。
    pub write_vmt: bool,
    /// 打包 VPK 的目标路径
    pub out_path: std::path::PathBuf,
}

/// 生成 VTF 字节流（单帧，向后兼容入口，主要用于测试）。
#[allow(dead_code)]
pub fn build_vtf(
    width: u32,
    height: u32,
    rgba: &[u8],
    format: PixelFormat,
    mipmaps: bool,
    version: VtfVersion,
) -> AppResult<Vec<u8>> {
    // 单帧就是 frames 长度为 1 的特例，保证与旧产物逐字节一致
    build_vtf_with_frames(width, height, &[rgba], format, mipmaps, version)
}

/// 社区「高清喷漆」尺寸（1020×1020）的放行条件。
///
/// 官方规范只写了 2 的幂，但引擎在喷漆这条路径上确实能吃下非 2 的幂的 VTF：
/// 1020×1020 = 255×255 = 65025 个 DXT1 块 = 520200 B，加 80 字节头是 520280 B，
/// 卡在 512 KB 以下；而 1024×1024 是 524288 B，加头就超了 —— 这就是社区把边长砍到 1020 的原因。
///
/// 代价是纹理过滤会坏、alpha 只有 1 位，所以只在 DXT1 + 无 mipmap 时放行：
/// 非 2 的幂没法逐级减半（1020→510→255→127.5），mip 链根本建不起来。
fn non_pot_allowed(w: usize, h: usize, format: PixelFormat, mipmaps: bool) -> bool {
    format == PixelFormat::Dxt1
        && !mipmaps
        && w % BLOCK_SIZE == 0
        && h % BLOCK_SIZE == 0
        // DXT1 每像素 0.5 B，面积封顶 1024² 才能保证不超 512 KB
        && w * h <= 1024 * 1024
}

/// 校验 VTF 尺寸是否合规：2 的幂、≤ 4096、DXT 需为 4 的倍数。
///
/// 生成和「预估」都走这一处，避免前端先按非法尺寸算出好看的体积、
/// 点生成才报错。
pub fn check_dimensions(
    w: usize,
    h: usize,
    format: PixelFormat,
    mipmaps: bool,
) -> AppResult<()> {
    if w == 0 || h == 0 {
        return Err(AppError::other("图片尺寸为 0"));
    }
    if w > MAX_VTF_SIZE || h > MAX_VTF_SIZE {
        return Err(AppError::other(format!(
            "VTF 单边最大 {MAX_VTF_SIZE}px（现在是 {w}x{h}）"
        )));
    }
    let is_pot = w.is_power_of_two() && h.is_power_of_two();
    if !is_pot && !non_pot_allowed(w, h, format, mipmaps) {
        return Err(AppError::other(format!(
            "VTF 要求宽高都是 2 的幂（现在是 {w}x{h}）。\
             非 2 的幂只有高清喷漆尺寸（如 1020×1020）能用，且必须同时满足：\
             DXT1、关闭 mipmap、宽高是 4 的倍数、不超过 1024×1024 像素"
        )));
    }
    // DXT 按 4x4 块编码，宽高必须是 4 的倍数；2 的幂里只有 1、2 不满足
    if format.is_compressed() && (w % BLOCK_SIZE != 0 || h % BLOCK_SIZE != 0) {
        return Err(AppError::other(format!(
            "DXT 压缩要求宽高是 4 的倍数（现在是 {w}x{h}），请选 ≥64 的尺寸"
        )));
    }
    Ok(())
}

/// 生成（多帧）VTF 字节流。
///
/// `frames` 中每一项是 `w*h*4` 的 RGBA 像素，所有帧尺寸必须一致。
/// 动图时 `frames.len()` 即动画帧数。
pub fn build_vtf_with_frames(
    width: u32,
    height: u32,
    frames: &[&[u8]],
    format: PixelFormat,
    mipmaps: bool,
    version: VtfVersion,
) -> AppResult<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    check_dimensions(w, h, format, mipmaps)?;
    if frames.is_empty() {
        return Err(AppError::other("至少需要一帧图像"));
    }
    // 非 2 的幂只有「高清喷漆」这一个理由，超了 512 KB 游戏直接不加载，
    // 与其生成一个装不进游戏的 vpk，不如当场拒绝
    if !(w.is_power_of_two() && h.is_power_of_two()) {
        let est = vtf_size_estimate(width, height, frames.len() as u32, format, false, version);
        if est > L4D2_SPRAY_LIMIT {
            return Err(AppError::other(format!(
                "高清尺寸 {w}x{h} 成品 {} KB，超过 L4D2 喷漆的 512 KB 上限，游戏不会加载",
                (est + 1023) / 1024
            )));
        }
    }
    for (i, f) in frames.iter().enumerate() {
        if f.len() != w * h * 4 {
            return Err(AppError::other(format!(
                "第 {} 帧像素数据长度不对：期望 {}，收到 {}",
                i,
                w * h * 4,
                f.len()
            )));
        }
    }

    // 逐帧的 mip 链（最小 mip 在前，mip0 最后）
    let mut frame_chains: Vec<Vec<(usize, usize, Vec<u8>)>> = Vec::with_capacity(frames.len());
    for f in frames {
        let mut levels: Vec<(usize, usize, Vec<u8>)> = Vec::new();
        if mipmaps {
            let mut cur_w = w;
            let mut cur_h = h;
            let mut cur: Vec<u8> = f.to_vec();
            let min_mip = format.min_mip();
            while cur_w > min_mip || cur_h > min_mip {
                let (nw, nh, next) = halve(&cur, cur_w, cur_h);
                levels.push((nw, nh, next.clone()));
                cur = next;
                cur_w = nw;
                cur_h = nh;
            }
            // VTF 要求最小 mip 在前
            levels.reverse();
        }
        levels.push((w, h, f.to_vec()));
        frame_chains.push(levels);
    }
    // 所有帧的 mip 级数相同
    let level_count = frame_chains[0].len();

    let mip_count = level_count as u8;
    // 全不透明的图不需要 alpha 标记，否则引擎会走半透明通道，喷漆会偏暗
    let has_transparency = frames[0].chunks_exact(4).any(|px| px[3] < 255);
    let flags = if !format.has_alpha() || !has_transparency {
        0
    } else if mip_alpha_is_binary(frames[0]) {
        FLAG_ONE_BIT_ALPHA
    } else {
        FLAG_EIGHT_BIT_ALPHA
    };

    // 平均色作为 reflectivity，引擎拿它做着色/光照估计（所有帧求平均）
    let (mut sr, mut sg, mut sb) = (0u64, 0u64, 0u64);
    let mut total_px = 0u64;
    for f in frames {
        for px in f.chunks_exact(4) {
            sr += px[0] as u64;
            sg += px[1] as u64;
            sb += px[2] as u64;
        }
        total_px += (w * h) as u64;
    }
    let count = total_px.max(1) as f32;
    let reflectivity = [
        sr as f32 / count / 255.0,
        sg as f32 / count / 255.0,
        sb as f32 / count / 255.0,
    ];

    let header_size = version.header_size();
    // 7.3+ 在 80 字节基础头之后追加一条「主图像数据」资源条目，numResources=1；
    // 7.2 没有资源目录，numResources=0，数据紧随 80 字节头
    let num_resources: u32 = if version.has_resource_dir() { 1 } else { 0 };

    let mut out = Vec::with_capacity(header_size as usize + w * h * 4 * frames.len());
    out.extend_from_slice(VTF_SIGNATURE);
    out.extend_from_slice(&version.major().to_le_bytes());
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
    out.push(mip_count);
    out.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // lowResFormat = none
    out.push(0); // lowResWidth
    out.push(0); // lowResHeight
    out.extend_from_slice(&1u16.to_le_bytes()); // depth
    out.extend_from_slice(&[0u8; 3]); // padding2
    out.extend_from_slice(&num_resources.to_le_bytes()); // numResources
    out.extend_from_slice(&[0u8; 8]); // padding3

    debug_assert_eq!(out.len(), VTF_HEADER_SIZE as usize);

    // 7.3+ 资源目录：一条主图像数据（tag=0x30），offset 指向紧随其后的像素段
    if version.has_resource_dir() {
        out.extend_from_slice(&RSRC_TAG_IMAGE); // tag[3]
        out.push(0); // flags
        // 绝对偏移 = header_size（数据段紧跟在完整头之后）
        out.extend_from_slice(&header_size.to_le_bytes());
    }
    debug_assert_eq!(out.len(), header_size as usize);

    // mip 链：先 mip 层级，再帧（VTF 7.x 布局：mip-major, frame-minor）
    for level in 0..level_count {
        for chain in &frame_chains {
            let (lw, lh, pixels) = &chain[level];
            let expected = lw * lh * 4;
            let src = &pixels[..expected.min(pixels.len())];
            write_level(&mut out, src, *lw, *lh, format);
        }
    }

    Ok(out)
}

fn write_level(out: &mut Vec<u8>, rgba: &[u8], w: usize, h: usize, format: PixelFormat) {
    if format.is_compressed() {
        for by in (0..h).step_by(BLOCK_SIZE) {
            for bx in (0..w).step_by(BLOCK_SIZE) {
                let mut block = [[0u8; 4]; 16];
                for dy in 0..BLOCK_SIZE {
                    for dx in 0..BLOCK_SIZE {
                        let sx = (bx + dx).min(w - 1);
                        let sy = (by + dy).min(h - 1);
                        let i = (sy * w + sx) * 4;
                        if i + 3 < rgba.len() {
                            block[dy * BLOCK_SIZE + dx]
                                .copy_from_slice(&rgba[i..i + 4]);
                        }
                    }
                }
                if format == PixelFormat::Dxt5 {
                    encode_bc3_alpha(out, &block);
                }
                encode_bc1_color(out, &block);
            }
        }
        return;
    }
    match format {
        PixelFormat::Bgra8888 | PixelFormat::Rgba8888 => {
            let swap = format == PixelFormat::Bgra8888;
            for px in rgba.chunks_exact(4) {
                if swap {
                    out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                } else {
                    out.extend_from_slice(&[px[0], px[1], px[2], px[3]]);
                }
            }
        }
        PixelFormat::Bgr888 => {
            for px in rgba.chunks_exact(4) {
                out.extend_from_slice(&[px[2], px[1], px[0]]);
            }
        }
        PixelFormat::Dxt1 | PixelFormat::Dxt5 => unreachable!("上面已处理块压缩"),
    }
}

/* ---------------- BC1 / BC3 块压缩 ---------------- */

fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    ((r as u16 >> 3) << 11) | ((g as u16 >> 2) << 5) | (b as u16 >> 3)
}

fn unpack565(v: u16) -> [u8; 3] {
    let r = ((v >> 11) & 0x1f) as u8;
    let g = ((v >> 5) & 0x3f) as u8;
    let b = (v & 0x1f) as u8;
    // 5/6 位还原到 8 位：高位左移 + 补低位，避免整体偏暗
    [
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    ]
}

fn color_dist(px: &[u8; 4], c: &[u8; 3]) -> u32 {
    let dr = px[0] as i32 - c[0] as i32;
    let dg = px[1] as i32 - c[1] as i32;
    let db = px[2] as i32 - c[2] as i32;
    (dr * dr + dg * dg + db * db) as u32
}

/// BC1 颜色块（8 字节）。端点取块内最远的两点（PCA 的简化版），
/// 再按 4 色调色板给 16 个像素各选 2-bit 索引。
fn encode_bc1_color(out: &mut Vec<u8>, block: &[[u8; 4]; 16]) {
    let mut a = block[0];
    let mut best = 0u32;
    for p in block.iter().skip(1) {
        let d = color_dist(p, &[a[0], a[1], a[2]]);
        if d > best {
            best = d;
            a = *p;
        }
    }
    let mut b = a;
    best = 0;
    for p in block {
        let d = color_dist(p, &[a[0], a[1], a[2]]);
        if d > best {
            best = d;
            b = *p;
        }
    }
    let mut c0 = rgb565(a[0], a[1], a[2]);
    let mut c1 = rgb565(b[0], b[1], b[2]);
    // BC1 用 c0 > c1 表示 4 色模式；相等时退化成单色
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let p0 = unpack565(c0);
    let p1 = unpack565(c1);
    let palette: [[u8; 3]; 4] = if c0 > c1 {
        [
            p0,
            p1,
            [
                ((2 * p0[0] as u16 + p1[0] as u16) / 3) as u8,
                ((2 * p0[1] as u16 + p1[1] as u16) / 3) as u8,
                ((2 * p0[2] as u16 + p1[2] as u16) / 3) as u8,
            ],
            [
                ((p0[0] as u16 + 2 * p1[0] as u16) / 3) as u8,
                ((p0[1] as u16 + 2 * p1[1] as u16) / 3) as u8,
                ((p0[2] as u16 + 2 * p1[2] as u16) / 3) as u8,
            ],
        ]
    } else {
        [p0, p0, p0, p0]
    };

    let mut indices = 0u32;
    for (i, px) in block.iter().enumerate() {
        let mut pick = 0usize;
        let mut nearest = u32::MAX;
        for (k, c) in palette.iter().enumerate() {
            let d = color_dist(px, c);
            if d < nearest {
                nearest = d;
                pick = k;
            }
        }
        indices |= (pick as u32) << (2 * i);
    }
    out.extend_from_slice(&c0.to_le_bytes());
    out.extend_from_slice(&c1.to_le_bytes());
    out.extend_from_slice(&indices.to_le_bytes());
}

/// BC3 alpha 块（8 字节，位于颜色块之前）。
fn encode_bc3_alpha(out: &mut Vec<u8>, block: &[[u8; 4]; 16]) {
    let mut lo = 255u8;
    let mut hi = 0u8;
    for px in block {
        lo = lo.min(px[3]);
        hi = hi.max(px[3]);
    }
    // a0 > a1 走 8 色插值；完全相同时把 a1 减 1，避免误入 6 色模式
    let a0 = hi;
    let a1 = if hi > lo { lo } else { hi.saturating_sub(1) };
    let mut palette = [0u8; 8];
    palette[0] = a0;
    palette[1] = a1;
    if a0 > a1 {
        for i in 2..8 {
            let n = (8 - i) as u16;
            let m = (i - 1) as u16;
            palette[i] = ((n * a0 as u16 + m * a1 as u16) / 7) as u8;
        }
    } else {
        for i in 2..6 {
            let n = (6 - i) as u16;
            let m = (i - 1) as u16;
            palette[i] = ((n * a0 as u16 + m * a1 as u16) / 5) as u8;
        }
        palette[6] = 0;
        palette[7] = 255;
    }

    let mut bits = 0u64;
    for (i, px) in block.iter().enumerate() {
        let mut pick = 0usize;
        let mut nearest = i32::MAX;
        for (k, a) in palette.iter().enumerate() {
            let d = (px[3] as i32 - *a as i32).abs();
            if d < nearest {
                nearest = d;
                pick = k;
            }
        }
        bits |= (pick as u64) << (3 * i);
    }
    out.push(a0);
    out.push(a1);
    out.extend_from_slice(&bits.to_le_bytes()[..6]);
}

fn mip_alpha_is_binary(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).all(|px| px[3] == 0 || px[3] == 255)
}

/// 2x2 平均缩小一级。
fn halve(src: &[u8], w: usize, h: usize) -> (usize, usize, Vec<u8>) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let sx = (x * 2 + dx).min(w - 1);
                    let sy = (y * 2 + dy).min(h - 1);
                    let i = (sy * w + sx) * 4;
                    if i + 3 < src.len() {
                        for c in 0..4 {
                            acc[c] += src[i + c] as u32;
                        }
                        n += 1;
                    }
                }
            }
            let o = (y * nw + x) * 4;
            for c in 0..4 {
                out[o + c] = if n == 0 { 0 } else { (acc[c] / n) as u8 };
            }
        }
    }
    (nw, nh, out)
}

/// 生成 VMT 文本。
pub fn build_vmt(opts: &SprayOptions) -> String {
    let shader = match opts.shader.as_str() {
        "DecalModulate" => "DecalModulate",
        "LightmappedGeneric" => "LightmappedGeneric",
        _ => "UnlitGeneric",
    };

    let mut out = format!("\"{shader}\"\n{{\n");
    out.push_str(&format!("\t\"$basetexture\" \"spray/{}\"\n", opts.name));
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
    if opts.animated {
        let rate = if opts.frame_rate == 0 { 10 } else { opts.frame_rate };
        out.push_str("\t\"Proxies\"\n\t{\n");
        out.push_str("\t\t\"AnimatedTexture\"\n\t\t{\n");
        out.push_str("\t\t\t\"animatedTextureVar\" \"$basetexture\"\n");
        out.push_str("\t\t\t\"animatedTextureFrameNumVar\" \"$frame\"\n");
        out.push_str(&format!(
            "\t\t\t\"animatedTextureFrameRate\" \"{rate}\"\n"
        ));
        out.push_str("\t\t}\n\t}\n");
    }
    out.push_str("}\n");
    out
}

fn build_addoninfo(opts: &SprayOptions) -> String {
    format!(
        "\"AddonInfo\"\n{{\n\t\"addonTitle\" \"{title}\"\n\t\"addonAuthor\" \"{author}\"\n\t\"addonVersion\" \"1.0\"\n\t\"addonTag\" \"Spray\"\n\t\"addonDesc\" \"由安全屋 SafeRoom 喷漆工具生成\"\n}}\n",
        title = escape_kv(&opts.title),
        author = escape_kv(&opts.author),
    )
}

fn escape_kv(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 只算体积、不算像素的 VTF 估算（给「预估成品大小」用，避免上传整张图）。
pub fn vtf_size_estimate(
    width: u32,
    height: u32,
    frame_count: u32,
    format: PixelFormat,
    mipmaps: bool,
    version: VtfVersion,
) -> usize {
    let header = version.header_size() as usize;
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return header;
    }
    let mut total = format.level_bytes(w, h);
    if mipmaps {
        let min_mip = format.min_mip();
        let mut cw = w;
        let mut ch = h;
        while cw > min_mip || ch > min_mip {
            cw = (cw / 2).max(1);
            ch = (ch / 2).max(1);
            total += format.level_bytes(cw, ch);
        }
    }
    header + total * frame_count.max(1) as usize
}

/// 喷漆计划：VMT 文本 + 各文件预估字节数（无需真实像素）。
pub struct SprayPlanInfo {
    pub vmt: String,
    pub vtf_bytes: usize,
    pub vmt_bytes: usize,
    pub addon_info_bytes: usize,
    pub vpk_bytes: usize,
    pub mip_count: u8,
    pub frames: u32,
    /// 封面（addonimage.jpg）字节数，0 表示不生成
    pub cover_bytes: usize,
    /// L4D2 喷漆 VTF 的实际上限，前端用来提示「超出游戏不加载」
    pub l4d2_limit: usize,
}

pub fn plan(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frame_count: u32,
    mipmaps: bool,
) -> SprayPlanInfo {
    let frame_count = frame_count.max(1);
    // 关掉 VMT 时预览与体积都按「不生成」算，避免界面显示一个不会写进包的文件
    let vmt = if opts.write_vmt { build_vmt(opts) } else { String::new() };
    let vtf_bytes = vtf_size_estimate(width, height, frame_count, opts.format, mipmaps, opts.version);
    let vmt_bytes = vmt.as_bytes().len();
    let addon_info_bytes = build_addoninfo(opts).as_bytes().len();
    // 封面只在 VPK 里有意义，估算时算进总量，单独也给一份给界面显示
    let cover_bytes = opts.cover.as_ref().map(|c| c.len()).unwrap_or(0);
    let vpk_bytes = vtf_bytes + vmt_bytes + addon_info_bytes + cover_bytes;

    let mut mip_count = 1u8;
    if mipmaps {
        let min_mip = opts.format.min_mip();
        let mut cw = width as usize;
        let mut ch = height as usize;
        while cw > min_mip || ch > min_mip {
            cw = (cw / 2).max(1);
            ch = (ch / 2).max(1);
            mip_count += 1;
        }
    }

    SprayPlanInfo {
        vmt,
        vtf_bytes,
        vmt_bytes,
        addon_info_bytes,
        vpk_bytes,
        mip_count,
        frames: frame_count,
        cover_bytes,
        l4d2_limit: L4D2_SPRAY_LIMIT,
    }
}

/// 生成整个喷漆 vpk（vtf + vmt + addoninfo）。
/// `frames` 每项都是 `w*h*4` 的 RGBA；长度为 1 即静态喷漆。
pub fn build_spray_vpk(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frames: &[Vec<u8>],
) -> AppResult<(Vec<PackEntry>, usize)> {
    if frames.is_empty() {
        return Err(AppError::other("至少需要一帧图像"));
    }
    if frames.len() == 1 && opts.animated {
        // 标了动图但只给了一帧，退化为静态，避免写出带代理却只有 1 帧的异常贴图
        let mut single = opts.clone();
        single.animated = false;
        return build_spray_vpk(&single, width, height, frames);
    }
    let name = sanitize_name(&opts.name)?;
    let frefs: Vec<&[u8]> = frames.iter().map(|f| f.as_slice()).collect();
    let vtf = build_vtf_with_frames(width, height, &frefs, opts.format, opts.mipmaps, opts.version)?;
    if vtf.len() > L4D2_SPRAY_LIMIT {
        crate::logs::warn(
            "spray",
            format!(
                "VTF 有 {} KB，超过 L4D2 喷漆上限 512 KB，游戏可能不加载；建议改用 DXT1/DXT5 压缩或降低尺寸/帧数",
                vtf.len() / 1024
            ),
        );
    }
    let mut entries = vec![PackEntry {
        path: format!("materials/spray/{name}.vtf"),
        data: vtf,
    }];
    // 材质定义可选：关掉时包里只有贴图，游戏不会自己加载这张喷漆
    if opts.write_vmt {
        entries.push(PackEntry {
            path: format!("materials/spray/{name}.vmt"),
            data: build_vmt(opts).into_bytes(),
        });
    }
    entries.push(PackEntry {
        path: "scripts/addoninfo.txt".to_string(),
        data: build_addoninfo(opts).into_bytes(),
    });
    // 封面必须放在 VPK 根目录的 addonimage.jpg，L4D2 和本工具的 MOD 卡片都按这个路径找
    if let Some(cover) = &opts.cover {
        entries.push(PackEntry {
            path: "addonimage.jpg".to_string(),
            data: cover.clone(),
        });
    }
    let size = entries.iter().map(|e| e.data.len()).sum();
    Ok((entries, size))
}

pub fn write_spray(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frames: &[Vec<u8>],
) -> AppResult<u64> {
    let (entries, _) = build_spray_vpk(opts, width, height, frames)?;
    write_vpk(&opts.out_path, &entries)
}

/// 不打包，直接把 `materials/spray/<name>.vtf` 与 `.vmt` 两个文件写到指定目录。
///
/// 给「我要自己塞进别的 addon / 手动测试」的用户用。目录结构保持
/// `materials/spray/...`，这样拷进游戏目录就是对的。封面只在 VPK 里生效，这里不写。
pub fn write_spray_files(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frames: &[Vec<u8>],
    out_dir: &std::path::Path,
) -> AppResult<u64> {
    let (entries, _) = build_spray_vpk(opts, width, height, frames)?;
    let mut total = 0u64;
    for entry in &entries {
        // 只要贴图和材质，addoninfo / 封面属于「打成 mod」的范畴
        if !(entry.path.ends_with(".vtf") || entry.path.ends_with(".vmt")) {
            continue;
        }
        let dest = out_dir.join(&entry.path);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| AppError::other(format!("创建目录失败 {}: {e}", parent.display())))?;
        }
        std::fs::write(&dest, &entry.data)
            .map_err(|e| AppError::other(format!("写入失败 {}: {e}", dest.display())))?;
        total += entry.data.len() as u64;
    }
    Ok(total)
}

/// 贴图名只允许 `a-z0-9_-`，因为要拼进 vmt 的 `$basetexture`。
pub fn sanitize_name(raw: &str) -> AppResult<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else if c.is_whitespace() {
                '_'
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('_').to_string();
    if cleaned.is_empty() {
        return Err(AppError::other(
            "贴图名不能为空，只能用英文、数字、下划线".to_string(),
        ));
    }
    if cleaned.len() > 48 {
        return Err(AppError::other("贴图名太长（最多 48 个字符）".to_string()));
    }
    Ok(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, px: [u8; 4]) -> Vec<u8> {
        px.iter().cycle().take(w * h * 4).copied().collect()
    }

    fn base_opts() -> SprayOptions {
        SprayOptions {
            name: "logo".into(),
            title: "测试喷漆".into(),
            author: "tester".into(),
            format: PixelFormat::Bgra8888,
            version: VtfVersion::V7_2,
            mipmaps: true,
            shader: "UnlitGeneric".into(),
            translucent: true,
            ignore_z: false,
            animated: false,
            frame_rate: 10,
            cover: None,
            write_vmt: true,
            out_path: std::path::PathBuf::from("x.vpk"),
        }
    }

    #[test]
    fn builds_valid_vtf_header() {
        let data = solid(4, 4, [255, 0, 0, 255]);
        let vtf = build_vtf(4, 4, &data, PixelFormat::Bgra8888, true, VtfVersion::V7_2).unwrap();
        assert_eq!(&vtf[0..4], b"VTF\0");
        assert_eq!(u32::from_le_bytes([vtf[4], vtf[5], vtf[6], vtf[7]]), 7);
        assert_eq!(u32::from_le_bytes([vtf[8], vtf[9], vtf[10], vtf[11]]), 2);
        assert_eq!(
            u32::from_le_bytes([vtf[12], vtf[13], vtf[14], vtf[15]]),
            VTF_HEADER_SIZE
        );
        assert_eq!(u16::from_le_bytes([vtf[16], vtf[17]]), 4);
        // mipCount 在头部第 56 字节；4x4 的 mip 链是 4,2,1 → 3 级
        assert_eq!(vtf[56], 3);
        // 数据段 = 1*1 + 2*2 + 4*4 像素 × 4 字节
        assert_eq!(vtf.len(), 80 + (1 + 4 + 16) * 4);
    }

    /// 7.3/7.4 在 80 字节基础头之后追加一条「主图像数据」资源条目（8 字节），
    /// headerSize 字段变成 88，numResources=1，资源 offset 指向 88 处的像素段。
    #[test]
    fn vtf_74_writes_resource_directory() {
        let data = solid(4, 4, [255, 0, 0, 255]);
        // 无 mip：每帧 64 字节
        for v in [VtfVersion::V7_3, VtfVersion::V7_4] {
            let vtf = build_vtf(4, 4, &data, PixelFormat::Bgra8888, false, v).unwrap();
            assert_eq!(&vtf[0..4], b"VTF\0", "{v:?} 签名");
            // major=7, minor=3/4
            assert_eq!(u32::from_le_bytes([vtf[4], vtf[5], vtf[6], vtf[7]]), 7);
            assert_eq!(u32::from_le_bytes([vtf[8], vtf[9], vtf[10], vtf[11]]), v.minor());
            // headerSize = 88
            assert_eq!(u32::from_le_bytes([vtf[12], vtf[13], vtf[14], vtf[15]]), 88);
            // numResources 在偏移 68（其后 72-79 是 padding3）
            assert_eq!(u32::from_le_bytes([vtf[68], vtf[69], vtf[70], vtf[71]]), 1);
            // 资源条目从偏移 80 开始：tag=0x30, flags=0, offset=88（绝对）
            assert_eq!(&vtf[80..83], &[0x30, 0x00, 0x00], "{v:?} 资源 tag");
            assert_eq!(vtf[83], 0, "{v:?} 资源 flags");
            assert_eq!(
                u32::from_le_bytes([vtf[84], vtf[85], vtf[86], vtf[87]]),
                88,
                "{v:?} 资源 offset"
            );
            // 像素段紧跟在完整头（88）之后
            assert_eq!(vtf.len(), 88 + 4 * 4 * 4);
            // 第一像素落盘为 BGRA：红 [255,0,0,255] → [0,0,255,255]
            assert_eq!(&vtf[88..92], &[0, 0, 255, 255]);
        }

        // 同一张图切到 7.4 只比 7.2 多 8 字节（资源条目本身）
        let v72 = build_vtf(4, 4, &data, PixelFormat::Bgra8888, false, VtfVersion::V7_2).unwrap();
        let v74 = build_vtf(4, 4, &data, PixelFormat::Bgra8888, false, VtfVersion::V7_4).unwrap();
        assert_eq!(v74.len(), v72.len() + 8);
        // 预估也要同步反映这 8 字节差异
        let e72 = vtf_size_estimate(4, 4, 1, PixelFormat::Bgra8888, false, VtfVersion::V7_2);
        let e74 = vtf_size_estimate(4, 4, 1, PixelFormat::Bgra8888, false, VtfVersion::V7_4);
        assert_eq!(e74, e72 + 8);
        assert_eq!(e74, v74.len());
    }

    #[test]
    fn rejects_non_power_of_two() {
        let data = solid(3, 3, [1, 2, 3, 255]);
        assert!(build_vtf(3, 3, &data, PixelFormat::Bgra8888, false, VtfVersion::V7_2).is_err());
    }

    /// 社区「高清喷漆」尺寸：1024×1020 DXT1 无 mip = 80 + 65280×8 = 522320 B。
    /// 比 1024×1024 少了 4 行，正好从 524368 B（超 512 KB）降到 510 KB。
    #[test]
    fn hires_1020x1020_dxt1_without_mips_fits_spray_limit() {
        let est = vtf_size_estimate(1020, 1020, 1, PixelFormat::Dxt1, false, VtfVersion::V7_2);
        // 255×255 个块 × 8 B + 80 B 头
        assert_eq!(est, 520_280);
        assert_eq!(est, 80 + 65_025 * 8);
        assert!(est <= L4D2_SPRAY_LIMIT);

        // 反过来：1024 见方连文件头都塞不进去，这就是为什么是 1020
        assert!(
            vtf_size_estimate(1024, 1024, 1, PixelFormat::Dxt1, false, VtfVersion::V7_2)
                > L4D2_SPRAY_LIMIT
        );

        let data = solid(1020, 1020, [200, 40, 40, 255]);
        let vtf = build_vtf(1020, 1020, &data, PixelFormat::Dxt1, false, VtfVersion::V7_2).unwrap();
        assert_eq!(vtf.len(), 520_280);
        assert_eq!(u16::from_le_bytes([vtf[16], vtf[17]]), 1020);
        assert_eq!(u16::from_le_bytes([vtf[18], vtf[19]]), 1020);
        // 无 mipmap → 只写 mip0
        assert_eq!(vtf[56], 1);
    }

    #[test]
    fn non_pot_only_for_dxt1_without_mips() {
        assert!(check_dimensions(1020, 1020, PixelFormat::Dxt1, false).is_ok());
        assert!(check_dimensions(1024, 1020, PixelFormat::Dxt1, false).is_ok());
        assert!(check_dimensions(1020, 1024, PixelFormat::Dxt1, false).is_ok());
        // 有 mip 链就建不起来：1020 减半到 255、127.5
        assert!(check_dimensions(1020, 1020, PixelFormat::Dxt1, true).is_err());
        // DXT5 每块 16 字节，体积翻倍必超 512 KB
        assert!(check_dimensions(1020, 1020, PixelFormat::Dxt5, false).is_err());
        assert!(check_dimensions(1020, 1020, PixelFormat::Bgra8888, false).is_err());
        // 不是 4 的倍数，DXT 块对不齐
        assert!(check_dimensions(1020, 1018, PixelFormat::Dxt1, false).is_err());
        // 面积超过 1024² 就装不进 512 KB
        assert!(check_dimensions(2048, 1020, PixelFormat::Dxt1, false).is_err());

        // 2 的幂该怎么用还怎么用
        assert!(check_dimensions(512, 512, PixelFormat::Dxt5, true).is_ok());
        assert!(check_dimensions(4096, 4096, PixelFormat::Dxt1, true).is_ok());
        assert!(check_dimensions(8192, 8192, PixelFormat::Dxt1, true).is_err());
    }

    #[test]
    fn vmt_quotes_and_paths() {
        let opts = base_opts();
        let vmt = build_vmt(&opts);
        assert!(vmt.contains("\"$basetexture\" \"spray/logo\""));
        assert!(vmt.contains("\"$translucent\" \"1\""));
        assert!(!vmt.contains("$ignorez"));
        assert!(!vmt.contains("AnimatedTexture"));

        let (entries, _) = build_spray_vpk(&opts, 4, 4, &[solid(4, 4, [9, 9, 9, 255])]).unwrap();
        assert_eq!(entries.len(), 3);
        let info = String::from_utf8(
            entries
                .iter()
                .find(|e| e.path.ends_with("addoninfo.txt"))
                .unwrap()
                .data
                .clone(),
        )
        .unwrap();
        assert!(info.contains("测试喷漆"));
    }

    #[test]
    fn animated_vmt_carries_proxies() {
        let mut opts = base_opts();
        opts.animated = true;
        opts.frame_rate = 15;
        let vmt = build_vmt(&opts);
        assert!(vmt.contains("\"Proxies\""));
        assert!(vmt.contains("\"AnimatedTexture\""));
        assert!(vmt.contains("\"animatedTextureVar\" \"$basetexture\""));
        assert!(vmt.contains("\"animatedTextureFrameRate\" \"15\""));
    }

    #[test]
    fn builds_animated_vtf_with_frame_count_and_layout() {
        let f0 = solid(4, 4, [255, 0, 0, 255]);
        let f1 = solid(4, 4, [0, 255, 0, 255]);
        let f2 = solid(4, 4, [0, 0, 255, 255]);
        // 无 mip：每帧 4x4*4 = 64 字节，3 帧共 192，加 80 头
        let vtf = build_vtf_with_frames(4, 4, &[&f0, &f1, &f2], PixelFormat::Bgra8888, false, VtfVersion::V7_2).unwrap();
        assert_eq!(u16::from_le_bytes([vtf[24], vtf[25]]), 3);
        assert_eq!(vtf[56], 1); // mipCount
        assert_eq!(vtf.len(), 80 + 3 * 4 * 4 * 4);

        // 校验数据段布局：mip-major、frame-minor —— 第一块应是 f0 全红。
        // 注意 VTF 存的是 BGRA：红 [255,0,0,255] 落盘为 [0,0,255,255]。
        let body = &vtf[80..];
        let first_frame = &body[..64];
        assert!(first_frame.chunks_exact(4).all(|px| px[2] == 255 && px[0] == 0 && px[1] == 0));
        let second_frame = &body[64..128];
        assert!(second_frame.chunks_exact(4).all(|px| px[1] == 255 && px[0] == 0 && px[2] == 0));
    }

    #[test]
    fn plan_estimate_matches_built_size() {
        let opts = base_opts();
        let p = plan(&opts, 64, 64, 1, true);
        assert_eq!(p.mip_count, 7);
        assert_eq!(p.frames, 1);
        // 直接 build 一次，字节数应当一致（VTF + VMT + addoninfo）
        let vtf = build_vtf(64, 64, &solid(64, 64, [10, 20, 30, 255]), PixelFormat::Bgra8888, true, VtfVersion::V7_2).unwrap();
        assert_eq!(p.vtf_bytes, vtf.len());
        assert_eq!(p.vpk_bytes, vtf.len() + p.vmt_bytes + p.addon_info_bytes);
    }

    #[test]
    fn dxt1_and_dxt5_write_correct_block_layout() {
        let data = solid(8, 8, [255, 0, 0, 255]);
        let dxt1 = build_vtf(8, 8, &data, PixelFormat::Dxt1, false, VtfVersion::V7_2).unwrap();
        // 8x8 = 4 个 4x4 块，BC1 每块 8 字节
        assert_eq!(dxt1.len(), 80 + 4 * 8);
        let fmt = u32::from_le_bytes([dxt1[52], dxt1[53], dxt1[54], dxt1[55]]);
        assert_eq!(fmt, IMAGE_FORMAT_DXT1);
        // 纯红端点：RGB565 = 0xF800
        let c0 = u16::from_le_bytes([dxt1[80], dxt1[81]]);
        assert_eq!(c0, 0xF800);
        assert_eq!(u32::from_le_bytes([dxt1[84], dxt1[85], dxt1[86], dxt1[87]]), 0);

        let dxt5 = build_vtf(8, 8, &data, PixelFormat::Dxt5, false, VtfVersion::V7_2).unwrap();
        // BC3 每块 16 字节 = alpha 8 + color 8
        assert_eq!(dxt5.len(), 80 + 4 * 16);
        let fmt = u32::from_le_bytes([dxt5[52], dxt5[53], dxt5[54], dxt5[55]]);
        assert_eq!(fmt, IMAGE_FORMAT_DXT5);
        assert_eq!(dxt5[80], 255, "alpha 端点 a0 = 最大 alpha");
        assert_eq!(dxt5[81], 254, "全不透明时 a1 退一档，保持 8 色插值模式");
        let c0 = u16::from_le_bytes([dxt5[88], dxt5[89]]);
        assert_eq!(c0, 0xF800, "颜色块紧跟在 alpha 块之后");
    }

    #[test]
    fn dxt_mip_chain_stops_at_4x4_and_estimate_matches() {
        let data = solid(64, 64, [10, 20, 30, 255]);
        for fmt in [PixelFormat::Dxt1, PixelFormat::Dxt5] {
            let vtf = build_vtf(64, 64, &data, fmt, true, VtfVersion::V7_2).unwrap();
            // 块压缩最小 mip 是 4x4：64/32/16/8/4 共 5 级
            assert_eq!(vtf[56], 5, "{fmt:?} 的 mip 级数");
            assert_eq!(vtf.len(), vtf_size_estimate(64, 64, 1, fmt, true, VtfVersion::V7_2));
            // 同尺寸同 mip 链下，压缩产物必须明显小于未压缩（64x64 全链 21824 字节）
            let raw = vtf_size_estimate(64, 64, 1, PixelFormat::Bgra8888, true, VtfVersion::V7_2);
            assert!(vtf.len() < raw / 3, "{fmt:?} 压缩后应远小于未压缩");
        }
        let raw = build_vtf(64, 64, &data, PixelFormat::Bgra8888, true, VtfVersion::V7_2).unwrap();
        assert_eq!(raw[56], 7, "未压缩一直降到 1x1");
    }

    #[test]
    fn dxt_rejects_dimensions_not_multiple_of_four() {
        let tiny = solid(2, 2, [1, 2, 3, 255]);
        assert!(build_vtf(2, 2, &tiny, PixelFormat::Dxt1, false, VtfVersion::V7_2).is_err());
        assert!(build_vtf(2, 2, &tiny, PixelFormat::Bgra8888, false, VtfVersion::V7_2).is_ok());
        assert_eq!(PixelFormat::parse("dxt5").unwrap(), PixelFormat::Dxt5);
        assert_eq!(PixelFormat::parse("bc1").unwrap(), PixelFormat::Dxt1);
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_name("My Spray!").unwrap(), "my_spray");
        assert!(sanitize_name("   ").is_err());
    }

    /// 端到端：喷漆 vpk 写出去以后，必须能被自己的 VPK 解析器读回来。
    /// 之前只断言过"字节数组里有三段"，但打包和解析是两套代码，
    /// 只有互相读得通才算真的能进游戏。
    #[test]
    fn spray_vpk_roundtrips_through_vpk_parser() {
        let dir = std::env::temp_dir().join(format!("saferoom-spray-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("spray_test.vpk");

        let opts = base_opts();
        let opts = SprayOptions {
            out_path: out.clone(),
            ..opts
        };
        write_spray(&opts, 8, 8, &[solid(8, 8, [10, 20, 30, 255])]).unwrap();

        let archive = crate::l4d2::vpk::VpkArchive::open(&out).unwrap();
        assert_eq!(archive.entries.len(), 3);
        let vtf = archive.read_path("materials/spray/logo.vtf").unwrap().unwrap();
        assert_eq!(&vtf[0..4], b"VTF\0");
        let vmt = archive.read_path("materials/spray/logo.vmt").unwrap().unwrap();
        assert!(String::from_utf8_lossy(&vmt).contains("$basetexture"));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 关掉 VMT：包里只剩 vtf + addoninfo，预估里的 vmt_bytes 归零，
    /// files 模式也只写出一个 .vtf。
    #[test]
    fn without_vmt_skips_material_file() {
        let dir = std::env::temp_dir().join(format!("saferoom-spray-novmt-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();

        let opts = SprayOptions {
            write_vmt: false,
            out_path: dir.join("no_vmt.vpk"),
            ..base_opts()
        };
        let (entries, size) = build_spray_vpk(&opts, 8, 8, &[solid(8, 8, [1, 2, 3, 255])]).unwrap();
        assert!(
            entries.iter().all(|e| !e.path.ends_with(".vmt")),
            "关掉 VMT 后不该再写 .vmt：{:?}",
            entries.iter().map(|e| &e.path).collect::<Vec<_>>()
        );
        assert_eq!(entries.len(), 2); // vtf + addoninfo
        assert_eq!(size, entries.iter().map(|e| e.data.len()).sum::<usize>());

        // 预估同步归零，不然界面上「材质 VMT」还显示一坨体积
        let p = plan(&opts, 8, 8, 1, true);
        assert_eq!(p.vmt_bytes, 0);
        assert!(p.vmt.is_empty());
        assert_eq!(
            p.vpk_bytes,
            p.vtf_bytes + p.addon_info_bytes + p.cover_bytes
        );

        // files 模式：只落一个 .vtf
        let out_dir = dir.join("files");
        let bytes = write_spray_files(&opts, 8, 8, &[solid(8, 8, [1, 2, 3, 255])], &out_dir).unwrap();
        let written: Vec<String> = std::fs::read_dir(out_dir.join("materials/spray"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(written, vec!["logo.vtf".to_string()]);
        assert!(bytes > 0);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 封面：addonimage.jpg 必须在 VPK 根目录（L4D2 和 MOD 卡片都按这个路径找），
    /// 且体积要算进 plan 的总量里，否则预估和实际对不上。
    #[test]
    fn cover_goes_to_vpk_root_and_counts_toward_plan() {
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4, 0xFF, 0xD9];
        let mut opts = base_opts();
        opts.cover = Some(jpeg.clone());

        let (entries, _) = build_spray_vpk(&opts, 8, 8, &[solid(8, 8, [1, 2, 3, 255])]).unwrap();
        assert_eq!(entries.len(), 4);
        let cover = entries.iter().find(|e| e.path == "addonimage.jpg").unwrap();
        assert_eq!(cover.data, jpeg);

        let p = plan(&opts, 8, 8, 1, true);
        assert_eq!(p.cover_bytes, jpeg.len());
        assert_eq!(
            p.vpk_bytes,
            p.vtf_bytes + p.vmt_bytes + p.addon_info_bytes + jpeg.len()
        );

        // 不生成封面时保持原样（不多出空文件）
        let mut no_cover = base_opts();
        no_cover.cover = None;
        let (entries2, _) = build_spray_vpk(&no_cover, 8, 8, &[solid(8, 8, [1, 2, 3, 255])]).unwrap();
        assert_eq!(entries2.len(), 3);
    }

    /// 「只出 VTF + VMT」：目录结构必须是 materials/spray/，且不写 addoninfo / 封面。
    #[test]
    fn write_spray_files_exports_only_texture_and_material() {
        let dir = std::env::temp_dir().join(format!("saferoom-spray-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let mut opts = base_opts();
        opts.cover = Some(vec![0xFF, 0xD8, 0xFF, 0xD9]);
        let bytes = write_spray_files(&opts, 8, 8, &[solid(8, 8, [9, 8, 7, 255])], &dir).unwrap();

        let vtf_path = dir.join("materials/spray/logo.vtf");
        let vmt_path = dir.join("materials/spray/logo.vmt");
        assert!(vtf_path.exists(), "VTF 没写出来");
        assert!(vmt_path.exists(), "VMT 没写出来");
        assert!(!dir.join("addonimage.jpg").exists(), "files 模式不该写封面");
        assert!(!dir.join("scripts/addoninfo.txt").exists(), "files 模式不该写 addoninfo");

        let vtf = std::fs::read(&vtf_path).unwrap();
        assert_eq!(&vtf[0..4], b"VTF\0");
        assert_eq!(
            bytes as usize,
            vtf.len() + std::fs::metadata(&vmt_path).unwrap().len() as usize
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 动图端到端：多帧写进 VPK 再读回来，帧数、体积、VMT 代理都得对。
    #[test]
    fn animated_spray_vpk_roundtrips_with_frame_count_and_proxy() {
        let dir = std::env::temp_dir().join(format!("saferoom-spray-anim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("anim.vpk");

        let mut opts = base_opts();
        opts.animated = true;
        opts.frame_rate = 12;
        opts.mipmaps = false;
        opts.out_path = out.clone();
        let f0 = solid(8, 8, [255, 0, 0, 255]);
        let f1 = solid(8, 8, [0, 255, 0, 255]);
        write_spray(&opts, 8, 8, &[f0, f1]).unwrap();

        let archive = crate::l4d2::vpk::VpkArchive::open(&out).unwrap();
        let vtf = archive.read_path("materials/spray/logo.vtf").unwrap().unwrap();
        assert_eq!(&vtf[0..4], b"VTF\0");
        assert_eq!(u16::from_le_bytes([vtf[24], vtf[25]]), 2, "VTF 头帧数");
        assert_eq!(vtf[56], 1, "关掉 mipmap 只有 1 级");
        assert_eq!(vtf.len(), 80 + 2 * 8 * 8 * 4);
        let vmt = String::from_utf8(
            archive.read_path("materials/spray/logo.vmt").unwrap().unwrap(),
        )
        .unwrap();
        assert!(vmt.contains("\"AnimatedTexture\""));
        assert!(vmt.contains("\"animatedTextureFrameRate\" \"12\""));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 二进制可复现性：同一张图、同一套参数，生成出来的 VTF 必须逐字节相同。
    ///
    /// 只测单帧（本阶段范围）。分辨率铺开到 1×1 / 2×2 边界、非方形、1024²、
    /// 以及 1020×1020 高清例外；格式覆盖全部 5 种，版本覆盖 7.2/7.3/7.4，
    /// mipmap 开/关都测。每组合连生成两次比对，任何随机数、时间戳、HashMap
    /// 迭代顺序或未初始化 padding 都会在这里现形。
    ///
    /// 末尾打印 FNV-1a 摘要：连续两次 `cargo test -- --nocapture` 的摘要若一致，
    /// 就证明跨进程也确定（HashMap 的随机种子正是跨进程才不同）。
    #[test]
    fn single_frame_vtf_is_byte_identical_across_builds() {
        /// 固定种子的伪随机图，比纯色更容易触发 DXT 调色板的不同分支；
        /// alpha 铺满 0..=255，顺带覆盖 flags 的判定路径。
        fn image(w: usize, h: usize) -> Vec<u8> {
            let mut seed = 0x1234_5678u32;
            let mut out = vec![0u8; w * h * 4];
            for px in out.chunks_exact_mut(4) {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                px[0] = (seed >> 16) as u8;
                px[1] = (seed >> 8) as u8;
                px[2] = seed as u8;
                px[3] = (seed >> 24) as u8;
            }
            out
        }

        fn mix(d: &mut u64, bytes: &[u8]) {
            for b in bytes {
                *d = (*d ^ (*b as u64)).wrapping_mul(0x100000001b3);
            }
        }

        // 小尺寸 1/2 只有未压缩格式合法，DXT 会自动被 check_dimensions 跳过；
        // 1020×1020 是「非 POT 仅供 DXT1 无 mip」的高清喷漆例外。
        let sizes: &[(u32, u32)] = &[
            (1, 1),
            (2, 2),
            (4, 4),
            (8, 8),
            (16, 16),
            (32, 32),
            (64, 64),
            (128, 128),
            (256, 256),
            (512, 512),
            (1024, 1024),
            (64, 32),
            (128, 64),
            (256, 128),
            (32, 64),
            (1020, 1020),
        ];
        let formats = [
            PixelFormat::Bgra8888,
            PixelFormat::Bgr888,
            PixelFormat::Rgba8888,
            PixelFormat::Dxt1,
            PixelFormat::Dxt5,
        ];
        let versions = [VtfVersion::V7_2, VtfVersion::V7_3, VtfVersion::V7_4];

        let mut digest = 0xcbf29ce484222325u64;
        let mut cases = 0usize;
        for &(w, h) in sizes {
            let px = image(w as usize, h as usize);
            for fmt in formats {
                for mipmaps in [false, true] {
                    if check_dimensions(w as usize, h as usize, fmt, mipmaps).is_err() {
                        continue;
                    }
                    for ver in versions {
                        let a = build_vtf_with_frames(w, h, &[&px], fmt, mipmaps, ver).unwrap();
                        let b = build_vtf_with_frames(w, h, &[&px], fmt, mipmaps, ver).unwrap();
                        assert_eq!(
                            a, b,
                            "同图同参却不是逐字节相同：{w}x{h} {fmt:?} mip={mipmaps} {ver:?}"
                        );
                        for v in [w, h, fmt.code(), mipmaps as u32, ver.major(), ver.minor()] {
                            mix(&mut digest, &v.to_le_bytes());
                        }
                        mix(&mut digest, &a);
                        cases += 1;
                    }
                }
            }
        }
        println!("[determinism] cases={cases} fnv1a64={digest:016x}");
        assert!(cases >= 200, "覆盖不足：只跑了 {cases} 个组合");
    }
}
