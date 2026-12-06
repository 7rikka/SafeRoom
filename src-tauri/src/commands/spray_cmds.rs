//! 喷漆打包（VTF 合成与 VPK 输出）。

use super::prelude::*;
use super::*;

/* ---------------- 工具箱：喷漆 ---------------- */

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayRequest {
    /// 贴图名（进 vmt 的 $basetexture），ASCII
    pub name: String,
    /// 显示名（写 addoninfo）
    pub title: String,
    #[serde(default)]
    pub author: String,
    pub width: u32,
    pub height: u32,
    /// RGBA 像素（前端 canvas 导出的原始数据），base64 编码后传过来：
    /// 512x512 是 1MB 的字节数组，直接走 JSON 数组会膨胀成几百 MB 的文本。
    pub rgba: String,
    #[serde(default)]
    pub format: String,
    /// VTF 文件格式版本（`"7.1"` / `"7.2"` / `"7.3"` / `"7.4"`，默认 7.2）
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub mipmaps: bool,
    #[serde(default)]
    pub shader: String,
    #[serde(default)]
    pub translucent: bool,
    #[serde(default)]
    pub ignore_z: bool,
    /// 动图喷漆：多帧 RGBA 像素（每帧 base64），仅在 animated 时有意义
    #[serde(default)]
    pub animated: bool,
    /// 帧率（fps），仅 animated 生效
    #[serde(default)]
    pub frame_rate: u32,
    /// 每帧 RGBA 像素的 base64（w*h*4），按帧顺序排列；为空则只用 `rgba` 单帧
    #[serde(default)]
    pub frames: Vec<String>,
    /// 替换指定 mip 级别的图像（每项是那一级分辨率的 RGBA base64）
    #[serde(default)]
    pub mip_overrides: Vec<MipOverrideRequest>,
    /// 可选封面图（JPEG 的 base64），写进 VPK 根的 addonimage.jpg；空串表示不生成
    #[serde(default)]
    pub cover: String,
    /// 是否生成材质 `.vmt`（默认生成；关掉只输出 .vtf，游戏不会自己加载）
    #[serde(default = "default_true")]
    pub vmt: bool,
    /// 输出方式：`"vpk"`（默认，打成 mod 进库）或 `"files"`（只写 VTF + VMT）
    #[serde(default)]
    pub mode: String,
    /// 导出目录（绝对路径）。`mode = "files"` 时必填；
    /// `mode = "vpk"` 时填了就把 .vpk 写到该目录、**不进库**，留空则写进库
    #[serde(default)]
    pub out_dir: Option<String>,
    #[serde(default)]
    pub library_id: Option<String>,
    /// 输出 vpk 文件名（不含扩展名），留空用 `name`
    #[serde(default)]
    pub file_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayResult {
    pub path: String,
    pub file_name: String,
    pub bytes: u64,
    pub texture_name: String,
    /// 这次打进去几张喷漆（单张路径恒为 1）
    pub count: usize,
}

#[tauri::command]
pub async fn spray_build(
    state: State<'_, AppState>,
    req: SprayRequest,
) -> AppResult<SprayResult> {
    let settings = state.settings()?;

    tauri::async_runtime::spawn_blocking(move || -> AppResult<SprayResult> {
        let texture = spray::sanitize_name(&req.name)?;
        let stem = if req.file_name.trim().is_empty() {
            texture.clone()
        } else {
            safe_stem(&req.file_name)?
        };

        let title = if req.title.trim().is_empty() {
            stem.clone()
        } else {
            req.title.trim().to_string()
        };

        // 输出方式：vpk（默认，进库）或 files（只写 VTF + VMT 到指定目录）
        let file_mode = req.mode.trim().eq_ignore_ascii_case("files");

        use base64::Engine;
        let cover = if req.cover.trim().is_empty() {
            None
        } else {
            Some(
                base64::engine::general_purpose::STANDARD
                    .decode(req.cover.trim())
                    .map_err(|e| AppError::other(format!("封面数据解码失败: {e}")))?,
            )
        };

        // 用户显式指定的目录（files 模式必填；vpk 模式给了就导到目录、不进库）
        let custom_dir = req
            .out_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from);
        let require_dir = |dir: Option<std::path::PathBuf>| -> AppResult<std::path::PathBuf> {
            let dir = dir.ok_or_else(|| AppError::other("请先选择导出目录"))?;
            if !dir.is_absolute() {
                return Err(AppError::other("导出目录必须是绝对路径"));
            }
            std::fs::create_dir_all(&dir)
                .map_err(|e| AppError::other(format!("创建导出目录失败：{e}")))?;
            Ok(dir)
        };

        // files：只写 VTF + VMT；vpk + 指定目录：写 .vpk 但不进库；vpk + 默认：进库
        let (out_path, _ctx) = if file_mode {
            (require_dir(custom_dir)?, None)
        } else if let Some(dir) = custom_dir {
            (
                require_dir(Some(dir))?.join(format!("{stem}.vpk")),
                None,
            )
        } else {
            let ctx = libraries::open(&settings, req.library_id.as_deref())?;
            let out = ctx.mods_dir.join(format!("{stem}.vpk"));
            (out, Some(ctx))
        };

        let opts = SprayOptions {
            name: texture.clone(),
            title: title.clone(),
            author: if req.author.trim().is_empty() {
                "安全屋 SafeRoom".to_string()
            } else {
                req.author.trim().to_string()
            },
            format: PixelFormat::parse(&req.format)?,
            version: spray::VtfVersion::parse(&req.version)?,
            mipmaps: req.mipmaps,
            shader: req.shader.clone(),
            translucent: req.translucent,
            ignore_z: req.ignore_z,
            animated: req.animated && !req.frames.is_empty(),
            frame_rate: if req.frame_rate == 0 { 10 } else { req.frame_rate },
            // 只有打进 vpk 才有封面这个文件，files 模式不写
            cover: if file_mode { None } else { cover },
            write_vmt: req.vmt,
            out_path: out_path.clone(),
        };

        let pixels = base64::engine::general_purpose::STANDARD
            .decode(req.rgba.trim())
            .map_err(|e| AppError::other(format!("图片数据解码失败: {e}")))?;
        // 动图：用 frames 里的多帧；否则退化成单帧
        let pixel_frames: Vec<Vec<u8>> = if req.animated && !req.frames.is_empty() {
            let mut v = Vec::with_capacity(req.frames.len());
            for (i, s) in req.frames.iter().enumerate() {
                let d = base64::engine::general_purpose::STANDARD
                    .decode(s.trim())
                    .map_err(|e| AppError::other(format!("第 {i} 帧图片数据解码失败: {e}")))?;
                v.push(d);
            }
            v
        } else {
            vec![pixels]
        };

        let mip_overrides = decode_mip_overrides(&req.mip_overrides)?;

        if file_mode {
            let bytes = spray::write_spray_files_with_mips(
                &opts,
                req.width,
                req.height,
                &pixel_frames,
                &mip_overrides,
                &out_path,
            )?;
            return Ok(SprayResult {
                path: out_path.to_string_lossy().to_string(),
                file_name: format!("{texture}.vtf"),
                bytes,
                texture_name: texture,
                count: 1,
            });
        }

        let bytes = spray::write_spray_with_mips(
            &opts,
            req.width,
            req.height,
            &pixel_frames,
            &mip_overrides,
        )?;
        let key = format!("{stem}.vpk");
        // 导出的 vpk 是平铺在库根的一个文件，没有自己的 meta.json；库级又只存
        // 加载顺序，所以标题就跟着 vpk 里的 addoninfo 走，不再单独记一份

        Ok(SprayResult {
            path: out_path.to_string_lossy().to_string(),
            file_name: key,
            bytes,
            texture_name: texture,
            count: 1,
        })
    })
    .await
    .map_err(|e| AppError::other(format!("喷漆生成异常: {e}")))?
}

