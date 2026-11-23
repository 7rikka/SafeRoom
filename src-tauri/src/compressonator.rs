//! AMD Compressonator 3.2 的 BC1/BC3 块编码器移植。
//!
//! 目标：逐字节复刻 VTFEdit Reloaded 依赖的 `Compressonator_MT.lib` 的
//! `CMP_ConvertTexture`，用于让本程序生成的 DXT 压缩数据与 VTFEdit 完全一致。
//!
//! # 来源
//! AMD GPUOpen-Tools/compressonator，tag v3.2.4691（MIT），
//! 以及 Jordon87/VTFLib commit 16aee39 的调用参数。
//!
//! # 关键实现约束
//! - **参考库编译时没有定义 `USE_SSE`**，`CompressRGBBlock` 走的是标量
//!   `CompressRGBBlockX` + `Refine` + `RampSrchW`，不是 SSE2 那套。
//!   两者结果不同：SSE2 版 `RefineSSE2` 的 lane 折叠会漏掉部分 ramp 点，
//!   mse 偏小，近优块会选到不同的端点。所以这里移植的是标量版。
//! - 反过来，`Codec_DXT1::Compress` 里 `#ifndef _WIN64` 的快速档分支在 x64 上
//!   被跳过，`CMP_ConvertTexture` 又因 `fquality = 1.0f` 显式设了
//!   `CMP_Speed_Normal`，因此 DXT1 一定走「3 色 / 4 色各试一次取误差小者」。
//! - `CODECFLOAT` 就是 `f32`，所有运算必须保持 f32 精度与源码顺序。
//! - 禁止编译器 fuse 乘加：源码是分离的 mul/add，Rust 侧也保持分离。
//! - VTFLib 传的 options 里 bUseChannelWeighting=false，故 `_pfWeights = NULL`，
//!   所有距离计算走不带权重的分支，weight 恒为 1.0。

#![allow(dead_code)]

const MAX_BLOCK: usize = 64;
const MAX_POINTS: usize = 16;
const NUM_CHANNELS: usize = 4;
const NUM_ENDPOINTS: usize = 2;
const BLOCK_SIZE: usize = MAX_BLOCK;

const EPS: f32 = (2.0f32 / 255.0) * (2.0 / 255.0);
const EPS2: f32 = 3.0f32 * (2.0 / 255.0) * (2.0 / 255.0);
const MAX_ERROR: f32 = 128000.0;

const AC: usize = 3;
const RC: usize = 2;
const GC: usize = 1;
const BC: usize = 0;

const PIX_GRID: i32 = 8;
const RG: i32 = 5;
const GG: i32 = 6;
const BG: i32 = 5;

/// `_mm_cvtps_epi32` 等价：float → int，round-to-nearest-even。
///
/// 标量路径不依赖它（`RampSrchW` 用的是 `floor`），但 SSE2 分支和
/// `RefineSSE2` 的索引量化都是这个语义，保留下来并配单测，方便对照源码。
/// 对 NaN / ±inf / 超 i32 范围，SSE 返回 0x80000000（integer indefinite）。
#[inline]
fn cvtps_epi32(x: f32) -> i32 {
    if !x.is_finite() || x >= 2147483648.0 || x < -2147483648.0 {
        return i32::MIN;
    }
    // Rust 的 round_ties_even 正是 IEEE round-to-nearest-even，与 SSE 默认模式一致。
    x.round_ties_even() as i32
}

/// C 的 floor，Rust f32::floor 一致。
#[inline]
fn cfloor(x: f32) -> f32 {
    x.floor()
}

/// min / max（注意 NaN 语义，这里输入有限，直接 f32::min/max 即可）。
#[inline]
fn cmin(a: f32, b: f32) -> f32 {
    a.min(b)
}
#[inline]
fn cmax(a: f32, b: f32) -> f32 {
    a.max(b)
}

/// ConstructColour(r,g,b) 宏：((r<<11)|(g<<5)|b)
#[inline]
fn construct_colour(r: u32, g: u32, b: u32) -> u32 {
    (r << 11) | (g << 5) | b
}

/// ConstructColor：把 8bit 端点按位宽压成 565 颜色（Clstr 里比较 c0/c1 用）。
#[inline]
fn construct_color(r: u8, nred: u8, g: u8, ngreen: u8, b: u8, nblue: u8) -> u32 {
    let mask = BYTE_BITS_MASK;
    ((r as u32 & mask[nred as usize] as u32) << (ngreen as i32 + nblue as i32 - (PIX_GRID - nred as i32)))
        | ((g as u32 & mask[ngreen as usize] as u32) << (nblue as i32 - (PIX_GRID - ngreen as i32)))
        | ((b as u32 & mask[nblue as usize] as u32) >> (PIX_GRID - nblue as i32))
}

const BYTE_BITS_MASK: [u8; 9] = [0x00, 0x80, 0xc0, 0xe0, 0xf0, 0xf8, 0xfc, 0xfe, 0xff];

// dwRndAmount[] from BldClrRmp
const DWRND_AMOUNT: [i32; 9] = [0, 0, 0, 0, 1, 1, 2, 2, 3];

/// BldClrRmp：线性插值端点得到 ramp（decompressor 视角）。
fn bld_clr_rmp(rmp: &mut [f32; MAX_POINTS], inp: &[f32; NUM_ENDPOINTS], npoints: u8) {
    let n = npoints as usize;
    rmp[0] = inp[0];
    rmp[n - 1] = inp[1];
    if n % 2 != 0 {
        rmp[n] = 1_000_000.0; // 3 点 ramp 不选第 4 点
    }
    for e in 1..n - 1 {
        rmp[e] = cfloor(
            (rmp[0] * ((n - 1 - e) as f32) + rmp[n - 1] * (e as f32)
                + DWRND_AMOUNT[n] as f32)
                / ((n - 1) as f32),
        );
    }
}

/// BldRmp：对 R/G/B 三通道构建 ramp。
fn bld_rmp(rmp: &mut [[f32; MAX_POINTS]; NUM_CHANNELS],
           inp: &[[f32; NUM_ENDPOINTS]; NUM_CHANNELS], npoints: u8) {
    for j in 0..3 {
        bld_clr_rmp(&mut rmp[j], &inp[j], npoints);
    }
}

/// MkWkRmpPts：把端点放到压缩网格上（低位复制），同时判断是否平坦。
fn mk_wk_rmp_pts(
    eq: &mut bool,
    out: &mut [[f32; NUM_ENDPOINTS]; NUM_CHANNELS],
    inp: &[[f32; NUM_ENDPOINTS]; NUM_CHANNELS],
    nred: u8, ngreen: u8, nblue: u8,
) {
    let fctrs = [ (1u32 << nred) as f32, (1u32 << ngreen) as f32, (1u32 << nblue) as f32 ];
    *eq = true;
    for j in 0..3 {
        *eq &= inp[j][0] == inp[j][1];
    }
    for j in 0..3 {
        for k in 0..2 {
            let v = inp[j][k] + cfloor(inp[j][k] / fctrs[j]);
            out[j][k] = cmax(0.0, cmin(255.0, v));
        }
    }
}

/// MkRmpOnGrid：把浮点端点吸附到 565 网格。
fn mk_rmp_on_grid(
    rmpf: &mut [[f32; NUM_ENDPOINTS]; NUM_CHANNELS],
    mnmx: &[[f32; NUM_ENDPOINTS]; NUM_CHANNELS],
    minv: f32, maxv: f32,
    nred: u8, ngreen: u8, nblue: u8,
) {
    let mut fctrs0 = [0f32; 3];
    let mut fctrs1 = [0f32; 3];
    fctrs1[RC] = (1u32 << nred) as f32;
    fctrs1[GC] = (1u32 << ngreen) as f32;
    fctrs1[BC] = (1u32 << nblue) as f32;
    fctrs0[RC] = (1u32 << (PIX_GRID - nred as i32)) as f32;
    fctrs0[GC] = (1u32 << (PIX_GRID - ngreen as i32)) as f32;
    fctrs0[BC] = (1u32 << (PIX_GRID - nblue as i32)) as f32;

    for j in 0..3 {
        for k in 0..2 {
            let mut v = cfloor(mnmx[j][k]);
            if v <= minv {
                v = minv;
            } else {
                v += cfloor(128.0 / fctrs1[j]) - cfloor(v / fctrs1[j]);
                v = cmin(v, maxv);
            }
            rmpf[j][k] = cfloor(v / fctrs0[j]) * fctrs0[j];
        }
    }
}

/// QSortIntCmp 对应的排序：按 u32 数值升序（qsort 不稳定，但 C 版对重复值
/// 只统计次数，稳定性不影响结果；Rust sort_unstable 即可）。
fn qsort_u32(a: &mut [u32]) {
    a.sort_unstable();
}

