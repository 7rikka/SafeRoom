// 用 VTFLib 读一份 VTF 并把每帧第 0 级解成 RGBA8888，用于跨实现对照。
//
// usage: vtf_decode.exe <in.vtf> <out_prefix>
//
// 写出 <out_prefix>.f0.rgba、<out_prefix>.f1.rgba …
// stdout 打印 "w h frames startframe format mipcount"，供调用方核对头部字段。
//
// 为什么需要它：VTFLib 的 Create 强制 2 的幂，但它自己的 Load 不检查尺寸，
// 所以非 2 幂（如 68x68 的动图）只能「我方生成 → VTFLib 读」这条单向链路验证。
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
#include "VTFLib.h"
#include "VTFWrapper.h"

int main(int argc, char** argv) {
    if (argc < 3) {
        printf("usage: vtf_decode.exe <in.vtf> <out_prefix>\n");
        return 2;
    }
    if (!vlInitialize()) { printf("vlInitialize failed\n"); return 5; }
    vlUInt img = 0;
    if (!vlCreateImage(&img) || !vlBindImage(img)) {
        printf("bind failed: %s\n", vlGetLastError());
        return 5;
    }
    if (!vlImageLoad(argv[1], vlFalse)) {
        printf("load failed: %s\n", vlGetLastError());
        return 6;
    }
    vlUInt w = vlImageGetWidth();
    vlUInt h = vlImageGetHeight();
    vlUInt frames = vlImageGetFrameCount();
    vlUInt start = vlImageGetStartFrame();
    VTFImageFormat fmt = vlImageGetFormat();
    vlUInt mips = vlImageGetMipmapCount();
    printf("%u %u %u %u %d %u\n", w, h, frames, start, (int)fmt, mips);

    std::vector<unsigned char> dst((size_t)w * h * 4);
    for (vlUInt f = 0; f < frames; f++) {
        vlByte* src = vlImageGetData(f, 0, 0, 0);
        if (!src) {
            printf("no data for frame %u\n", f);
            return 7;
        }
        if (!vlImageConvertToRGBA8888(src, dst.data(), w, h, fmt)) {
            printf("convert failed for frame %u\n", f);
            return 7;
        }
        char path[1024];
        snprintf(path, sizeof(path), "%s.f%u.rgba", argv[2], f);
        FILE* o = fopen(path, "wb");
        if (!o) { printf("cannot write %s\n", path); return 8; }
        fwrite(dst.data(), 1, dst.size(), o);
        fclose(o);
    }
    return 0;
}
