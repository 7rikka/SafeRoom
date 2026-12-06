//! 喷漆（spray）制作：RGBA 像素 → VTF + VMT → 打成 VPK 放进库。
//!
//! 为什么不解析 PNG/JPG：解码图片是另一件事，前端 `<canvas>` 本来就拿得到
//! RGBA 像素，直接传 `w*h*4` 字节过来最省事，也避免为此引入图片解码依赖。
//!
//! VTF 头有两个长度：7.0/7.1 是 64 字节（写到低分辨率图高为止，按 4 字节对齐
//! 补齐）；7.2 起补到 80 字节（新增 depth，并预留 numResources 的位置）。
//! 7.2 的数据紧随 80 字节头之后（缩略图在前、主图像在后）；7.3/7.4 在 80 字节
//! 基础头之后追加资源目录，每条 8 字节：带缩略图时两条（tag=0x01 缩略图、
//! tag=0x30 主图像），`headerSize` 为 96；不带缩略图时一条，`headerSize` 为 88。
//! 像素按「最小 mip 在前、mip0 在最后」排列。
//!
//! 7.1 是 HL2 刚发布时的老格式，留着是为了迁就只认这个版本的旧工具：它的头
//! 短 16 字节，其余字段与 7.2 一一对应，图像数据整体前移，文件也小 16 字节。
//! 动图（多帧）时，布局为 mip-major / frame-minor：先某一个 mip 层级的所有帧，
//! 再下一个 mip 层级，依此类推。
//!
//! 这里的目标是与 VTFEdit（VTFLib）的产物逐字节一致，所以 mip、缩略图、
//! reflectivity、flags 都按 VTFLib 的默认行为实现，而不是按「看起来合理」的做法。

use std::collections::HashMap;

use crate::error::{AppError, AppResult};
use crate::l4d2::vpk_write::{write_vpk, PackEntry};

const VTF_SIGNATURE: &[u8; 4] = b"VTF\0";
/// VTF 7.2+ 的基础头长度
const VTF_HEADER_SIZE: u32 = 80;
/// VTF 7.0/7.1 的头长度：写到低分辨率图高（偏移 62）为止，对齐补齐到 64
const VTF_HEADER_SIZE_V71: u32 = 64;
const IMAGE_FORMAT_RGBA8888: u32 = 0;
const IMAGE_FORMAT_BGR888: u32 = 3;
const IMAGE_FORMAT_BGRA8888: u32 = 12;
/// GPU 块压缩格式（VTF 的 imageFormat 枚举值，跨引擎分支稳定）
const IMAGE_FORMAT_DXT1: u32 = 13;
const IMAGE_FORMAT_DXT1_ONEBITALPHA: u32 = 20;
const IMAGE_FORMAT_DXT5: u32 = 15;
/// TEXTUREFLAGS_EIGHTBITALPHA
const FLAG_EIGHT_BIT_ALPHA: u32 = 0x2000;
/// TEXTUREFLAGS_ONEBITALPHA：DXT1 单比特透明
const FLAG_ONE_BIT_ALPHA: u32 = 0x1000;
/// TEXTUREFLAGS_NOMIP / NOLOD：VTFLib 在不生成 mip 时会同时置这两位
const FLAG_NO_MIP: u32 = 0x0100;
const FLAG_NO_LOD: u32 = 0x0200;
/// VTF 规范：宽高为 2 的幂， Source 引擎分支常规上限 4096
const MAX_VTF_SIZE: usize = 4096;
/// 块压缩按 4x4 编码，宽高必须是 4 的倍数
const BLOCK_SIZE: usize = 4;
/// 7.3+ 资源目录：「主图像数据」资源 tag（小端 u32）
const RSRC_TAG_IMAGE: u32 = 0x30;
/// 7.3+ 资源目录：「缩略图」资源 tag
const RSRC_TAG_LOW_RES: u32 = 0x01;
/// L4D2 喷漆 VTF 的实际上限（超出游戏不会加载）；UI 用它给警告
pub const L4D2_SPRAY_LIMIT: usize = 512 * 1024;

/// 一个喷漆包最多放多少张。
///
/// 上限不是引擎限制，而是实用限制：喷漆菜单是一列竖排，张数再多就得滚很久，
/// 而且每张都要占内存和加载时间。工坊上的喷漆包普遍 10 张左右。
pub const MAX_SPRAY_ITEMS: usize = 16;

/// VTF 文件格式版本。
///
/// - 7.1：HL2 刚发布时的老格式（spheremap 时代）。头只有 64 字节，比 7.2 少
///   16 字节；留着是为了迁就只认 7.1 的旧工具。
/// - 7.2：Source 早期分支（含 L4D2）最稳妥的选择，80 字节头 + 数据紧随其后。
/// - 7.3/7.4：Source 2013+ 工具链期望的写法，80 字节基础头之后追加 8 字节
///   「资源目录」条目（一条主图像数据，tag=0x30），`headerSize` 字段变成 88。
///
/// 7.3 与 7.4 结构完全相同，只是 minor 号不同（7.4 修了 Xbox 360 TV 输出的
/// 伽马校正，与 7.3 位级等价）。默认 7.2，因为喷漆这条路在所有分支上都吃 7.2，
/// 而部分老引擎读不懂带资源目录的 7.3+。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VtfVersion {
    V7_1,
    #[default]
    V7_2,
    V7_3,
    V7_4,
}