/// QSortFCmp 对应的 f32 升序排序。
fn qsort_f32(a: &mut [f32]) {
    a.sort_unstable_by(|x, y| {
        if *x - *y < 0.0 { std::cmp::Ordering::Less }
        else if *x - *y > 0.0 { std::cmp::Ordering::Greater }
        else { std::cmp::Ordering::Equal }
    });
}

/// ClstrErr：对当前 ramp 计算累计误差（走 _pfWeights = NULL 分支，纯 RGB 平方和）。
fn clstr_err(
    blk: &[[f32; NUM_CHANNELS]],
    rpt: &[f32],
    rmp: &[[f32; MAX_POINTS]; NUM_CHANNELS],
    nmb_clrs: usize,
    blcktp: u8,
    const_ramp: bool,
) -> f32 {
    let rmp_l = if const_ramp { 1 } else { blcktp as usize };
    let mut f_error = 0.0f32;
    for i in 0..nmb_clrs {
        let mut f_shortest = 99_999_999_999.0f32;
        for r in 0..rmp_l {
            let dr = blk[i][RC] - rmp[RC][r];
            let dg = blk[i][GC] - rmp[GC][r];
            let db = blk[i][BC] - rmp[BC][r];
            let d = dr * dr + dg * dg + db * db;
            if d < f_shortest { f_shortest = d; }
        }
        f_error += f_shortest * rpt[i];
    }
    f_error
}

/// ClstrIntnl：计算每个颜色到最近簇的索引，并累计误差。
fn clstr_intnl(
    blk: &[[f32; NUM_CHANNELS]],
    indxs: &mut [u8],
    rmp: &[[f32; MAX_POINTS]; NUM_CHANNELS],
    block_size: usize,
    npoints: u8,
    const_ramp: bool,
    use_alpha: bool,
) -> f32 {
    let rmp_l = if const_ramp { 1 } else { npoints as usize };
    let mut err = 0.0f32;
    for i in 0..block_size {
        if use_alpha && f32::from_bits(blk[i][AC].to_bits()) == 0.0 {
            // 源码用 *((DWORD*)&_Blk[i][AC]) == 0，即 alpha 那 4 字节位模式为 0
            indxs[i] = npoints;
        } else {
            let mut shortest = 99_999_999_999.0f32;
            let mut shortest_index = 0u8;
            for r in 0..rmp_l {
                let dr = blk[i][RC] - rmp[RC][r];
                let dg = blk[i][GC] - rmp[GC][r];
                let db = blk[i][BC] - rmp[BC][r];
                let d = dr * dr + dg * dg + db * db;
                if d < shortest {
                    shortest = d;
                    shortest_index = r as u8;
                }
            }
            err += shortest;
            // 重排为 DXTC 索引顺序
            if shortest_index == npoints - 1 {
                shortest_index = 1;
            } else if shortest_index != 0 {
                shortest_index += 1;
            }
            indxs[i] = shortest_index;
        }
    }
    err
}

/// ClstrBas：以 decompressor 视角构建 ramp 然后簇化。
fn clstr_bas(
    indxs: &mut [u8],
    blk: &[[f32; NUM_CHANNELS]],
    inp_rmp: &[[f32; NUM_ENDPOINTS]; NUM_CHANNELS],
    block_size: usize,
    npoints: u8,
    use_alpha: bool,
    nred: u8, ngreen: u8, nblue: u8,
) -> f32 {
    let mut eq = true;
    let mut wk = [[0f32; NUM_ENDPOINTS]; NUM_CHANNELS];
    mk_wk_rmp_pts(&mut eq, &mut wk, inp_rmp, nred, ngreen, nblue);
    let mut rmp = [[0f32; MAX_POINTS]; NUM_CHANNELS];
    bld_rmp(&mut rmp, &wk, npoints);
    clstr_intnl(blk, indxs, &rmp, block_size, npoints, eq, use_alpha)
}

/// Clstr：CMP_DWORD 版（CompRGBBlock 调用）。
#[allow(clippy::too_many_arguments)]
fn clstr(
    block32: &[u32],
    block_size: usize,
    endpoints: &[[u8; NUM_ENDPOINTS]; 3],
    indices: &mut [u8],
    npoints: u8,
    use_alpha: bool,
    alpha_threshold: u8,
    nred: u8, ngreen: u8, nblue: u8,
) -> f32 {
    let c0 = construct_color(endpoints[RC][0], nred, endpoints[GC][0], ngreen, endpoints[BC][0], nblue);
    let c1 = construct_color(endpoints[RC][1], nred, endpoints[GC][1], ngreen, endpoints[BC][1], nblue);
    let (mut i0, mut i1) = (0usize, 1usize);
    if ((npoints & 1) == 0 && c0 <= c1) || ((npoints & 1) == 1 && c0 > c1) {
        i0 = 1;
        i1 = 0;
    }
    let mut inp = [[0f32; NUM_ENDPOINTS]; NUM_CHANNELS];
    inp[RC][0] = endpoints[RC][i0] as f32; inp[RC][1] = endpoints[RC][i1] as f32;
    inp[GC][0] = endpoints[GC][i0] as f32; inp[GC][1] = endpoints[GC][i1] as f32;
    inp[BC][0] = endpoints[BC][i0] as f32; inp[BC][1] = endpoints[BC][i1] as f32;

    let dw_alpha_threshold = (alpha_threshold as u32) << 24;
    let mut blk = [[0f32; NUM_CHANNELS]; MAX_BLOCK];
    for i in 0..block_size {
        blk[i][RC] = ((block32[i] & 0x00ff_0000) >> 16) as f32;
        blk[i][GC] = ((block32[i] & 0x0000_ff00) >> 8) as f32;
        blk[i][BC] = (block32[i] & 0xff) as f32;
        if use_alpha {
            blk[i][AC] = if (block32[i] & 0xff00_0000) >= dw_alpha_threshold { 1.0 } else { 0.0 };
        }
    }
    clstr_bas(indices, &blk, &inp, block_size, npoints, use_alpha, nred, ngreen, nblue)
}

/// FindAxis：找输入点集的主轴（协方差矩阵特征向量近似）。
#[allow(clippy::too_many_arguments)]
fn find_axis(
    out_blk: &mut [[f32; NUM_CHANNELS]; MAX_BLOCK],
    line_dir: &mut [f32; NUM_CHANNELS],
    block_center: &mut [f32; NUM_CHANNELS],
    small: &mut bool,
    inp_blk: &[[f32; NUM_CHANNELS]; MAX_BLOCK],
    inp_rpt: &[f32],
    ndimensions: usize,
    nnum_colors: usize,
) {
    let mut crrl = [0f32; NUM_CHANNELS];
    let mut rgb2 = [0f32; NUM_CHANNELS];
    for v in line_dir.iter_mut().chain(rgb2.iter_mut()).chain(crrl.iter_mut()).chain(block_center.iter_mut()) {
        *v = 0.0;
    }

    let mut f_num_points = 0.0f32;
    for i in 0..nnum_colors {
        block_center[0] += inp_blk[i][0] * inp_rpt[i];
        block_center[1] += inp_blk[i][1] * inp_rpt[i];
        block_center[2] += inp_blk[i][2] * inp_rpt[i];
        f_num_points += inp_rpt[i];
    }
    block_center[0] /= f_num_points;
    block_center[1] /= f_num_points;
    block_center[2] /= f_num_points;

    for i in 0..nnum_colors {
        out_blk[i][0] = inp_blk[i][0] - block_center[0];
        out_blk[i][1] = inp_blk[i][1] - block_center[1];
        out_blk[i][2] = inp_blk[i][2] - block_center[2];
        for j in 0..ndimensions {
            rgb2[j] += out_blk[i][j] * out_blk[i][j] * inp_rpt[i];
            crrl[j] += out_blk[i][j] * out_blk[i][(j + 1) % 3] * inp_rpt[i];
        }
    }

    let mut i0 = 0usize;
    let mut mx_rgb2 = 0.0f32;
    let mut k = 0usize;
    let f_eps = f_num_points * EPS;
    for j in 0..3 {
        if rgb2[j] >= f_eps { k += 1; } else { rgb2[j] = 0.0; }
        if mx_rgb2 < rgb2[j] {
            mx_rgb2 = rgb2[j];
            i0 = j;
        }
    }

    let f_eps2 = f_num_points * EPS2;
    *small = true;
    for j in 0..3 {
        *small &= rgb2[j] < f_eps2;
    }
    if *small { return; }

    if k == 1 {
        line_dir[i0] = 1.0;
    } else if k == 2 {
        let i1 = if rgb2[(i0 + 1) % 3] > 0.0 { (i0 + 1) % 3 } else { (i0 + 2) % 3 };
        let crl = if i1 == (i0 + 1) % 3 { crrl[i0] } else { crrl[(i0 + 2) % 3] };
        line_dir[i1] = crl / rgb2[i0];
        line_dir[i0] = 1.0;
    } else {
        let mut max_det = 100_000.0f32;
        let mut cs = [0f32; 3];
        for j in 0..ndimensions {
            let det = rgb2[j] * rgb2[(j + 1) % 3] - crrl[j] * crrl[j];
            cs[j] = (crrl[j] / (rgb2[j] * rgb2[(j + 1) % 3]).sqrt()).abs();
            if max_det < det {
                max_det = det;
                i0 = j;
            }
        }
        let mut mtrx1 = [[0f32; 2]; 2];
        let mut vc1 = [0f32; 2];
        let mut vc = [0f32; 2];
        vc1[0] = crrl[(i0 + 2) % 3];
        vc1[1] = crrl[(i0 + 1) % 3];
        mtrx1[0][0] = rgb2[(i0 + 1) % 3];
        mtrx1[1][1] = rgb2[i0];
        mtrx1[1][0] = -crrl[i0];
        mtrx1[0][1] = -crrl[i0];
        vc[0] = mtrx1[0][0] * vc1[0] + mtrx1[0][1] * vc1[1];
        vc[1] = mtrx1[1][0] * vc1[0] + mtrx1[1][1] * vc1[1];
        vc[0] /= max_det;
        vc[1] /= max_det;
        line_dir[i0] = 1.0;
        line_dir[(i0 + 1) % 3] = 1.0;
        line_dir[(i0 + 2) % 3] = vc[0] + vc[1];
        let _ = cs; // C 版算了但没用
    }

    let mut len = line_dir[0] * line_dir[0] + line_dir[1] * line_dir[1] + line_dir[2] * line_dir[2];
    len = len.sqrt();
    for j in 0..3 {
        line_dir[j] = if len > 0.0 { line_dir[j] / len } else { 0.0 };
    }
}

