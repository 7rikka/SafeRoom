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

use crate::qc_engine::vpk::VpkArchive;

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
        self.materials.contains(&crate::qc_engine::qc::normalize(path))
    }

    /// 直接从路径造一份引用集（单测用，不碰 VPK）。
    #[cfg(test)]
    pub(crate) fn from_paths(paths: &[&str]) -> Self {
        Self {
            materials: paths.iter().map(|p| crate::qc_engine::qc::normalize(p)).collect(),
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

/// 解析模型读到的全部材质路径（每个贴图名 × 每个 cd 目录的候选拍平）。
/// 和 [`parse_mdl`] 共用一套偏移，供「哪些贴图被模型读过」的集合判断用。
pub(crate) fn mdl_materials(data: &[u8]) -> Option<Vec<String>> {
    Some(mdl_material_groups(data)?.into_iter().flatten().collect())
}

/// 解析模型读到的材质路径，**按贴图名分组**：每组是同一个贴图名在各个
/// `cdtexture` 目录下的候选落点。
///
/// 引擎查材质时会依次试这些目录，只要有一个命中就加载；所以引用图里每个
/// 贴图名只该建一条边（优先取包里存在的那个候选），不能把没命中的目录
/// 也全算成「缺失」——3dskybox 相机模型 6 个目录 × 6 张贴图，一乘就多出 30 条假缺失。
pub(crate) fn mdl_material_groups(data: &[u8]) -> Option<Vec<Vec<String>>> {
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
    //
    // **空串是合法目录**：Portal 2 移植来的模型（如 `models/props/portal_button.mdl`）
    // 把完整路径写进贴图名（`models/props/portal_button_blue`），再配一个 `""` 目录；
    // 早先用 `cstr` 读目录，空串被当成失败丢掉，于是贴图名只能和第一个目录拼，
    // 拼出 `models/props/models/props/...` 判缺失，对应的 VMT / VTF 全被标成冗余。
    let mut dirs = Vec::with_capacity(num_cd as usize);
    for i in 0..num_cd as usize {
        let Some(off) = read_i32(data, cd_at + i * 4) else {
            return None;
        };
        if off < 0 || off as usize >= data.len() {
            continue;
        }
        let at = off as usize;
        let Some(n) = data[at..].iter().position(|b| *b == 0) else {
            continue;
        };
        if n > 256 {
            continue;
        }
        dirs.push(String::from_utf8_lossy(&data[at..at + n]).into_owned());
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
        let mut group = Vec::with_capacity(dirs.len());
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
            group.push(crate::qc_engine::qc::normalize(&full));
        }
        if !group.is_empty() {
            out.push(group);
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
    fn groups_candidates_across_cdtexture_dirs() {
        // 3dskybox 相机模型：6 个 cd 目录 × 1 个贴图名 = 6 个候选，但只有 tt/ 命中。
        // 引用图应按组只取命中的那个，不能把另外 5 个目录也报成缺失。
        let mut d = vec![0u8; 232];
        d[0..4].copy_from_slice(b"IDST");
        let tex_at = 232usize;
        let cd_at = tex_at + TEXTURE_STRIDE;
        d.resize(cd_at + 8, 0);
        let mut strs = Vec::new();
        for s in ["nanningcity\\black\\concrete\\", "nanningcity\\black\\tt\\"] {
            strs.push(d.len());
            d.extend_from_slice(s.as_bytes());
            d.push(0);
        }
        let name_at = d.len();
        d.extend_from_slice(b"blend_bricknew2");
        d.push(0);
        d[204..208].copy_from_slice(&1i32.to_le_bytes());
        d[208..212].copy_from_slice(&(tex_at as i32).to_le_bytes());
        d[212..216].copy_from_slice(&2i32.to_le_bytes());
        d[216..220].copy_from_slice(&(cd_at as i32).to_le_bytes());
        d[cd_at..cd_at + 4].copy_from_slice(&(strs[0] as i32).to_le_bytes());
        d[cd_at + 4..cd_at + 8].copy_from_slice(&(strs[1] as i32).to_le_bytes());
        d[tex_at..tex_at + 4].copy_from_slice(&((name_at as i32) - (tex_at as i32)).to_le_bytes());

        let groups = mdl_material_groups(&d).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[0][0], "materials/nanningcity/black/concrete/blend_bricknew2.vmt");
        assert_eq!(groups[0][1], "materials/nanningcity/black/tt/blend_bricknew2.vmt");
    }

    #[test]
    fn empty_cdtexture_dir_keeps_full_path_texture_names() {
        // Portal 2 模型：cd 目录是 `models\props\` 和空串 `""`，部分贴图名自带完整
        // 路径。空串目录必须保留，否则只会拼出 models/props/models/props/...
        let mut d = vec![0u8; 232];
        d[0..4].copy_from_slice(b"IDST");
        let tex_at = 232usize;
        let cd_at = tex_at + 2 * TEXTURE_STRIDE;
        d.resize(cd_at + 8, 0);
        let mut strs = Vec::new();
        for s in ["models\\props\\", ""] {
            strs.push(d.len());
            d.extend_from_slice(s.as_bytes());
            d.push(0);
        }
        let mut names = Vec::new();
        for n in ["models/props/portal_button_blue", "portal_button_orange"] {
            names.push(d.len());
            d.extend_from_slice(n.as_bytes());
            d.push(0);
        }
        d[204..208].copy_from_slice(&2i32.to_le_bytes());
        d[208..212].copy_from_slice(&(tex_at as i32).to_le_bytes());
        d[212..216].copy_from_slice(&2i32.to_le_bytes());
        d[216..220].copy_from_slice(&(cd_at as i32).to_le_bytes());
        d[cd_at..cd_at + 4].copy_from_slice(&(strs[0] as i32).to_le_bytes());
        d[cd_at + 4..cd_at + 8].copy_from_slice(&(strs[1] as i32).to_le_bytes());
        for (i, at) in names.into_iter().enumerate() {
            let base = tex_at + i * TEXTURE_STRIDE;
            d[base..base + 4].copy_from_slice(&((at as i32) - (base as i32)).to_le_bytes());
        }

        let groups = mdl_material_groups(&d).unwrap();
        assert_eq!(groups.len(), 2);
        assert!(
            groups[0].contains(&"materials/models/props/portal_button_blue.vmt".to_string()),
            "{:?}",
            groups[0]
        );
        assert!(
            groups[1].contains(&"materials/models/props/portal_button_orange.vmt".to_string()),
            "{:?}",
            groups[1]
        );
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
