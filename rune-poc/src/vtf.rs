//! VTF 头部解析（只读头部 / 资源目录 / mip 链尺寸，不解码像素）。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct VtfResource {
    pub tag: [u8; 3],
    pub flags: u8,
    pub data: u32,
}

impl VtfResource {
    pub fn tag_hex(&self) -> String {
        format!("{:02x} {:02x} {:02x}", self.tag[0], self.tag[1], self.tag[2])
    }

    pub fn kind(&self) -> &'static str {
        match self.tag[0] {
            0x01 => "高分辨率图像",
            0x02 => "低分辨率缩略图",
            0x10 => "图集（sheet）",
            0x30 => "CRC",
            0x43 => "LOD",
            _ => "其他 / 未知",
        }
    }
}

#[allow(dead_code)]  // 数据模型字段，保留以兼容外部数据/解析结果
pub struct VtfInfo {
    pub path: PathBuf,
    pub file_name: String,
    pub file_size: u64,
    pub major: u32,
    pub minor: u32,
    pub header_size: u32,
    pub expected_header_size: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub flags: u32,
    pub frames: u32,
    pub first_frame: u32,
    pub reflectivity: [f32; 3],
    pub bump_scale: f32,
    pub format: u32,
    pub format_name: String,
    pub mip_count: u32,
    pub low_res_format: i64,
    pub low_res_name: String,
    pub low_res_w: u32,
    pub low_res_h: u32,
    pub num_resources: u32,
    pub resources: Vec<VtfResource>,
    /// (level, width, height, 单帧字节数)
    pub mips: Vec<(u32, u32, u32, u64)>,
    pub image_bytes: u64,
    pub lowres_bytes: u64,
    /// (标签, 起始, 长度)
    pub layout: Vec<(&'static str, u64, u64)>,
    pub warnings: Vec<String>,
}

pub fn format_name(fmt: i64) -> String {
    let n = match fmt {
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
        -1 => "无（-1）",
        _ => return format!("未知格式 {fmt}"),
    };
    format!("{n}（{fmt}）")
}

/// 每种像素格式的 (每像素字节数 或 块字节数, 是否块压缩)
fn format_layout(fmt: i64) -> Option<(u64, bool)> {
    Some(match fmt {
        0 | 1 | 11 | 12 | 16 | 23 | 26 => (4, false),
        2 | 3 | 9 | 10 => (3, false),
        4 | 6 | 17 | 18 | 19 | 21 | 22 => (2, false),
        5 | 7 | 8 => (1, false),
        24 | 25 => (8, false),
        13 | 20 => (8, true),
        14 | 15 => (16, true),
        _ => return None,
    })
}

fn mip_bytes(w: u32, h: u32, fmt: i64) -> u64 {
    let Some((unit, block)) = format_layout(fmt) else {
        return 0;
    };
    if block {
        let bw = (w.max(1) as u64).div_ceil(4);
        let bh = (h.max(1) as u64).div_ceil(4);
        bw * bh * unit
    } else {
        w.max(1) as u64 * h.max(1) as u64 * unit
    }
}

pub fn flags_list(flags: u32) -> Vec<&'static str> {
    const TABLE: &[(u32, &str)] = &[
        (0x0000_0001, "POINTSAMPLE"),
        (0x0000_0002, "TRILINEAR"),
        (0x0000_0004, "CLAMPS"),
        (0x0000_0008, "CLAMPT"),
        (0x0000_0010, "ANISOTROPIC"),
        (0x0000_0020, "HINT_DXT5"),
        (0x0000_0040, "PWL_CORRECTED"),
        (0x0000_0080, "NORMAL"),
        (0x0000_0100, "NOMIP"),
        (0x0000_0200, "NOLOD"),
        (0x0000_0400, "ALL_MIPS"),
        (0x0000_0800, "PROCEDURAL"),
        (0x0000_1000, "ONE_BIT_ALPHA"),
        (0x0000_2000, "MULTIBIT_ALPHA"),
        (0x0000_4000, "ENVMAP"),
        (0x0000_8000, "RENDERTARGET"),
        (0x0001_0000, "DEPTH_RENDERTARGET"),
        (0x0002_0000, "NODEBUG"),
        (0x0004_0000, "SINGLE_COPY"),
        (0x0020_0000, "SRGB"),
    ];
    TABLE
        .iter()
        .filter(|(bit, _)| flags & bit != 0)
        .map(|(_, name)| *name)
        .collect()
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

pub fn parse(path: &Path) -> Result<VtfInfo, String> {
    let mut f = File::open(path).map_err(|e| format!("打不开文件：{e}"))?;
    let file_size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = [0u8; 80];
    let got = f.read(&mut head).map_err(|e| format!("读取失败：{e}"))?;
    if got < 64 {
        return Err("文件太短，不是有效的 VTF".to_owned());
    }
    if &head[0..4] != b"VTF\0" {
        return Err("不是 VTF 文件（签名不是 VTF\\0）".to_owned());
    }
    let major = u32_at(&head, 4);
    let minor = u32_at(&head, 8);
    if major != 7 {
        return Err(format!(
            "不支持的 VTF 版本 {major}.{minor}（本工具只解析 7.x）"
        ));
    }
    let header_size = u32_at(&head, 12);
    let width = u16_at(&head, 16) as u32;
    let height = u16_at(&head, 18) as u32;
    let flags = u32_at(&head, 20);
    let frames = u16_at(&head, 24) as u32;
    let first_frame = u16_at(&head, 26) as u32;
    let reflectivity = [
        f32_at(&head, 32),
        f32_at(&head, 36),
        f32_at(&head, 40),
    ];
    let bump_scale = f32_at(&head, 48);
    let format = u32_at(&head, 52);
    let mip_count = head[56] as u32;
    let low_res_format = u32_at(&head, 57) as i32 as i64;
    let low_res_w = head[61] as u32;
    let low_res_h = head[62] as u32;
    let depth = if minor >= 2 { u16_at(&head, 63) as u32 } else { 1 };
    let depth = depth.max(1);
    let num_resources = if minor >= 3 { u32_at(&head, 68) } else { 0 };

    let mut warnings: Vec<String> = Vec::new();
    if width == 0 || height == 0 {
        return Err(format!("尺寸非法：{width}×{height}"));
    }
    if !width.is_power_of_two() || !height.is_power_of_two() {
        warnings.push(format!(
            "尺寸 {width}×{height} 不是 2 的幂：老引擎部分显卡会显示异常。"
        ));
    }
    if minor > 5 {
        warnings.push(format!(
            "次版本 7.{minor} 比已知的 7.5 还新，部分字段可能解析不准。"
        ));
    }

    // 资源目录：7.3+ 从 0x50 开始，每条 8 字节
    let mut resources: Vec<VtfResource> = Vec::new();
    let mut expected_header_size = if minor >= 2 { 80 } else { 64 };
    if minor >= 3 && num_resources > 0 && num_resources <= 64 {
        f.seek(SeekFrom::Start(80))
            .map_err(|e| format!("定位失败：{e}"))?;
        let mut buf = vec![0u8; num_resources as usize * 8];
        f.read_exact(&mut buf)
            .map_err(|_| "资源目录被截断".to_owned())?;
        for i in 0..num_resources as usize {
            let o = i * 8;
            resources.push(VtfResource {
                tag: [buf[o], buf[o + 1], buf[o + 2]],
                flags: buf[o + 3],
                data: u32_at(&buf, o + 4),
            });
        }
        expected_header_size = 80 + num_resources * 8;
    }
    if minor >= 3 && num_resources > 64 {
        warnings.push(format!(
            "numResources = {num_resources} 偏大，疑似头部损坏，已跳过资源目录解析。"
        ));
        expected_header_size = 80;
    }
    if header_size != expected_header_size {
        warnings.push(format!(
            "headerSize = {header_size}，按 7.{minor} 规范应为 {expected_header_size}：图像数据起点以文件里写的为准。"
        ));
    }

    // mip 链
    let mut mips: Vec<(u32, u32, u32, u64)> = Vec::new();
    let levels = mip_count.max(1);
    let mut image_bytes = 0u64;
    for l in 0..levels {
        let w = (width >> l).max(1);
        let h = (height >> l).max(1);
        let bytes = mip_bytes(w, h, format as i64);
        mips.push((l, w, h, bytes));
        image_bytes += bytes * frames.max(1) as u64 * depth as u64;
    }
    if format_layout(format as i64).is_none() {
        warnings.push(format!(
            "未知的高分辨率格式 {format}：mip 大小按 0 计算。"
        ));
    }
    if mip_count <= 1 {
        warnings.push("没有 mipmap 链（mipmapCount ≤ 1）：远处会闪烁、出摩尔纹。".to_owned());
    }
    if flags & 0x100 != 0 {
        warnings.push("带 NOMIP 标记：文件里没有存 mipmap。".to_owned());
    }

    // 低分辨率缩略图
    let lowres_bytes = if low_res_format >= 0 && low_res_w > 0 && low_res_h > 0 {
        mip_bytes(low_res_w, low_res_h, low_res_format)
    } else {
        0
    };

    let header_end = header_size as u64;
    let mut layout: Vec<(&'static str, u64, u64)> = Vec::new();
    layout.push(("头部", 0, header_end));
    let mut cursor = header_end;
    if lowres_bytes > 0 {
        layout.push(("低分辨率缩略图", cursor, lowres_bytes));
        cursor += lowres_bytes;
    }
    let remaining = file_size.saturating_sub(cursor);
    let image_len = image_bytes.min(remaining);
    layout.push(("高分辨率图像", cursor, image_len));
    if remaining > image_bytes && image_bytes > 0 {
        warnings.push(format!(
            "图像数据之后还有 {} 字节多余数据（文件比预期大）。",
            remaining - image_bytes
        ));
    }
    if image_bytes > remaining {
        warnings.push(format!(
            "按头部尺寸算图像需要 {image_bytes} 字节，但文件只剩 {remaining} 字节：文件可能被截断。"
        ));
    }
    if flags & 0x20 != 0 {
        // HINT_DXT5：DXT1 图会附带 DXT5 alpha 块，属于正常
    }

    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();

    Ok(VtfInfo {
        path: path.to_path_buf(),
        file_name,
        file_size,
        major,
        minor,
        header_size,
        expected_header_size,
        width,
        height,
        depth,
        flags,
        frames: frames.max(1),
        first_frame,
        reflectivity,
        bump_scale,
        format,
        format_name: format_name(format as i64),
        mip_count,
        low_res_format,
        low_res_name: format_name(low_res_format),
        low_res_w,
        low_res_h,
        num_resources,
        resources,
        mips,
        image_bytes,
        lowres_bytes,
        layout,
        warnings,
    })
}
