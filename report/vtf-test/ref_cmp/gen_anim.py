"""生成多帧（动图）用例的源图与 VTFLib 参考产物。

用法（在 ref_cmp 目录下）：
    python gen_anim.py

做的事：
  1. 以现有单帧 src_<w>x<h>.bin 为第 0 帧，派生第 1..N-1 帧，
     写出 src_<w>x<h>_f<N>.bin / src_<w>x<h>_fa<N>.bin（N 帧按序拼接）。
  2. 调 vtf_reference.exe 生成 m_...vtf。
  3. 把最终用例清单写进 cases.txt：单帧 5 列，其余 6 列（帧数），
     需要额外标记时再加第 7 列，逗号分隔：
         a     每帧 alpha 形状不同（源图用 _fa 后缀）
         s3    StartFrame = 3（VTFLib 会把它钳到 frames-1 以内）

派生帧的变换是确定性的（横向环绕平移 + 通道偏移 + 块棋盘 alpha），不做随机：
参考产物要能反复重生成，否则夹具本身就成了不确定源。
"""

import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
CASES = os.path.join(HERE, "cases.txt")
REF = os.path.join(HERE, "vtf_reference.exe")

FORMATS = ["rgba8888", "bgr888", "bgra8888", "dxt1", "dxt5", "dxt1a"]