impl VtfVersion {
    /// 解析前端传来的字符串（`"7.1"` / `"7.2"` / `"7.3"` / `"7.4"`，空串走默认 7.2）
    pub fn parse(raw: &str) -> AppResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "7.1" | "71" | "v7.1" => Ok(Self::V7_1),
            "" | "7.2" | "72" | "v7.2" => Ok(Self::V7_2),
            "7.3" | "73" | "v7.3" => Ok(Self::V7_3),
            "7.4" | "74" | "v7.4" => Ok(Self::V7_4),
            other => Err(AppError::other(format!(
                "不支持的 VTF 版本：{other}（可选 7.1 / 7.2 / 7.3 / 7.4）"
            ))),
        }
    }

    pub fn major(self) -> u32 {
        7
    }

    pub fn minor(self) -> u32 {
        match self {
            Self::V7_1 => 1,
            Self::V7_2 => 2,
            Self::V7_3 => 3,
            Self::V7_4 => 4,
        }
    }

    /// 7.3+ 在 80 字节基础头之后写资源目录
    pub fn has_resource_dir(self) -> bool {
        matches!(self, Self::V7_3 | Self::V7_4)
    }

    /// 完整头大小（写进 VTF 的 headerSize 字段）。
    ///
    /// 7.1 恒为 64；7.2 恒为 80（都没有资源目录）；7.3/7.4 由调用方按资源条数
    /// 传入（带缩略图 2 条 → 96，不带 1 条 → 88）。
    pub fn header_size(self, num_resources: u32) -> u32 {
        match self {
            Self::V7_1 => VTF_HEADER_SIZE_V71,
            Self::V7_3 | Self::V7_4 => VTF_HEADER_SIZE + num_resources * 8,
            Self::V7_2 => VTF_HEADER_SIZE,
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
    /// BC1 + 单比特透明（`IMAGE_FORMAT_DXT1_ONEBITALPHA`）。
    ///
    /// 压缩数据与 `Dxt1` 完全相同，只是 ImageFormat 与 `ONEBITALPHA` 标志不同——
    /// VTFLib 用 `nAlphaThreshold = 0` 建图时单比特透明等于「全部不透明」。
    Dxt1OneBitAlpha,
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
            "dxt1a" | "bc1a" | "dxt1_onebitalpha" => Ok(Self::Dxt1OneBitAlpha),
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
            Self::Dxt1OneBitAlpha => IMAGE_FORMAT_DXT1_ONEBITALPHA,
            Self::Dxt5 => IMAGE_FORMAT_DXT5,
        }
    }

    fn has_alpha(self) -> bool {
        !matches!(self, Self::Bgr888 | Self::Dxt1)
    }

    fn is_compressed(self) -> bool {
        matches!(self, Self::Dxt1 | Self::Dxt1OneBitAlpha | Self::Dxt5)
    }

    /// 每个 4x4 块的字节数（DXT1=8，DXT5=16）
    fn block_bytes(self) -> usize {
        match self {
            Self::Dxt1 | Self::Dxt1OneBitAlpha => 8,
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
            let bw = w.div_ceil(BLOCK_SIZE);
            let bh = h.div_ceil(BLOCK_SIZE);
            bw * bh * self.block_bytes()
        } else {
            w * h * self.bytes_per_pixel()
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
    /// VTF 文件格式版本（7.1 / 7.2 / 7.3 / 7.4）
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
    matches!(format, PixelFormat::Dxt1 | PixelFormat::Dxt1OneBitAlpha)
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

/// 生成（多帧）VTF 字节流（每级 mip 都从 mip0 自动缩小）。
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
    build_vtf_with_mip_overrides(
        width,
        height,
        frames,
        &HashMap::new(),
        format,
        mipmaps,
        version,
    )
}

/// 同上，但指定级别的 mip 用调用方给的像素，不从 mip0 缩小。
///
/// 用来做「渐变喷漆」：近处看 mip0，远处的低分辨率级换成另一张图，
/// 游戏按距离切换 LOD 时就能看到颜色/图案渐变。覆盖图必须与那一级同分辨率，
/// 对多帧动图的所有帧都生效（mip 级别是贴图级属性，不是帧级属性）。
pub fn build_vtf_with_mip_overrides(
    width: u32,
    height: u32,
    frames: &[&[u8]],
    mip_overrides: &HashMap<usize, Vec<u8>>,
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
    // Frames 是头部里的 u16：超了会被 `as u16` 静默截断，写出一份「帧数和数据对不上」
    // 的贴图，解析端只会报体积不符，很难倒推到这里
    if frames.len() > u16::MAX as usize {
        return Err(AppError::other(format!(
            "帧数太多：VTF 头部只能用 u16 存帧数，最多 {} 帧（现在是 {}）",
            u16::MAX,
            frames.len()
        )));
    }
    // 非 2 的幂只有「高清喷漆」这一个理由，超了 512 KB 游戏直接不加载，
    // 与其生成一个装不进游戏的 vpk，不如当场拒绝
    if !(w.is_power_of_two() && h.is_power_of_two()) {
        let est = vtf_size_estimate(width, height, frames.len() as u32, format, false, version);
        if est > L4D2_SPRAY_LIMIT {
            return Err(AppError::other(format!(
                "高清尺寸 {w}x{h} 成品 {} KB，超过 L4D2 喷漆的 512 KB 上限，游戏不会加载",
                est.div_ceil(1024)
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

    // mip 级数：VTFLib 的 ComputeMipmapCount 一路算到 1×1（不是只到 4×4）
    let mip_count: usize = if mipmaps {
        (w.max(h).ilog2() as usize) + 1
    } else {
        1
    };

    // 覆盖图先整体校验一遍：级别越界或尺寸不对就在写文件前报出来，
    // 不要等写到一半才发现，留下半份 VTF。
    for (&level, rgba) in mip_overrides {
        if level == 0 || level >= mip_count {
            return Err(AppError::other(format!(
                "mip {level} 不存在（当前共 {mip_count} 级，可替换 1～{}）",
                mip_count - 1
            )));
        }
        let lw = (w >> level).max(1);
        let lh = (h >> level).max(1);
        if rgba.len() != lw * lh * 4 {
            return Err(AppError::other(format!(
                "mip {level} 的像素长度不对：期望 {} 字节（{lw}x{lh} RGBA），收到 {}",
                lw * lh * 4,
                rgba.len()
            )));
        }
    }

    // 逐帧的 mip 链，mip0 在最前。默认每一级都从 mip0 直接重采样，而不是逐级减半——
    // VTFLib 的 Create() 就是这么做的（`stbir_resize` 从 pSource 到 w>>m）。
    // 被替换的级别直接塞调用方的像素，所有帧共用这一张。
    let mut frame_chains: Vec<Vec<(usize, usize, Vec<u8>)>> = Vec::with_capacity(frames.len());
    for f in frames {
        let mut chain = Vec::with_capacity(mip_count);
        chain.push((w, h, f.to_vec()));
        for m in 1..mip_count {
            let lw = (w >> m).max(1);
            let lh = (h >> m).max(1);
            let pixels = match mip_overrides.get(&m) {
                Some(override_pixels) => override_pixels.clone(),
                None => resize_stb(f, w, h, lw, lh, StbFilter::Box),
            };
            chain.push((lw, lh, pixels));
        }
        frame_chains.push(chain);
    }

    // 缩略图：固定 DXT1，边长取「逐次减半后第一个 ≤16」。有同尺寸 mip 就解那一级，
    // 没有就从 mip0 解出来再按 catmull-rom 缩小 —— 对应 VTFLib 的 GenerateThumbnail()。
    // 关键点：主格式是 DXT 时，VTFLib 不是拿原始 RGBA 生成缩略图，而是把已压好的
    // 块数据解回 RGBA 再压一遍，所以这里必须跟着解码，否则二进制对不上。
    let (thumb_w, thumb_h) = {
        let (mut tw, mut th) = (w, h);
        while tw > 16 || th > 16 {
            tw = (tw / 2).max(1);
            th = (th / 2).max(1);
        }
        (tw, th)
    };
    let match_idx = frame_chains[0]
        .iter()
        .position(|(lw, lh, _)| *lw == thumb_w && *lh == thumb_h);
    // VTFLib 手里只有已经转换/压缩过的数据，它把存好的字节解回 RGBA 再处理。
    // 所以这里也要「存一遍再解一遍」，否则 alpha 语义（BGR 的 255、DXT 的量化值）
    // 就和它不一样。
    let decode_compressed = |rgba: &[u8], lw: usize, lh: usize| -> Vec<u8> {
        let mut enc = Vec::new();
        write_level(&mut enc, rgba, lw, lh, format);
        decode_level(&enc, lw, lh, format)
    };
    let mut thumb_data = Vec::new();
    match match_idx {
        Some(i) => {
            let (lw, lh, rgba) = &frame_chains[0][i];
            // 只有主格式与低分辨率格式（恒为 DXT1）相同时，VTFLib 才直接拷这一级的
            // 块数据；Dxt1a 的 ImageFormat 是 20、低分辨率格式是 13，走的是 Convert 分支，
            // 也就是「解码成 RGBA 再按 DXT1 压一遍」，不能直接拷。
            let src = if format == PixelFormat::Dxt1 {
                rgba.clone()
            } else {
                decode_compressed(rgba, *lw, *lh)
            };
            write_level(&mut thumb_data, &src, thumb_w, thumb_h, PixelFormat::Dxt1);
        }
        None => {
            let base = decode_compressed(frames[0], w, h);
            // 注意：VTFLib 的 CVTFFile::Resize 把滤波参数写死成了 STBIR_FILTER_BOX，
            // 调用处传的 MIPMAP_FILTER_CATROM 实际不生效。
            let src = resize_stb(&base, w, h, thumb_w, thumb_h, StbFilter::Box);
            write_level(&mut thumb_data, &src, thumb_w, thumb_h, PixelFormat::Dxt1);
        }
    }

    // flags 只由「格式」的 alpha 位数决定（VTFLib 不检查像素内容），
    // 关掉 mip 时额外置 NOMIP/NOLOD
    let mut flags = match format {
        PixelFormat::Dxt5 | PixelFormat::Bgra8888 | PixelFormat::Rgba8888 => FLAG_EIGHT_BIT_ALPHA,
        PixelFormat::Dxt1OneBitAlpha => FLAG_ONE_BIT_ALPHA,
        PixelFormat::Dxt1 | PixelFormat::Bgr888 => 0,
    };
    if !mipmaps {
        flags |= FLAG_NO_MIP | FLAG_NO_LOD;
    }

    // reflectivity：VTFLib 用 pow(v/255, 2.2) 查表，再按「行内求和 → 除以宽 →
    // 纵向累加 → 除以高」两级平均。顺序不能改，浮点结果会变。
    let mut reflectivity = [0.0f32; 3];
    for f in frames {
        let [rx, ry, rz] = compute_image_reflectivity(f, w, h);
        reflectivity[0] += rx;
        reflectivity[1] += ry;
        reflectivity[2] += rz;
    }
    let inv_frames = 1.0f32 / frames.len() as f32;
    for v in &mut reflectivity {
        *v *= inv_frames;
    }

    // 带缩略图时 7.3/7.4 有两条资源（缩略图 + 主图像），7.1/7.2 没有资源目录
    let has_thumb = true;
    let num_resources: u32 = if version.has_resource_dir() {
        if has_thumb { 2 } else { 1 }
    } else {
        0
    };
    let header_size = version.header_size(num_resources);
    let image_off = header_size as usize + thumb_data.len();

    let mut out = Vec::with_capacity(image_off + w * h * 4 * frames.len());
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
    out.push(mip_count as u8);
    if has_thumb {
        out.extend_from_slice(&IMAGE_FORMAT_DXT1.to_le_bytes());
        out.push(thumb_w as u8);
        out.push(thumb_h as u8);
    } else {
        out.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // lowResFormat = none
        out.push(0); // lowResWidth
        out.push(0); // lowResHeight
    }
    // depth 及之后的字段是 7.2 才补进来的；7.1 的头到低分辨率图高就结束了，
    // 这 16 字节在 7.1 文件里根本不存在（不是写成 0），否则图像数据会整体后移
    if version != VtfVersion::V7_1 {
        out.extend_from_slice(&1u16.to_le_bytes()); // depth（2D 贴图恒为 1）
        out.extend_from_slice(&[0u8; 3]); // padding2
        out.extend_from_slice(&num_resources.to_le_bytes()); // numResources
        out.extend_from_slice(&[0u8; 8]); // padding3
    } else {
        // 7.1 的头到此 63 字节，补 1 字节对齐到 64
        out.push(0);
    }

    // 到这里只写了「基础头」：7.1 是 64 字节，7.2+ 是 80 字节
    debug_assert_eq!(
        out.len(),
        version.header_size(0) as usize,
        "基础头长度"
    );

    // 7.3+ 资源目录。偏移是绝对位置：缩略图紧跟头，主图像在缩略图之后
    if version.has_resource_dir() {
        if has_thumb {
            out.extend_from_slice(&RSRC_TAG_LOW_RES.to_le_bytes());
            out.extend_from_slice(&header_size.to_le_bytes());
        }
        out.extend_from_slice(&RSRC_TAG_IMAGE.to_le_bytes());
        out.extend_from_slice(&(image_off as u32).to_le_bytes());
    }
    debug_assert_eq!(out.len(), header_size as usize);

    // 缩略图在前（7.2 无资源目录时同样如此）
    out.extend_from_slice(&thumb_data);

    // mip 链：先最小 mip，再逐级到 mip0；每级内按帧排列
    for level in (0..mip_count).rev() {
        for chain in &frame_chains {
            let (lw, lh, pixels) = &chain[level];
            write_level(&mut out, pixels, *lw, *lh, format);
        }
    }

    Ok(out)
}

/// Compressonator 的 `PadLine` / `PadBlock` 语义：把小图的已有像素按 2 的幂
/// **平铺**补齐到 4 个，而不是复制边缘像素。
///
/// 2×2 的块补成
/// `p0 p1 p0 p1 / p2 p3 p2 p3 / p0 p1 p0 p1 / p2 p3 p2 p3`，
/// 1×1 补成整块同色。1×1、2×2 这两个 mip 级只有 1 个块，块内像素排布会直接
/// 影响 BC1 的索引位，所以必须照抄。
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
        for by in (0..h).step_by(BLOCK_SIZE) {
            for bx in (0..w).step_by(BLOCK_SIZE) {
                let bw = BLOCK_SIZE.min(w - bx);
                let bh = BLOCK_SIZE.min(h - by);
                let mut rows = [[[0u8; 4]; BLOCK_SIZE]; BLOCK_SIZE];
                // 先填有效像素，再把行尾（和块尾部整行）补零——BC 块必须是满 4×4。
                for (dy, row) in rows.iter_mut().enumerate().take(bh) {
                    for (dx, cell) in row.iter_mut().enumerate().take(bw) {
                        let i = ((by + dy) * w + bx + dx) * 4;
                        *cell = [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]];
                    }
                    pad_tail(row, bw, BLOCK_SIZE);
                }
                pad_tail(&mut rows, bh, BLOCK_SIZE);
                // Compressonator 内部按 BGRA_8888 字节读取，等价于 0xAARRGGBB DWORD。
                // flatten 出来正是行优先顺序，与 block[dy * 4 + dx] 一一对应。
                let mut block = [0u32; 16];
                for (slot, px) in block.iter_mut().zip(rows.iter().flatten()) {
                    *slot = ((px[3] as u32) << 24)
                        | ((px[0] as u32) << 16)
                        | ((px[1] as u32) << 8)
                        | (px[2] as u32);
                }
                if format == PixelFormat::Dxt5 {
                    out.extend_from_slice(&crate::compressonator::compress_bc3_block(&block));
                } else if format == PixelFormat::Dxt1OneBitAlpha {
                    // VTFLib 对 DXT1 单比特透明传 bDXT1UseAlpha=true、nAlphaThreshold=0。
                    // 阈值 0 等于「所有像素都不透明」，所以产出与 Dxt1 完全一致。
                    out.extend_from_slice(&crate::compressonator::compress_bc1_block(&block, true, 0));
                } else {
                    out.extend_from_slice(&crate::compressonator::compress_bc1_block(&block, false, 0));
                }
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
        PixelFormat::Dxt1 | PixelFormat::Dxt1OneBitAlpha | PixelFormat::Dxt5 => {
            unreachable!("上面已处理块压缩")
        }
    }
}

/// 把「按目标格式存好的字节」还原成 RGBA8888。
///
/// VTFLib 生成缩略图时手里只有已经转换/压缩过的数据（`ConvertToRGBA8888`），
/// 所以 BGR888 解出来的 alpha 是 255、DXT1/DXT5 解出来的是量化后的值。缩略图
/// 的降采样又按 alpha 加权，这一步不还原就会和 VTFEdit 的产物对不上。
fn decode_level(data: &[u8], w: usize, h: usize, format: PixelFormat) -> Vec<u8> {
    match format {
        PixelFormat::Rgba8888 => data.to_vec(),
        PixelFormat::Bgra8888 => {
            let mut out = Vec::with_capacity(data.len());
            for px in data.chunks_exact(4) {
                out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
            out
        }
        PixelFormat::Bgr888 => {
            let mut out = Vec::with_capacity(w * h * 4);
            for px in data.chunks_exact(3) {
                out.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
            out
        }
        PixelFormat::Dxt1 | PixelFormat::Dxt1OneBitAlpha | PixelFormat::Dxt5 => {
            let bw = w.div_ceil(BLOCK_SIZE);
            let bh = h.div_ceil(BLOCK_SIZE);
            let bpb = format.block_bytes();
            let mut out = vec![0u8; w * h * 4];
            for by in 0..bh {
                for bx in 0..bw {
                    let off = (by * bw + bx) * bpb;
                    let px: [u32; 16] = if format == PixelFormat::Dxt5 {
                        let mut blk = [0u8; 16];
                        blk.copy_from_slice(&data[off..off + 16]);
                        crate::compressonator::decompress_bc3_block(&blk)
                    } else {
                        let mut blk = [0u8; 8];
                        blk.copy_from_slice(&data[off..off + 8]);
                        crate::compressonator::decompress_bc1_block(&blk)
                    };
                    for dy in 0..BLOCK_SIZE {
                        for dx in 0..BLOCK_SIZE {
                            let x = bx * BLOCK_SIZE + dx;
                            let y = by * BLOCK_SIZE + dy;
                            if x >= w || y >= h {
                                continue;
                            }
                            let p = px[dy * BLOCK_SIZE + dx];
                            let o = (y * w + x) * 4;
                            out[o] = (p >> 16) as u8;
                            out[o + 1] = (p >> 8) as u8;
                            out[o + 2] = p as u8;
                            out[o + 3] = (p >> 24) as u8;
                        }
                    }
                }
            }
            out
        }
    }
}

/* ---------------- reflectivity（VTFLib 算法） ---------------- */

/// VTFLib 的 `CVTFFile::ComputeImageReflectivity`。
///
/// 先用 `pow(v/255, 2.2)` 建 256 项查表，然后**分行**累加、每行除以宽度累加到
/// 列总和，最后除以高度。这种两级平均是为了避免大图在 f32 上累加丢精度，
/// 但也意味着加法顺序会影响最后一位——要和 VTFEdit 对齐就必须照抄。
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
    [
        sums[0] * col_inv,
        sums[1] * col_inv,
        sums[2] * col_inv,
    ]
}

/* ---------------- stb_image_resize 迁移（VTFLib 生成 mip / 缩略图就用它） ---------------- */

/// VTFLib 调 `stbir_resize_uint8_generic` 时参数是固定的：4 通道、alpha 是第 3 个
/// 通道、边缘 clamp、线性色彩空间。它先把颜色按 alpha 预乘（再给 alpha 加一个极小
/// 的 epsilon，避免 alpha=0 把颜色抹掉），做水平、垂直两趟一维滤波，最后反预乘并
/// 四舍五入回 8 位。
#[derive(Clone, Copy, PartialEq, Eq)]
enum StbFilter {
    /// `STBIR_FILTER_BOX`：生成 mip 和缩略图都用它（源码里 box 实际是 trapezoid 核）
    Box,
    /// `STBIR_FILTER_CATMULLROM`。
    ///
    /// VTFLib 的调用处写的是 `MIPMAP_FILTER_CATROM`，但 `CVTFFile::Resize` 内部把
    /// 滤波写死成了 `STBIR_FILTER_BOX`，所以这条分支实际走不到；保留实现是为了
    /// 对照源码，也方便将来 VTFLib 改回来时直接切换。
    #[allow(dead_code)]
    CatmullRom,
}

/// stb 给整型像素 alpha 加的量：2^-80。四次除以 2^20 在 f32 里都是精确的。
const STBIR_ALPHA_EPSILON: f32 = 1.0 / 1048576.0 / 1048576.0 / 1048576.0 / 1048576.0;

fn stbir_support(filter: StbFilter, scale: f32) -> f32 {
    match filter {
        // trapezoid：support = 0.5 + scale/2
        StbFilter::Box => 0.5 + scale / 2.0,
        StbFilter::CatmullRom => 2.0,
    }
}

fn stbir_kernel(filter: StbFilter, x: f32, scale: f32) -> f32 {
    let x = x.abs();
    match filter {
        StbFilter::Box => {
            let halfscale = scale / 2.0;
            let t = 0.5 + halfscale;
            if x >= t {
                0.0
            } else {
                let r = 0.5 - halfscale;
                if x <= r {
                    1.0
                } else {
                    (t - x) / scale
                }
            }
        }
        StbFilter::CatmullRom => {
            if x < 1.0 {
                1.0 - x * x * (2.5 - 1.5 * x)
            } else if x < 2.0 {
                2.0 - x * (4.0 + x * (0.5 * x - 2.5))
            } else {
                0.0
            }
        }
    }
}

/// 一个输入像素对哪些输出像素有贡献、各占多少权重
struct StbContributor {
    n0: i32,
    n1: i32,
    coef: Vec<f32>,
}

/// 按 stb 的降采样规则算一维权重：先遍历输入像素收集贡献，再逐个输出像素归一化。
///
/// 归一化是必须的——trapezoid / catmull-rom 在边界处的权重和不是 1，不归一化
/// 会让边缘变暗。
fn stbir_axis_weights(n_in: usize, n_out: usize, filter: StbFilter) -> (i32, Vec<StbContributor>) {
    let scale = n_out as f32 / n_in as f32;
    let support = stbir_support(filter, scale);
    let pixel_width = (support * 2.0 / scale).ceil() as i32;
    let margin = pixel_width / 2;
    let num_contrib = n_in as i32 + margin * 2;
    let in_radius = support / scale;

    let mut groups: Vec<StbContributor> = Vec::with_capacity(num_contrib as usize);
    for n in 0..num_contrib {
        let in_center = (n - margin) as f32 + 0.5;
        let lower = (in_center - in_radius) * scale;
        let upper = (in_center + in_radius) * scale;
        let out_center = in_center * scale;
        let first = (lower + 0.5).floor() as i32;
        let mut last = (upper - 0.5).floor() as i32;
        let mut coef = Vec::with_capacity((last - first + 1).max(1) as usize);
        for i in 0..=(last - first) {
            let out_pixel_center = (i + first) as f32 + 0.5;
            coef.push(stbir_kernel(filter, out_pixel_center - out_center, scale) * scale);
        }
        // 尾部权重为 0 的项直接丢掉，n1 跟着缩
        while coef.len() > 1 && coef[coef.len() - 1] == 0.0 {
            coef.pop();
            last -= 1;
        }
        groups.push(StbContributor {
            n0: first,
            n1: last,
            coef,
        });
    }

    // 逐输出归一化：同一个输出可能被多个输入覆盖，按输入顺序累加
    for i in 0..n_out as i32 {
        let mut total = 0.0f32;
        for g in &groups {
            if i < g.n0 {
                break;
            }
            if i <= g.n1 {
                total += g.coef[(i - g.n0) as usize];
            }
        }
        let inv = 1.0 / total;
        for g in &mut groups {
            if i < g.n0 {
                break;
            }
            if i <= g.n1 {
                g.coef[(i - g.n0) as usize] *= inv;
            }
        }
    }

    for g in &mut groups {
        g.n1 = g.n1.min(n_out as i32 - 1);
    }
    (margin, groups)
}

/// 一趟一维滤波。`horizontal` 为真时按行横向重采样，否则按列纵向。
///
/// 累加顺序必须与 stb 一致：它遍历输入像素、把贡献散播到输出上，所以对同一个
/// 输出像素来说，贡献是按输入下标升序叠加的。
fn stbir_filter_axis(
    src: &[f32],
    w: usize,
    h: usize,
    n_out: usize,
    filter: StbFilter,
    horizontal: bool,
) -> Vec<f32> {
    if horizontal {
        let (margin, groups) = stbir_axis_weights(w, n_out, filter);
        let mut out = vec![0.0f32; h * n_out * 4];
        for y in 0..h {
            for (gi, g) in groups.iter().enumerate() {
                let xin = (gi as i32 - margin).clamp(0, w as i32 - 1) as usize;
                let src_off = (y * w + xin) * 4;
                let k0 = g.n0.max(0);
                let k1 = g.n1.min(n_out as i32 - 1);
                for k in k0..=k1 {
                    let c = g.coef[(k - g.n0) as usize];
                    let off = (y * n_out + k as usize) * 4;
                    for ch in 0..4 {
                        out[off + ch] += src[src_off + ch] * c;
                    }
                }
            }
        }
        out
    } else {
        let (margin, groups) = stbir_axis_weights(h, n_out, filter);
        let mut out = vec![0.0f32; n_out * w * 4];
        for (gi, g) in groups.iter().enumerate() {
            let yin = (gi as i32 - margin).clamp(0, h as i32 - 1) as usize;
            let src_row = yin * w * 4;
            let k0 = g.n0.max(0);
            let k1 = g.n1.min(n_out as i32 - 1);
            for k in k0..=k1 {
                let c = g.coef[(k - g.n0) as usize];
                let off = k as usize * w * 4;
                for x in 0..w {
                    for ch in 0..4 {
                        out[off + x * 4 + ch] += src[src_row + x * 4 + ch] * c;
                    }
                }
            }
        }
        out
    }
}

/// 把浮点值写回 8 位：先夹到 [0,1]，再 `(int)(v*255 + 0.5)`（C 的截断，不是四舍六入）
fn stbir_encode_u8(v: f32) -> u8 {
    // NaN 走到这里会原样留下，clamp 的 NaN 行为与此一致
    let clamped = v.clamp(0.0, 1.0);
    (clamped * 255.0 + 0.5) as u8
}

/// 等价于 VTFLib 里那次 `stbir_resize_uint8_generic` 调用的降采样。
fn resize_stb(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize, filter: StbFilter) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    // 解码：归一化到 0..1，alpha 加 epsilon，颜色按 alpha 预乘
    let mut dec = vec![0.0f32; sw * sh * 4];
    for i in 0..sw * sh {
        let o = i * 4;
        let a = src[o + 3] as f32 / 255.0 + STBIR_ALPHA_EPSILON;
        dec[o] = src[o] as f32 / 255.0 * a;
        dec[o + 1] = src[o + 1] as f32 / 255.0 * a;
        dec[o + 2] = src[o + 2] as f32 / 255.0 * a;
        dec[o + 3] = a;
    }
    let hbuf = stbir_filter_axis(&dec, sw, sh, dw, filter, true);
    let vbuf = stbir_filter_axis(&hbuf, dw, sh, dh, filter, false);
    // 编码：反预乘、夹紧、四舍五入
    let mut out = vec![0u8; dw * dh * 4];
    for i in 0..dw * dh {
        let o = i * 4;
        let a = vbuf[o + 3];
        let inv = if a != 0.0 { 1.0 / a } else { 0.0 };
        out[o] = stbir_encode_u8(vbuf[o] * inv);
        out[o + 1] = stbir_encode_u8(vbuf[o + 1] * inv);
        out[o + 2] = stbir_encode_u8(vbuf[o + 2] * inv);
        out[o + 3] = stbir_encode_u8(a);
    }
    out
}

/// 生成 VMT 文本。
pub fn build_vmt(opts: &SprayOptions) -> String {
    build_vmt_for(opts, &opts.name, opts.animated, opts.frame_rate)
}

/// 生成某一张喷漆的 VMT。
///
/// 多张打包时每张的贴图名、是否动图、帧率都可能不同，所以这三项由调用方给，
/// 其余材质参数（shader / 透明 / 忽略Z）整包共用。
fn build_vmt_for(opts: &SprayOptions, name: &str, animated: bool, frame_rate: u32) -> String {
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
    if animated {
        let rate = if frame_rate == 0 { 10 } else { frame_rate };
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

/// 生成 `scripts/sprays_manifest.txt`。
///
/// 键是喷漆菜单里的显示名，值是对应的 vtf 文件名（只写文件名，不带目录）。
/// 排版照工坊喷漆包来的：块名不加引号，条目是「8 空格 + 两个制表符 + 8 空格」对齐。
/// **行序就是菜单顺序**，所以顺序由调用方（用户拖出来的列表顺序）决定。
fn build_manifest(items: &[(String, String)]) -> String {
    let mut out = String::from("sprays_manifest\n{\n\n");
    for (label, name) in items {
        out.push_str(&format!(
            "        \"{}\"\t\t        \"{name}.vtf\"\n",
            escape_kv(label)
        ));
    }
    out.push_str("\n}\n");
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
    // 与 build_vtf 保持一致：缩略图固定带，7.3/7.4 因此有两条资源
    let has_thumb = true;
    let num_resources: u32 = if version.has_resource_dir() {
        if has_thumb { 2 } else { 1 }
    } else {
        0
    };
    let header = version.header_size(num_resources) as usize;
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return header;
    }
    // 单帧的 mip 链体积：帧数只乘这一份，缩略图是整张贴图共用一张
    let mut per_frame = format.level_bytes(w, h);
    if mipmaps {
        // 一路降到 1×1，与 build_vtf 的 mip 链一致
        let mip_count = (w.max(h).ilog2() as usize) + 1;
        for m in 1..mip_count {
            per_frame += format.level_bytes((w >> m).max(1), (h >> m).max(1));
        }
    }
    let mut thumb = 0;
    if has_thumb {
        let (mut tw, mut th) = (w, h);
        while tw > 16 || th > 16 {
            tw = (tw / 2).max(1);
            th = (th / 2).max(1);
        }
        let blocks = tw.div_ceil(BLOCK_SIZE) * th.div_ceil(BLOCK_SIZE);
        thumb = blocks * PixelFormat::Dxt1.block_bytes();
    }
    header + per_frame * frame_count.max(1) as usize + thumb
}

/// 计划里的一张：只描述「叫什么、几帧」，不含像素。
pub struct SprayItemMeta {
    pub name: String,
    pub label: String,
    pub frames: u32,
    pub animated: bool,
    pub frame_rate: u32,
}

/// 计划里的一张的估算结果。
pub struct SprayItemPlan {
    pub name: String,
    pub label: String,
    pub vtf_bytes: usize,
    pub vmt_bytes: usize,
    pub frames: u32,
    pub over_limit: bool,
    /// 这张的 VMT 文本（关掉 VMT 时为空）
    pub vmt: String,
}

/// 喷漆计划：VMT 文本 + 各文件预估字节数（无需真实像素）。
pub struct SprayPlanInfo {
    /// 第一张的 VMT（单张时的旧字段，多张请用 `items[i].vmt`）
    pub vmt: String,
    /// 各张之和
    pub vtf_bytes: usize,
    pub vmt_bytes: usize,
    pub addon_info_bytes: usize,
    /// `scripts/sprays_manifest.txt` 的字节数（喷漆清单，files 模式不写）
    pub manifest_bytes: usize,
    pub vpk_bytes: usize,
    pub mip_count: u8,
    /// 所有张的帧数之和
    pub frames: u32,
    /// 封面（addonimage.jpg）字节数，0 表示不生成
    pub cover_bytes: usize,
    /// L4D2 喷漆 VTF 的实际上限，前端用来提示「超出游戏不加载」
    pub l4d2_limit: usize,
    pub items: Vec<SprayItemPlan>,
}

pub fn plan(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frame_count: u32,
    mipmaps: bool,
) -> SprayPlanInfo {
    plan_pack(
        opts,
        width,
        height,
        &[SprayItemMeta {
            name: opts.name.clone(),
            label: opts.title.trim().to_string(),
            frames: frame_count,
            animated: opts.animated,
            frame_rate: opts.frame_rate,
        }],
        mipmaps,
    )
}

/// 多张喷漆的预估。每张的 VTF 体积单独算，manifest 按最终顺序拼接，
/// 所以「哪一张超了 512 KB」能精确指到具体那一张。
pub fn plan_pack(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    items: &[SprayItemMeta],
    mipmaps: bool,
) -> SprayPlanInfo {
    let mut plans: Vec<SprayItemPlan> = Vec::with_capacity(items.len());
    let mut total_vtf = 0usize;
    let mut total_vmt = 0usize;
    let mut total_frames = 0u32;
    let mut pairs: Vec<(String, String)> = Vec::with_capacity(items.len());

    for it in items {
        let frames = it.frames.max(1);
        // 关掉 VMT 时预览与体积都按「不生成」算，避免界面显示一个不会写进包的文件
        let vmt = if opts.write_vmt {
            build_vmt_for(opts, &it.name, it.animated && frames > 1, it.frame_rate)
        } else {
            String::new()
        };
        let vtf_bytes = vtf_size_estimate(width, height, frames, opts.format, mipmaps, opts.version);
        total_vtf += vtf_bytes;
        total_vmt += vmt.len();
        total_frames += frames;
        let label = if it.label.trim().is_empty() {
            it.name.clone()
        } else {
            it.label.trim().to_string()
        };
        plans.push(SprayItemPlan {
            name: it.name.clone(),
            label: label.clone(),
            vtf_bytes,
            vmt_bytes: vmt.len(),
            frames,
            over_limit: vtf_bytes > L4D2_SPRAY_LIMIT,
            vmt,
        });
        pairs.push((label, it.name.clone()));
    }

    let manifest_bytes = build_manifest(&pairs).len();
    let addon_info_bytes = build_addoninfo(opts).len();
    // 封面只在 VPK 里有意义，估算时算进总量，单独也给一份给界面显示
    let cover_bytes = opts.cover.as_ref().map(|c| c.len()).unwrap_or(0);
    let vpk_bytes =
        total_vtf + total_vmt + addon_info_bytes + manifest_bytes + cover_bytes;

    let mip_count = if mipmaps {
        let w = (width as usize).max(1);
        let h = (height as usize).max(1);
        ((w.max(h).ilog2() as usize) + 1) as u8
    } else {
        1
    };

    let vmt = plans.first().map(|p| p.vmt.clone()).unwrap_or_default();

    SprayPlanInfo {
        vmt,
        vtf_bytes: total_vtf,
        vmt_bytes: total_vmt,
        addon_info_bytes,
        manifest_bytes,
        vpk_bytes,
        mip_count,
        frames: total_frames,
        cover_bytes,
        l4d2_limit: L4D2_SPRAY_LIMIT,
        items: plans,
    }
}

/// 打包里的一张喷漆：贴图名（未 sanitize）、菜单显示名、逐帧像素。
pub struct SprayItem {
    pub name: String,
    pub label: String,
    /// 每帧 `w*h*4` 的 RGBA；长度为 1 即静态
    pub frames: Vec<Vec<u8>>,
    pub animated: bool,
    pub frame_rate: u32,
    /// 逐级 mip 覆盖图（key 为 mip 级别，1 起）；空表示全部自动缩小
    pub mip_overrides: HashMap<usize, Vec<u8>>,
}

/// 生成整个喷漆 vpk：N 张贴图 + N 份材质 + 一份喷漆清单 + addoninfo（+ 可选封面）。
///
/// 目录结构照工坊喷漆包（`materials/vgui/logos/`、`scripts/sprays_manifest.txt`）。
/// 顺序即 `items` 顺序，也就是游戏喷漆菜单里的排列顺序。
pub fn build_spray_pack(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    items: &[SprayItem],
) -> AppResult<(Vec<PackEntry>, usize)> {
    if items.is_empty() {
        return Err(AppError::other("至少需要一张喷漆"));
    }
    if items.len() > MAX_SPRAY_ITEMS {
        return Err(AppError::other(format!(
            "一个包最多 {MAX_SPRAY_ITEMS} 张喷漆（现在 {} 张）",
            items.len()
        )));
    }

    // 先把所有名字定下来：重名会互相覆盖文件，必须在编码前拦掉
    let mut names: Vec<String> = Vec::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        let name = sanitize_name(&it.name).map_err(|e| {
            AppError::other(format!(
                "第 {} 张的贴图名有问题：{e}",
                i + 1
            ))
        })?;
        if names.contains(&name) {
            return Err(AppError::other(format!(
                "第 {} 张的贴图名「{name}」和前面重复了，文件名会撞车",
                i + 1
            )));
        }
        names.push(name);
    }

    let mut entries: Vec<PackEntry> = Vec::with_capacity(items.len() * 2 + 3);
    let mut pairs: Vec<(String, String)> = Vec::with_capacity(items.len());

    for (i, it) in items.iter().enumerate() {
        if it.frames.is_empty() {
            return Err(AppError::other(format!("第 {} 张没有图像数据", i + 1)));
        }
        let name = &names[i];
        let frefs: Vec<&[u8]> = it.frames.iter().map(|f| f.as_slice()).collect();
        let vtf = build_vtf_with_mip_overrides(
            width,
            height,
            &frefs,
            &it.mip_overrides,
            opts.format,
            opts.mipmaps,
            opts.version,
        )?;
        if vtf.len() > L4D2_SPRAY_LIMIT {
            crate::logs::warn(
                "spray",
                format!(
                    "第 {} 张（{name}）的 VTF 有 {} KB，超过 L4D2 喷漆上限 512 KB，游戏可能不加载；建议改用 DXT1/DXT5 压缩或降低尺寸/帧数",
                    i + 1,
                    vtf.len() / 1024
                ),
            );
        }
        entries.push(PackEntry {
            path: format!("materials/vgui/logos/{name}.vtf"),
            data: vtf,
        });
        // 标了动图但只给一帧时按静态写，避免写出带代理却只有 1 帧的异常贴图
        let animated = it.animated && it.frames.len() > 1;
        // 材质定义可选：关掉时包里只有贴图，游戏不会自己加载这张喷漆
        if opts.write_vmt {
            entries.push(PackEntry {
                path: format!("materials/vgui/logos/{name}.vmt"),
                data: build_vmt_for(opts, name, animated, it.frame_rate).into_bytes(),
            });
        }
        let label = if it.label.trim().is_empty() {
            name.clone()
        } else {
            it.label.trim().to_string()
        };
        pairs.push((label, name.clone()));
    }

    // 喷漆清单 / addoninfo / 封面：三份公共文件，与暂存打包共用同一段生成逻辑
    entries.extend(build_pack_meta(opts, &pairs));
    let size = entries.iter().map(|e| e.data.len()).sum();
    Ok((entries, size))
}

/// 生成一个喷漆包里的三份公共文件：`sprays_manifest.txt`、`addoninfo.txt`、封面。
///
/// 贴图与材质由调用方提供（打包时现编码，多张暂存时从临时目录读回），
/// 这样「整包字节」不会因为走哪条路径而不同。
pub fn build_pack_meta(opts: &SprayOptions, pairs: &[(String, String)]) -> Vec<PackEntry> {
    // 喷漆清单：游戏靠它把 vgui/logos 下的贴图登记进「喷漆」菜单，
    // 工坊里的喷漆包都带这一份，缺了包里就算有图也选不到
    let mut out = vec![PackEntry {
        path: "scripts/sprays_manifest.txt".to_string(),
        data: build_manifest(pairs).into_bytes(),
    }];
    // addoninfo 放包根：L4D2 认的是根目录（见 l4d2/addons.rs::addoninfo_entry），
    // MOD 库也按同一顺序找，才有标题/作者
    out.push(PackEntry {
        path: "addoninfo.txt".to_string(),
        data: build_addoninfo(opts).into_bytes(),
    });
    // 封面必须放在 VPK 根目录的 addonimage.jpg，L4D2 和本工具的 MOD 卡片都按这个路径找
    if let Some(cover) = &opts.cover {
        out.push(PackEntry {
            path: "addonimage.jpg".to_string(),
            data: cover.clone(),
        });
    }
    out
}

/// 单张入口，保留原签名（大量既有测试与调用点都按它写）。
#[allow(dead_code)] // 保留无覆盖版给外部调用/旧代码，命令侧走 _with_mips
pub fn build_spray_vpk(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frames: &[Vec<u8>],
) -> AppResult<(Vec<PackEntry>, usize)> {
    build_spray_vpk_with_mips(opts, width, height, frames, &HashMap::new())
}

/// 单张喷漆成包，可指定逐 mip 覆盖图。
pub fn build_spray_vpk_with_mips(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frames: &[Vec<u8>],
    mip_overrides: &HashMap<usize, Vec<u8>>,
) -> AppResult<(Vec<PackEntry>, usize)> {
    if frames.is_empty() {
        return Err(AppError::other("至少需要一帧图像"));
    }
    let item = SprayItem {
        name: opts.name.clone(),
        label: opts.title.trim().to_string(),
        frames: frames.to_vec(),
        animated: opts.animated,
        frame_rate: opts.frame_rate,
        mip_overrides: mip_overrides.clone(),
    };
    build_spray_pack(opts, width, height, &[item])
}

#[allow(dead_code)]
pub fn write_spray(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frames: &[Vec<u8>],
) -> AppResult<u64> {
    write_spray_with_mips(opts, width, height, frames, &HashMap::new())
}

/// 打成 VPK，可指定逐 mip 覆盖图。
pub fn write_spray_with_mips(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frames: &[Vec<u8>],
    mip_overrides: &HashMap<usize, Vec<u8>>,
) -> AppResult<u64> {
    let (entries, _) =
        build_spray_vpk_with_mips(opts, width, height, frames, mip_overrides)?;
    write_vpk(&opts.out_path, &entries)
}

/// 不打包，只把 `<name>.vtf` 与 `.vmt` 两个成品文件平铺写到指定目录。
///
/// 给「我要自己塞进别的 addon / 手动测试」的用户用：不建子目录，
/// 清单 / addoninfo / 封面属于「打成 mod」的范畴，这里都不写。
#[allow(dead_code)]
pub fn write_spray_files(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frames: &[Vec<u8>],
    out_dir: &std::path::Path,
) -> AppResult<u64> {
    write_spray_files_with_mips(opts, width, height, frames, &HashMap::new(), out_dir)
}

/// 导出 VTF + VMT 两个文件，可指定逐 mip 覆盖图。
///
/// 只取包内路径的文件名平铺写到 `out_dir`，不再创建 `materials/vgui/logos/` 子目录。
pub fn write_spray_files_with_mips(
    opts: &SprayOptions,
    width: u32,
    height: u32,
    frames: &[Vec<u8>],
    mip_overrides: &HashMap<usize, Vec<u8>>,
    out_dir: &std::path::Path,
) -> AppResult<u64> {
    let (entries, _) = build_spray_vpk_with_mips(opts, width, height, frames, mip_overrides)?;
    std::fs::create_dir_all(out_dir)
        .map_err(|e| AppError::other(format!("创建导出目录失败 {}: {e}", out_dir.display())))?;
    let mut total = 0u64;
    for entry in &entries {
        // 只要贴图和材质，清单 / addoninfo / 封面属于「打成 mod」的范畴
        if !(entry.path.ends_with(".vtf") || entry.path.ends_with(".vmt")) {
            continue;
        }
        // 包内路径形如 materials/vgui/logos/x.vtf，这里只取文件名平铺落盘
        let file_name = std::path::Path::new(&entry.path)
            .file_name()
            .ok_or_else(|| AppError::other(format!("无效的导出文件名: {}", entry.path)))?;
        let dest = out_dir.join(file_name);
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
            } else {
                // 空白和标点都压成下划线：贴图名要能直接当 VTF 文件名用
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

    /// 与 VTFLib 参考程序做全矩阵逐字节对照（尺寸 × 格式 × 版本 × mip 开关 × 帧数）。
    ///
    /// 需要外部夹具（不在仓库里），所以默认 `#[ignore]`。夹具由
    /// `report/vtf-test/ref_cmp/vtf_reference.exe` 用 VTFLib 自带 lib 生成：
    ///
    /// ```text
    /// # 夹具目录结构：D:/s/report/vtf-test/ref_cmp/
    /// #   cases.txt             每行 "<format> <mips 0|1> <minor> <w> <h> [frames]"
    /// #   src_<w>x<h>.bin       该尺寸的 RGBA8888 源图（单帧）
    /// #   src_<w>x<h>_f<N>.bin  多帧源图（N 帧按序拼接）
    /// #   m_<format>_<mips>_<minor>_<w>x<h>[_f<N>].vtf   VTFLib 产物
    /// python gen_anim.py    # 重新生成多帧源图与产物
    /// cargo test --release matches_vtflib_reference -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "需要 report/vtf-test/ref_cmp 下的 VTFLib 夹具"]
    fn matches_vtflib_reference() {
        let dir = std::path::Path::new("D:/s/report/vtf-test/ref_cmp");
        let cases = std::fs::read_to_string(dir.join("cases.txt")).unwrap();
        let mut total = 0usize;
        let mut bad = 0usize;
        let mut animated = 0usize;
        for line in cases.lines() {
            let p: Vec<&str> = line.split_whitespace().collect();
            if p.len() < 5 {
                continue;
            }
            let fmt = match p[0] {
                "rgba8888" => PixelFormat::Rgba8888,
                "bgr888" => PixelFormat::Bgr888,
                "bgra8888" => PixelFormat::Bgra8888,
                "dxt1" => PixelFormat::Dxt1,
                "dxt1a" => PixelFormat::Dxt1OneBitAlpha,
                "dxt5" => PixelFormat::Dxt5,
                _ => continue,
            };
            let mips = p[1] == "1";
            let ver = match p[2] {
                "2" => VtfVersion::V7_2,
                "3" => VtfVersion::V7_3,
                _ => VtfVersion::V7_4,
            };
            let w: u32 = p[3].parse().unwrap();
            let h: u32 = p[4].parse().unwrap();
            let frames: usize = p.get(5).map(|s| s.parse().unwrap()).unwrap_or(1);
            // 第 7 列是逗号分隔的额外标记：a = 每帧 alpha 不同，s3 = StartFrame=3
            let extra = p.get(6).copied().unwrap_or("");
            let alpha_var = extra.split(',').any(|t| t == "a");
            let start_frame: u16 = extra
                .split(',')
                .find_map(|t| t.strip_prefix('s'))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let (src_path, name) = if frames > 1 {
                animated += 1;
                let suffix = if alpha_var {
                    format!("_fa{frames}")
                } else {
                    format!("_f{frames}")
                };
                let mut name =
                    format!("m_{}_{}_{}_{}x{}{}", p[0], p[1], p[2], w, h, suffix);
                if start_frame > 0 {
                    name.push_str(&format!("_s{start_frame}"));
                }
                name.push_str(".vtf");
                (format!("src_{w}x{h}{suffix}.bin"), name)
            } else {
                (
                    format!("src_{w}x{h}.bin"),
                    format!("m_{}_{}_{}_{}x{}.vtf", p[0], p[1], p[2], w, h),
                )
            };
            let src = std::fs::read(dir.join(src_path)).unwrap();
            let n = w as usize * h as usize * 4;
            let refs: Vec<&[u8]> = src.chunks_exact(n).take(frames).collect();
            assert_eq!(refs.len(), frames, "{name}: 源图不够 {frames} 帧");
            let mut ours = build_vtf_with_frames(w, h, &refs, fmt, mips, ver).unwrap();
            if start_frame > 0 {
                // build_vtf 把 StartFrame 写死 0（与 VTFLib 的默认一致）。这批夹具是
                // SetStartFrame 的产物，差异理应只有 0x1A 那两个字节——补上再比，
                // 这样后面头布局、缩略图、mip 链仍然全部过字节校验。
                ours[0x1A..0x1C].copy_from_slice(&start_frame.to_le_bytes());
            }
            let want = std::fs::read(dir.join(&name)).unwrap();
            total += 1;
            if ours != want {
                bad += 1;
                let at = ours
                    .iter()
                    .zip(want.iter())
                    .position(|(a, b)| a != b)
                    .unwrap_or(usize::MAX);
                println!(
                    "MISMATCH {name}: len {} vs {} first_diff={at}",
                    ours.len(),
                    want.len()
                );
            }
        }
        println!(
            "vtflib reference: {}/{} cases byte-identical（其中动图 {} 例）",
            total - bad,
            total,
            animated
        );
        assert_eq!(bad, 0, "{bad} cases differ from VTFLib");
    }

    /// 从产物里读出实际布局：`(缩略图偏移, 缩略图字节数, 主图像偏移)`。
    ///
    /// 7.2 里缩略图紧跟在头后面；7.3+ 在资源目录里有两条 entry（先低分辨率、后主图像），
    /// 断言一律走这个函数，避免把偏移写死在测试里。
    fn layout_of(vtf: &[u8]) -> (usize, usize, usize) {
        let minor = u32::from_le_bytes([vtf[8], vtf[9], vtf[10], vtf[11]]);
        let tw = vtf[61] as usize;
        let th = vtf[62] as usize;
        let thumb_len = PixelFormat::Dxt1.level_bytes(tw, th);
        if minor >= 3 {
            let low_off = u32::from_le_bytes([vtf[84], vtf[85], vtf[86], vtf[87]]) as usize;
            let img_off = u32::from_le_bytes([vtf[92], vtf[93], vtf[94], vtf[95]]) as usize;
            (low_off, thumb_len, img_off)
        } else {
            let hsize = u32::from_le_bytes([vtf[12], vtf[13], vtf[14], vtf[15]]) as usize;
            (hsize, thumb_len, hsize + thumb_len)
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
        // mipCount 在头部第 56 字节；mip 链一路算到 1x1，4x4 → 3 级
        assert_eq!(vtf[56], 3);
        // 4x4 已 <= 16，缩略图就是 4x4（和 mip0 同尺寸，但格式固定为 DXT1）
        assert_eq!(vtf[57], IMAGE_FORMAT_DXT1 as u8, "低分辨率格式恒为 DXT1");
        assert_eq!((vtf[61], vtf[62]), (4, 4), "缩略图尺寸");
        let (thumb_off, thumb_len, img_off) = layout_of(&vtf);
        assert_eq!(thumb_off, VTF_HEADER_SIZE as usize);
        assert_eq!(thumb_len, 8, "4x4 是一块 DXT1");
        assert_eq!(img_off, VTF_HEADER_SIZE as usize + thumb_len);
        // 数据段 = 缩略图 + 1*1 + 2*2 + 4*4 像素 × 4 字节
        assert_eq!(vtf.len(), img_off + (1 + 4 + 16) * 4);
    }

    /// 7.1 的头只有 64 字节（7.2 补到 80 时新增了 depth 与 numResources 位置），
    /// 图像数据整体前移 16 字节，前 64 字节与 7.2 一一对应。
    #[test]
    fn vtf_71_writes_64_byte_header() {
        let data = solid(4, 4, [10, 20, 30, 255]);
        let v71 = build_vtf(4, 4, &data, PixelFormat::Dxt5, false, VtfVersion::V7_1).unwrap();
        let v72 = build_vtf(4, 4, &data, PixelFormat::Dxt5, false, VtfVersion::V7_2).unwrap();

        assert_eq!(&v71[0..4], b"VTF\0");
        assert_eq!(u32::from_le_bytes([v71[4], v71[5], v71[6], v71[7]]), 7);
        assert_eq!(
            u32::from_le_bytes([v71[8], v71[9], v71[10], v71[11]]),
            1,
            "minor"
        );
        assert_eq!(
            u32::from_le_bytes([v71[12], v71[13], v71[14], v71[15]]),
            VTF_HEADER_SIZE_V71,
            "7.1 头 64 字节"
        );
        // 前 64 字节里只有三处不同：minor（8）、headerSize（12）、
        // 以及 7.1 的末位 padding（63）对上 7.2 的 depth 低字节（1）
        let diff: Vec<usize> = (0..64).filter(|&i| v71[i] != v72[i]).collect();
        assert_eq!(diff, vec![8, 12, 63], "7.1 头与 7.2 的差异仅在版本号与尾部字段");
        assert_eq!(&v71[16..63], &v72[16..63], "头中段逐字节相同");
        assert_eq!(v71.len(), v72.len() - 16, "比 7.2 少 16 字节");

        let thumb_len = PixelFormat::Dxt1.level_bytes(4, 4);
        assert_eq!(
            v71.len(),
            VTF_HEADER_SIZE_V71 as usize + thumb_len + PixelFormat::Dxt5.level_bytes(4, 4),
            "缩略图紧跟 64 字节头"
        );
        assert_eq!(&v71[64..], &v72[80..], "图像数据整体前移 16 字节");

        assert_eq!(
            vtf_size_estimate(4, 4, 1, PixelFormat::Dxt5, false, VtfVersion::V7_1),
            v71.len()
        );
    }

    #[test]
    fn accepts_71_spelling_variants() {
        for raw in ["7.1", "71", "v7.1", "V7.1"] {
            assert_eq!(VtfVersion::parse(raw).unwrap(), VtfVersion::V7_1, "{raw}");
        }
        // 空串还是默认 7.2，没被 7.1 抢走
        assert_eq!(VtfVersion::parse("").unwrap(), VtfVersion::V7_2);
        assert!(VtfVersion::parse("7.0").is_err());
    }

    /// 7.3/7.4 在 80 字节基础头之后追加资源条目（每条 8 字节）。
    /// 带缩略图时是两条：低分辨率(tag=0x01) + 主图像(tag=0x30)，headerSize=96。
    #[test]
    fn vtf_74_writes_resource_directory() {
        let data = solid(4, 4, [255, 0, 0, 255]);
        for v in [VtfVersion::V7_3, VtfVersion::V7_4] {
            let vtf = build_vtf(4, 4, &data, PixelFormat::Bgra8888, false, v).unwrap();
            assert_eq!(&vtf[0..4], b"VTF\0", "{v:?} 签名");
            assert_eq!(u32::from_le_bytes([vtf[4], vtf[5], vtf[6], vtf[7]]), 7);
            assert_eq!(u32::from_le_bytes([vtf[8], vtf[9], vtf[10], vtf[11]]), v.minor());
            // headerSize = 80 + 2*8
            assert_eq!(u32::from_le_bytes([vtf[12], vtf[13], vtf[14], vtf[15]]), 96);
            // numResources 在偏移 68（其后 72-79 是 padding3）
            assert_eq!(u32::from_le_bytes([vtf[68], vtf[69], vtf[70], vtf[71]]), 2);
            // 第一条：低分辨率缩略图
            assert_eq!(vtf[80], RSRC_TAG_LOW_RES as u8, "{v:?} 第 1 条 tag");
            assert_eq!(
                u32::from_le_bytes([vtf[84], vtf[85], vtf[86], vtf[87]]),
                96,
                "{v:?} 第 1 条 offset"
            );
            // 第二条：主图像，紧跟缩略图之后
            assert_eq!(vtf[88], RSRC_TAG_IMAGE as u8, "{v:?} 第 2 条 tag");
            let thumb_len = 8;
            assert_eq!(
                u32::from_le_bytes([vtf[92], vtf[93], vtf[94], vtf[95]]),
                (96 + thumb_len) as u32,
                "{v:?} 第 2 条 offset"
            );
            // 像素段紧跟完整头之后
            assert_eq!(vtf.len(), 96 + thumb_len + 4 * 4 * 4);
            // 第一像素落盘为 BGRA：红 [255,0,0,255] → [0,0,255,255]
            assert_eq!(&vtf[96 + thumb_len..100 + thumb_len], &[0, 0, 255, 255]);
        }

        // 同一张图切到 7.4 只比 7.2 多 16 字节（两条资源条目本身）
        let v72 = build_vtf(4, 4, &data, PixelFormat::Bgra8888, false, VtfVersion::V7_2).unwrap();
        let v74 = build_vtf(4, 4, &data, PixelFormat::Bgra8888, false, VtfVersion::V7_4).unwrap();
        assert_eq!(v74.len(), v72.len() + 16);
        // 预估也要同步反映这 16 字节差异
        let e72 = vtf_size_estimate(4, 4, 1, PixelFormat::Bgra8888, false, VtfVersion::V7_2);
        let e74 = vtf_size_estimate(4, 4, 1, PixelFormat::Bgra8888, false, VtfVersion::V7_4);
        assert_eq!(e74, e72 + 16);
        assert_eq!(e74, v74.len());
    }

    #[test]
    fn rejects_non_power_of_two() {
        let data = solid(3, 3, [1, 2, 3, 255]);
        assert!(build_vtf(3, 3, &data, PixelFormat::Bgra8888, false, VtfVersion::V7_2).is_err());
    }

    /// 社区「高清喷漆」尺寸：1024×1020 DXT1 无 mip。
    /// 缩略图 15×15 → 4×4 块 × 8 B = 128 B，加 80 B 头 + 255×255×8 B，
    /// 合计 520408 B，仍在 512 KB 以内；1024×1024 就会超。
    #[test]
    fn hires_1020x1020_dxt1_without_mips_fits_spray_limit() {
        let est = vtf_size_estimate(1020, 1020, 1, PixelFormat::Dxt1, false, VtfVersion::V7_2);
        // 255×255 个块 × 8 B + 15×15 缩略图（4×4 块 × 8 B）+ 80 B 头
        assert_eq!(est, 80 + 128 + 65_025 * 8);
        assert_eq!(est, 520_408);
        assert!(est <= L4D2_SPRAY_LIMIT);

        // 反过来：1024 见方连文件头都塞不进去，这就是为什么是 1020
        assert!(
            vtf_size_estimate(1024, 1024, 1, PixelFormat::Dxt1, false, VtfVersion::V7_2)
                > L4D2_SPRAY_LIMIT
        );

        let data = solid(1020, 1020, [200, 40, 40, 255]);
        let vtf = build_vtf(1020, 1020, &data, PixelFormat::Dxt1, false, VtfVersion::V7_2).unwrap();
        assert_eq!(vtf.len(), 520_408);
        assert_eq!(u16::from_le_bytes([vtf[16], vtf[17]]), 1020);
        assert_eq!(u16::from_le_bytes([vtf[18], vtf[19]]), 1020);
        // 无 mipmap → 只写 mip0
        assert_eq!(vtf[56], 1);
        // 1020 逐次减半到 15，缩略图就取 15x15
        assert_eq!((vtf[61], vtf[62]), (15, 15));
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
        assert!(vmt.contains("\"$basetexture\" \"vgui/logos/logo\""));
        assert!(vmt.contains("\"$translucent\" \"1\""));
        assert!(!vmt.contains("$ignorez"));
        assert!(!vmt.contains("AnimatedTexture"));

        let (entries, _) = build_spray_vpk(&opts, 4, 4, &[solid(4, 4, [9, 9, 9, 255])]).unwrap();
        // vtf + vmt + sprays_manifest + addoninfo
        assert_eq!(entries.len(), 4);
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
        // 无 mip：每帧 4x4*4 = 64 字节，3 帧共 192，加 80 头 + 缩略图
        let vtf = build_vtf_with_frames(4, 4, &[&f0, &f1, &f2], PixelFormat::Bgra8888, false, VtfVersion::V7_2).unwrap();
        assert_eq!(u16::from_le_bytes([vtf[24], vtf[25]]), 3);
        assert_eq!(vtf[56], 1); // mipCount
        let (_, thumb_len, img_off) = layout_of(&vtf);
        assert_eq!(vtf.len(), img_off + 3 * 4 * 4 * 4);

        // 校验数据段布局：mip-major、frame-minor —— 第一块应是 f0 全红。
        // 注意 VTF 存的是 BGRA：红 [255,0,0,255] 落盘为 [0,0,255,255]。
        let body = &vtf[img_off..];
        assert_eq!(body.len(), 3 * 4 * 4 * 4);
        let first_frame = &body[..64];
        assert!(first_frame.chunks_exact(4).all(|px| px[2] == 255 && px[0] == 0 && px[1] == 0));
        let second_frame = &body[64..128];
        assert!(second_frame.chunks_exact(4).all(|px| px[1] == 255 && px[0] == 0 && px[2] == 0));
        let _ = thumb_len;
    }

    #[test]
    fn mip_override_replaces_only_that_level() {
        use std::collections::HashMap;

        let base = solid(8, 8, [255, 0, 0, 255]); // 红
        let green = solid(2, 2, [0, 255, 0, 255]);
        let mut overrides = HashMap::new();
        overrides.insert(2usize, green);
        let vtf = build_vtf_with_mip_overrides(
            8,
            8,
            &[&base],
            &overrides,
            PixelFormat::Bgra8888,
            true,
            VtfVersion::V7_2,
        )
        .unwrap();

        let (_, _, img_off) = layout_of(&vtf);
        // 图像段按「最小级在前」写：1x1(4B) → 2x2(16B) → 4x4 → 8x8
        let mip2 = &vtf[img_off + 4..img_off + 20];
        assert!(mip2
            .chunks_exact(4)
            .all(|p| p[0] == 0 && p[1] == 255 && p[2] == 0 && p[3] == 255));
        // mip0 仍是原图（BGRA 存红 = [0,0,255,255]）
        let mip0 = &vtf[vtf.len() - 256..];
        assert!(mip0
            .chunks_exact(4)
            .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 255 && p[3] == 255));
    }

    #[test]
    fn mip_override_rejects_wrong_size() {
        use std::collections::HashMap;

        let base = solid(8, 8, [255, 0, 0, 255]);
        let mut overrides = HashMap::new();
        // mip 2 是 2x2，给 4x4 的数据必须当场报错
        overrides.insert(2usize, solid(4, 4, [0, 255, 0, 255]));
        assert!(build_vtf_with_mip_overrides(
            8,
            8,
            &[&base],
            &overrides,
            PixelFormat::Bgra8888,
            true,
            VtfVersion::V7_2,
        )
        .is_err());
    }

    #[test]
    fn plan_estimate_matches_built_size() {
        let opts = base_opts();
        let p = plan(&opts, 64, 64, 1, true);
        assert_eq!(p.mip_count, 7);
        assert_eq!(p.frames, 1);
        // 直接 build 一次，字节数应当一致（VTF + VMT + 喷漆清单 + addoninfo）
        let vtf = build_vtf(64, 64, &solid(64, 64, [10, 20, 30, 255]), PixelFormat::Bgra8888, true, VtfVersion::V7_2).unwrap();
        assert_eq!(p.vtf_bytes, vtf.len());
        assert_eq!(
            p.vpk_bytes,
            vtf.len() + p.vmt_bytes + p.addon_info_bytes + p.manifest_bytes
        );
    }

    #[test]
    fn dxt1_and_dxt5_write_correct_block_layout() {
        let data = solid(8, 8, [255, 0, 0, 255]);
        // 8x8 缩略图就是 8x8（<=16），一块 4x4 的... 实际是 2x2=4 个块
        let dxt1 = build_vtf(8, 8, &data, PixelFormat::Dxt1, false, VtfVersion::V7_2).unwrap();
        let (thumb_off, thumb_len, img_off) = layout_of(&dxt1);
        let blocks = 4; // 8x8 / (4x4) = 2x2
        assert_eq!(thumb_len, blocks * 8);
        // 8x8 = 4 个 4x4 块，BC1 每块 8 字节
        assert_eq!(dxt1.len(), img_off + blocks * 8);
        let fmt = u32::from_le_bytes([dxt1[52], dxt1[53], dxt1[54], dxt1[55]]);
        assert_eq!(fmt, IMAGE_FORMAT_DXT1);
        // 纯红端点：RGB565 = 0xF800
        let c0 = u16::from_le_bytes([dxt1[img_off], dxt1[img_off + 1]]);
        assert_eq!(c0, 0xF800);
        assert_eq!(
            u32::from_le_bytes([
                dxt1[img_off + 4], dxt1[img_off + 5], dxt1[img_off + 6], dxt1[img_off + 7]
            ]),
            0
        );
        let _ = thumb_off;

        let dxt5 = build_vtf(8, 8, &data, PixelFormat::Dxt5, false, VtfVersion::V7_2).unwrap();
        let (_, _, img_off) = layout_of(&dxt5);
        // BC3 每块 16 字节 = alpha 8 + color 8
        assert_eq!(dxt5.len(), img_off + blocks * 16);
        let fmt = u32::from_le_bytes([dxt5[52], dxt5[53], dxt5[54], dxt5[55]]);
        assert_eq!(fmt, IMAGE_FORMAT_DXT5);
        // Compressonator 的 8 点 alpha ramp 会把 [255,256] 原地交换，
        // 最终写入的字节是 a0=0、a1=255（与 VTFLib 自带 lib 一致）。
        assert_eq!(dxt5[img_off], 0, "alpha 端点 a0");
        assert_eq!(dxt5[img_off + 1], 255, "alpha 端点 a1");
        let c0 = u16::from_le_bytes([dxt5[img_off + 8], dxt5[img_off + 9]]);
        assert_eq!(c0, 0xF800, "颜色块紧跟在 alpha 块之后");
    }

    #[test]
    fn mip_chain_runs_to_one_by_one_and_estimate_matches() {
        let data = solid(64, 64, [10, 20, 30, 255]);
        for fmt in [PixelFormat::Dxt1, PixelFormat::Dxt5] {
            let vtf = build_vtf(64, 64, &data, fmt, true, VtfVersion::V7_2).unwrap();
            // mip 链一路算到 1x1：64/32/16/8/4/2/1 共 7 级
            assert_eq!(vtf[56], 7, "{fmt:?} 的 mip 级数");
            assert_eq!(vtf.len(), vtf_size_estimate(64, 64, 1, fmt, true, VtfVersion::V7_2));
            // 同尺寸同 mip 链下，压缩产物必须明显小于未压缩
            let raw = vtf_size_estimate(64, 64, 1, PixelFormat::Bgra8888, true, VtfVersion::V7_2);
            assert!(vtf.len() < raw / 3, "{fmt:?} 压缩后应远小于未压缩");
        }
        let raw = build_vtf(64, 64, &data, PixelFormat::Bgra8888, true, VtfVersion::V7_2).unwrap();
        assert_eq!(raw[56], 7, "未压缩也是 7 级");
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
        // vtf + vmt + 喷漆清单 + addoninfo
        assert_eq!(archive.entries.len(), 4);
        let vtf = archive.read_path("materials/vgui/logos/logo.vtf").unwrap().unwrap();
        assert_eq!(&vtf[0..4], b"VTF\0");
        let vmt = archive.read_path("materials/vgui/logos/logo.vmt").unwrap().unwrap();
        assert!(String::from_utf8_lossy(&vmt).contains("$basetexture"));
        let manifest = archive
            .read_path("scripts/sprays_manifest.txt")
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&manifest).contains("\"logo.vtf\""));
        assert!(archive.read_path("addoninfo.txt").unwrap().is_some());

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
        assert_eq!(entries.len(), 3); // vtf + sprays_manifest + addoninfo
        assert_eq!(size, entries.iter().map(|e| e.data.len()).sum::<usize>());

        // 预估同步归零，不然界面上「材质 VMT」还显示一坨体积
        let p = plan(&opts, 8, 8, 1, true);
        assert_eq!(p.vmt_bytes, 0);
        assert!(p.vmt.is_empty());
        assert_eq!(
            p.vpk_bytes,
            p.vtf_bytes + p.addon_info_bytes + p.manifest_bytes + p.cover_bytes
        );

        // files 模式：只落一个 .vtf，平铺在目录根
        let out_dir = dir.join("files");
        let bytes = write_spray_files(&opts, 8, 8, &[solid(8, 8, [1, 2, 3, 255])], &out_dir).unwrap();
        let written: Vec<String> = std::fs::read_dir(&out_dir)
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
        // vtf + vmt + sprays_manifest + addoninfo + 封面
        assert_eq!(entries.len(), 5);
        let cover = entries.iter().find(|e| e.path == "addonimage.jpg").unwrap();
        assert_eq!(cover.data, jpeg);

        let p = plan(&opts, 8, 8, 1, true);
        assert_eq!(p.cover_bytes, jpeg.len());
        assert_eq!(
            p.vpk_bytes,
            p.vtf_bytes + p.vmt_bytes + p.addon_info_bytes + p.manifest_bytes + jpeg.len()
        );

        // 不生成封面时保持原样（不多出空文件）
        let mut no_cover = base_opts();
        no_cover.cover = None;
        let (entries2, _) = build_spray_vpk(&no_cover, 8, 8, &[solid(8, 8, [1, 2, 3, 255])]).unwrap();
        assert_eq!(entries2.len(), 4);
    }

    /// 「只出 VTF + VMT」：两个文件平铺在导出目录根，不建子目录，也不写 addoninfo / 封面。
    #[test]
    fn write_spray_files_exports_only_texture_and_material() {
        let dir = std::env::temp_dir().join(format!("saferoom-spray-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let mut opts = base_opts();
        opts.cover = Some(vec![0xFF, 0xD8, 0xFF, 0xD9]);
        let bytes = write_spray_files(&opts, 8, 8, &[solid(8, 8, [9, 8, 7, 255])], &dir).unwrap();

        let vtf_path = dir.join("logo.vtf");
        let vmt_path = dir.join("logo.vmt");
        assert!(vtf_path.exists(), "VTF 没写到目录根");
        assert!(vmt_path.exists(), "VMT 没写到目录根");
        assert!(!dir.join("addonimage.jpg").exists(), "files 模式不该写封面");
        assert!(!dir.join("addoninfo.txt").exists(), "files 模式不该写 addoninfo");
        assert!(
            !dir.join("scripts/sprays_manifest.txt").exists(),
            "files 模式不该写喷漆清单"
        );
        assert!(
            !dir.join("materials").exists(),
            "files 模式不该建 materials/ 子目录"
        );
        // 目录里只有这两个成品文件
        let listed: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(listed.len(), 2, "files 模式应只有两个文件: {listed:?}");

        let vtf = std::fs::read(&vtf_path).unwrap();
        assert_eq!(&vtf[0..4], b"VTF\0");
        assert_eq!(
            bytes as usize,
            vtf.len() + std::fs::metadata(&vmt_path).unwrap().len() as usize
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 动图端到端：多帧写进 VPK，再用解析器从包里读回来。
    ///
    /// 覆盖三件事：
    ///   1. 头部帧数、mip 级数、总体积（缩略图是整张贴图共用一张，不能乘帧数）；
    ///   2. 体积估算与实际字节数一致——估算偏了，界面上的「成品大小」和
    ///      512 KB 上限判断就都跟着偏；
    ///   3. 逐帧预览取到的是自己那一帧（帧偏移要按当前 mip 级算，不是整条链除以帧数）。
    #[test]
    fn animated_spray_vpk_roundtrips_with_frame_count_and_proxy() {
        use crate::vtf::{inspect, preview, VtfSource};
        use base64::Engine as _;

        let dir = std::env::temp_dir().join(format!("saferoom-spray-anim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("anim.vpk");
        let entry = "materials/vgui/logos/logo.vtf".to_string();
        let as_src = || VtfSource::Vpk {
            vpk: out.to_string_lossy().to_string(),
            entry: entry.clone(),
        };

        // ① 无 mipmap：帧数进头部，缩略图只一张
        let colors = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 200],
        ];
        let mut opts = base_opts();
        opts.animated = true;
        opts.frame_rate = 12;
        opts.mipmaps = false;
        opts.out_path = out.clone();
        let frames: Vec<Vec<u8>> = colors.iter().map(|c| solid(8, 8, *c)).collect();
        write_spray(&opts, 8, 8, &frames).unwrap();

        let archive = crate::l4d2::vpk::VpkArchive::open(&out).unwrap();
        let vtf = archive.read_path(&entry).unwrap().unwrap();
        assert_eq!(&vtf[0..4], b"VTF\0");
        assert_eq!(u16::from_le_bytes([vtf[24], vtf[25]]), 3, "VTF 头帧数");
        assert_eq!(vtf[56], 1, "关掉 mipmap 只有 1 级");
        // 8x8 缩略图 = 4 块 DXT1 = 32 B，紧跟头之后；后面是 3 帧 × 8×8×4
        assert_eq!(vtf.len(), 80 + 4 * 8 + 3 * 8 * 8 * 4);
        assert_eq!(
            vtf.len(),
            vtf_size_estimate(8, 8, 3, opts.format, false, opts.version),
            "估算体积要等于实际字节数"
        );

        let info = inspect(&as_src()).unwrap();
        assert_eq!(info.frames, 3);
        assert_eq!(info.mip_count, 1);
        for (k, want) in colors.iter().enumerate() {
            let pv = preview(&as_src(), 0, k as u32).unwrap();
            assert!(pv.ok, "第 {k} 帧解不出来：{:?}", pv.message);
            let px = base64::engine::general_purpose::STANDARD
                .decode(&pv.pixels)
                .unwrap();
            assert_eq!(&px[0..4], want, "第 {k} 帧取错了");
        }

        let vmt = String::from_utf8(archive.read_path("materials/vgui/logos/logo.vmt").unwrap().unwrap())
            .unwrap();
        assert!(vmt.contains("\"AnimatedTexture\""));
        assert!(vmt.contains("\"animatedTextureFrameRate\" \"12\""));
        drop(archive);

        // ② 带 mipmap + DXT5：每帧自己的整条 mip 链都要能按帧取到
        let out2 = dir.join("anim_mips.vpk");
        let mut opts2 = base_opts();
        opts2.animated = true;
        opts2.format = PixelFormat::Dxt5;
        opts2.mipmaps = true;
        opts2.out_path = out2.clone();
        let colors2 = [
            [200, 30, 20, 255],
            [20, 200, 90, 255],
            [40, 60, 210, 255],
        ];
        let frames2: Vec<Vec<u8>> = colors2.iter().map(|c| solid(16, 16, *c)).collect();
        write_spray(&opts2, 16, 16, &frames2).unwrap();

        let info2 = inspect(&VtfSource::Vpk {
            vpk: out2.to_string_lossy().to_string(),
            entry: entry.clone(),
        })
        .unwrap();
        assert_eq!(info2.frames, 3);
        assert_eq!(info2.mip_count, 5, "16×16 一路到 1×1");
        for k in 0..3u32 {
            for level in [0u32, 4] {
                let pv = preview(
                    &VtfSource::Vpk {
                        vpk: out2.to_string_lossy().to_string(),
                        entry: entry.clone(),
                    },
                    level,
                    k,
                )
                .unwrap();
                assert!(
                    pv.ok,
                    "第 {k} 帧 mip{level} 解不出来：{:?}",
                    pv.message
                );
            }
        }
        let px = base64::engine::general_purpose::STANDARD
            .decode(
                &preview(
                    &VtfSource::Vpk {
                        vpk: out2.to_string_lossy().to_string(),
                        entry: entry.clone(),
                    },
                    0,
                    1,
                )
                .unwrap()
                .pixels,
            )
            .unwrap();
        // 第 1 帧是 (20,200,90)，DXT5 量化后允许几级误差
        assert!((px[0] as i32 - 20).abs() <= 6, "R={}", px[0]);
        assert!((px[1] as i32 - 200).abs() <= 6, "G={}", px[1]);
        assert!((px[2] as i32 - 90).abs() <= 8, "B={}", px[2]);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 二进制可复现性：同一张图、同一套参数，生成出来的 VTF 必须逐字节相同。
    ///
    /// 只测单帧（本阶段范围）。分辨率铺开到 1×1 / 2×2 边界、非方形、1024²、
    /// 以及 1020×1020 高清例外；格式覆盖全部 5 种，版本覆盖 7.2/7.3/7.4（7.1 只是头短 16 字节，另有专门用例），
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
        //
        // 最大那档在 debug 构建里最贵：一整条 mip 链逐级做 DXT 压缩，纯标量循环
        // 没有优化，16 种尺寸 × 5 格式 × 3 版本跑下来超过十分钟。这个测试要验证的
        // 是「同样输入多次构建字节一致」，mip 链用 512 一样覆盖得到，所以 debug
        // 下用 512 顶上；`cargo test --release` 仍然跑满 1024。
        let large: (u32, u32) = if cfg!(debug_assertions) {
            (512, 512)
        } else {
            (1024, 1024)
        };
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
            large,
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

    /// 帧数超过 u16 时必须在生成前拒绝：`as u16` 会静默截断，
    /// 写出来的贴图帧数与数据长度对不上，解析端只会报「体积不符」。
    #[test]
    fn rejects_frame_count_beyond_u16() {
        let one = vec![0u8, 0, 0, 255];
        let frames: Vec<Vec<u8>> = (0..=u16::MAX as usize).map(|_| one.clone()).collect();
        let refs: Vec<&[u8]> = frames.iter().map(|f| f.as_slice()).collect();
        let err = build_vtf_with_frames(
            1,
            1,
            &refs,
            PixelFormat::Bgra8888,
            false,
            VtfVersion::V7_2,
        )
        .unwrap_err();
        assert!(err.to_string().contains("帧数太多"), "{err}");
    }

    /// 非 2 的幂的动图。
    ///
    /// VTFLib 的 `Create` 会直接拒绝非 2 幂（`Invalid image width 68`），所以这批
    /// 没有参考产物可对；能验证的是我方产物的结构与逐帧解码。L4D2 的「高清喷漆」
    /// 正是靠非 2 幂尺寸把画面塞进 512 KB，所以这条路必须真的能走通。
    #[test]
    fn non_pot_animated_vtf_roundtrips() {
        use crate::vtf::{inspect, preview, VtfSource};
        use base64::Engine as _;

        let (w, h) = (68u32, 68u32);
        // DXT1 的端点走 RGB565，只有 0/255 这类值量化后能原样还原；
        // 用 220 会在解码时变成 222，断言颜色就没有意义了
        let colors = [[255u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];
        let frames: Vec<Vec<u8>> = colors
            .iter()
            .map(|c| solid(w as usize, h as usize, *c))
            .collect();
        let refs: Vec<&[u8]> = frames.iter().map(|f| f.as_slice()).collect();
        let bytes = build_vtf_with_frames(
            w,
            h,
            &refs,
            PixelFormat::Dxt1,
            false,
            VtfVersion::V7_4,
        )
        .unwrap();

        // 缩略图：68 → 34 → 17 → 8，8×8 DXT1 = 4 块 = 32 B
        assert_eq!((bytes[61], bytes[62]), (8, 8), "缩略图尺寸");
        assert_eq!(u16::from_le_bytes([bytes[24], bytes[25]]), 3, "帧数");
        assert_eq!(bytes[56], 1, "非 2 幂只允许无 mip");
        // 68×68 = 17×17 个 4×4 块，每块 8 B
        let per_frame = 17 * 17 * 8;
        assert_eq!(bytes.len(), 96 + 32 + per_frame * 3, "7.4 布局");

        let dir = std::env::temp_dir().join(format!("saferoom-nonpot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("np.vtf");
        std::fs::write(&path, &bytes).unwrap();
        let src = VtfSource::File {
            path: path.to_string_lossy().to_string(),
        };
        let info = inspect(&src).unwrap();
        assert_eq!(info.frames, 3);
        assert_eq!((info.width, info.height), (w, h));
        assert!(info.warnings.is_empty(), "{:?}", info.warnings);
        assert_eq!(info.trailing_bytes, 0);
        assert_eq!(
            info.image_bytes,
            per_frame as u64 * 3,
            "每帧体积应等于块数×8"
        );
        // 纯色块在 DXT1 里是精确的（端点同色，4 个索引同色），可逐帧断言
        for (k, want) in colors.iter().enumerate() {
            let pv = preview(&src, 0, k as u32).unwrap();
            assert!(pv.ok, "第 {k} 帧解不出来：{:?}", pv.message);
            let px = base64::engine::general_purpose::STANDARD
                .decode(&pv.pixels)
                .unwrap();
            assert_eq!(&px[0..4], want, "第 {k} 帧取错了");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 1020×1020 的动图必须被拒：单帧 520 KB 已经贴住 512 KB 上限，
    /// 两帧就是 1.04 MB，游戏根本不会加载。与其产出一个装不进去的 vpk，
    /// 不如在生成前说清楚。
    #[test]
    fn rejects_hires_1020x1020_animated() {
        let (w, h) = (1020u32, 1020u32);
        let one = solid(w as usize, h as usize, [10, 20, 30, 255]);
        let two = solid(w as usize, h as usize, [30, 20, 10, 255]);
        let err = build_vtf_with_frames(
            w,
            h,
            &[&one, &two],
            PixelFormat::Dxt1,
            false,
            VtfVersion::V7_4,
        )
        .unwrap_err();
        assert!(err.to_string().contains("512 KB"), "{err}");
        // 单帧本身是合法的，别把边界一起关掉
        let ok = build_vtf_with_frames(
            w,
            h,
            &[&one],
            PixelFormat::Dxt1,
            false,
            VtfVersion::V7_4,
        );
        assert!(ok.is_ok(), "1020×1020 单帧应该能生成：{:?}", ok.err());
    }

    /// 非 2 幂的动图：VTFLib 的 `Create` 硬性要求 2 的幂，造不出参考产物，
    /// 但它自己的 `Load` **不检查尺寸**。所以走单向交叉验证：我方生成，
    /// 交给 `vtf_decode.exe`（VTFLib）解成 RGBA，再和我方解码比对。
    #[test]
    #[ignore = "需要 report/vtf-test/ref_cmp 下的 vtf_decode.exe"]
    fn vtflib_decodes_our_non_pot_animated() {
        use base64::Engine as _;

        let dir = std::env::temp_dir().join(format!("saferoom-nonpot-x-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = "D:/s/report/vtf-test/ref_cmp/vtf_decode.exe";

        // 1020×8 顺带压到「缩略图 15×1」这条最窄的分支
        let cases: [(u32, u32, usize); 3] = [(68, 68, 2), (100, 100, 3), (1020, 8, 2)];
        for (w, h, n) in cases {
            // 同上：只用 RGB565 能精确还原的 0/255
            let palette = [[255u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];
            let colors: Vec<[u8; 4]> = (0..n).map(|k| palette[k % 3]).collect();
            let frames: Vec<Vec<u8>> = colors
                .iter()
                .map(|c| solid(w as usize, h as usize, *c))
                .collect();
            let refs: Vec<&[u8]> = frames.iter().map(|f| f.as_slice()).collect();
            let bytes = build_vtf_with_frames(
                w,
                h,
                &refs,
                PixelFormat::Dxt1,
                false,
                VtfVersion::V7_4,
            )
            .unwrap();
            let vtf = dir.join(format!("np_{w}x{h}.vtf"));
            std::fs::write(&vtf, &bytes).unwrap();

            let prefix = dir.join(format!("np_{w}x{h}"));
            let out = std::process::Command::new(exe)
                .arg(&vtf)
                .arg(&prefix)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{w}x{h}: vtf_decode 失败 {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let head = String::from_utf8_lossy(&out.stdout);
            let f: Vec<&str> = head.split_whitespace().collect();
            assert_eq!(f[0].parse::<u32>().unwrap(), w, "VTFLib 读到的宽");
            assert_eq!(f[1].parse::<u32>().unwrap(), h, "VTFLib 读到的高");
            assert_eq!(f[2].parse::<u32>().unwrap(), n as u32, "VTFLib 读到的帧数");

            let src = crate::vtf::VtfSource::File {
                path: vtf.to_string_lossy().to_string(),
            };
            for (k, want) in colors.iter().enumerate() {
                let raw = std::fs::read(format!("{}.f{k}.rgba", prefix.to_string_lossy())).unwrap();
                assert_eq!(raw.len(), w as usize * h as usize * 4, "解码缓冲大小");
                for i in 0..(w * h) as usize {
                    assert_eq!(
                        &raw[i * 4..i * 4 + 4],
                        want,
                        "{w}x{h} 第 {k} 帧第 ({}, {}) 个像素，VTFLib 解出来的不对",
                        i as u32 % w,
                        i as u32 / w
                    );
                }
                // 我方解码也得一致，否则只是「两边都错得一样」
                let pv = crate::vtf::preview(&src, 0, k as u32).unwrap();
                assert!(pv.ok, "{w}x{h} 第 {k} 帧我方解不出来：{:?}", pv.message);
                let px = base64::engine::general_purpose::STANDARD
                    .decode(&pv.pixels)
                    .unwrap();
                assert_eq!(&px[0..4], want, "{w}x{h} 第 {k} 帧我方解码");
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 动图版的二进制确定性：同一批帧、同一套参数，两次生成必须逐字节相同。
    ///
    /// 单帧测不出「帧顺序 / 逐帧 mip / 帧数参与 reflectivity 平均」这些多帧特有的
    /// 非确定性来源，比如 HashMap 迭代帧、或按帧并行时累加顺序不定。
    #[test]
    fn animated_vtf_is_byte_identical_across_builds() {
        /// 第 k 帧：有区分度的渐变 + 每帧不同的 alpha 台阶
        fn frame(w: usize, h: usize, k: usize) -> Vec<u8> {
            let mut out = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    out[i] = ((x * 7 + k * 31) & 0xFF) as u8;
                    out[i + 1] = ((y * 11 + k * 17) & 0xFF) as u8;
                    out[i + 2] = ((x * y + k * 5) & 0xFF) as u8;
                    out[i + 3] = if (x + y + k) % 5 == 0 { 0 } else { 255 };
                }
            }
            out
        }

        let mut cases = 0usize;
        for fmt in [
            PixelFormat::Dxt1,
            PixelFormat::Dxt1OneBitAlpha,
            PixelFormat::Dxt5,
            PixelFormat::Bgra8888,
        ] {
            for mipmaps in [false, true] {
                for ver in [VtfVersion::V7_2, VtfVersion::V7_3, VtfVersion::V7_4] {
                    let fs: Vec<Vec<u8>> = (0..4).map(|k| frame(32, 32, k)).collect();
                    let refs: Vec<&[u8]> = fs.iter().map(|f| f.as_slice()).collect();
                    let a = build_vtf_with_frames(32, 32, &refs, fmt, mipmaps, ver).unwrap();
                    let b = build_vtf_with_frames(32, 32, &refs, fmt, mipmaps, ver).unwrap();
                    assert_eq!(
                        a, b,
                        "同帧同参却不是逐字节相同：{fmt:?} mip={mipmaps} {ver:?}"
                    );
                    // 帧数必须真的写进产物里（否则「两次相同」可能只是都漏了帧）
                    let three = build_vtf_with_frames(32, 32, &refs[..3], fmt, mipmaps, ver).unwrap();
                    assert_ne!(a, three, "{fmt:?}: 3 帧和 4 帧的产物居然一样");
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 24, "组合数不对");
    }

    fn item(name: &str, label: &str, frames: Vec<Vec<u8>>, animated: bool) -> SprayItem {
        SprayItem {
            name: name.into(),
            label: label.into(),
            frames,
            animated,
            frame_rate: 12,
            mip_overrides: std::collections::HashMap::new(),
        }
    }

    #[test]
    fn packs_many_sprays_in_list_order() {
        let mut opts = base_opts();
        opts.animated = false;
        let items: Vec<SprayItem> = (1..=16)
            .map(|i| {
                item(
                    &format!("spray_{i:02}"),
                    &format!("喷漆 {i}"),
                    vec![solid(8, 8, [i as u8, 2, 3, 255])],
                    false,
                )
            })
            .collect();
        let (entries, size) = build_spray_pack(&opts, 8, 8, &items).unwrap();
        // 16 张 × (vtf + vmt) + manifest + addoninfo
        assert_eq!(entries.len(), 16 * 2 + 2);
        assert_eq!(
            size,
            entries.iter().map(|e| e.data.len()).sum::<usize>()
        );

        let manifest = entries
            .iter()
            .find(|e| e.path == "scripts/sprays_manifest.txt")
            .unwrap();
        let text = String::from_utf8(manifest.data.clone()).unwrap();
        // 行序必须跟列表顺序一致（这就是游戏菜单里的顺序）
        let mut cursor = 0;
        for i in 1..=16 {
            let needle = format!("\"喷漆 {i}\"\t\t        \"spray_{i:02}.vtf\"");
            let at = text[cursor..]
                .find(&needle)
                .unwrap_or_else(|| panic!("第 {i} 行顺序不对：\n{text}"));
            cursor += at + needle.len();
        }
        // 每张各自一对贴图/材质，路径都在 vgui/logos 下
        for i in 1..=16 {
            assert!(entries
                .iter()
                .any(|e| e.path == format!("materials/vgui/logos/spray_{i:02}.vtf")));
            assert!(entries
                .iter()
                .any(|e| e.path == format!("materials/vgui/logos/spray_{i:02}.vmt")));
        }
    }

    #[test]
    fn reorder_changes_manifest_rows_only() {
        let opts = base_opts();
        let a = item("a", "甲", vec![solid(8, 8, [1, 0, 0, 255])], false);
        let b = item("b", "乙", vec![solid(8, 8, [2, 0, 0, 255])], false);
        let (ab, _) = build_spray_pack(&opts, 8, 8, &[a, b]).unwrap();
        let a2 = item("a", "甲", vec![solid(8, 8, [1, 0, 0, 255])], false);
        let b2 = item("b", "乙", vec![solid(8, 8, [2, 0, 0, 255])], false);
        let (ba, _) = build_spray_pack(&opts, 8, 8, &[b2, a2]).unwrap();
        let rows = |entries: &[PackEntry]| {
            let m = entries
                .iter()
                .find(|e| e.path == "scripts/sprays_manifest.txt")
                .unwrap();
            String::from_utf8(m.data.clone()).unwrap()
        };
        let first = rows(&ab);
        let second = rows(&ba);
        assert_ne!(first, second, "换顺序后清单居然一样");
        assert!(first.find("甲").unwrap() < first.find("乙").unwrap());
        assert!(second.find("乙").unwrap() < second.find("甲").unwrap());
        // 贴图字节本身与顺序无关
        let vtf = |entries: &[PackEntry], p: &str| {
            entries
                .iter()
                .find(|e| e.path == p)
                .unwrap()
                .data
                .clone()
        };
        assert_eq!(
            vtf(&ab, "materials/vgui/logos/a.vtf"),
            vtf(&ba, "materials/vgui/logos/a.vtf")
        );
    }

    #[test]
    fn mixed_static_and_animated_write_proxy_per_item() {
        let mut opts = base_opts();
        opts.animated = false; // 整包开关不再决定单张：每张自己带
        let stat = item("still", "静态", vec![solid(8, 8, [9, 9, 9, 255])], false);
        let anim = item(
            "moving",
            "动图",
            vec![
                solid(8, 8, [1, 1, 1, 255]),
                solid(8, 8, [2, 2, 2, 255]),
                solid(8, 8, [3, 3, 3, 255]),
            ],
            true,
        );
        let (entries, _) = build_spray_pack(&opts, 8, 8, &[stat, anim]).unwrap();
        let vmt = |name: &str| {
            let p = format!("materials/vgui/logos/{name}.vmt");
            String::from_utf8(
                entries
                    .iter()
                    .find(|e| e.path == p)
                    .unwrap()
                    .data
                    .clone(),
            )
            .unwrap()
        };
        assert!(!vmt("still").contains("AnimatedTexture"));
        let moving = vmt("moving");
        assert!(moving.contains("AnimatedTexture"));
        assert!(moving.contains("\"animatedTextureFrameRate\" \"12\""));
        // 动图那张的 VTF 头里帧数应当是 3
        let vtf = &entries
            .iter()
            .find(|e| e.path == "materials/vgui/logos/moving.vtf")
            .unwrap()
            .data;
        let frames = u16::from_le_bytes([vtf[24], vtf[25]]);
        assert_eq!(frames, 3);
    }

    #[test]
    fn rejects_duplicate_names_in_pack() {
        let opts = base_opts();
        let a = item("dup", "甲", vec![solid(8, 8, [1, 1, 1, 255])], false);
        let b = item("DUP", "乙", vec![solid(8, 8, [2, 2, 2, 255])], false);
        let err = match build_spray_pack(&opts, 8, 8, &[a, b]) {
            Ok(_) => panic!("重名的包应当被拒绝"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("重复"), "错误信息里该指出重名：{err}");
        assert!(err.contains("第 2 张"), "错误信息里该指出是第几张：{err}");
    }

    #[test]
    fn rejects_more_than_sixteen() {
        let opts = base_opts();
        let items: Vec<SprayItem> = (0..17)
            .map(|i| {
                item(
                    &format!("s{i}"),
                    "",
                    vec![solid(8, 8, [i as u8, 0, 0, 255])],
                    false,
                )
            })
            .collect();
        let err = match build_spray_pack(&opts, 8, 8, &items) {
            Ok(_) => panic!("超过 16 张应当被拒绝"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("16"), "{err}");
    }

    #[test]
    fn pack_of_three_writes_readable_vpk() {
        let opts = base_opts();
        let items = vec![
            item("first", "第一张", vec![solid(16, 16, [10, 0, 0, 255])], false),
            item(
                "gif_one",
                "动图喷漆",
                vec![
                    solid(16, 16, [0, 10, 0, 255]),
                    solid(16, 16, [0, 20, 0, 255]),
                ],
                true,
            ),
            item("third", "第三张", vec![solid(16, 16, [0, 0, 10, 255])], false),
        ];
        let (entries, size) = build_spray_pack(&opts, 16, 16, &items).unwrap();
        let dir = std::env::temp_dir().join("saferoom-spray-test");
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("pack-three.vpk");
        let written = crate::l4d2::vpk_write::write_vpk(&out, &entries).unwrap();
        // size 只统计包内文件的数据字节（与 plan().vpk_bytes 同口径，供前端估算）；
        // 落盘的 VPK 还要写容器头和目录区，所以真实文件一定更大。
        assert!(
            written > size as u64,
            "VPK 应含头与目录开销：written={written}, data={size}"
        );

        let archive = crate::l4d2::vpk::VpkArchive::open(&out).unwrap();
        // 3 张 × (vtf + vmt) + manifest + addoninfo
        assert_eq!(archive.entries.len(), 8);
        let read = |path: &str| archive.read_path(path).unwrap().unwrap();
        assert_eq!(&read("materials/vgui/logos/first.vtf")[0..4], b"VTF\0");
        let manifest = String::from_utf8(read("scripts/sprays_manifest.txt")).unwrap();
        let first = manifest.find("第一张").unwrap();
        let second = manifest.find("动图喷漆").unwrap();
        let third = manifest.find("第三张").unwrap();
        assert!(first < second && second < third, "清单顺序应与列表一致：\n{manifest}");
        // 动图那张的 VMT 带代理，静态那张不带
        assert!(String::from_utf8(read("materials/vgui/logos/gif_one.vmt"))
            .unwrap()
            .contains("AnimatedTexture"));
        assert!(!String::from_utf8(read("materials/vgui/logos/first.vmt"))
            .unwrap()
            .contains("AnimatedTexture"));
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn plan_pack_totals_match_per_item_sum() {
        let opts = base_opts();
        let metas = vec![
            SprayItemMeta {
                name: "a".into(),
                label: "甲".into(),
                frames: 1,
                animated: false,
                frame_rate: 10,
            },
            SprayItemMeta {
                name: "b".into(),
                label: "乙".into(),
                frames: 4,
                animated: true,
                frame_rate: 8,
            },
        ];
        let info = plan_pack(&opts, 64, 64, &metas, true);
        assert_eq!(info.items.len(), 2);
        assert_eq!(info.vtf_bytes, info.items.iter().map(|i| i.vtf_bytes).sum::<usize>());
        assert_eq!(info.vmt_bytes, info.items.iter().map(|i| i.vmt_bytes).sum::<usize>());
        assert_eq!(info.frames, 5);
        assert!(!info.items[0].over_limit);
        // 4 帧的 VTF 必须比单帧大（否则帧数没算进去）
        assert!(info.items[1].vtf_bytes > info.items[0].vtf_bytes);
        assert!(info.items[1].vmt.contains("AnimatedTexture"));
        assert!(!info.items[0].vmt.contains("AnimatedTexture"));
        // 清单是按行算的：两张就是两行
        let manifest = build_manifest(&[("甲".into(), "a".into()), ("乙".into(), "b".into())]);
        assert_eq!(info.manifest_bytes, manifest.len());
    }
}
