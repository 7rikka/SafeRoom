import struct, sys, os

REF = "D:/s/report/vtf-test/ref_cmp"
OUR = "D:/s/report/vtf-test/ours"


def parse(path):
    d = open(path, "rb").read()
    assert d[:4] == b"VTF\0"
    major, minor, hsize = struct.unpack_from("<III", d, 4)
    w, h = struct.unpack_from("<HH", d, 16)
    flags, frames, start = struct.unpack_from("<IHH", d, 20)
    fmt, mips = d[52], d[56]
    lowfmt, loww, lowh = d[57], d[61], d[62]
    rcount = struct.unpack_from("<I", d, 68)[0]
    res = []
    for i in range(rcount):
        tag = d[80 + i * 8]
        off = struct.unpack_from("<I", d, 80 + i * 8 + 4)[0]
        res.append((tag, off))
    return dict(d=d, major=major, minor=minor, hsize=hsize, w=w, h=h,
                flags=flags, frames=frames, fmt=fmt, mips=mips,
                lowfmt=lowfmt, loww=loww, lowh=lowh, res=res)


BLOCK_BYTES = {1: 8, 2: 8, 6: 8, 7: 16, 8: 16}  # rough


def mip_offset(info, level):
    """按 VTFLib 布局计算 mip level 的绝对偏移（单帧单面单层）。"""
    # 数据段起点
    if info["res"]:
        img = [o for t, o in info["res"] if t == 0x30]
        base = img[0]
    else:
        base = info["hsize"]
        # 7.2 缩略图在头之后
    return base


def main(name):
    a = parse(os.path.join(REF, name))
    b = parse(os.path.join(OUR, name))
    for k in ("major", "minor", "hsize", "w", "h", "flags", "mips", "lowfmt", "loww", "lowh"):
        if a[k] != b[k]:
            print(f"  header {k}: ref={a[k]} ours={b[k]}")
    print(f"  len ref={len(a['d'])} ours={len(b['d'])}  res={a['res']}")
    # 逐字节差异区段
    da, db = a["d"], b["d"]
    n = min(len(da), len(db))
    runs = []
    i = 0
    while i < n:
        if da[i] != db[i]:
            j = i
            while j < n and da[j] != db[j]:
                j += 1
            runs.append((i, j))
            i = j
        else:
            i += 1
    total = sum(j - i for i, j in runs)
    print(f"  diff runs={len(runs)} bytes={total}")
    for s, e in runs[:12]:
        print(f"    [{s},{e}) len={e-s}")
    if len(runs) > 12:
        print(f"    ... {len(runs) - 12} more")


if __name__ == "__main__":
    for name in sys.argv[1:]:
        print(name)
        main(name)