def frame_variant(base, w, h, k):
    """第 k 帧：整幅横向环绕平移 k*(w//8) 像素，R/B 加偏移。

    alpha 原样保留：这一路专门验证「颜色逐帧变、alpha 不变」的常见动图。
    """
    shift = k * max(1, w // 8)
    out = bytearray(len(base))
    for y in range(h):
        row = y * w * 4
        for x in range(w):
            sx = (x + shift) % w
            o = row + x * 4
            s = row + sx * 4
            out[o + 0] = (base[s + 0] + 29 * k) & 0xFF
            out[o + 1] = base[s + 1]
            out[o + 2] = (base[s + 2] + 17 * k) & 0xFF
            out[o + 3] = base[s + 3]
    return bytes(out)


def alpha_variant(base, w, h, k):
    """第 k 帧：颜色同 frame_variant，再把 alpha 换成按帧移位的 4x4 块棋盘。

    块内 alpha 恒定（全 0 或全 255），所以 DXT5 的 8 档插值能精确表示，
    可以和无损格式一样做逐像素对照，不需要开容差。每帧棋盘相位不同，
    帧间 alpha 一定不同——这正是原来那批夹具缺的维度。
    """
    out = bytearray(frame_variant(base, w, h, k))
    for y in range(h):
        row = y * w * 4
        by = y // 4
        for x in range(w):
            on = ((x // 4) + by + k) % 2 == 0
            out[row + x * 4 + 3] = 255 if on else 0
    return bytes(out)


def make_base(w, h):
    """给非 2 的幂尺寸造基础图：确定性渐变 + 4x4 块棋盘色。

    现有尺寸一律复用 src_<w>x<h>.bin，不能用这个覆盖，否则旧夹具全变。
    """
    buf = bytearray(w * h * 4)
    for y in range(h):
        for x in range(w):
            o = (y * w + x) * 4
            blk = (x // 4 + y // 4) & 1
            buf[o + 0] = x * 255 // max(1, w - 1)
            buf[o + 1] = y * 255 // max(1, h - 1)
            buf[o + 2] = 40 if blk else 210
            buf[o + 3] = 255
    return bytes(buf)


def build_src(w, h, frames, alpha_var=False):
    suffix = ("_fa%d" if alpha_var else "_f%d") % frames
    path = os.path.join(HERE, "src_%dx%d%s.bin" % (w, h, suffix))
    if os.path.exists(path):
        return path
    base_path = os.path.join(HERE, "src_%dx%d.bin" % (w, h))
    if os.path.exists(base_path):
        base = open(base_path, "rb").read()
    else:
        base = make_base(w, h)
        open(base_path, "wb").write(base)
        print("base %s" % os.path.basename(base_path))
    assert len(base) == w * h * 4, (w, h, len(base))
    derive = alpha_variant if alpha_var else frame_variant
    buf = bytearray(base)
    for k in range(1, frames):
        buf += derive(base, w, h, k)
    if alpha_var:
        # 第 0 帧也套上 k=0 的棋盘，保证「每帧 alpha 都不同」
        buf[0 : w * h * 4] = alpha_variant(base, w, h, 0)
    open(path, "wb").write(buf)
    print("src %s (%d frames)" % (os.path.basename(path), frames))
    return path


def out_name(fmt, mips, minor, w, h, frames, extra):
    name = "m_%s_%d_%d_%dx%d" % (fmt, mips, minor, w, h)
    if frames > 1:
        name += ("_fa%d" if "a" in extra else "_f%d") % frames
    for tag in extra:
        if tag.startswith("s"):
            name += "_" + tag
    return name + ".vtf"


def cases():
    """返回 (fmt, mips, minor, w, h, frames, extra_tags)。"""
    out = []
    # 主矩阵：小尺寸 × 全部格式 × 帧数 2/4 × mip 开关
    for w, h in [(32, 32), (64, 16), (16, 64)]:
        minors = [2, 3, 4] if (w, h) == (32, 32) else [4]
        for fmt in FORMATS:
            for frames in (2, 4):
                for mips in (0, 1):
                    for minor in minors:
                        out.append((fmt, mips, minor, w, h, frames, []))
    # 零散补充：帧数 3/5/8、更大尺寸、极小尺寸
    extra = [
        ("dxt1", 1, 4, 64, 64, 3),
        ("dxt5", 1, 4, 64, 64, 3),
        ("rgba8888", 1, 4, 64, 64, 3),
        ("dxt1", 1, 4, 128, 128, 8),
        ("dxt5", 1, 4, 128, 128, 8),
        ("dxt5", 0, 3, 256, 256, 2),
        ("dxt1", 1, 2, 512, 512, 2),
        ("dxt5", 1, 4, 8, 8, 5),
        ("rgba8888", 1, 4, 8, 8, 5),
        ("dxt1", 0, 2, 4, 4, 2),
    ]
    out += [(f, m, v, w, h, n, []) for f, m, v, w, h, n in extra]

    # A. 每帧 alpha 不同（块棋盘遮罩，帧间相位偏移）
    for fmt in ["rgba8888", "bgra8888", "dxt5", "dxt1a"]:
        for frames in (2, 3, 4):
            for mips in (0, 1):
                out.append((fmt, mips, 4, 32, 32, frames, ["a"]))
    out += [
        ("dxt5", 1, 4, 64, 64, 8, ["a"]),
        ("rgba8888", 1, 3, 16, 16, 5, ["a"]),
        ("bgra8888", 0, 2, 64, 16, 2, ["a"]),
        ("dxt1a", 1, 4, 128, 128, 4, ["a"]),
    ]

    # B. 帧数 > 8
    for w, h in [(8, 8), (16, 16), (32, 32)]:
        for frames in (16, 32):
            for fmt in ["dxt1", "dxt5", "rgba8888"]:
                for mips in (0, 1):
                    out.append((fmt, mips, 4, w, h, frames, []))
    out += [
        ("dxt5", 1, 4, 64, 64, 12, []),
        ("dxt1", 0, 2, 64, 64, 24, []),
    ]

    # C. 非 2 的幂：这里**不放**，因为 VTFLib 的 Create 硬性要求 2 的幂
    #    （CheckImageDimensions 直接拒绝 68/100/1020），造不出参考产物。
    #    那条路只能单向验证：我方生成 → vtf_decode.exe 读回，见 spray.rs 的
    #    non_pot_animated_* 测试。

    # D. StartFrame != 0（VTFLib 把 >= frames 的值钳到 frames-1）
    for fmt in ["rgba8888", "dxt1", "dxt5"]:
        for mips in (0, 1):
            out.append((fmt, mips, 4, 32, 32, 4, ["s2"]))
    out += [
        ("dxt5", 1, 4, 64, 64, 5, ["s3"]),
        ("dxt1", 1, 2, 64, 16, 4, ["s1"]),
        ("rgba8888", 0, 4, 16, 16, 8, ["s7"]),
    ]
    return out


def main():
    if not os.path.exists(REF):
        sys.exit("缺少 vtf_reference.exe，先跑 build_vtfref.bat")

    generated = 0
    for fmt, mips, minor, w, h, frames, extra in cases():
        src = build_src(w, h, frames, alpha_var="a" in extra)
        name = out_name(fmt, mips, minor, w, h, frames, extra)
        out = os.path.join(HERE, name)
        if os.path.exists(out):
            continue
        start = next((int(t[1:]) for t in extra if t.startswith("s")), 0)
        args = [REF, fmt, str(mips), str(minor), src, str(w), str(h), out, str(frames)]
        if start:
            args.append(str(start))
        r = subprocess.run(args, capture_output=True, text=True)
        if r.returncode != 0:
            sys.exit("生成 %s 失败：%s %s" % (name, r.stdout, r.stderr))
        generated += 1
    print("new fixtures: %d" % generated)

    # 清单：保留原有单帧行（5 列），其余全部按 cases() 重建
    old = []
    if os.path.exists(CASES):
        for line in open(CASES):
            line = line.strip()
            if not line or len(line.split()) != 5:
                continue
            old.append(line)
    anim = []
    for fmt, mips, minor, w, h, frames, extra in cases():
        row = "%s %d %d %d %d %d" % (fmt, mips, minor, w, h, frames)
        if extra:
            row += " " + ",".join(extra)
        anim.append(row)
    with open(CASES, "w", newline="\n") as f:
        f.write("\n".join(old + anim) + "\n")
    print("cases.txt: %d single-frame + %d animated" % (len(old), len(anim)))


if __name__ == "__main__":
    main()