/// 一维端点搜索（标量 `RampSrchW`）。
///
/// 注意：参考库 `Compressonator_MT.lib` 未定义 `USE_SSE`，实际走这条标量路径。
/// 标量版用 `floor((del + step/2) * rstep)` 量化、按颜色顺序累加、超过上限就提前
/// 退出；SSE2 版用银行家舍入 + 4 lane 并行累加，两者在近优块上会选到不同端点。
#[allow(clippy::too_many_arguments)]
fn ramp_srch_w(
    blck: &[f32], blck_err: &[f32], rpt: &[f32],
    maxerror: f32, min_ex: f32, max_ex: f32,
    nmb_clrs: usize, npoints: u8,
) -> f32 {
    let step = (max_ex - min_ex) / ((npoints - 1) as f32);
    let step_h = step * 0.5;
    let rstep = 1.0f32 / step;

    let mut error = 0.0f32;
    for i in 0..nmb_clrs {
        let del = blck[i] - min_ex;
        let v = if del <= 0.0 {
            min_ex
        } else if blck[i] - max_ex >= 0.0 {
            max_ex
        } else {
            cfloor((del + step_h) * rstep) * step + min_ex
        };

        let d = blck[i] - v;
        // 源码：CODECFLOAT err = _Rpt[i] * d + _BlckErr[i]; error += err;
        let e = rpt[i] * (d * d) + blck_err[i];
        error += e;
        if maxerror < error {
            error = maxerror;
            break;
        }
    }
    error
}

/// Refine 的三通道 refinement 核心（红/绿/蓝各调用一次，结构同构）。
///
/// 语义：固定另外两通道，沿当前通道把两个端点各在 ±8 步内穷举，找最小 MSE。
/// 标量版按颜色顺序累加：`mse += min_r(RmpErr[r][k] + d²·w) * Rpt[k]`，
/// 且 `rmp_l = Eq ? 1 : dwNumPoints`（ramp 平坦时只比较第一个点）。
#[allow(clippy::too_many_arguments)]
fn refine_channel_mse(
    channel: usize,
    rmp: &[[f32; MAX_POINTS]; NUM_CHANNELS],
    blk: &[[f32; NUM_CHANNELS]; MAX_BLOCK],
    rpt: &[f32],
    rmp_err: &[[f32; MAX_POINTS]; MAX_BLOCK],
    nmr_clrs: usize,
    npoints: u8,
    weight: f32,
    eq: bool,
) -> f32 {
    let rmp_l = if eq { 1 } else { npoints as usize };
    let mut mse = 0.0f32;
    for k in 0..nmr_clrs {
        let mut min_err = 10_000_000.0f32;
        for r in 0..rmp_l {
            let d = rmp[channel][r] - blk[k][channel];
            let e = rmp_err[k][r] + d * d * weight;
            if e < min_err { min_err = e; }
        }
        mse += min_err * rpt[k];
    }
    mse
}

/// Refine 完整版：依次精化 R、G、B 三通道端点（标量路径）。
///
/// 与 SSE2 版的两处实质差异：
/// 1. mse 按颜色顺序累加（SSE2 把 ramp 点放 lane 再折叠，且折叠漏点）；
/// 2. 标量版尾段**不**重算 ClstrErr，直接返回累加得到的 bestE。
#[allow(clippy::too_many_arguments)]
fn refine(
    out_rmp: &mut [[f32; NUM_ENDPOINTS]; NUM_CHANNELS],
    inp_rmp: &[[f32; NUM_ENDPOINTS]; NUM_CHANNELS],
    blk: &[[f32; NUM_CHANNELS]; MAX_BLOCK],
    rpt: &[f32],
    nmr_clrs: usize,
    npoints: u8,
    nred: u8, ngreen: u8, nblue: u8,
    nrefine_steps: u8,
) -> f32 {
    // 索引按通道常量布局：BC=0, GC=1, RC=2
    let mut fctrs = [0f32; 3];
    fctrs[RC] = (1u32 << (PIX_GRID - nred as i32)) as f32;
    fctrs[GC] = (1u32 << (PIX_GRID - ngreen as i32)) as f32;
    fctrs[BC] = (1u32 << (PIX_GRID - nblue as i32)) as f32;

    let mut inp0 = [[0f32; NUM_ENDPOINTS]; NUM_CHANNELS];
    let mut inp = [[0f32; NUM_ENDPOINTS]; NUM_CHANNELS];
    for k in 0..2 {
        for j in 0..3 {
            let v = inp_rmp[j][k];
            out_rmp[j][k] = v;
            inp[j][k] = v;
            inp0[j][k] = v;
        }
    }

    let mut eq = true;
    let mut wk = [[0f32; NUM_ENDPOINTS]; NUM_CHANNELS];
    mk_wk_rmp_pts(&mut eq, &mut wk, &inp, nred, ngreen, nblue);
    let mut rmp = [[0f32; MAX_POINTS]; NUM_CHANNELS];
    bld_rmp(&mut rmp, &wk, npoints);

    let mut best_e = clstr_err(blk, rpt, &rmp, nmr_clrs, npoints, eq);
    if best_e == 0.0 || nrefine_steps == 0 {
        return best_e;
    }

    let mut rmp_err = [[0f32; MAX_POINTS]; MAX_BLOCK];
    let refine_start = -(nrefine_steps.min(8) as i32);
    let refine_end = nrefine_steps.min(8) as i32;

    // C++ Refine 的固定顺序是 Red -> Green -> Blue。
    // 注意通道常量布局是 BC=0, GC=1, RC=2，不能写 for ch in 0..3。
    // 每轮开始前，RmpErr = 另两个通道的误差和。
    for ch in [RC, GC, BC] {
        // 更新 RmpErr：另两个通道的平方和
        for i in 0..nmr_clrs {
            for r in 0..npoints as usize {
                let (c1, c2) = match ch {
                    RC => (GC, BC),
                    GC => (RC, BC),
                    _  => (RC, GC),
                };
                let d1 = rmp[c1][r] - blk[i][c1];
                let d2 = rmp[c2][r] - blk[i][c2];
                rmp_err[i][r] = d1 * d1 + d2 * d2; // weight = 1.0
            }
        }

        let mut bst_c0 = inp0[ch][0];
        let mut bst_c1 = inp0[ch][1];
        for i in refine_start..=refine_end {
            for j in refine_start..=refine_end {
                inp[ch][0] = cmin(cmax(inp0[ch][0] + i as f32 * fctrs[ch], 0.0), 255.0);
                inp[ch][1] = cmin(cmax(inp0[ch][1] + j as f32 * fctrs[ch], 0.0), 255.0);

                mk_wk_rmp_pts(&mut eq, &mut wk, &inp, nred, ngreen, nblue);
                // 源码：R/G 通道用 BldClrRmp 只更新单通道；B 通道用 BldRmp 全通道。
                // 但每次只改一个通道，其余通道的 ramp 不变，等价。
                bld_clr_rmp(&mut rmp[ch], &wk[ch], npoints);

                let mse = refine_channel_mse(ch, &rmp, blk, rpt, &rmp_err,
                                             nmr_clrs, npoints, 1.0, eq);
                if mse < best_e {
                    bst_c0 = inp[ch][0];
                    bst_c1 = inp[ch][1];
                    best_e = mse;
                }
            }
        }
        inp[ch][0] = bst_c0;
        inp[ch][1] = bst_c1;
        mk_wk_rmp_pts(&mut eq, &mut wk, &inp, nred, ngreen, nblue);
        bld_rmp(&mut rmp, &wk, npoints);
    }

    for j in 0..3 {
        for k in 0..2 {
            out_rmp[j][k] = inp[j][k];
        }
    }
    best_e
}

