"""生成多帧（动图）用例的源图与 VTFLib 参考产物。

用法（在 ref_cmp 目录下）：
    python gen_anim.py

做的事：
  1. 以现有单帧 src_<w>x<h>.bin 为第 0 帧，派生第 1..N-1 帧，
     写出 src_<w>x<h>_f<N>.bin（N 帧按序拼接，每帧 w*h*4 字节）。
  2. 调 vtf_reference.exe 生成 m_<fmt>_<mips>_<minor>_<w>x<h>_f<N>.vtf。
  3. 把最终用例清单写进 cases.txt：单帧行 5 列，多帧行 6 列（末列是帧数）。

派生帧的变换是确定性的（横向环绕平移 + 通道偏移），不做随机：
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

    alpha 原样保留：动图喷漆的逐帧 alpha 形状通常不变，这样也顺带验证
    「alpha 通道不参与 mip 颜色平均」这类容易写错的点。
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


def build_src(w, h, frames):
    path = os.path.join(HERE, "src_%dx%d_f%d.bin" % (w, h, frames))
    if os.path.exists(path):
        return path
    base = open(os.path.join(HERE, "src_%dx%d.bin" % (w, h)), "rb").read()
    assert len(base) == w * h * 4, (w, h, len(base))
    buf = bytearray(base)
    for k in range(1, frames):
        buf += frame_variant(base, w, h, k)
    open(path, "wb").write(buf)
    print("src %s (%d frames)" % (os.path.basename(path), frames))
    return path


def cases():
    out = []
    # 主矩阵：小尺寸 × 全部格式 × 帧数 2/4 × mip 开关
    for w, h in [(32, 32), (64, 16), (16, 64)]:
        minors = [2, 3, 4] if (w, h) == (32, 32) else [4]
        for fmt in FORMATS:
            for frames in (2, 4):
                for mips in (0, 1):
                    for minor in minors:
                        out.append((fmt, mips, minor, w, h, frames))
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
    return out + extra


def main():
    if not os.path.exists(REF):
        sys.exit("缺少 vtf_reference.exe，先跑 build_vtfref.bat")

    generated = 0
    for fmt, mips, minor, w, h, frames in cases():
        src = build_src(w, h, frames)
        name = "m_%s_%d_%d_%dx%d_f%d.vtf" % (fmt, mips, minor, w, h, frames)
        out = os.path.join(HERE, name)
        if os.path.exists(out):
            continue
        r = subprocess.run(
            [REF, fmt, str(mips), str(minor), src, str(w), str(h), out, str(frames)],
            capture_output=True, text=True,
        )
        if r.returncode != 0:
            sys.exit("生成 %s 失败：%s %s" % (name, r.stdout, r.stderr))
        generated += 1
    print("new fixtures: %d" % generated)

    # 清单：保留原有单帧行，替换掉所有 6 列行
    old = []
    if os.path.exists(CASES):
        for line in open(CASES):
            line = line.strip()
            if not line or len(line.split()) != 5:
                continue
            old.append(line)
    anim = [
        "%s %d %d %d %d %d" % (fmt, mips, minor, w, h, frames)
        for fmt, mips, minor, w, h, frames in cases()
    ]
    with open(CASES, "w", newline="\n") as f:
        f.write("\n".join(old + anim) + "\n")
    print("cases.txt: %d single-frame + %d animated" % (len(old), len(anim)))


if __name__ == "__main__":
    main()