/* ---------------- 工具箱：喷漆计划（预览用，无需像素） ---------------- */

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPlanRequest {
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub format: String,
    /// VTF 文件格式版本（`"7.1"` / `"7.2"` / `"7.3"` / `"7.4"`，默认 7.2）
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub mipmaps: bool,
    #[serde(default)]
    pub shader: String,
    #[serde(default)]
    pub translucent: bool,
    #[serde(default)]
    pub ignore_z: bool,
    #[serde(default)]
    pub animated: bool,
    #[serde(default)]
    pub frame_rate: u32,
    /// 动图帧数（不含真实像素，只用于估算体积）
    #[serde(default)]
    pub frame_count: u32,
    /// 封面（addonimage.jpg）字节数，0 表示不生成；前端知道 JPEG 的实际大小
    #[serde(default)]
    pub cover_bytes: usize,
    /// 是否生成材质 `.vmt`；关掉后预估里的 vmtBytes 为 0、VMT 预览为空
    #[serde(default = "default_true")]
    pub vmt: bool,
    /// 多张喷漆：每张的贴图名 / 显示名 / 帧数。给空数组时退回单张字段
    #[serde(default)]
    pub items: Vec<SprayPlanItemReq>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPlanItemReq {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub frame_count: u32,
    #[serde(default)]
    pub animated: bool,
    #[serde(default)]
    pub frame_rate: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPlanItemRes {
    pub name: String,
    pub label: String,
    pub vtf_bytes: usize,
    pub vmt_bytes: usize,
    pub frames: u32,
    pub over_limit: bool,
    /// 这张的 VMT 文本（关掉 VMT 时为空串）
    pub vmt: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPlanResult {
    pub vmt: String,
    pub vtf_bytes: usize,
    pub vmt_bytes: usize,
    pub addon_info_bytes: usize,
    /// `scripts/sprays_manifest.txt` 的字节数
    pub manifest_bytes: usize,
    pub vpk_bytes: usize,
    pub mip_count: u8,
    pub frames: u32,
    pub cover_bytes: usize,
    pub l4d2_limit: usize,
    /// 逐张明细（顺序同请求里的 items）
    pub items: Vec<SprayPlanItemRes>,
}

#[tauri::command]
pub async fn spray_plan(req: SprayPlanRequest) -> AppResult<SprayPlanResult> {
    let opts = SprayOptions {
        name: spray::sanitize_name(&req.name).unwrap_or_else(|_| "spray".to_string()),
        title: if req.title.trim().is_empty() {
            "spray".to_string()
        } else {
            req.title.trim().to_string()
        },
        author: if req.author.trim().is_empty() {
            "安全屋 SafeRoom".to_string()
        } else {
            req.author.trim().to_string()
        },
        format: PixelFormat::parse(&req.format)?,
        version: spray::VtfVersion::parse(&req.version)?,
        mipmaps: req.mipmaps,
        shader: req.shader.clone(),
        translucent: req.translucent,
        ignore_z: req.ignore_z,
        animated: req.animated && req.frame_count > 1,
        frame_rate: if req.frame_rate == 0 { 10 } else { req.frame_rate },
        // 预估只关心体积，用等长的占位数据即可
        cover: if req.cover_bytes > 0 {
            Some(vec![0u8; req.cover_bytes])
        } else {
            None
        },
        write_vmt: req.vmt,
        out_path: std::path::PathBuf::from("plan.vpk"),
    };
    // 预估也要校验尺寸，否则非法尺寸会先算出体积、点生成才报错
    spray::check_dimensions(
        req.width as usize,
        req.height as usize,
        opts.format,
        req.mipmaps,
    )?;
    let info = if req.items.is_empty() {
        spray::plan(&opts, req.width, req.height, req.frame_count, req.mipmaps)
    } else {
        let metas: Vec<spray::SprayItemMeta> = req
            .items
            .iter()
            .map(|it| spray::SprayItemMeta {
                name: spray::sanitize_name(&it.name).unwrap_or_else(|_| "spray".to_string()),
                label: it.label.trim().to_string(),
                frames: it.frame_count.max(1),
                animated: it.animated,
                frame_rate: if it.frame_rate == 0 { 10 } else { it.frame_rate },
            })
            .collect();
        spray::plan_pack(&opts, req.width, req.height, &metas, req.mipmaps)
    };
    Ok(SprayPlanResult {
        vmt: info.vmt,
        vtf_bytes: info.vtf_bytes,
        vmt_bytes: info.vmt_bytes,
        addon_info_bytes: info.addon_info_bytes,
        manifest_bytes: info.manifest_bytes,
        vpk_bytes: info.vpk_bytes,
        mip_count: info.mip_count,
        frames: info.frames,
        cover_bytes: info.cover_bytes,
        l4d2_limit: info.l4d2_limit,
        items: info
            .items
            .into_iter()
            .map(|it| SprayPlanItemRes {
                name: it.name,
                label: it.label,
                vtf_bytes: it.vtf_bytes,
                vmt_bytes: it.vmt_bytes,
                frames: it.frames,
                over_limit: it.over_limit,
                vmt: it.vmt,
            })
            .collect(),
    })
}

/* ---------------- 工具箱：多张喷漆（逐张暂存 → 一次成包） ---------------- */

/// 暂存根目录：`%TEMP%/saferoom-spray/<session>/items/<name>.vtf`。
///
/// 为什么不把 16 张的像素塞进一个请求：单张 512×512×30 帧 base64 就有 31 MB，
/// 16 张一次性过 IPC 会直接卡死。逐张暂存后，每次只传一张，失败也能只重试那一张。
fn spray_sessions_root() -> PathBuf {
    std::env::temp_dir().join("saferoom-spray")
}

/// session 名只允许 ASCII 字母数字与 `-`，杜绝 `..` 之类的路径穿越
fn spray_session_dir(session: &str) -> AppResult<PathBuf> {
    let ok = !session.is_empty()
        && session.len() <= 48
        && session
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !ok {
        return Err(AppError::other("暂存会话无效，请重新生成"));
    }
    Ok(spray_sessions_root().join(session))
}

fn new_spray_session() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}", nanos)
}

/// 清掉 12 小时前留下的暂存目录（程序被杀掉时来不及删的那种）
fn prune_spray_sessions() {
    let root = spray_sessions_root();
    let Ok(read) = std::fs::read_dir(&root) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in read.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d.as_secs() > 12 * 3600)
            .unwrap_or(false);
        if stale {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayStageRequest {
    /// 空串表示新建一个会话，返回值里带回
    #[serde(default)]
    pub session: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// 每帧 RGBA 的 base64（w*h*4）
    #[serde(default)]
    pub frames: Vec<String>,
    /// 替换指定 mip 级别的图像（每项是那一级分辨率的 RGBA base64）
    #[serde(default)]
    pub mip_overrides: Vec<MipOverrideRequest>,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub mipmaps: bool,
    #[serde(default)]
    pub shader: String,
    #[serde(default)]
    pub translucent: bool,
    #[serde(default)]
    pub ignore_z: bool,
    #[serde(default)]
    pub animated: bool,
    #[serde(default)]
    pub frame_rate: u32,
    #[serde(default = "default_true")]
    pub vmt: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayStageResult {
    pub session: String,
    pub name: String,
    pub vtf_bytes: usize,
    pub vmt_bytes: usize,
    pub frames: u32,
    pub over_limit: bool,
}

#[tauri::command]
pub async fn spray_stage_item(req: SprayStageRequest) -> AppResult<SprayStageResult> {
    tauri::async_runtime::spawn_blocking(move || -> AppResult<SprayStageResult> {
        use base64::Engine;

        let format = PixelFormat::parse(&req.format)?;
        let version = spray::VtfVersion::parse(&req.version)?;
        spray::check_dimensions(
            req.width as usize,
            req.height as usize,
            format,
            req.mipmaps,
        )?;

        let session = if req.session.trim().is_empty() {
            prune_spray_sessions();
            new_spray_session()
        } else {
            req.session.trim().to_string()
        };
        let dir = spray_session_dir(&session)?;
        let items_dir = dir.join("items");
        std::fs::create_dir_all(&items_dir)
            .map_err(|e| AppError::other(format!("创建暂存目录失败：{e}")))?;

        let expect = req.width as usize * req.height as usize * 4;
        let mut frames: Vec<Vec<u8>> = Vec::with_capacity(req.frames.len());
        for (i, s) in req.frames.iter().enumerate() {
            if s.trim().is_empty() {
                continue;
            }
            let d = base64::engine::general_purpose::STANDARD
                .decode(s.trim())
                .map_err(|e| AppError::other(format!("第 {} 帧数据解码失败：{e}", i + 1)))?;
            if d.len() != expect {
                return Err(AppError::other(format!(
                    "第 {} 帧的像素长度不对（{} 字节，应为 {}）",
                    i + 1,
                    d.len(),
                    expect
                )));
            }
            frames.push(d);
        }
        if frames.is_empty() {
            return Err(AppError::other("这张还没有图像数据"));
        }

        let name = spray::sanitize_name(&req.name)?;
        let opts = SprayOptions {
            name: name.clone(),
            title: String::new(),
            author: String::new(),
            format,
            version,
            mipmaps: req.mipmaps,
            shader: req.shader.clone(),
            translucent: req.translucent,
            ignore_z: req.ignore_z,
            // 只有一帧就按静态写，避免带代理却只有 1 帧的异常贴图
            animated: req.animated && frames.len() > 1,
            frame_rate: if req.frame_rate == 0 {
                10
            } else {
                req.frame_rate
            },
            cover: None,
            write_vmt: req.vmt,
            out_path: dir.join("stage.vpk"),
        };

        let frefs: Vec<&[u8]> = frames.iter().map(|f| f.as_slice()).collect();
        let mip_overrides = decode_mip_overrides(&req.mip_overrides)?;
        let vtf = spray::build_vtf_with_mip_overrides(
            req.width,
            req.height,
            &frefs,
            &mip_overrides,
            format,
            req.mipmaps,
            version,
        )?;
        std::fs::write(items_dir.join(format!("{name}.vtf")), &vtf)
            .map_err(|e| AppError::other(format!("写入暂存贴图失败：{e}")))?;

        let mut vmt_bytes = 0usize;
        if req.vmt {
            let vmt = spray::build_vmt(&opts).into_bytes();
            vmt_bytes = vmt.len();
            std::fs::write(items_dir.join(format!("{name}.vmt")), &vmt)
                .map_err(|e| AppError::other(format!("写入暂存材质失败：{e}")))?;
        }

        Ok(SprayStageResult {
            session,
            name,
            vtf_bytes: vtf.len(),
            vmt_bytes,
            frames: frames.len() as u32,
            over_limit: vtf.len() > spray::L4D2_SPRAY_LIMIT,
        })
    })
    .await
    .map_err(|e| AppError::other(format!("暂存喷漆异常: {e}")))?
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPackItem {
    pub name: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SprayPackRequest {
    pub session: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: String,
    /// 顺序就是喷漆菜单顺序
    pub items: Vec<SprayPackItem>,
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub out_dir: Option<String>,
    #[serde(default)]
    pub library_id: Option<String>,
    #[serde(default)]
    pub file_name: String,
}

#[tauri::command]
pub async fn spray_pack_finish(
    state: State<'_, AppState>,
    req: SprayPackRequest,
) -> AppResult<SprayResult> {
    let settings = state.settings()?;

    tauri::async_runtime::spawn_blocking(move || -> AppResult<SprayResult> {
        use base64::Engine;

        if req.items.is_empty() {
            return Err(AppError::other("至少需要一张喷漆"));
        }
        if req.items.len() > spray::MAX_SPRAY_ITEMS {
            return Err(AppError::other(format!(
                "一个包最多 {} 张喷漆（现在 {} 张）",
                spray::MAX_SPRAY_ITEMS,
                req.items.len()
            )));
        }

        let dir = spray_session_dir(req.session.trim())?;
        let items_dir = dir.join("items");
        if !items_dir.is_dir() {
            return Err(AppError::other("暂存目录不见了，请重新生成"));
        }

        // 名字先去重：重名会在包里互相覆盖
        let mut names: Vec<String> = Vec::with_capacity(req.items.len());
        for (i, it) in req.items.iter().enumerate() {
            let name = spray::sanitize_name(&it.name).map_err(|e| {
                AppError::other(format!("第 {} 张的贴图名有问题：{e}", i + 1))
            })?;
            if names.contains(&name) {
                return Err(AppError::other(format!(
                    "第 {} 张的贴图名「{name}」和前面重复了",
                    i + 1
                )));
            }
            names.push(name);
        }

        let mut entries: Vec<vpk_write::PackEntry> =
            Vec::with_capacity(req.items.len() * 2 + 3);
        let mut pairs: Vec<(String, String)> = Vec::with_capacity(req.items.len());
        for (i, it) in req.items.iter().enumerate() {
            let name = &names[i];
            let vtf_path = items_dir.join(format!("{name}.vtf"));
            let vtf = std::fs::read(&vtf_path).map_err(|_| {
                AppError::other(format!("第 {} 张（{name}）还没暂存好，请重新生成", i + 1))
            })?;
            entries.push(vpk_write::PackEntry {
                path: format!("materials/vgui/logos/{name}.vtf"),
                data: vtf,
            });
            // 材质在暂存时就写好了（是动图、帧率都在里面），有就读回来
            let vmt_path = items_dir.join(format!("{name}.vmt"));
            if vmt_path.is_file() {
                let vmt = std::fs::read(&vmt_path)
                    .map_err(|e| AppError::other(format!("读取暂存材质失败：{e}")))?;
                entries.push(vpk_write::PackEntry {
                    path: format!("materials/vgui/logos/{name}.vmt"),
                    data: vmt,
                });
            }
            let label = if it.label.trim().is_empty() {
                name.clone()
            } else {
                it.label.trim().to_string()
            };
            pairs.push((label, name.clone()));
        }

        let stem = if req.file_name.trim().is_empty() {
            names[0].clone()
        } else {
            safe_stem(&req.file_name)?
        };
        let title = if req.title.trim().is_empty() {
            stem.clone()
        } else {
            req.title.trim().to_string()
        };
        let cover = if req.cover.trim().is_empty() {
            None
        } else {
            Some(
                base64::engine::general_purpose::STANDARD
                    .decode(req.cover.trim())
                    .map_err(|e| AppError::other(format!("封面数据解码失败: {e}")))?,
            )
        };

        // 只用到 title / author / cover，格式类字段已在暂存阶段落盘
        let meta_opts = SprayOptions {
            name: names[0].clone(),
            title: title.clone(),
            author: if req.author.trim().is_empty() {
                "安全屋 SafeRoom".to_string()
            } else {
                req.author.trim().to_string()
            },
            format: PixelFormat::Dxt5,
            version: spray::VtfVersion::V7_2,
            mipmaps: true,
            shader: String::new(),
            translucent: false,
            ignore_z: false,
            animated: false,
            frame_rate: 10,
            cover,
            write_vmt: true,
            out_path: dir.join("pack.vpk"),
        };
        entries.extend(spray::build_pack_meta(&meta_opts, &pairs));

        let file_mode = req.mode.trim().eq_ignore_ascii_case("files");
        let custom_dir = req
            .out_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let require_dir = |dir: Option<PathBuf>| -> AppResult<PathBuf> {
            let dir = dir.ok_or_else(|| AppError::other("请先选择导出目录"))?;
            if !dir.is_absolute() {
                return Err(AppError::other("导出目录必须是绝对路径"));
            }
            std::fs::create_dir_all(&dir)
                .map_err(|e| AppError::other(format!("创建导出目录失败：{e}")))?;
            Ok(dir)
        };

        let (out_path, file_name, bytes) = if file_mode {
            let out = require_dir(custom_dir)?;
            let mut total = 0u64;
            for entry in &entries {
                // 只要贴图和材质，清单 / addoninfo / 封面属于「打成 mod」的范畴
                if !(entry.path.ends_with(".vtf") || entry.path.ends_with(".vmt")) {
                    continue;
                }
                // 只取文件名平铺写到目录根，不再建 materials/vgui/logos/ 子目录
                let name = std::path::Path::new(&entry.path)
                    .file_name()
                    .ok_or_else(|| AppError::other(format!("无效的导出文件名: {}", entry.path)))?;
                let dest = out.join(name);
                std::fs::write(&dest, &entry.data).map_err(|e| {
                    AppError::other(format!("写入失败 {}: {e}", dest.display()))
                })?;
                total += entry.data.len() as u64;
            }
            let label = if names.len() > 1 {
                format!("{} 张喷漆", names.len())
            } else {
                format!("{}.vtf", names[0])
            };
            (out, label, total)
        } else {
            let out = if let Some(dir) = custom_dir {
                require_dir(Some(dir))?.join(format!("{stem}.vpk"))
            } else {
                let ctx = libraries::open(&settings, req.library_id.as_deref())?;
                ctx.mods_dir.join(format!("{stem}.vpk"))
            };
            let written = vpk_write::write_vpk(&out, &entries)?;
            (out, format!("{stem}.vpk"), written)
        };

        // 成包就清掉暂存，失败也不留垃圾（下一次成功或 12 小时后自动清）
        let _ = std::fs::remove_dir_all(&dir);

        Ok(SprayResult {
            path: out_path.to_string_lossy().to_string(),
            file_name,
            bytes,
            texture_name: names[0].clone(),
            count: names.len(),
        })
    })
    .await
    .map_err(|e| AppError::other(format!("喷漆打包异常: {e}")))?
}

/// 放弃这次批量打包（用户关掉页面 / 清空列表时调用），删掉暂存目录
#[tauri::command]
pub async fn spray_abort(session: String) -> AppResult<()> {
    let dir = spray_session_dir(session.trim())?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