/// CompressRGBBlockX：3D 颜色块压缩主体（标量路径）。
#[allow(clippy::too_many_arguments)]
fn compress_rgb_block_x(
    out_rmp: &mut [[f32; NUM_ENDPOINTS]; NUM_CHANNELS],
    blk_in: &[[f32; NUM_CHANNELS]; MAX_BLOCK],
    rpt: &[f32],
    uniq_clrs: usize,
    npoints: u8,
    nred: u8, ngreen: u8, nblue: u8,
) {
    let mut blk = [[0f32; NUM_CHANNELS]; MAX_BLOCK];
    for i in 0..uniq_clrs {
        for j in 0..3 {
            blk[i][j] = blk_in[i][j] / 255.0;
        }
    }

    let mut rslt_c = [[0f32; NUM_ENDPOINTS]; NUM_CHANNELS];
    let mut done = false;

    if uniq_clrs <= 2 {
        for j in 0..3 {
            rslt_c[j][0] = blk_in[0][j];
            rslt_c[j][1] = blk_in[uniq_clrs - 1][j];
        }
        done = true;
    }

    let mut blk_sh = [[0f32; NUM_CHANNELS]; MAX_BLOCK];
    let mut line_dir0 = [0f32; NUM_CHANNELS];
    let mut mdl = [0f32; NUM_CHANNELS];

    if !done {
        let mut small = true;
        find_axis(&mut blk_sh, &mut line_dir0, &mut mdl, &mut small,
                  &blk, rpt, 3, uniq_clrs);
        if small {
            for j in 0..3 {
                rslt_c[j][0] = blk_in[0][j];
                rslt_c[j][1] = blk_in[uniq_clrs - 1][j];
            }
            done = true;
        }
    }

    if !done {
        let mut err_g = 10_000_000.0f32;
        let mut prj_bnd = [0f32; NUM_ENDPOINTS];
        let mut pre_mrep = [0f32; BLOCK_SIZE];
        let mut prj0 = [0f32; BLOCK_SIZE];
        let mut prj = [0f32; BLOCK_SIZE];
        let mut prj_err = [0f32; BLOCK_SIZE];
        let mut rmp_indxs = [0f32; BLOCK_SIZE];
        let mut line_dir = [0f32; NUM_CHANNELS];
        for j in 0..3 { line_dir[j] = line_dir0[j]; }

        let mut line_dir_g = [0f32; NUM_CHANNELS];
        let mut pos_g = [0f32; NUM_ENDPOINTS];

        loop {
            prj_bnd[0] = 1000.0;
            prj_bnd[1] = -1000.0;
            for i in 0..BLOCK_SIZE {
                prj0[i] = 0.0; prj[i] = 0.0; prj_err[i] = 0.0; pre_mrep[i] = 0.0;
            }
            for i in 0..uniq_clrs {
                prj0[i] = blk_sh[i][0] * line_dir[0] + blk_sh[i][1] * line_dir[1] + blk_sh[i][2] * line_dir[2];
                prj[i] = prj0[i];
                let e0 = blk_sh[i][0] - line_dir[0] * prj[i];
                let e1 = blk_sh[i][1] - line_dir[1] * prj[i];
                let e2 = blk_sh[i][2] - line_dir[2] * prj[i];
                prj_err[i] = e0 * e0 + e1 * e1 + e2 * e2;
                prj_bnd[0] = cmin(prj_bnd[0], prj[i]);
                prj_bnd[1] = cmax(prj_bnd[1], prj[i]);
            }

            let mut scl = [0f32; NUM_ENDPOINTS];
            scl[0] = prj_bnd[0] - (prj_bnd[1] - prj_bnd[0]) * 0.125;
            scl[1] = prj_bnd[1] + (prj_bnd[1] - prj_bnd[0]) * 0.125;
            let scl2 = (scl[1] - scl[0]) * (scl[1] - scl[0]);
            let over_scl = 1.0 / (scl[1] - scl[0]);
            for i in 0..uniq_clrs {
                prj[i] = (prj[i] - scl[0]) * over_scl;
                pre_mrep[i] = rpt[i] * scl2;
            }
            for k in 0..2 {
                prj_bnd[k] = (prj_bnd[k] - scl[0]) * over_scl;
            }

            let mut err = MAX_ERROR;
            let stp = 0.025f32;
            let ls = if prj_bnd[0] - 2.0 * stp > 0.0 { prj_bnd[0] - 2.0 * stp } else { 0.0 };
            let he = if prj_bnd[1] + 2.0 * stp < 1.0 { prj_bnd[1] + 2.0 * stp } else { 1.0 };

            let mut pos = [0f32; NUM_ENDPOINTS];
            // 注意：lP/hP 是浮点累加，不是 base + k*stp
            let mut lp = ls;
            for _l in 0..8 {
                let mut hp = he;
                for _h in 0..8 {
                    // 源码：err = Err（当前最优），传入后作为提前退出上限
                    let e = ramp_srch_w(&prj, &prj_err, &pre_mrep,
                                        err, lp, hp, uniq_clrs, npoints);
                    if e < err {
                        err = e;
                        pos[0] = lp;
                        pos[1] = hp;
                    }
                    hp -= stp;
                }
                lp += stp;
            }

            for k in 0..2 {
                pos[k] = pos[k] * (scl[1] - scl[0]) + scl[0];
            }

            if err + 0.001 < err_g {
                err_g = err;
                line_dir_g = line_dir;
                pos_g = pos;

                // 索引向量（标量分支写法）
                let step = (pos[1] - pos[0]) / ((npoints - 1) as f32);
                let step_h = step * 0.5;
                let rstep = 1.0 / step;
                let over_blk_tp = 1.0 / ((npoints - 1) as f32);
                let indx_avrg = ((npoints - 1) as f32) / 2.0;
                for i in 0..uniq_clrs {
                    let del = prj0[i] - pos[0];
                    let mut v = if del <= 0.0 {
                        0.0
                    } else if prj0[i] - pos[1] >= 0.0 {
                        (npoints - 1) as f32
                    } else {
                        cfloor((del + step_h) * rstep)
                    };
                    v = (v - indx_avrg) * over_blk_tp;
                    rmp_indxs[i] = v;
                }

                let mut crs = [0f32; 3];
                let mut len = 0.0f32;
                for i in 0..uniq_clrs {
                    let pre_mlt = rmp_indxs[i] * rpt[i];
                    len += rmp_indxs[i] * pre_mlt;
                    for j in 0..3 {
                        crs[j] += blk_sh[i][j] * pre_mlt;
                    }
                }
                line_dir = [0.0; NUM_CHANNELS];
                if len > 0.0 {
                    line_dir[0] = crs[0] / len;
                    line_dir[1] = crs[1] / len;
                    line_dir[2] = crs[2] / len;
                    let len2 = (line_dir[0] * line_dir[0] + line_dir[1] * line_dir[1]
                                + line_dir[2] * line_dir[2]).sqrt();
                    line_dir[0] /= len2;
                    line_dir[1] /= len2;
                    line_dir[2] /= len2;
                }
            } else {
                break;
            }
        }

        for k in 0..2 {
            for j in 0..3 {
                rslt_c[j][k] = (pos_g[k] * line_dir_g[j] + mdl[j]) * 255.0;
            }
        }
    }

    let mut inp_rmp_endpts = [[0f32; NUM_ENDPOINTS]; NUM_CHANNELS];
    mk_rmp_on_grid(&mut inp_rmp_endpts, &rslt_c, 0.0, 255.0, nred, ngreen, nblue);
    // b3DRefinement = false → Refine
    refine(out_rmp, &inp_rmp_endpts, blk_in, rpt, uniq_clrs, npoints,
           nred, ngreen, nblue, 1);
}

