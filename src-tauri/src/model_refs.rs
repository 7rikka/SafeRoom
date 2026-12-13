//! 模型引用检查：读 VPK 里的 `.mdl`，解析它们真正会去读的材质路径。
//!
//! Source 的贴图名分两段存：贴图目录（`cdtexture`）和贴图名（`mstudiotexture_t`）。
//! 引擎把两段拼起来，再补 `materials/` 前缀和 `.vmt` 后缀去查文件。所以
//! `materials\tt\` + `trash_new04` 命中的是 `materials/materials/tt/trash_new04.vmt`——
//! 看着像「目录名写错」，其实是作者把贴图目录多写了一层，再用双前缀文件兜住了。
//! 质检只看目录树时会把它误判成 typo，这里把真实引用补上。
//!
//! **只用来「救」typo 路径**：正常路径不参与，因为它们还可能被 BSP 的 texdata、
//! 脚本或粒子文件引用，模型没引用不代表游戏不读。反过来用引用集去否定正常路径
//! 会制造大量假阴性。

use std::collections::HashSet;

use crate::l4d2::vpk::VpkArchive;

const MDL_HEADER_MIN: usize = 220;
const TEXTURE_STRIDE: usize = 64;
const MAX_TEXTURES: usize = 4096;
const MAX_CD_DIRS: usize = 64;

/// 一次质检里从模型贴图表收集到的引用。
#[derive(Debug, Clone, Default)]
pub struct ModelRefs {
    /// 引擎会去读的材质路径（小写、`/`、带 `.vmt`）
    materials: HashSet<String>,
    /// 实际解析成功的模型数
    pub models: usize,
}

impl ModelRefs {
    /// 解析一个 VPK 里所有 `.mdl` 的贴图引用。单个模型解析失败就跳过，
    /// 不影响其他模型——这个模块只是给 typo 判定补证据，不是校验器。
    pub fn collect(vpk: &VpkArchive) -> Self {
        let mut out = Self::default();
        for e in &vpk.entries {
            if !e.path.to_ascii_lowercase().ends_with(".mdl") {
                continue;
            }
            let Ok(data) = vpk.read_entry(e) else {
                continue;
            };
            if parse_mdl(&data, &mut out.materials) {
                out.models += 1;
            }
        }
        out
    }

    /// 这个路径是否真的有模型在读。
    pub fn contains(&self, path: &str) -> bool {
        self.materials.contains(&crate::qc::normalize(path))
    }

    /// 直接从路径造一份引用集（单测用，不碰 VPK）。
    #[cfg(test)]
    pub(crate) fn from_paths(paths: &[&str]) -> Self {
        Self {
            materials: paths.iter().map(|p| crate::qc::normalize(p)).collect(),
            models: 0,
        }
    }
}

fn read_i32(data: &[u8], at: usize) -> Option<i32> {
    let raw = data.get(at..at + 4)?;
    Some(i32::from_le_bytes(raw.try_into().ok()?))
}

/// 读一段以 NUL 结尾的 ASCII 名字。MDL 里的路径都是 ANSI，按字节处理即可。
fn cstr(data: &[u8], at: usize) -> Option<String> {
    if at >= data.len() {
        return None;
    }
    let end = data[at..].iter().position(|b| *b == 0).map(|n| at + n)?;
    let raw = &data[at..end];
    if raw.is_empty() || raw.len() > 256 {
        return None;
    }
    Some(String::from_utf8_lossy(raw).into_owned())
}

/// 解析 studiohdr_t，把这个模型会读的材质路径写进 `out`。
///
/// 字段偏移（L4D2 的 MDL v49/v53 都一样）：
/// - 204 `numtexture`
/// - 208 `textureindex`：指向 `numtexture` 个 `mstudiotexture_t`，每个 64 字节，
///   头 4 字节是 `szNameIndex`，**相对这个结构体自身**；
/// - 212 `numcdtextures`
/// - 216 `cdtextureindex`：指向 `numcdtextures` 个 i32，每个是**绝对**字符串偏移。
fn parse_mdl(data: &[u8], out: &mut HashSet<String>) -> bool {
    let Some(mats) = mdl_materials(data) else {
        return false;
    };
    out.extend(mats);
    true
}

