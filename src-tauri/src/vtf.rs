//! VTF（Valve Texture Format）只读解析。
//!
//! 只做「看」不做「改」：读头部字段、算 mip 链偏移、列 7.3+ 的资源目录，
//! 顺带把 mip0 解出来给前端当预览图。
//!
//! 几个反直觉的点（都来自实测，别按直觉改回去）：
//! - `Version` 是**两个 u32**（主/次），不是两个 u16；按 u16 读会把 `headerSize`
//!   读成次版本号，后面全部错位。
//! - **mip 链倒着存**：紧跟数据区的是最小层，mip0（最大层）在文件末尾，
//!   所以偏移要从最小层往大层累加。
//! - 7.3+ 的 `headerSize` 不是常数：`80 + 8 × 资源数`（`-nothumbnail` 时是 88）。
//! - 偏移 44 是 `padding1`，`bumpScale` 在 48。

use std::path::Path;

use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::l4d2::vpk::VpkArchive;

const SIGNATURE: &[u8; 4] = b"VTF\0";
/// 读文件上限：真贴图不会这么大，超了直接拒，免得一次申请几 GB
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// 预览图最长边（前端 canvas 用不到更大，base64 白占内存）
const PREVIEW_MAX: u32 = 384;
/// L4D2 单个喷漆贴图上限，与 `spray.rs` 保持一致
const SPRAY_LIMIT: u64 = 512 * 1024;

/// 预览/解析的输入：磁盘上的文件，或 VPK 里的某个条目。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VtfSource {
    File {
        path: String,
    },
    Vpk {
        vpk: String,
        entry: String,
    },
}

struct Loaded {
    bytes: Vec<u8>,
    name: String,
    origin: String,
    kind: &'static str,
}

fn load(src: &VtfSource) -> AppResult<Loaded> {
    match src {
        VtfSource::File { path } => {
            let p = Path::new(path);
            let meta = std::fs::metadata(p).map_err(|e| {
                AppError::InvalidPath(format!("读不到这个文件：{path}（{e}）"))
            })?;
            if !meta.is_file() {
                return Err(AppError::InvalidPath(format!("不是文件：{path}")));
            }
            if meta.len() > MAX_FILE_BYTES {
                return Err(AppError::other(format!(
                    "文件太大（{}），不像是贴图",
                    human(meta.len())
                )));
            }
            let bytes = std::fs::read(p)?;
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("texture.vtf")
                .to_string();
            Ok(Loaded {
                bytes,
                name,
                origin: path.clone(),
                kind: "file",
            })
        }
        VtfSource::Vpk { vpk, entry } => {
            let archive = VpkArchive::open(vpk)?;
            // 先按完整路径精确匹配（`find` 是后缀匹配，会撞到同名文件）
            let needle = entry.trim_start_matches('/');
            let item = archive
                .entries
                .iter()
                .find(|e| e.path.eq_ignore_ascii_case(needle))
                .or_else(|| archive.find(needle))
                .ok_or_else(|| {
                    AppError::parse(format!("包里找不到这个条目：{entry}"))
                })?;
            if item.length as u64 + item.preload.len() as u64 > MAX_FILE_BYTES {
                return Err(AppError::other(format!(
                    "条目太大（{}），不像是贴图",
                    human(item.length as u64)
                )));
            }
            // 贴图经常超过 8MB（那是给读文本设的限），这里走无上限的读法
            let bytes = archive.read_entry_unbounded(item)?;
            let name = needle
                .rsplit('/')
                .next()
                .unwrap_or("texture.vtf")
                .to_string();
            Ok(Loaded {
                bytes,
                name,
                origin: format!("{vpk} → {needle}"),
                kind: "vpk",
            })
        }
    }
}

/* ---------------- 数据结构 ---------------- */

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VtfInfo {
    pub name: String,
    pub origin: String,
    pub source_kind: String,
    pub file_bytes: u64,

    pub version: String,
    pub major: u32,
    pub minor: u32,
    pub header_size: u32,
    pub expected_header_size: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub frames: u32,
    pub start_frame: u32,
    pub flags: u32,
    pub flag_rows: Vec<FlagRow>,
    pub reflectivity: [f32; 3],
    pub bump_scale: f32,

    pub image_format: u32,
    pub image_format_name: String,
    pub mip_count: u32,
    pub max_mips: u32,
    pub low_res_format: i64,
    pub low_res_format_name: String,
    pub low_res_width: u32,
    pub low_res_height: u32,

    pub faces: u32,
    pub is_cube: bool,

    pub resources: Vec<ResourceRow>,
    pub mips: Vec<MipRow>,
    pub thumbnail: Option<ThumbRow>,
    pub image_offset: u64,
    pub image_bytes: u64,
    pub layout: Vec<Segment>,
    pub trailing_bytes: u64,
    pub computed_bytes: u64,

    pub checks: Vec<Check>,
    pub warnings: Vec<String>,
    pub header_dump: Vec<u8>,
    pub preview: VtfPreview,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub ok: bool,
    pub message: Option<String>,
    pub width: u32,
    pub height: u32,
    pub source_width: u32,
    pub source_height: u32,
    pub level: u32,
    pub frame: u32,
    /// 原始 RGBA8888 字节的 base64（交给前端 canvas 画，不用在后端做 PNG）
    pub pixels: String,
}

/// 前端按这个名字取类型（对外导出别名，避免 clippy 抱怨名字太泛）
pub type VtfPreview = Preview;

/// 导出 PNG 用的一整帧：**不缩放**，尺寸就是这一级 mip 的真实尺寸。
///
/// 预览走 [`PREVIEW_MAX`] 缩小是为了显示快，但导出要的是原图——
/// 拿预览那张 384px 的图存盘，512² 的喷漆就变成 384² 了。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameRgba {
    pub width: u32,
    pub height: u32,
    pub level: u32,
    pub frame: u32,
    /// RGBA8888 字节的 base64，前端用 canvas 编成 PNG（后端不引 PNG 编码器）
    pub pixels: String,
}