/// CompRGBBlock（CMP_DWORD 版）：去重、排序、压缩、生成索引。
#[allow(clippy::too_many_arguments)]
fn comp_rgb_block(
    block32: &[u32],
    endpoints: &mut [[u8; NUM_ENDPOINTS]; 3],
    indices: &mut [u8],
    npoints: u8,
    use_alpha: bool,
    alpha_threshold: u8,
    nred: u8, ngreen: u8, nblue: u8,
) -> f32 {
    let block_size = block32.len();
    let alpha_thr_dw = (alpha_threshold as u32) << 24;

    // 过滤透明像素
    let mut dw_blk = [0u32; MAX_BLOCK];
    let mut colors = 0usize;
    for i in 0..block_size {
        if !use_alpha || (block32[i] & 0xff00_0000) >= alpha_thr_dw {
            dw_blk[colors] = block32[i] | 0xff00_0000;
            colors += 1;
        }
    }

    if colors == 0 {
        // 全透明
        for c in 0..3 { endpoints[c][0] = 0; endpoints[c][1] = 0xff; }
        for i in 0..block_size { indices[i] = 0xff; }
        return 0.0;
    }

    let has_alpha = colors != block_size;
    if has_alpha && use_alpha && (npoints & 1) == 0 {
        return f32::MAX;
    }

    qsort_u32(&mut dw_blk[..colors]);

    // 统计 unique colors 与重复次数
    let mut blk_u = [0u32; MAX_BLOCK];
    let mut rpt = [0f32; MAX_BLOCK];
    let mut uniq = 0usize;
    let mut new_p = dw_blk[0];
    blk_u[0] = new_p;
    rpt[0] = 1.0;
    for i in 1..colors {
        if new_p != dw_blk[i] {
            uniq += 1;
            new_p = dw_blk[i];
            blk_u[uniq] = new_p;
            rpt[uniq] = 1.0;
        } else {
            rpt[uniq] += 1.0;
        }
    }
    uniq += 1;

    let mut blk_in = [[0f32; NUM_CHANNELS]; MAX_BLOCK];
    for i in 0..uniq {
        blk_in[i][RC] = ((blk_u[i] >> 16) & 0xff) as f32;
        blk_in[i][GC] = ((blk_u[i] >> 8) & 0xff) as f32;
        blk_in[i][BC] = (blk_u[i] & 0xff) as f32;
        blk_in[i][AC] = 255.0;
    }

    let mut rslt = [[0f32; NUM_ENDPOINTS]; NUM_CHANNELS];
    compress_rgb_block_x(&mut rslt, &blk_in, &rpt, uniq, npoints, nred, ngreen, nblue);

    // 回到整数端点
    for i in 0..3 {
        for j in 0..2 {
            endpoints[i][j] = rslt[i][j] as u8; // C: (CMP_BYTE)rsltC[i][j] 截断
        }
    }

    clstr(block32, block_size, endpoints, indices, npoints,
          use_alpha, alpha_threshold, nred, ngreen, nblue)
}

/// 压缩单个 4x4 RGBA 块为 BC1（8 字节），复刻 DXT1 Normal 速度（3色/4色选优）。
/// rgba: 16 个 0xAARRGGBB 小端 u32（低字节 B、byte1 G、byte2 R、高字节 A）。
/// 这与 BGRA_8888 内存字节被当作 DWORD 读取后的 Compressonator 内部布局一致。
pub fn compress_bc1_block(rgba: &[u32; 16], use_alpha: bool, alpha_threshold: u8) -> [u8; 8] {
    // Normal 速度：先 3 色，再 4 色，取误差小的
    let mut ep3 = [[0u8; 2]; 3];
    let mut idx3 = [0u8; 16];
    let e3 = comp_rgb_block(rgba, &mut ep3, &mut idx3, 3,
                            use_alpha, alpha_threshold, RG as u8, GG as u8, BG as u8);

    let (ep, idx, method) = if e3 == 0.0 {
        // fError4 = FLT_MAX，取 3 色
        (ep3, idx3, 0usize)
    } else {
        let mut ep4 = [[0u8; 2]; 3];
        let mut idx4 = [0u8; 16];
        let e4 = comp_rgb_block(rgba, &mut ep4, &mut idx4, 4,
                                use_alpha, alpha_threshold, RG as u8, GG as u8, BG as u8);
        if e3 <= e4 { (ep3, idx3, 0usize) } else { (ep4, idx4, 1usize) }
    };

    assemble_bc_block(&ep, &idx, method)
}

/// 把端点/索引组装成 8 字节 BC1 block。
fn assemble_bc_block(ep: &[[u8; 2]; 3], idx: &[u8; 16], method: usize) -> [u8; 8] {
    // 源码：ConstructColour(c >> (8-RG), c >> (8-GG), c >> (8-BG))
    // 绿通道 6 位，红蓝 5 位——漏掉这个移位会得到错误的 565 颜色。
    let sh = |v: u8, bits: i32| (v as u32) >> (8 - bits);
    let c0 = construct_colour(sh(ep[RC][0], RG), sh(ep[GC][0], GG), sh(ep[BC][0], BG));
    let c1 = construct_colour(sh(ep[RC][1], RG), sh(ep[GC][1], GG), sh(ep[BC][1], BG));
    // C++ 源码：
    // if (nMethod == 1 && c0 <= c1 || nMethod == 0 && c0 > c1)
    //     compressedBlock[0] = c1 | (c0 << 16);
    // else
    //     compressedBlock[0] = c0 | (c1 << 16);
    let swap = (method == 1 && c0 <= c1) || (method == 0 && c0 > c1);
    let w0 = if swap { c1 | (c0 << 16) } else { c0 | (c1 << 16) };
    let mut w1 = 0u32;
    for i in 0..16 {
        w1 |= (idx[i] as u32) << (2 * i);
    }
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&w0.to_le_bytes());
    out[4..8].copy_from_slice(&w1.to_le_bytes());
    out
}

// --- BC3 / DXT5 alpha block ---

const GBL_SCH_STEP: f32 = 0.018;
const GBL_SCH_EXT: f32 = 0.1;
const LCL_SCH_STEP: f32 = 0.6;
const SCH_STPS: usize = 3;
const S_MV_F: [f32; 17] = [
    0.0, -1.0, 1.0, -2.0, 2.0, -3.0, 3.0, -4.0, 4.0,
    -5.0, 5.0, -6.0, 6.0, -7.0, 7.0, -8.0, 8.0,
];

fn bld_rmp1(rmp: &mut [f32; MAX_POINTS], inp: &[f32; NUM_ENDPOINTS], npoints: u8) {
    let n = npoints as usize;
    for e in n..MAX_POINTS {
        rmp[e] = 100_000.0;
    }
    rmp[0] = inp[0];
    rmp[1] = inp[1];
    for e in 1..n {
        rmp[e + 1] = (rmp[0] * ((n - 1 - e) as f32) + rmp[1] * (e as f32)) / ((n - 1) as f32);
    }
}

fn get_rmp1(
    ramp_dat: &mut [f32; MAX_POINTS],
    ramp: &mut [f32; NUM_ENDPOINTS],
    npoints: u8,
    fixed_ramp_points: bool,
    int_prec: u8,
    frac_prec: u8,
    fixed_ramp: bool,
) {
    if ramp[0] == ramp[1] {
        return;
    }
    if (!fixed_ramp_points && ramp[0] <= ramp[1]) || (fixed_ramp_points && ramp[0] > ramp[1]) {
        ramp.swap(0, 1);
    }
    ramp_dat[0] = ramp[0];
    ramp_dat[1] = ramp[1];

    let int_fctr = (1u32 << int_prec) as f32;
    let frac_fctr = (1u32 << frac_prec) as f32;
    let scaled = [ramp[0] * frac_fctr, ramp[1] * frac_fctr];
    bld_rmp1(ramp_dat, &scaled, npoints);
    if fixed_ramp_points {
        ramp_dat[npoints as usize] = 0.0;
        ramp_dat[npoints as usize + 1] = frac_fctr * int_fctr - 1.0;
    }
    if fixed_ramp {
        for i in 0..npoints as usize {
            ramp_dat[i] = (ramp_dat[i] + 0.5).floor() / frac_fctr;
        }
    }
}

fn clstr1(
    indices: &mut [u8],
    block: &[f32],
    endpoints: &mut [f32; NUM_ENDPOINTS],
    npoints: u8,
    fixed_ramp_points: bool,
) -> f32 {
    for x in indices.iter_mut() {
        *x = 0;
    }
    if endpoints[0] == endpoints[1] {
        return 0.0;
    }

    // C++ 把端点数组按引用传给 GetRmp1，交换会写回调用方。
    let mut alpha = [0f32; MAX_POINTS];
    get_rmp1(&mut alpha, endpoints, npoints, fixed_ramp_points, 8, 0, true);

    let n = if fixed_ramp_points { npoints as usize + 2 } else { npoints as usize };
    let over_int_fctr = 1.0 / 255.0;
    for i in 0..n {
        alpha[i] *= over_int_fctr;
    }

    let mut err_total = 0.0f32;
    for i in 0..block.len() {
        let mut shortest = 10_000_000.0f32;
        let mut best = 0u8;
        let cur = block[i];
        for j in 0..n {
            let d = cur - alpha[j];
            let d = d * d;
            if d < shortest {
                shortest = d;
                best = j as u8;
            }
        }
        indices[i] = best;
        err_total += shortest;
    }
    err_total
}