/// 解析模型读到的全部材质路径。和 [`parse_mdl`] 共用一套偏移，
/// 供引用图拿它建 MDL → VMT 的边（需要逐条边，不只是「包含不包含」）。
pub(crate) fn mdl_materials(data: &[u8]) -> Option<Vec<String>> {
    if data.len() < MDL_HEADER_MIN || &data[0..4] != b"IDST" {
        return None;
    }
    let Some(num_tex) = read_i32(data, 204) else {
        return None;
    };
    let Some(tex_at) = read_i32(data, 208) else {
        return None;
    };
    let Some(num_cd) = read_i32(data, 212) else {
        return None;
    };
    let Some(cd_at) = read_i32(data, 216) else {
        return None;
    };
    if !(0..=MAX_TEXTURES as i32).contains(&num_tex)
        || !(0..=MAX_CD_DIRS as i32).contains(&num_cd)
        || tex_at < 0
        || cd_at < 0
    {
        return None;
    }
    let (tex_at, cd_at) = (tex_at as usize, cd_at as usize);
    let tex_bytes = num_tex as usize * TEXTURE_STRIDE;
    let cd_bytes = num_cd as usize * 4;
    let Some(tex_end) = tex_at.checked_add(tex_bytes) else {
        return None;
    };
    let Some(cd_end) = cd_at.checked_add(cd_bytes) else {
        return None;
    };
    if tex_end > data.len() || cd_end > data.len() {
        return None;
    }

    // 贴图目录：绝对偏移。多半只有一个，仍按数组全读，避免漏掉多 cd 的老模型。
    let mut dirs = Vec::with_capacity(num_cd as usize);
    for i in 0..num_cd as usize {
        let Some(off) = read_i32(data, cd_at + i * 4) else {
            return None;
        };
        if let Some(s) = cstr(data, off.max(0) as usize) {
            dirs.push(s);
        }
    }
    if dirs.is_empty() {
        dirs.push(String::new());
    }

    let mut out = Vec::with_capacity(num_tex as usize);
    for i in 0..num_tex as usize {
        let base = tex_at + i * TEXTURE_STRIDE;
        let Some(rel) = read_i32(data, base) else {
            continue;
        };
        // szNameIndex **相对结构体自身**，可以是负数：Valve 的模型把名字放在贴图表
        // 前面，偏移就是负的（实测 v_rifle.mdl 全是 -800 多）。早先写 `rel.max(0)`
        // 把负数当 0，读出来是结构体自己的字节，一个名字都拿不到——整把枪的贴图
        // 于是全被算成「没人引用」。
        let at = base as i64 + rel as i64;
        if at < 0 {
            continue;
        }
        let Some(name) = cstr(data, at as usize) else {
            continue;
        };
        for dir in &dirs {
            let joined = if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}{name}")
            };
            let full = if joined.to_ascii_lowercase().starts_with("materials/") {
                joined
            } else {
                format!("materials/{joined}")
            };
            let full = if full.to_ascii_lowercase().ends_with(".vmt") {
                full
            } else {
                format!("{full}.vmt")
            };
            out.push(crate::qc::normalize(&full));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一份最小 MDL：头 + 贴图表 + 目录表 + 字符串池。
    fn build_mdl(cd: &str, names: &[&str]) -> Vec<u8> {
        let mut d = vec![0u8; 232];
        d[0..4].copy_from_slice(b"IDST");
        let tex_at = 232usize;
        let cd_at = tex_at + names.len() * TEXTURE_STRIDE;
        d.resize(cd_at + 4, 0);

        let cd_str_at = d.len();
        d.extend_from_slice(cd.as_bytes());
        d.push(0);
        let mut name_at = Vec::new();
        for n in names {
            name_at.push(d.len());
            d.extend_from_slice(n.as_bytes());
            d.push(0);
        }

        d[204..208].copy_from_slice(&(names.len() as i32).to_le_bytes());
        d[208..212].copy_from_slice(&(tex_at as i32).to_le_bytes());
        d[212..216].copy_from_slice(&1i32.to_le_bytes());
        d[216..220].copy_from_slice(&(cd_at as i32).to_le_bytes());
        d[cd_at..cd_at + 4].copy_from_slice(&(cd_str_at as i32).to_le_bytes());
        for (i, at) in name_at.into_iter().enumerate() {
            let base = tex_at + i * TEXTURE_STRIDE;
            d[base..base + 4].copy_from_slice(&((at as i32) - (base as i32)).to_le_bytes());
        }
        d
    }

    #[test]
    fn parses_cdtexture_and_texture_names() {
        let mut out = HashSet::new();
        let mdl = build_mdl("materials\\tt\\", &["trash_new04", "kt\\kt"]);
        assert!(parse_mdl(&mdl, &mut out));
        assert!(out.contains("materials/materials/tt/trash_new04.vmt"), "{out:?}");
        assert!(out.contains("materials/materials/tt/kt/kt.vmt"), "{out:?}");
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn stock_style_cdtexture_points_to_normal_path() {
        let mut out = HashSet::new();
        let mdl = build_mdl("models\\windows01\\", &["metal_corrugated01b"]);
        assert!(parse_mdl(&mdl, &mut out));
        assert!(out.contains("materials/models/windows01/metal_corrugated01b.vmt"));
    }

    #[test]
    fn negative_name_offset_is_followed() {
        // Valve 的模型把贴图名字放在贴图表**前面**，szNameIndex 因此是负数。
        // 早先按 `max(0)` 处理，读出来是结构体自己的字节，所有贴图都没了引用。
        let mut d = vec![0u8; 232];
        d[0..4].copy_from_slice(b"IDST");
        let tex_at = 232usize;
        let cd_at = tex_at + TEXTURE_STRIDE;
        d.resize(cd_at + 4, 0);
        // 名字放在贴图表前面（真正的相对负偏移）
        let name_at = 160usize;
        d[name_at..name_at + 12].copy_from_slice(b"viper\\gun_x\0");
        let cd_str_at = d.len();
        d.extend_from_slice(b"materials\\viper\\");
        d.push(0);

        d[204..208].copy_from_slice(&1i32.to_le_bytes());
        d[208..212].copy_from_slice(&(tex_at as i32).to_le_bytes());
        d[212..216].copy_from_slice(&1i32.to_le_bytes());
        d[216..220].copy_from_slice(&(cd_at as i32).to_le_bytes());
        d[cd_at..cd_at + 4].copy_from_slice(&(cd_str_at as i32).to_le_bytes());
        d[tex_at..tex_at + 4]
            .copy_from_slice(&((name_at as i32) - (tex_at as i32)).to_le_bytes());

        let mut out = HashSet::new();
        assert!(parse_mdl(&d, &mut out));
        assert!(
            out.iter().any(|p| p.ends_with("gun_x.vmt")),
            "负偏移要能读到名字：{out:?}"
        );
    }

    #[test]
    fn malformed_model_is_skipped() {
        let mut out = HashSet::new();
        assert!(!parse_mdl(b"not an mdl", &mut out));
        assert!(out.is_empty());
    }
}