impl Preview {
    fn failed(level: u32, frame: u32, w: u32, h: u32, message: impl Into<String>) -> Preview {
        Preview {
            ok: false,
            message: Some(message.into()),
            width: 0,
            height: 0,
            source_width: w,
            source_height: h,
            level,
            frame,
            pixels: String::new(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlagRow {
    pub bit: u32,
    pub name: String,
    pub set: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceRow {
    pub type_id: u32,
    pub name: String,
    pub flags: u32,
    pub offset: u32,
    /// `RSRCF_HAS_NO_DATA_CHUNK`：最后 4 字节是内联值，不是文件偏移
    pub inline: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MipRow {
    /// 0 = 最大层（mip0）
    pub level: u32,
    pub width: u32,
    pub height: u32,
    pub offset: u64,
    pub bytes: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbRow {
    pub offset: u64,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub format_name: String,
    pub preview: Preview,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub label: String,
    /// header / resources / thumb / image / extra
    pub kind: String,
    pub offset: u64,
    pub bytes: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub key: String,
    pub label: String,
    pub ok: bool,
    /// 只是提示，不算「不满足」：比如没有 alpha 通道，只影响能不能做透明喷漆，
    /// 不影响这张贴图能不能当喷漆用
    pub hint: bool,
    pub detail: String,
}

/* ---------------- 头部 ---------------- */

#[derive(Debug, Clone)]
struct Header {
    major: u32,
    minor: u32,
    header_size: u32,
    width: u32,
    height: u32,
    flags: u32,
    frames: u32,
    start_frame: u32,
    reflectivity: [f32; 3],
    bump_scale: f32,
    image_format: u32,
    mip_count: u32,
    low_res_format: i64,
    low_res_width: u32,
    low_res_height: u32,
    depth: u32,
    resources: Vec<(u32, u32, u32)>, // (type_id, flags, offset)
}

fn need(bytes: &[u8], offset: usize, len: usize) -> AppResult<()> {
    if bytes.len() < offset + len {
        return Err(AppError::parse(format!(
            "文件太短：0x{offset:02X} 处需要 {len} 字节，实际只有 {} 字节",
            bytes.len()
        )));
    }
    Ok(())
}

fn u8_at(bytes: &[u8], offset: usize) -> u8 {
    bytes[offset]
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn f32_at(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn parse_header(bytes: &[u8]) -> AppResult<Header> {
    if bytes.len() < 4 {
        return Err(AppError::parse("文件太短，连签名都没有"));
    }
    if &bytes[0..4] != SIGNATURE {
        return Err(AppError::parse(format!(
            "不是 VTF 文件（签名是 {:02X} {:02X} {:02X} {:02X}，应该是 56 54 46 00）",
            bytes[0], bytes[1], bytes[2], bytes[3]
        )));
    }
    if bytes.len() < 64 {
        return Err(AppError::parse("文件太短，连 64 字节的基础头都没有"));
    }

    let major = u32_at(bytes, 0x04);
    let minor = u32_at(bytes, 0x08);
    let header_size = u32_at(bytes, 0x0C);
    let width = u16_at(bytes, 0x10) as u32;
    let height = u16_at(bytes, 0x12) as u32;
    let flags = u32_at(bytes, 0x14);
    let frames = u16_at(bytes, 0x18) as u32;
    let start_frame = u16_at(bytes, 0x1A) as u32;

    need(bytes, 0x20, 12)?;
    let reflectivity = [
        f32_at(bytes, 0x20),
        f32_at(bytes, 0x24),
        f32_at(bytes, 0x28),
    ];
    need(bytes, 0x30, 4)?;
    let bump_scale = f32_at(bytes, 0x30);
    need(bytes, 0x34, 4)?;
    let image_format = u32_at(bytes, 0x34);
    let mip_count = u8_at(bytes, 0x38) as u32;
    need(bytes, 0x39, 4)?;
    let low_res_format = u32_at(bytes, 0x39) as i32 as i64;
    let low_res_width = u8_at(bytes, 0x3D) as u32;
    let low_res_height = u8_at(bytes, 0x3E) as u32;

    // 7.0/7.1 没有 depth 字段（那两版 0x3F 的残留字节不代表支持体纹理）
    let depth = if minor >= 2 && bytes.len() >= 0x41 {
        (u16_at(bytes, 0x3F) as u32).max(1)
    } else {
        1
    };

    let mut resources = Vec::new();
    if minor >= 3 && bytes.len() >= 0x48 {
        let count = u32_at(bytes, 0x44) as usize;
        let count = count.min(32); // 规范最多 32 项，坏文件别把我们带飞
        for i in 0..count {
            let at = 0x50 + i * 8;
            if bytes.len() < at + 8 {
                break;
            }
            let raw = u32_at(bytes, at);
            let type_id = raw & 0x00FF_FFFF;
            let rflags = raw >> 24;
            let offset = u32_at(bytes, at + 4);
            resources.push((type_id, rflags, offset));
        }
    }

    Ok(Header {
        major,
        minor,
        header_size,
        width: width.max(1),
        height: height.max(1),
        flags,
        frames: frames.max(1),
        start_frame,
        reflectivity,
        bump_scale,
        image_format,
        mip_count,
        low_res_format,
        low_res_width,
        low_res_height,
        depth,
        resources,
    })
}

/* ---------------- 像素格式 ---------------- */

/// 图像格式（ImageFormat 枚举的只读包装）
#[derive(Debug, Clone, Copy)]
struct Format(u32);

impl Format {
    fn name(self) -> &'static str {
        match self.0 {
            0 => "RGBA8888",
            1 => "ABGR8888",
            2 => "RGB888",
            3 => "BGR888",
            4 => "RGB565",
            5 => "I8",
            6 => "IA88",
            7 => "P8",
            8 => "A8",
            9 => "RGB888_BLUESCREEN",
            10 => "BGR888_BLUESCREEN",
            11 => "ARGB8888",
            12 => "BGRA8888",
            13 => "DXT1",
            14 => "DXT3",
            15 => "DXT5",
            16 => "BGRX8888",
            17 => "BGR565",
            18 => "BGRX5551",
            19 => "BGRA4444",
            20 => "DXT1_ONEBITALPHA",
            21 => "BGRA5551",
            22 => "UV88",
            23 => "UVWQ8888",
            24 => "RGBA16161616F",
            25 => "RGBA16161616",
            26 => "UVLX8888",
            u32::MAX => "NONE",
            _ => "未知格式",
        }
    }

    fn valid(self) -> bool {
        self.0 != u32::MAX && self.0 <= 26
    }

    /// 块压缩格式每个 4×4 块的字节数
    fn block_bytes(self) -> Option<u64> {
        match self.0 {
            13 | 20 => Some(8),
            14 | 15 => Some(16),
            _ => None,
        }
    }

    /// 未压缩格式每个像素占多少字节
    fn bpp(self) -> Option<u64> {
        match self.0 {
            0 | 1 | 11 | 12 | 16 => Some(4),
            2 | 3 | 9 | 10 => Some(3),
            4 | 6 | 17 | 18 | 19 | 21 => Some(2),
            5 | 7 | 8 | 22 => Some(1),
            _ => None,
        }
    }

    fn has_alpha(self) -> bool {
        matches!(self.0, 0 | 1 | 6 | 8 | 11 | 12 | 14 | 15 | 19 | 21 | 23 | 24 | 25 | 26)
    }
}

fn level_bytes(fmt: Format, w: u32, h: u32) -> u64 {
    if let Some(bb) = fmt.block_bytes() {
        let bw = (w as u64 + 3) / 4;
        let bh = (h as u64 + 3) / 4;
        bw.max(1) * bh.max(1) * bb
    } else if let Some(bpp) = fmt.bpp() {
        w as u64 * h as u64 * bpp
    } else {
        0
    }
}

fn level_dims(w0: u32, h0: u32, level: u32) -> (u32, u32) {
    (
        (w0 >> level.min(31)).max(1),
        (h0 >> level.min(31)).max(1),
    )
}

/// 理论上最多能有几级 mip。
///
/// 注意：块压缩格式**也会一路写到 1×1**（VTFCmd 实测 256×256 有 9 级），
/// 2×2 / 1×1 各占一个 4×4 块（16 字节）。所以这里不能像生成器那样
/// 砍到 4×4 为止，否则真实文件的偏移会整体少算几十字节，预览直接错位。
fn max_mip_levels(w: u32, h: u32) -> u32 {
    let longest = w.max(h).max(1);
    (31 - longest.leading_zeros()) + 1 // floor(log2)+1
}

/* ---------------- 布局计算 ---------------- */

struct Parsed {
    header: Header,
    fmt: Format,
    faces: u32,
    mips: u32,
    mip_rows: Vec<MipRow>,
    image_offset: u64,
    image_bytes: u64,
    thumbnail: Option<(u64, u64, u32, u32, u32)>, // (offset, bytes, w, h, format)
    warnings: Vec<String>,
}

impl Parsed {
    fn build(bytes: &[u8]) -> AppResult<Parsed> {
        let header = parse_header(bytes)?;
        let fmt = Format(header.image_format);
        let mut warnings = Vec::new();

        if header.major != 7 {
            warnings.push(format!(
                "主版本号是 {}，VTF 只见过 7.x，后面按 7.x 的布局强行解析",
                header.major
            ));
        }
        if header.minor > 5 {
            warnings.push(format!(
                "次版本号 7.{} 没在 L4D2 里出现过，字段布局按 7.5 处理",
                header.minor
            ));
        }
        if !fmt.valid() {
            warnings.push(format!(
                "图像格式 {} 不认识，mip 体积没法算，预览也解不了",
                header.image_format
            ));
        }

        // 资源目录：7.3+ 才能显式定位，其余版本按「头 → 缩略图 → 主图」推导
        let res_low = header
            .resources
            .iter()
            .find(|(t, f, _)| *t == 0x01 && (f & 0x02) == 0)
            .map(|(_, _, o)| *o as u64);
        let res_image = header
            .resources
            .iter()
            .find(|(t, f, _)| *t == 0x30 && (f & 0x02) == 0)
            .map(|(_, _, o)| *o as u64);

        // 缩略图
        let low_fmt = Format(header.low_res_format as u32);
        let has_thumb = low_fmt.valid()
            && header.low_res_width > 0
            && header.low_res_height > 0;
        let thumb_bytes = if has_thumb {
            level_bytes(low_fmt, header.low_res_width, header.low_res_height)
        } else {
            0
        };
        let thumb_offset = if has_thumb {
            res_low.unwrap_or(header.header_size as u64)
        } else {
            0
        };
        let thumbnail = if has_thumb {
            Some((
                thumb_offset,
                thumb_bytes,
                header.low_res_width,
                header.low_res_height,
                header.low_res_format as u32,
            ))
        } else {
            None
        };

        // 主图：有资源目录就信目录，否则紧跟在缩略图后面
        let image_offset = if let Some(off) = res_image {
            off
        } else {
            header.header_size as u64 + if has_thumb { thumb_bytes } else { 0 }
        };

        let faces = if header.flags & 0x4000 != 0 {
            if header.minor < 5 && header.start_frame == 0xFFFF {
                7 // 7.5 之前，StartFrame=0xFFFF 表示带球面图的立方体贴图
            } else {
                6
            }
        } else {
            1
        };

        let max_mips = max_mip_levels(header.width, header.height);
        let declared = if header.mip_count == 0 { 1 } else { header.mip_count };
        if header.mip_count > max_mips {
            warnings.push(format!(
                "头部写着 {} 级 mip，{w}×{h} 最多只放得下 {max_mips} 级",
                header.mip_count,
                w = header.width,
                h = header.height
            ));
        }
        let mips = declared.min(max_mips).max(1);

        // 每级体积 = 该级像素 × 帧 × 面 × 该级深度（体纹理逐级减半）
        let mut levels = Vec::with_capacity(mips as usize);
        for level in 0..mips {
            let (w, h) = level_dims(header.width, header.height, level);
            let depth_at = (header.depth >> level.min(31)).max(1) as u64;
            let one = level_bytes(fmt, w, h);
            levels.push((w, h, one * header.frames as u64 * faces as u64 * depth_at));
        }

        // 倒序累加：紧跟数据区的是最小层
        let mut mip_rows = vec![
            MipRow {
                level: 0,
                width: header.width,
                height: header.height,
                offset: 0,
                bytes: 0,
            };
            mips as usize
        ];
        let mut cursor = image_offset;
        for level in (0..mips).rev() {
            let (w, h, total) = levels[level as usize];
            mip_rows[level as usize] = MipRow {
                level,
                width: w,
                height: h,
                offset: cursor,
                bytes: total,
            };
            cursor = cursor.saturating_add(total);
        }
        let image_bytes = cursor.saturating_sub(image_offset);

        let file_len = bytes.len() as u64;
        let computed_end = cursor;
        if computed_end > file_len {
            warnings.push(format!(
                "按头部算出来的数据到第 {} 字节，文件只有 {} 字节 —— 大概率被截断",
                computed_end, file_len
            ));
        }
        let expected_header = expected_header_size(&header);
        if header.header_size != expected_header {
            warnings.push(format!(
                "headerSize 字段是 {}，按版本和资源目录应为 {}",
                header.header_size, expected_header
            ));
        }
        if header.header_size as u64 > file_len {
            warnings.push("headerSize 超过文件长度，头部字段可能已经损坏".to_string());
        }

        Ok(Parsed {
            header,
            fmt,
            faces,
            mips,
            mip_rows,
            image_offset,
            image_bytes,
            thumbnail,
            warnings,
        })
    }

    /// 取某一级（某一帧）的像素，缩到预览尺寸后返回 RGBA。
    fn preview(&self, bytes: &[u8], level: u32, frame: u32) -> Preview {
        let level = level.min(self.mips.saturating_sub(1));
        let frame = frame.min(self.header.frames.saturating_sub(1));
        let Some(row) = self.mip_rows.get(level as usize) else {
            return Preview::failed(level, frame, self.header.width, self.header.height, "mip 数据越界");
        };
        // 帧偏移必须按「当前这一级」的体积算：同一级里帧是连续的，级与级之间
        // 才是 mip 边界。早先这里用的是 image_bytes / frames（整条链除以帧数），
        // 只有单级 mip 时才凑巧正确；一旦带 mip，第 1 帧就会读到别的层上。
        let stride = row.bytes / self.header.frames.max(1) as u64;
        let offset = row.offset + frame as u64 * stride;
        preview_at(self.fmt, bytes, offset, row.width, row.height, level, frame)
    }

    /// 取某一级某一帧的**原始尺寸** RGBA，不缩放。给「导出 PNG」用。
    fn raw_frame(&self, bytes: &[u8], level: u32, frame: u32) -> AppResult<FrameRgba> {
        let level = level.min(self.mips.saturating_sub(1));
        let frame = frame.min(self.header.frames.saturating_sub(1));
        if !self.fmt.valid() {
            return Err(AppError::other(format!(
                "图像格式 {} 暂不支持解码，导不出 PNG",
                self.fmt.0
            )));
        }
        let row = self
            .mip_rows
            .get(level as usize)
            .ok_or_else(|| AppError::other(format!("mip {level} 不存在")))?;
        let need = level_bytes(self.fmt, row.width, row.height) as usize;
        // 与 preview 同一套偏移：同一级里帧连续，级与级之间才是 mip 边界
        let stride = row.bytes / self.header.frames.max(1) as u64;
        let start = (row.offset + frame as u64 * stride) as usize;
        let end = start.saturating_add(need);
        if end > bytes.len() {
            return Err(AppError::other(format!(
                "像素数据不完整：需要到第 {end} 字节，文件只有 {} 字节",
                bytes.len()
            )));
        }
        let rgba = decode(self.fmt, &bytes[start..end], row.width, row.height)?;
        Ok(FrameRgba {
            width: row.width,
            height: row.height,
            level,
            frame,
            pixels: base64::engine::general_purpose::STANDARD.encode(&rgba),
        })
    }
}

/// 从 `data` 的 `offset` 处解一张图，缩到 [`PREVIEW_MAX`] 以内。
fn preview_at(
    fmt: Format,
    data: &[u8],
    offset: u64,
    w: u32,
    h: u32,
    level: u32,
    frame: u32,
) -> Preview {
    if !fmt.valid() {
        return Preview::failed(level, frame, w, h, format!("图像格式 {} 暂不支持解码", fmt.0));
    }
    let need_bytes = level_bytes(fmt, w, h);
    let start = offset as usize;
    let end = start.saturating_add(need_bytes as usize);
    if end > data.len() {
        return Preview::failed(
            level,
            frame,
            w,
            h,
            format!(
                "像素数据不完整：需要到第 {end} 字节，文件只有 {} 字节",
                data.len()
            ),
        );
    }
    match decode(fmt, &data[start..end], w, h) {
        Ok(rgba) => {
            let (pw, ph, scaled) = downscale(&rgba, w, h, PREVIEW_MAX);
            Preview {
                ok: true,
                message: None,
                width: pw,
                height: ph,
                source_width: w,
                source_height: h,
                level,
                frame,
                pixels: base64::engine::general_purpose::STANDARD.encode(&scaled),
            }
        }
        Err(err) => Preview::failed(level, frame, w, h, err.to_string()),
    }
}

fn expected_header_size(header: &Header) -> u32 {
    let base = if header.minor <= 1 { 64 } else { 80 };
    let dir = if header.minor >= 3 {
        8 * header.resources.len() as u32
    } else {
        0
    };
    base + dir
}

/* ---------------- 解码 ---------------- */

fn rgb565(v: u16) -> (u8, u8, u8) {
    let r = ((v >> 11) & 0x1F) as u32;
    let g = ((v >> 5) & 0x3F) as u32;
    let b = (v & 0x1F) as u32;
    (
        ((r * 255 + 15) / 31) as u8,
        ((g * 255 + 31) / 63) as u8,
        ((b * 255 + 15) / 31) as u8,
    )
}

/// BC1（DXT1 / DXT1_ONEBITALPHA）：8 字节一个 4×4 块。
///
/// `force_four` 给 DXT3/DXT5 用：这两种格式的 alpha 单独存，颜色块永远走
/// 四色插值，不看 `c0 > c1`。
/// 解 BC1 颜色块，**只写 RGB**，alpha 交给调用方。
///
/// 返回每个像素在 BC1 语义下的 alpha（4 色模式全 255，3 色模式索引 3 为 0）。
/// 这里不能顺手把 alpha 写进 `out`：DXT3/DXT5 的 alpha 在另外 8 字节里，
/// 颜色块直接覆盖会把真正的透明信息抹掉——DXT5 贴图会整张变成不透明。
fn decode_bc1_color(block: &[u8], out: &mut [[u8; 4]; 16], force_four: bool) -> [u8; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let (r0, g0, b0) = rgb565(c0);
    let (r1, g1, b1) = rgb565(c1);

    let mut pal = [[0u8; 4]; 4];
    pal[0] = [r0, g0, b0, 255];
    pal[1] = [r1, g1, b1, 255];
    if force_four || c0 > c1 {
        pal[2] = [
            ((2 * r0 as u16 + r1 as u16) / 3) as u8,
            ((2 * g0 as u16 + g1 as u16) / 3) as u8,
            ((2 * b0 as u16 + b1 as u16) / 3) as u8,
            255,
        ];
        pal[3] = [
            ((r0 as u16 + 2 * r1 as u16) / 3) as u8,
            ((g0 as u16 + 2 * g1 as u16) / 3) as u8,
            ((b0 as u16 + 2 * b1 as u16) / 3) as u8,
            255,
        ];
    } else {
        pal[2] = [
            ((r0 as u16 + r1 as u16) / 2) as u8,
            ((g0 as u16 + g1 as u16) / 2) as u8,
            ((b0 as u16 + b1 as u16) / 2) as u8,
            255,
        ];
        // 三色模式下索引 3 是透明
        pal[3] = [0, 0, 0, 0];
    }

    let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    let mut alpha = [255u8; 16];
    for (i, px) in out.iter_mut().enumerate() {
        let idx = ((bits >> (2 * i)) & 0x3) as usize;
        px[0] = pal[idx][0];
        px[1] = pal[idx][1];
        px[2] = pal[idx][2];
        if !force_four && c0 <= c1 && idx == 3 {
            alpha[i] = 0;
        }
    }
    alpha
}

/// BC3（DXT5）的插值 alpha：8 字节一块。
fn decode_bc3_alpha(block: &[u8], out: &mut [[u8; 4]; 16]) {
    let a0 = block[0];
    let a1 = block[1];
    let mut pal = [0u8; 8];
    pal[0] = a0;
    pal[1] = a1;
    if a0 > a1 {
        for i in 0..6 {
            pal[2 + i] =
                (((6 - i) as u16 * a0 as u16 + (1 + i) as u16 * a1 as u16) / 7) as u8;
        }
    } else {
        for i in 0..4 {
            pal[2 + i] =
                (((4 - i) as u16 * a0 as u16 + (1 + i) as u16 * a1 as u16) / 5) as u8;
        }
        pal[6] = 0;
        pal[7] = 255;
    }
    let mut bits: u64 = 0;
    for i in 0..6 {
        bits |= (block[2 + i] as u64) << (8 * i);
    }
    for (i, px) in out.iter_mut().enumerate() {
        px[3] = pal[((bits >> (3 * i)) & 0x7) as usize];
    }
}

fn decode(fmt: Format, data: &[u8], w: u32, h: u32) -> AppResult<Vec<u8>> {
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];

    if let Some(block_bytes) = fmt.block_bytes() {
        let bw = (w as usize + 3) / 4;
        let bh = (h as usize + 3) / 4;
        let need = bw * bh * block_bytes as usize;
        if data.len() < need {
            return Err(AppError::parse(format!(
                "块数据不足：需要 {need} 字节，只有 {}",
                data.len()
            )));
        }
        let mut block;
        for by in 0..bh {
            for bx in 0..bw {
                let base = (by * bw + bx) * block_bytes as usize;
                let src = &data[base..base + block_bytes as usize];
                block = [[0u8; 4]; 16];
                match fmt.0 {
                    13 | 20 => {
                        // DXT1 / DXT1a：alpha 由颜色块的三色模式决定
                        let alpha = decode_bc1_color(src, &mut block, false);
                        for (i, px) in block.iter_mut().enumerate() {
                            px[3] = alpha[i];
                        }
                    }
                    14 => {
                        // DXT3：8 字节显式 4bit alpha + 8 字节颜色
                        for i in 0..16 {
                            let nibble = src[i / 2];
                            let a = if i % 2 == 0 { nibble & 0x0F } else { nibble >> 4 };
                            block[i][3] = (a as u16 * 17) as u8;
                        }
                        decode_bc1_color(&src[8..16], &mut block, true);
                    }
                    15 => {
                        // DXT5：alpha 在 alpha 块里，颜色块不能动它
                        decode_bc3_alpha(src, &mut block);
                        decode_bc1_color(&src[8..16], &mut block, true);
                    }
                    _ => unreachable!(),
                }
                for py in 0..4usize {
                    let y = by * 4 + py;
                    if y >= h as usize {
                        break;
                    }
                    for px in 0..4usize {
                        let x = bx * 4 + px;
                        if x >= w as usize {
                            continue;
                        }
                        let dst = (y * w as usize + x) * 4;
                        out[dst..dst + 4].copy_from_slice(&block[py * 4 + px]);
                    }
                }
            }
        }
        return Ok(out);
    }

    let bpp = fmt
        .bpp()
        .ok_or_else(|| AppError::parse(format!("图像格式 {} 暂不支持解码", fmt.name())))?;
    let need = w as usize * h as usize * bpp as usize;
    if data.len() < need {
        return Err(AppError::parse(format!(
            "像素数据不足：需要 {need} 字节，只有 {}",
            data.len()
        )));
    }

    for i in 0..(w as usize * h as usize) {
        let s = i * bpp as usize;
        let p = &data[s..s + bpp as usize];
        let rgba = match fmt.0 {
            0 => [p[0], p[1], p[2], p[3]],
            1 => [p[3], p[2], p[1], p[0]],
            2 | 9 => [p[0], p[1], p[2], 255],
            3 | 10 => [p[2], p[1], p[0], 255],
            11 => [p[1], p[2], p[3], p[0]],
            12 => [p[2], p[1], p[0], p[3]],
            16 => [p[2], p[1], p[0], 255],
            4 => {
                let (r, g, b) = rgb565(u16::from_le_bytes([p[0], p[1]]));
                [r, g, b, 255]
            }
            17 => {
                let v = u16::from_le_bytes([p[0], p[1]]);
                let b = (v & 0x1F) as u32;
                let g = ((v >> 5) & 0x3F) as u32;
                let r = ((v >> 11) & 0x1F) as u32;
                [
                    ((r * 255 + 15) / 31) as u8,
                    ((g * 255 + 31) / 63) as u8,
                    ((b * 255 + 15) / 31) as u8,
                    255,
                ]
            }
            5 => [p[0], p[0], p[0], 255],
            6 => [p[0], p[0], p[0], p[1]],
            8 => [255, 255, 255, p[0]],
            19 => {
                let v = u16::from_le_bytes([p[0], p[1]]);
                let b = (v & 0x0F) as u8 * 17;
                let g = ((v >> 4) & 0x0F) as u8 * 17;
                let r = ((v >> 8) & 0x0F) as u8 * 17;
                let a = ((v >> 12) & 0x0F) as u8 * 17;
                [r, g, b, a]
            }
            21 => {
                let v = u16::from_le_bytes([p[0], p[1]]);
                let b = (v & 0x1F) as u32;
                let g = ((v >> 5) & 0x1F) as u32;
                let r = ((v >> 10) & 0x1F) as u32;
                let a = if v & 0x8000 != 0 { 255 } else { 0 };
                [
                    ((r * 255 + 15) / 31) as u8,
                    ((g * 255 + 15) / 31) as u8,
                    ((b * 255 + 15) / 31) as u8,
                    a,
                ]
            }
            other => {
                return Err(AppError::parse(format!(
                    "图像格式 {other}（{}）暂不支持解码",
                    fmt.name()
                )))
            }
        };
        out[i * 4..i * 4 + 4].copy_from_slice(&rgba);
    }
    Ok(out)
}

/// 面积平均缩放到 `max` 以内（4096 的贴图直接传原图会把 base64 撑爆）。
fn downscale(rgba: &[u8], w: u32, h: u32, max: u32) -> (u32, u32, Vec<u8>) {
    let longest = w.max(h);
    if longest <= max {
        return (w, h, rgba.to_vec());
    }
    let scale = max as f64 / longest as f64;
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];

    for y in 0..nh {
        let y0 = (y as u64 * h as u64 / nh as u64) as u32;
        let y1 = (((y + 1) as u64 * h as u64 + nh as u64 - 1) / nh as u64).max(y0 as u64 + 1) as u32;
        for x in 0..nw {
            let x0 = (x as u64 * w as u64 / nw as u64) as u32;
            let x1 = (((x + 1) as u64 * w as u64 + nw as u64 - 1) / nw as u64).max(x0 as u64 + 1) as u32;
            let mut acc = [0u64; 4];
            let mut n = 0u64;
            for sy in y0..y1.min(h) {
                for sx in x0..x1.min(w) {
                    let s = ((sy * w + sx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += rgba[s + c] as u64;
                    }
                    n += 1;
                }
            }
            let n = n.max(1);
            let d = ((y * nw + x) * 4) as usize;
            for c in 0..4 {
                out[d + c] = (acc[c] / n) as u8;
            }
        }
    }
    (nw, nh, out)
}

/* ---------------- 对外入口 ---------------- */

const FLAG_BITS: &[(u32, &str)] = &[
    (0x0000_0001, "POINTSAMPLE"),
    (0x0000_0002, "TRILINEAR"),
    (0x0000_0004, "CLAMPS"),
    (0x0000_0008, "CLAMPT"),
    (0x0000_0010, "ANISOTROPIC"),
    (0x0000_0020, "HINT_DXT5"),
    (0x0000_0040, "SRGB"),
    (0x0000_0080, "NORMAL"),
    (0x0000_0100, "NOMIP"),
    (0x0000_0200, "NOLOD"),
    (0x0000_0400, "MINMIP"),
    (0x0000_0800, "PROCEDURAL"),
    (0x0000_1000, "ONEBITALPHA"),
    (0x0000_2000, "EIGHTBITALPHA"),
    (0x0000_4000, "ENVMAP"),
    (0x0000_8000, "RENDERTARGET"),
    (0x0001_0000, "DEPTHRENDERTARGET"),
];

/// VTF 资源目录里的类型 ID：要么是数字枚举，要么是 3 字节 tag（`TAG('L','O','D')`）。
fn tag(a: u8, b: u8, c: u8) -> u32 {
    a as u32 | (b as u32) << 8 | (c as u32) << 16
}

fn resource_name(type_id: u32) -> String {
    match type_id {
        0x01 => "LOW_RES_IMAGE（缩略图）".to_string(),
        0x10 => "SHEET（图集）".to_string(),
        0x30 => "IMAGE（主图 / mip 链）".to_string(),
        t if t == tag(b'C', b'R', b'C') => "CRC（图像校验值）".to_string(),
        t if t == tag(b'L', b'O', b'D') => "LOD（LOD 设置）".to_string(),
        t if t == tag(b'T', b'S', b'O') => "TSO（扩展纹理设置）".to_string(),
        t if t == tag(b'K', b'V', b'D') => "KVD（键值数据）".to_string(),
        other => format!("未知类型 0x{other:X}"),
    }
}

fn flag_rows(flags: u32) -> Vec<FlagRow> {
    let mut rows: Vec<FlagRow> = FLAG_BITS
        .iter()
        .map(|(bit, name)| FlagRow {
            bit: *bit,
            name: (*name).to_string(),
            set: flags & bit != 0,
        })
        .collect();

    // 已知位之外还有值就单列出来，别让用户以为 flags 就这些
    let known: u32 = FLAG_BITS.iter().map(|(b, _)| *b).sum();
    let extra = flags & !known;
    if extra != 0 {
        rows.push(FlagRow {
            bit: extra,
            name: format!("其他（0x{extra:04X}）"),
            set: true,
        });
    }
    rows
}

fn human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{:.2} MB", b / (KB * KB))
    }
}

/// mip 链是否一路铺到 ≤4×4（游戏对远处采样靠它，断链会闪）
fn mip_chain_ok(p: &Parsed) -> bool {
    p.mip_rows
        .last()
        .map(|m| m.width <= 4 && m.height <= 4)
        .unwrap_or(false)
}

fn checks(p: &Parsed, file_bytes: u64) -> Vec<Check> {
    let h = &p.header;
    let pot = h.width.is_power_of_two() && h.height.is_power_of_two();
    let within = h.width <= 512 && h.height <= 512;
    let limit = file_bytes < SPRAY_LIMIT;
    let alpha = p.fmt.has_alpha()
        || h.flags & 0x1000 != 0
        || h.flags & 0x2000 != 0;

    let mut out = vec![
        Check {
            key: "pot".to_string(),
            label: "宽高是 2 的幂".to_string(),
            ok: pot,
            hint: false,
            detail: if pot {
                "引擎按 POT 采样，没问题".to_string()
            } else {
                "非 2 的幂大概率被拒载（紫黑棋盘 / 不显示）".to_string()
            },
        },
        Check {
            key: "size".to_string(),
            label: "边长 ≤ 512".to_string(),
            ok: within,
            hint: false,
            detail: if within {
                format!("{}×{} 在喷漆上限内", h.width, h.height)
            } else {
                format!("{}×{} 超过 512，选不进喷漆列表", h.width, h.height)
            },
        },
        Check {
            key: "limit".to_string(),
            label: "体积 < 512 KB".to_string(),
            ok: limit,
            hint: false,
            detail: format!(
                "当前 {}{}",
                human(file_bytes),
                if limit { "" } else { "，联机服务器会屏蔽" }
            ),
        },
        Check {
            key: "alpha".to_string(),
            label: "带 alpha".to_string(),
            ok: alpha,
            // 没有 alpha 只是做不了透明喷漆，不透明喷漆照样能用，所以只算提示
            hint: !alpha,
            detail: if alpha {
                format!("{} + flags 里 alpha 位正常", p.fmt.name())
            } else {
                "没有 alpha 通道：只能做不透明喷漆；要镂空透明背景请改用 DXT5".to_string()
            },
        },
        Check {
            key: "square".to_string(),
            label: "正方形".to_string(),
            ok: h.width == h.height,
            hint: false,
            detail: if h.width == h.height {
                "喷漆按正方形投影，比例正确".to_string()
            } else {
                "非正方形不会被拒绝，但游戏里会被拉成正方形".to_string()
            },
        },
        Check {
            key: "mips".to_string(),
            label: "完整 mip 链".to_string(),
            ok: mip_chain_ok(p),
            hint: false,
            detail: match p.mip_rows.last() {
                Some(_) if p.mips <= 1 => "没有 mipmap，远处采样会闪".to_string(),
                Some(last) => format!("{} 级，最小 {}×{}", p.mips, last.width, last.height),
                None => "没有 mip 数据".to_string(),
            },
        },
    ];

    // 版本兼容单独一条：7.5 之后的语义 L4D2 分支没见过
    let version_ok = h.major == 7 && h.minor <= 4;
    out.push(Check {
        key: "version".to_string(),
        label: "L4D2 能吃这个版本".to_string(),
        ok: version_ok,
        hint: false,
        detail: format!(
            "{}.{}{}",
            h.major,
            h.minor,
            if version_ok {
                ""
            } else {
                "：L4D2 分支早于 7.5，可能读不了"
            }
        ),
    });

    out
}

/// 解析一个 VTF，返回头部、mip 链、布局与 mip0 预览。
pub fn inspect(src: &VtfSource) -> AppResult<VtfInfo> {
    let loaded = load(src)?;
    let p = Parsed::build(&loaded.bytes)?;
    let h = &p.header;
    let file_bytes = loaded.bytes.len() as u64;

    let preview = p.preview(&loaded.bytes, 0, 0);

    let thumbnail = p.thumbnail.and_then(|(offset, bytes, w, hh, fmt)| {
        let preview = if offset + bytes <= file_bytes {
            preview_at(Format(fmt), &loaded.bytes, offset, w, hh, 0, 0)
        } else {
            Preview::failed(0, 0, w, hh, "缩略图数据越界")
        };
        Some(ThumbRow {
            offset,
            bytes,
            width: w,
            height: hh,
            format_name: Format(fmt).name().to_string(),
            preview,
        })
    });

    let mut layout = Vec::new();
    if h.header_size > 0 {
        layout.push(Segment {
            label: if h.resources.is_empty() {
                "头部".to_string()
            } else {
                "头部 + 资源目录".to_string()
            },
            kind: "header".to_string(),
            offset: 0,
            bytes: h.header_size as u64,
        });
    }
    if let Some(t) = &thumbnail {
        layout.push(Segment {
            label: "缩略图".to_string(),
            kind: "thumb".to_string(),
            offset: t.offset,
            bytes: t.bytes,
        });
    }
    if p.image_bytes > 0 {
        layout.push(Segment {
            label: "图像数据（mip 链）".to_string(),
            kind: "image".to_string(),
            offset: p.image_offset,
            bytes: p.image_bytes,
        });
    }
    let computed_end = p.image_offset.saturating_add(p.image_bytes);
    let trailing = file_bytes.saturating_sub(computed_end);
    if trailing > 0 {
        layout.push(Segment {
            label: "尾部未识别".to_string(),
            kind: "extra".to_string(),
            offset: computed_end,
            bytes: trailing,
        });
    }
    layout.sort_by_key(|s| s.offset);

    let dump_len = (h.header_size as usize).clamp(64, 256).min(loaded.bytes.len());

    Ok(VtfInfo {
        name: loaded.name,
        origin: loaded.origin,
        source_kind: loaded.kind.to_string(),
        file_bytes,
        version: format!("{}.{}", h.major, h.minor),
        major: h.major,
        minor: h.minor,
        header_size: h.header_size,
        expected_header_size: expected_header_size(h),
        width: h.width,
        height: h.height,
        depth: h.depth,
        frames: h.frames,
        start_frame: h.start_frame,
        flags: h.flags,
        flag_rows: flag_rows(h.flags),
        reflectivity: h.reflectivity,
        bump_scale: h.bump_scale,
        image_format: h.image_format,
        image_format_name: p.fmt.name().to_string(),
        mip_count: h.mip_count,
        max_mips: max_mip_levels(h.width, h.height),
        low_res_format: h.low_res_format,
        low_res_format_name: Format(h.low_res_format as u32).name().to_string(),
        low_res_width: h.low_res_width,
        low_res_height: h.low_res_height,
        faces: p.faces,
        is_cube: p.faces > 1,
        resources: h
            .resources
            .iter()
            .map(|(t, f, o)| ResourceRow {
                type_id: *t,
                name: resource_name(*t),
                flags: *f,
                offset: *o,
                inline: f & 0x02 != 0,
            })
            .collect(),
        mips: p.mip_rows.clone(),
        thumbnail,
        image_offset: p.image_offset,
        image_bytes: p.image_bytes,
        layout,
        trailing_bytes: trailing,
        computed_bytes: computed_end,
        checks: checks(&p, file_bytes),
        warnings: p.warnings.clone(),
        header_dump: loaded.bytes[..dump_len].to_vec(),
        preview,
    })
}

/// 只取某一级（某一帧）的预览，给前端的 mip / 帧切换用。
pub fn preview(src: &VtfSource, level: u32, frame: u32) -> AppResult<VtfPreview> {
    let loaded = load(src)?;
    let p = Parsed::build(&loaded.bytes)?;
    Ok(p.preview(&loaded.bytes, level, frame))
}

/// 取某一级某一帧的原始像素，给「导出 PNG」用。
pub fn frame_rgba(src: &VtfSource, level: u32, frame: u32) -> AppResult<FrameRgba> {
    let loaded = load(src)?;
    let p = Parsed::build(&loaded.bytes)?;
    p.raw_frame(&loaded.bytes, level, frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spray::{build_vtf, build_vtf_with_frames, PixelFormat, VtfVersion};

    fn temp_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "l4d2_vtf_{tag}_{}.vtf",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    fn solid(w: usize, h: usize, px: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * 4);
        for _ in 0..w * h {
            out.extend_from_slice(&px);
        }
        out
    }

    #[test]
    fn reads_header_and_mip_chain() {
        let path = temp_path("header");
        let rgba = solid(64, 64, [200, 40, 30, 255]);
        let bytes = build_vtf(
            64,
            64,
            &rgba,
            PixelFormat::Dxt5,
            true,
            VtfVersion::V7_2,
        )
        .unwrap();
        std::fs::write(&path, &bytes).unwrap();

        let info = inspect(&VtfSource::File {
            path: path.to_string_lossy().to_string(),
        })
        .unwrap();

        assert_eq!(info.version, "7.2");
        assert_eq!((info.width, info.height), (64, 64));
        assert_eq!(info.image_format_name, "DXT5");
        assert_eq!(info.mip_count, 7); // 64→32→16→8→4→2→1
        assert_eq!(info.mips.len(), 7);
        // 7.2 没有资源目录：头之后是 16x16 DXT1 缩略图（128 B），再是 mip 链
        assert_eq!(info.image_offset, 80 + 128);
        // 最小层紧跟数据区，mip0 在最后
        assert_eq!(info.mips[6].offset, 80 + 128);
        assert!(info.mips[0].offset > info.mips[6].offset);
        assert_eq!(
            info.image_bytes,
            info.mips.iter().map(|m| m.bytes).sum::<u64>()
        );
        assert!(info.preview.ok, "预览应该能解出来");
        assert_eq!((info.preview.width, info.preview.height), (64, 64));

        std::fs::remove_file(&path).ok();
    }

    /// 动图的帧在同一 mip 级里是连续存放的，所以帧偏移必须按「当前这一级」的体积算。
    ///
    /// 这条回归是给 `Parsed::preview` 的旧实现留的：它用 `image_bytes / frames`
    /// （整条链除以帧数）当帧步长，单级 mip 时凑巧对，带 mip 时第 1 帧起全部错位。
    #[test]
    fn reads_animated_frames_in_order() {
        let colors = [
            [220, 30, 20, 255],
            [20, 200, 90, 128],
            [40, 60, 210, 255],
            [250, 240, 10, 0],
        ];
        let frames: Vec<Vec<u8>> = colors.iter().map(|c| solid(16, 16, *c)).collect();
        let refs: Vec<&[u8]> = frames.iter().map(|f| f.as_slice()).collect();

        for mips in [false, true] {
            let bytes = build_vtf_with_frames(
                16,
                16,
                &refs,
                PixelFormat::Rgba8888,
                mips,
                VtfVersion::V7_2,
            )
            .unwrap();
            let path = temp_path("anim");
            std::fs::write(&path, &bytes).unwrap();
            let src = VtfSource::File {
                path: path.to_string_lossy().to_string(),
            };
            let info = inspect(&src).unwrap();

            assert_eq!(info.frames, 4, "帧数要写进头部");
            assert_eq!(info.mip_count, if mips { 5 } else { 1 }, "16×16 到 1×1 是 5 级");
            // 每级体积 = 该级像素 × 帧数
            for m in &info.mips {
                assert_eq!(
                    m.bytes,
                    m.width as u64 * m.height as u64 * 4 * 4,
                    "mip{} 体积里要含 4 帧",
                    m.level
                );
            }

            for (k, want) in colors.iter().enumerate() {
                let pv = preview(&src, 0, k as u32).unwrap();
                assert!(pv.ok, "第 {k} 帧解不出来：{:?}", pv.message);
                let px = base64::engine::general_purpose::STANDARD
                    .decode(&pv.pixels)
                    .unwrap();
                assert_eq!(&px[0..4], want, "第 {k} 帧颜色不对（帧偏移算错了？）");
            }

            if mips {
                // 最小那级（1×1）也要能按帧取到，且落在该级自己的帧区里
                let pv = preview(&src, 4, 3).unwrap();
                assert!(pv.ok, "1×1 级第 3 帧解不出来：{:?}", pv.message);
                let px = base64::engine::general_purpose::STANDARD
                    .decode(&pv.pixels)
                    .unwrap();
                assert_eq!(px[3], 0, "第 3 帧 alpha 是 0，解出来也该是 0");
            }

            std::fs::remove_file(&path).ok();
        }
    }

    /// 用 VTFLib 生成的真实动图夹具走一遍解析：帧数、每级体积、无损格式逐帧像素。
    ///
    /// 夹具不在仓库里，默认 `#[ignore]`；生成方式见 `spray.rs::matches_vtflib_reference`。
    #[test]
    #[ignore = "需要 report/vtf-test/ref_cmp 下的 VTFLib 夹具"]
    fn parses_vtflib_animated_fixtures() {
        let dir = std::path::Path::new("D:/s/report/vtf-test/ref_cmp");
        let cases = std::fs::read_to_string(dir.join("cases.txt")).unwrap();
        let engine = base64::engine::general_purpose::STANDARD;
        let mut files = 0usize;
        let mut frames_checked = 0usize;

        for line in cases.lines() {
            let p: Vec<&str> = line.split_whitespace().collect();
            // 只跑带帧数的行（6 列或 6 列 + 额外标记），单帧那批由 spray 的字节对照负责
            if p.len() < 6 {
                continue;
            }
            let (fmt_name, w, h, frames) = (
                p[0],
                p[3].parse::<u32>().unwrap(),
                p[4].parse::<u32>().unwrap(),
                p[5].parse::<u32>().unwrap(),
            );
            // 第 7 列：a = 每帧 alpha 不同（源图 _fa 后缀），s3 = StartFrame=3
            let extra = p.get(6).copied().unwrap_or("");
            let alpha_var = extra.split(',').any(|t| t == "a");
            let start_frame: u32 = extra
                .split(',')
                .find_map(|t| t.strip_prefix('s'))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let suffix = if alpha_var {
                format!("_fa{frames}")
            } else {
                format!("_f{frames}")
            };
            let mut name = format!("m_{}_{}_{}_{}x{}{}", p[0], p[1], p[2], w, h, suffix);
            if start_frame > 0 {
                name.push_str(&format!("_s{start_frame}"));
            }
            name.push_str(".vtf");
            let path = dir.join(&name);
            let src = VtfSource::File {
                path: path.to_string_lossy().to_string(),
            };
            let info = inspect(&src).unwrap();

            assert_eq!(info.frames, frames, "{name}: 帧数");
            assert_eq!(info.start_frame, start_frame, "{name}: StartFrame");
            assert!(info.warnings.is_empty(), "{name}: 有警告 {:?}", info.warnings);
            assert_eq!(info.trailing_bytes, 0, "{name}: 尾部有未识别字节");
            assert_eq!(
                info.image_bytes,
                info.mips.iter().map(|m| m.bytes).sum::<u64>(),
                "{name}: 图像区体积和各 mip 之和对不上"
            );
            for m in &info.mips {
                assert_eq!(
                    m.bytes % frames as u64,
                    0,
                    "{name}: mip{} 体积不是帧数的整数倍",
                    m.level
                );
            }

            // 无损格式（含 alpha）：逐帧逐像素必须和源图完全一致。
            // BGR888 没有 alpha 通道，VTFLib 会补 255。
            let lossless = matches!(fmt_name, "rgba8888" | "bgra8888" | "bgr888");
            // DXT5 的 alpha 遮罩是块内恒定的 0/255，8 档插值能精确表示，可以逐像素断言。
            // DXT1a 不行：VTFLib 的 CompressDXTn 只设了 bDXT1UseAlpha，没设
            // nAlphaThreshold（结构体零初始化 → 0），Compressonator 里判断的是
            // `alpha < threshold`，永假，所以压缩产物里根本没有透明块；
            // 用 vtf_decode.exe 解同一文件，alpha 全是 255。这是参考实现的实际行为，
            // 不是我们解错了。
            let alpha_exact = lossless || fmt_name == "dxt5";
            if lossless || alpha_var {
                let raw = std::fs::read(dir.join(format!("src_{w}x{h}{suffix}.bin"))).unwrap();
                let stride = (w * h * 4) as usize;
                for f in 0..frames {
                    let pv = preview(&src, 0, f).unwrap();
                    assert!(pv.ok, "{name}: 第 {f} 帧解不出来 {:?}", pv.message);
                    let got = engine.decode(&pv.pixels).unwrap();
                    let want = &raw[f as usize * stride..][..stride];
                    for i in 0..(w * h) as usize {
                        // dxt1a 的颜色在透明块里不可靠（3 色模式），只保证不透明处；
                        // alpha 变体里透明块占一半，所以颜色对照只对无损格式做
                        if lossless {
                            assert_eq!(
                                &got[i * 4..i * 4 + 3],
                                &want[i * 4..i * 4 + 3],
                                "{name}: 第 {f} 帧第 ({}, {}) 个像素颜色",
                                i as u32 % w,
                                i as u32 / w
                            );
                        }
                        if alpha_exact {
                            let want_a = if fmt_name == "bgr888" { 255 } else { want[i * 4 + 3] };
                            assert_eq!(
                                got[i * 4 + 3],
                                want_a,
                                "{name}: 第 {f} 帧第 ({}, {}) 个像素 alpha",
                                i as u32 % w,
                                i as u32 / w
                            );
                        }
                    }
                    frames_checked += 1;
                }
            }
            files += 1;
        }

        println!("animated fixtures: {files} 个文件解析通过，{frames_checked} 帧逐像素对照源图一致");
        assert!(files >= 200, "夹具数量不对：{files}");
    }

    #[test]
    fn decodes_dxt5_color_and_alpha() {
        let path = temp_path("dxt5");
        let rgba = solid(16, 16, [10, 220, 60, 255]);
        let bytes = build_vtf(
            16,
            16,
            &rgba,
            PixelFormat::Dxt5,
            false,
            VtfVersion::V7_2,
        )
        .unwrap();
        std::fs::write(&path, &bytes).unwrap();

        let src = VtfSource::File {
            path: path.to_string_lossy().to_string(),
        };
        let info = inspect(&src).unwrap();
        let pixels = base64::engine::general_purpose::STANDARD
            .decode(&info.preview.pixels)
            .unwrap();
        // 纯色块经过 DXT 压缩允许有少量偏差
        assert!((pixels[0] as i32 - 10).abs() <= 6, "R={}", pixels[0]);
        assert!((pixels[1] as i32 - 220).abs() <= 6, "G={}", pixels[1]);
        assert!((pixels[2] as i32 - 60).abs() <= 8, "B={}", pixels[2]);
        assert_eq!(pixels[3], 255);

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn reads_74_resource_directory() {
        let path = temp_path("res74");
        let rgba = solid(32, 32, [1, 2, 3, 255]);
        let bytes = build_vtf(
            32,
            32,
            &rgba,
            PixelFormat::Bgra8888,
            true,
            VtfVersion::V7_4,
        )
        .unwrap();
        std::fs::write(&path, &bytes).unwrap();

        let info = inspect(&VtfSource::File {
            path: path.to_string_lossy().to_string(),
        })
        .unwrap();
        assert_eq!(info.version, "7.4");
        // 两条资源：低分辨率缩略图 + 主图像
        assert_eq!(info.header_size, 96);
        assert_eq!(info.resources.len(), 2);
        assert_eq!(info.resources[0].type_id, 0x01);
        assert_eq!(info.resources[1].type_id, 0x30);
        // 缩略图 16x16 DXT1 = 128 B
        assert_eq!(info.image_offset, 96 + 128);
        assert!(info.preview.ok);

        std::fs::remove_file(&path).ok();
    }

    /// 7.1 的头只有 64 字节：解析端得按 headerSize 定位缩略图与 mip 链，
    /// 不能按 7.2 的 80 字节硬算，否则整条链会偏 16 字节。
    #[test]
    fn reads_71_short_header() {
        let path = temp_path("res71");
        let rgba = solid(32, 32, [9, 8, 7, 255]);
        let bytes = build_vtf(
            32,
            32,
            &rgba,
            PixelFormat::Bgra8888,
            true,
            VtfVersion::V7_1,
        )
        .unwrap();
        std::fs::write(&path, &bytes).unwrap();

        let info = inspect(&VtfSource::File {
            path: path.to_string_lossy().to_string(),
        })
        .unwrap();
        assert_eq!(info.version, "7.1");
        assert_eq!(info.header_size, 64);
        assert_eq!(info.expected_header_size, 64);
        assert!(info.resources.is_empty(), "7.1 没有资源目录");
        // 缩略图 16x16 DXT1 = 128 B，紧跟 64 字节头
        assert_eq!(info.image_offset, 64 + 128);
        assert!(info.preview.ok);
        assert_eq!(info.trailing_bytes, 0);
        assert!(info.warnings.is_empty(), "{:?}", info.warnings);

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn truncated_file_is_flagged() {
        let path = temp_path("trunc");
        let rgba = solid(64, 64, [9, 9, 9, 255]);
        let mut bytes = build_vtf(
            64,
            64,
            &rgba,
            PixelFormat::Dxt5,
            true,
            VtfVersion::V7_2,
        )
        .unwrap();
        bytes.truncate(bytes.len() / 2);
        std::fs::write(&path, &bytes).unwrap();

        let info = inspect(&VtfSource::File {
            path: path.to_string_lossy().to_string(),
        })
        .unwrap();
        assert!(
            info.warnings.iter().any(|w| w.contains("截断")),
            "应该提示截断：{:?}",
            info.warnings
        );
        assert!(!info.preview.ok, "数据不全时预览应失败");

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn rejects_non_vtf() {
        let path = temp_path("bad");
        std::fs::write(&path, b"not a texture at all").unwrap();
        let err = inspect(&VtfSource::File {
            path: path.to_string_lossy().to_string(),
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("不是 VTF"), "错误文案不对: {err}");
        std::fs::remove_file(&path).ok();
    }
}