/// RmpSrch1SSE2 的标量等价实现：err = sum(rpt * (blk - snapped)^2)。
/// 一维 alpha 端点搜索（标量 `RmpSrch1`）。
fn rmp_srch1(
    blk: &[f32],
    rpt: &[f32],
    count: usize,
    max_error: f32,
    min_ex: f32,
    max_ex: f32,
    npoints: u8,
) -> f32 {
    let step = (max_ex - min_ex) / ((npoints - 1) as f32);
    let step_h = step * 0.5;
    let rstep = 1.0 / step;

    let mut error = 0.0f32;
    for i in 0..count {
        let del = blk[i] - min_ex;
        let v = if del <= 0.0 {
            min_ex
        } else if blk[i] - max_ex >= 0.0 {
            max_ex
        } else {
            cfloor((del + step_h) * rstep) * step + min_ex
        };

        let d = blk[i] - v;
        error += d * d * rpt[i];
        if max_error < error {
            error = max_error;
            break;
        }
    }
    error
}

fn refine1(
    uniq: &[f32],
    rpt: &[f32],
    count: usize,
    min_ex: &mut f32,
    max_ex: &mut f32,
    m_step: f32,
    min_bnd: f32,
    max_bnd: f32,
    npoints: u8,
) -> f32 {
    let mut maxerror = MAX_ERROR;
    let mut lo = *min_ex;
    let mut hi = *max_ex;
    loop {
        let mut bestmode: i32 = -1;
        let mut cr_min0 = lo;
        let mut cr_max0 = hi;
        for mode in 0..SCH_STPS * SCH_STPS {
            let mut cr_min = lo + m_step * S_MV_F[mode / SCH_STPS];
            let mut cr_max = hi + m_step * S_MV_F[mode % SCH_STPS];
            cr_min = cr_min.max(min_bnd);
            cr_max = cr_max.min(max_bnd);
            let err = rmp_srch1(uniq, rpt, count, maxerror, cr_min, cr_max, npoints);
            if err < maxerror {
                maxerror = err;
                bestmode = mode as i32;
                cr_min0 = cr_min;
                cr_max0 = cr_max;
            }
        }
        if bestmode == -1 {
            break;
        }
        lo = cr_min0;
        hi = cr_max0;
    }
    *min_ex = lo;
    *max_ex = hi;
    maxerror
}

/// CompBlock1 + CompBlock1X：求一维 alpha ramp 的两个端点与索引，返回簇误差。
fn comp_block1(block01: &[f32; 16], npoints: u8, fixed_ramp_points: bool) -> ([u8; 2], [u8; 16], f32) {
    let int_fctr = 256.0f32;
    let mut fblk = [0f32; MAX_BLOCK];
    fblk[..16].copy_from_slice(block01);
    qsort_f32(&mut fblk[..16]);

    let mut uniq = [0f32; MAX_BLOCK];
    let mut rpt = [0f32; MAX_BLOCK];
    let mut uniq_n = 0usize;
    let mut new_p = -2.0f32;
    let mut requires_calculation = true;
    let mut endpoints = [0f32; 2];

    if fixed_ramp_points {
        let mut n0s = 0i32;
        let mut n1s = 0i32;
        for i in 0..16 {
            if new_p != fblk[i] {
                new_p = fblk[i];
                if new_p <= 1.5 / 255.0 {
                    n0s += 1;
                } else if new_p >= 253.5 / 255.0 {
                    n1s += 1;
                } else {
                    uniq[uniq_n] = fblk[i];
                    rpt[uniq_n] = 1.0;
                    uniq_n += 1;
                }
            } else if uniq_n > 0 && uniq[uniq_n - 1] == new_p {
                rpt[uniq_n - 1] += 1.0;
            }
        }
        let _ = (n0s, n1s);
        if uniq_n <= 2 {
            if uniq_n == 2 {
                endpoints[0] = (uniq[0] * (int_fctr - 1.0) + 0.5).floor();
                endpoints[1] = (uniq[1] * (int_fctr - 1.0) + 0.5).floor();
            } else if uniq_n == 1 {
                endpoints[0] = (uniq[0] * (int_fctr - 1.0) + 0.5).floor();
                endpoints[1] = endpoints[0] + 1.0;
            } else {
                endpoints[0] = 128.0;
                endpoints[1] = 129.0;
            }
            requires_calculation = false;
        }
    } else {
        for i in 0..16 {
            if new_p != fblk[i] {
                new_p = fblk[i];
                uniq[uniq_n] = fblk[i];
                rpt[uniq_n] = 1.0;
                uniq_n += 1;
            } else {
                rpt[uniq_n - 1] += 1.0;
            }
        }
        if uniq_n <= 2 {
            endpoints[0] = (uniq[0] * (int_fctr - 1.0) + 0.5).floor();
            endpoints[1] = if uniq_n == 1 {
                endpoints[0] + 1.0
            } else {
                (uniq[1] * (int_fctr - 1.0) + 0.5).floor()
            };
            requires_calculation = false;
        }
    }

    if requires_calculation {
        let min_ex0 = uniq[0];
        let max_ex0 = uniq[uniq_n - 1];
        let mut min_r = min_ex0;
        let mut max_r = max_ex0;
        let cntr = (min_r + max_r) / 2.0;
        let mut gbl_err = MAX_ERROR;
        let mut gbl_l = 0.0f32;
        let mut gbl_r = 0.0f32;

        // _INT_GRID = fixed_ramp && frac_prec==0，这里恒为 true。
        let wants_search = !(max_ex0 - min_ex0 <= 48.0 / int_fctr);
        if wants_search {
            let gbl_llb = if 0.0 > min_r - GBL_SCH_EXT { 0.0 } else { min_r - GBL_SCH_EXT };
            let gbl_rrb = if 1.0 < max_r + GBL_SCH_EXT { 1.0 } else { max_r + GBL_SCH_EXT };
            let gbl_lrb = if cntr < min_r + GBL_SCH_EXT { cntr } else { min_r + GBL_SCH_EXT };
            let gbl_rlb = if cntr > max_r - GBL_SCH_EXT { cntr } else { max_r - GBL_SCH_EXT };

            let mut step_l = gbl_llb;
            while step_l < gbl_lrb {
                let mut step_r = gbl_rrb;
                while gbl_rlb <= step_r {
                    let err = rmp_srch1(&uniq, &rpt, uniq_n, gbl_err,
                                        step_l, step_r, npoints);
                    if err < gbl_err {
                        gbl_err = err;
                        gbl_l = step_l;
                        gbl_r = step_r;
                    }
                    step_r -= GBL_SCH_STEP;
                }
                step_l += GBL_SCH_STEP;
            }
            min_r = gbl_l;
            max_r = gbl_r;
        }

        let m_step = LCL_SCH_STEP / int_fctr;
        let _ = refine1(&uniq, &rpt, uniq_n, &mut min_r, &mut max_r,
                        m_step, 0.0, 1.0, npoints);

        let mut max_ex = max_r * (int_fctr - 1.0);
        let mut min_ex = min_r * (int_fctr - 1.0);
        // _INT_GRID 分支跳过 collapse 重算。
        endpoints[1] = (max_ex + 0.5).floor();
        endpoints[0] = (min_ex + 0.5).floor();
        let _ = &mut max_ex;
        let _ = &mut min_ex;
    }

    if endpoints[0] == endpoints[1] {
        if endpoints[1] < 255.0 {
            endpoints[1] += 1.0;
        } else {
            endpoints[1] -= 1.0;
        }
    }

    let mut indices = [0u8; 16];
    let err = clstr1(&mut indices, block01, &mut endpoints, npoints, fixed_ramp_points);

    // C 的 (BYTE)float 是先截断成整数再取低 8 位；Rust 的 f32 as u8 会饱和。
    // 例如 256.0f 在 C 里变 0，在 Rust 里会变 255。
    let endpoints_u8 = [(endpoints[0] as i32) as u8, (endpoints[1] as i32) as u8];
    (endpoints_u8, indices, err)
}

fn encode_alpha_block(endpoints: [u8; 2], indices: &[u8; 16]) -> [u8; 8] {
    let mut w0 = endpoints[0] as u32 | ((endpoints[1] as u32) << 8);
    let mut w1 = 0u32;
    for i in 0..16 {
        if i < 5 {
            w0 |= ((indices[i] as u32) & 0x7) << (16 + i * 3);
        } else if i > 5 {
            w1 |= ((indices[i] as u32) & 0x7) << (2 + (i - 6) * 3);
        } else {
            w0 |= ((indices[i] as u32) & 0x1) << 31;
            w1 |= ((indices[i] as u32) & 0x6) >> 1;
        }
    }
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&w0.to_le_bytes());
    out[4..8].copy_from_slice(&w1.to_le_bytes());
    out
}

fn compress_alpha_block(alpha: &[u8; 16]) -> [u8; 8] {
    let mut block01 = [0f32; 16];
    for i in 0..16 {
        block01[i] = alpha[i] as f32 / 255.0;
    }
    let (ep8, idx8, err8) = comp_block1(&block01, 8, false);
    let (ep6, idx6, err6) = if err8 == 0.0 {
        ([0u8; 2], [0u8; 16], f32::MAX)
    } else {
        comp_block1(&block01, 6, true)
    };
    if err8 <= err6 {
        encode_alpha_block(ep8, &idx8)
    } else {
        encode_alpha_block(ep6, &idx6)
    }
}

/// BC3 颜色块使用非 DXT1 的 4 端点路径，端点交换条件与 BC1 的 3 色分支相反。
fn assemble_bc3_color_block(ep: &[[u8; 2]; 3], idx: &[u8; 16]) -> [u8; 8] {
    let sh = |v: u8, bits: i32| (v as u32) >> (8 - bits);
    let c0 = construct_colour(sh(ep[RC][0], RG), sh(ep[GC][0], GG), sh(ep[BC][0], BG));
    let c1 = construct_colour(sh(ep[RC][1], RG), sh(ep[GC][1], GG), sh(ep[BC][1], BG));
    let w0 = if c0 <= c1 { c1 | (c0 << 16) } else { c0 | (c1 << 16) };
    let mut w1 = 0u32;
    for i in 0..16 {
        w1 |= (idx[i] as u32) << (2 * i);
    }
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&w0.to_le_bytes());
    out[4..8].copy_from_slice(&w1.to_le_bytes());
    out
}

/// 压缩单个 4x4 块为 BC3/DXT5（16 字节：8 字节 alpha + 8 字节颜色）。
pub fn compress_bc3_block(rgba: &[u32; 16]) -> [u8; 16] {
    let mut alpha = [0u8; 16];
    for i in 0..16 {
        alpha[i] = ((rgba[i] >> 24) & 0xff) as u8;
    }
    let alpha_block = compress_alpha_block(&alpha);

    let mut ep = [[0u8; 2]; 3];
    let mut idx = [0u8; 16];
    comp_rgb_block(rgba, &mut ep, &mut idx, 4, false, 0,
                   RG as u8, GG as u8, BG as u8);
    let color_block = assemble_bc3_color_block(&ep, &idx);

    let mut out = [0u8; 16];
    out[0..8].copy_from_slice(&alpha_block);
    out[8..16].copy_from_slice(&color_block);
    out
}

/// 解码一个 BC3 块成 16 个 `0xAA_RR_GG_BB` 像素。
///
/// VTFLib 在「主格式 DXT5、缩略图 DXT1」时不是拿原始 RGBA 生成缩略图，而是把
/// 已压好的 DXT5 mip 解回 RGBA 再压一遍，所以这一步也得和 Compressonator 的
/// 解码器逐位一致：565 展开用高位复制，三分之二插值带 +1 取整，alpha ramp
/// 用 +3 / +2 取整。
pub fn decompress_bc3_block(block: &[u8; 16]) -> [u32; 16] {
    let a0 = block[0] as u32;
    let a1 = block[1] as u32;
    let mut alpha = [0u8; 8];
    alpha[0] = a0 as u8;
    alpha[1] = a1 as u8;
    if a0 > a1 {
        alpha[2] = ((6 * a0 + a1 + 3) / 7) as u8;
        alpha[3] = ((5 * a0 + 2 * a1 + 3) / 7) as u8;
        alpha[4] = ((4 * a0 + 3 * a1 + 3) / 7) as u8;
        alpha[5] = ((3 * a0 + 4 * a1 + 3) / 7) as u8;
        alpha[6] = ((2 * a0 + 5 * a1 + 3) / 7) as u8;
        alpha[7] = ((a0 + 6 * a1 + 3) / 7) as u8;
    } else {
        alpha[2] = ((4 * a0 + a1 + 2) / 5) as u8;
        alpha[3] = ((3 * a0 + 2 * a1 + 2) / 5) as u8;
        alpha[4] = ((2 * a0 + 3 * a1 + 2) / 5) as u8;
        alpha[5] = ((a0 + 4 * a1 + 2) / 5) as u8;
        alpha[6] = 0;
        alpha[7] = 255;
    }

    // 48 位 alpha 索引码流（连续 3 位一组）
    let mut abits = 0u64;
    for (i, b) in block[2..8].iter().enumerate() {
        abits |= (*b as u64) << (8 * i);
    }

    let c0 = u16::from_le_bytes([block[8], block[9]]);
    let c1 = u16::from_le_bytes([block[10], block[11]]);
    let idx = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);

    let expand = |c: u16| -> [u32; 3] {
        let mut r = ((c & 0xf800) >> 8) as u32;
        let mut g = ((c & 0x07e0) >> 3) as u32;
        let mut b = ((c & 0x001f) << 3) as u32;
        r += r >> 5;
        g += g >> 6;
        b += b >> 5;
        [r, g, b]
    };
    let p0 = expand(c0);
    let p1 = expand(c1);
    // 注意：Compressonator 的新版源码这里写 `(2*a+b+1)/3`，但参考库实测是不带 +1 的
    // 整数截断；用 512x512 DXT5 mip0 全量验证，带 +1 会有约 15 万字节偏差。
    let p2 = [
        (2 * p0[0] + p1[0]) / 3,
        (2 * p0[1] + p1[1]) / 3,
        (2 * p0[2] + p1[2]) / 3,
    ];
    let p3 = [
        (2 * p1[0] + p0[0]) / 3,
        (2 * p1[1] + p0[1]) / 3,
        (2 * p1[2] + p0[2]) / 3,
    ];
    let pal = [p0, p1, p2, p3];

    let mut out = [0u32; 16];
    for i in 0..16 {
        let c = pal[((idx >> (2 * i)) & 3) as usize];
        let a = alpha[((abits >> (3 * i)) & 7) as usize] as u32;
        out[i] = (a << 24) | (c[0] << 16) | (c[1] << 8) | c[2];
    }
    out
}

/// 解码一个 BC1 块成 16 个 `0xAA_RR_GG_BB` 像素。
///
/// 对应 Compressonator 的 `DecompressRGBBlock(..., bDXT1=true)`：`c0 <= c1` 时
/// 走 3 色 + 透明分支，索引 3 解出来是全透明黑。
pub fn decompress_bc1_block(block: &[u8; 8]) -> [u32; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let idx = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);

    let expand = |c: u16| -> [u32; 3] {
        let mut r = ((c & 0xf800) >> 8) as u32;
        let mut g = ((c & 0x07e0) >> 3) as u32;
        let mut b = ((c & 0x001f) << 3) as u32;
        r += r >> 5;
        g += g >> 6;
        b += b >> 5;
        [r, g, b]
    };
    let p0 = expand(c0);
    let p1 = expand(c1);
    let mut out = [0u32; 16];
    if c0 > c1 {
        // 同上：插值不带 +1
        let p2 = [
            (2 * p0[0] + p1[0]) / 3,
            (2 * p0[1] + p1[1]) / 3,
            (2 * p0[2] + p1[2]) / 3,
        ];
        let p3 = [
            (2 * p1[0] + p0[0]) / 3,
            (2 * p1[1] + p0[1]) / 3,
            (2 * p1[2] + p0[2]) / 3,
        ];
        let pal = [p0, p1, p2, p3];
        for i in 0..16 {
            let c = pal[((idx >> (2 * i)) & 3) as usize];
            out[i] = (0xff << 24) | (c[0] << 16) | (c[1] << 8) | c[2];
        }
    } else {
        let p2 = [
            (p0[0] + p1[0]) / 2,
            (p0[1] + p1[1]) / 2,
            (p0[2] + p1[2]) / 2,
        ];
        for i in 0..16 {
            out[i] = match (idx >> (2 * i)) & 3 {
                0 => (0xff << 24) | (p0[0] << 16) | (p0[1] << 8) | p0[2],
                1 => (0xff << 24) | (p1[0] << 16) | (p1[1] << 8) | p1[2],
                2 => (0xff << 24) | (p2[0] << 16) | (p2[1] << 8) | p2[2],
                _ => 0,
            };
        }
    }
    out
}

/// 简单确定性类型，模块内测试用。
#[cfg(test)]
mod tests {
    use super::*;

    /// 临时：单块调试，对照 block_probe.exe。
    #[test]
    fn debug_single_block() {
        let px: [u32; 16] = [
            0x8c000400, 0x8d07048c, 0x8e0e0418, 0x8f1504a4, 0x8d000f00, 0x8e070f8d,
            0x8f0e0f1a, 0x90150fa7, 0x8e001a00, 0x8f071a8e, 0x900e1a1c, 0x91151aaa,
            0x8f002500, 0x9007258f, 0x910e251e, 0x921525ad,
        ];
        let got = compress_bc1_block(&px, false, 0);
        println!("rust bc1: {:02x?}", got);
        let mut ep = [[0u8; 2]; 3];
        let mut idx = [0u8; 16];
        let e3 = comp_rgb_block(&px, &mut ep, &mut idx, 3, false, 0,
                                RG as u8, GG as u8, BG as u8);
        println!("npoints=3 err={} ep={:?} idx={:?}", e3, ep, idx);
        let mut ep4 = [[0u8; 2]; 3];
        let mut idx4 = [0u8; 16];
        let e4 = comp_rgb_block(&px, &mut ep4, &mut idx4, 4, false, 0,
                                RG as u8, GG as u8, BG as u8);
        println!("npoints=4 err={} ep={:?} idx={:?}", e4, ep4, idx4);
    }

    /// 与 VTFLib 自带 Compressonator_MT.lib 的黄金数据逐块对照。
    /// 数据由 report/vtf-test/ref_cmp/harness.cpp 生成。
    #[test]
    fn bc1_matches_golden_lib() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../report/vtf-test/ref_cmp/golden_g");
        let src = std::fs::read(base.with_extension("").with_file_name("golden_g_src.bin"))
            .expect("golden src bin");
        let gold = std::fs::read(base.with_file_name("golden_g_bc1.bin"))
            .expect("golden bc1 bin");
        assert_eq!(src.len(), 8 * 8 * 16 * 4);
        assert_eq!(gold.len(), 8 * 8 * 8);

        let mut mismatches = 0usize;
        let mut mismatch_indices = Vec::new();
        let mut first: Option<(usize, [u8; 8], [u8; 8])> = None;
        for by in 0..8 {
            for bx in 0..8 {
                let block_idx = by * 8 + bx;
                let mut pixels = [0u32; 16];
                for y in 0..4 {
                    for x in 0..4 {
                        // harness 用 bx*4+x 的像素坐标，逐行 RGBA。
                        // CMP_ConvertTexture 会先把 RGBA_8888 swizzle 成 BGRA_8888，
                        // codec 按 DWORD 读到的就是 0xAARRGGBB。
                        let px = bx * 4 + x;
                        let py = by * 4 + y;
                        let o = (py * 32 + px) * 4;
                        let r = src[o] as u32;
                        let g = src[o + 1] as u32;
                        let b = src[o + 2] as u32;
                        let a = src[o + 3] as u32;
                        pixels[y * 4 + x] = (a << 24) | (r << 16) | (g << 8) | b;
                    }
                }
                let ours = compress_bc1_block(&pixels, false, 0);
                let g0 = block_idx * 8;
                let mut expected = [0u8; 8];
                expected.copy_from_slice(&gold[g0..g0 + 8]);
                if ours != expected {
                    mismatches += 1;
                    mismatch_indices.push(block_idx);
                    if first.is_none() { first = Some((block_idx, ours, expected)); }
                }
            }
        }
        if let Some((idx, ours, exp)) = first {
            println!("first mismatch block {idx}: ours={:02x?} expected={:02x?}", ours, exp);
        }
        println!("BC1 golden: {} / 64 blocks mismatch", mismatches);
        println!("mismatch blocks: {:?}", mismatch_indices);
        assert_eq!(mismatches, 0, "BC1 output differs from Compressonator lib");
    }

    /// DXT1 one-bit alpha：VTFLib 只设置 bDXT1UseAlpha，nAlphaThreshold 保持 0。
    #[test]
    fn bc1_one_bit_alpha_matches_golden_lib() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../report/vtf-test/ref_cmp/golden_g");
        let src = std::fs::read(base.with_file_name("golden_g_src.bin"))
            .expect("golden src bin");
        let gold = std::fs::read(base.with_file_name("golden_g_bc1a.bin"))
            .expect("golden bc1a bin");
        assert_eq!(src.len(), 8 * 8 * 16 * 4);
        assert_eq!(gold.len(), 8 * 8 * 8);

        let mut mismatches = 0usize;
        let mut first: Option<(usize, [u8; 8], [u8; 8])> = None;
        for by in 0..8 {
            for bx in 0..8 {
                let block_idx = by * 8 + bx;
                let mut pixels = [0u32; 16];
                for y in 0..4 {
                    for x in 0..4 {
                        let px = bx * 4 + x;
                        let py = by * 4 + y;
                        let o = (py * 32 + px) * 4;
                        let r = src[o] as u32;
                        let g = src[o + 1] as u32;
                        let b = src[o + 2] as u32;
                        let a = src[o + 3] as u32;
                        pixels[y * 4 + x] = (a << 24) | (r << 16) | (g << 8) | b;
                    }
                }
                let ours = compress_bc1_block(&pixels, true, 0);
                let g0 = block_idx * 8;
                let mut expected = [0u8; 8];
                expected.copy_from_slice(&gold[g0..g0 + 8]);
                if ours != expected {
                    mismatches += 1;
                    if first.is_none() {
                        first = Some((block_idx, ours, expected));
                    }
                }
            }
        }
        if let Some((idx, ours, exp)) = first {
            println!("first BC1A mismatch block {idx}: ours={:02x?} expected={:02x?}", ours, exp);
        }
        println!("BC1A golden: {} / 64 blocks mismatch", mismatches);
        assert_eq!(mismatches, 0, "BC1A output differs from Compressonator lib");
    }

    /// 与 VTFLib 自带 Compressonator_MT.lib 的 BC3 黄金数据逐块对照。
    #[test]
    fn bc3_matches_golden_lib() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../report/vtf-test/ref_cmp/golden_g");
        let src = std::fs::read(base.with_file_name("golden_g_src.bin"))
            .expect("golden src bin");
        let gold = std::fs::read(base.with_file_name("golden_g_bc3.bin"))
            .expect("golden bc3 bin");
        assert_eq!(src.len(), 8 * 8 * 16 * 4);
        assert_eq!(gold.len(), 8 * 8 * 16);

        let mut mismatches = 0usize;
        let mut mismatch_indices = Vec::new();
        let mut first: Option<(usize, [u8; 16], [u8; 16])> = None;
        for by in 0..8 {
            for bx in 0..8 {
                let block_idx = by * 8 + bx;
                let mut pixels = [0u32; 16];
                for y in 0..4 {
                    for x in 0..4 {
                        let px = bx * 4 + x;
                        let py = by * 4 + y;
                        let o = (py * 32 + px) * 4;
                        let r = src[o] as u32;
                        let g = src[o + 1] as u32;
                        let b = src[o + 2] as u32;
                        let a = src[o + 3] as u32;
                        pixels[y * 4 + x] = (a << 24) | (r << 16) | (g << 8) | b;
                    }
                }
                let ours = compress_bc3_block(&pixels);
                let g0 = block_idx * 16;
                let mut expected = [0u8; 16];
                expected.copy_from_slice(&gold[g0..g0 + 16]);
                if ours != expected {
                    mismatches += 1;
                    mismatch_indices.push(block_idx);
                    if first.is_none() {
                        first = Some((block_idx, ours, expected));
                    }
                }
            }
        }
        if let Some((idx, ours, exp)) = first {
            println!("first BC3 mismatch block {idx}: ours={:02x?} expected={:02x?}", ours, exp);
        }
        println!("BC3 golden: {} / 64 blocks mismatch", mismatches);
        println!("BC3 mismatch blocks: {:?}", mismatch_indices);
        assert_eq!(mismatches, 0, "BC3 output differs from Compressonator lib");
    }

    #[test]
    fn cvtps_matches_bankers_rounding() {
        // _mm_cvtps_epi32 在默认 MXCSR 下是银行家舍入
        assert_eq!(cvtps_epi32(0.5), 0);
        assert_eq!(cvtps_epi32(1.5), 2);
        assert_eq!(cvtps_epi32(2.5), 2);
        assert_eq!(cvtps_epi32(3.5), 4);
        assert_eq!(cvtps_epi32(-0.5), 0);
        assert_eq!(cvtps_epi32(-1.5), -2);
        assert_eq!(cvtps_epi32(2.49), 2);
        assert_eq!(cvtps_epi32(2.51), 3);
    }
}
