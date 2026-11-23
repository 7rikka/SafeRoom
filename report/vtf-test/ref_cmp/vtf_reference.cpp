// VTFLib reference VTF generator (for byte-exact comparison with our Rust writer).
//
// usage: vtf_reference.exe <format> <mips 0/1> <minor> <src.bin> <w> <h> <out.vtf> [frames] [startFrame]
//
// src.bin 里放着 frames 帧 RGBA8888（每帧 w*h*4 字节，帧间无间隔）。
// frames 省略或为 1 时走 vlImageCreateSingle，>1 走 vlImageCreateMultiple——
// 后者是 VTFLib 唯一的多帧入口，逐帧按自己的 mip0 生成 mip 链。
//
// startFrame 走 SVTFCreateOptions.uiStartFrame → SetStartFrame，注意 VTFLib 会把
// >= frames 的值钳到 frames-1，所以想验证 3 至少要 4 帧。
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
#include "VTFLib.h"
// 源码树里的 VTFLib.h 只带了 C++ 类（VTFFile.h），vl* 这套 C 接口在 VTFWrapper.h 里。
#include "VTFWrapper.h"

int main(int argc, char** argv) {
    if (argc < 8) {
        printf("usage: vtf_reference.exe <format> <mips> <minor> <src.bin> <w> <h> <out.vtf> [frames] [startFrame]\n");
        printf("format: rgba8888|bgr888|bgra8888|dxt1|dxt5|dxt1a\n");
        return 2;
    }
    const char* fmtName = argv[1];
    int mips = atoi(argv[2]);
    int minor = atoi(argv[3]);
    const char* srcPath = argv[4];
    unsigned int W = (unsigned int)atoi(argv[5]);
    unsigned int H = (unsigned int)atoi(argv[6]);
    const char* outPath = argv[7];
    unsigned int frames = argc > 8 ? (unsigned int)atoi(argv[8]) : 1u;
    if (frames == 0) frames = 1;
    unsigned int startFrame = argc > 9 ? (unsigned int)atoi(argv[9]) : 0u;

    VTFImageFormat fmt;
    if (!strcmp(fmtName, "rgba8888")) fmt = IMAGE_FORMAT_RGBA8888;
    else if (!strcmp(fmtName, "bgr888")) fmt = IMAGE_FORMAT_BGR888;
    else if (!strcmp(fmtName, "bgra8888")) fmt = IMAGE_FORMAT_BGRA8888;
    else if (!strcmp(fmtName, "dxt1")) fmt = IMAGE_FORMAT_DXT1;
    else if (!strcmp(fmtName, "dxt5")) fmt = IMAGE_FORMAT_DXT5;
    else if (!strcmp(fmtName, "dxt1a")) fmt = IMAGE_FORMAT_DXT1_ONEBITALPHA;
    else return 3;

    const size_t frameBytes = (size_t)W * H * 4;
    FILE* f = fopen(srcPath, "rb");
    if (!f) { printf("no src\n"); return 4; }
    std::vector<unsigned char> src(frameBytes * frames);
    if (fread(src.data(), 1, src.size(), f) != src.size()) { printf("short src\n"); return 4; }
    fclose(f);

    if (!vlInitialize()) { printf("vlInitialize failed\n"); return 5; }
    vlUInt img = 0;
    if (!vlCreateImage(&img) || !vlBindImage(img)) {
        printf("bind failed: %s\n", vlGetLastError());
        return 5;
    }
    SVTFCreateOptions opt;
    vlImageCreateDefaultCreateStructure(&opt);
    opt.uiVersion[0] = 7;
    opt.uiVersion[1] = minor;
    opt.ImageFormat = fmt;
    opt.bMipmaps = mips ? vlTrue : vlFalse;
    opt.bThumbnail = vlTrue;
    opt.bReflectivity = vlTrue;
    opt.bSRGB = vlFalse;
    opt.uiStartFrame = startFrame; // SetStartFrame 会把 >= frames 的值钳到 frames-1

    vlBool ok;
    std::vector<vlByte*> ptrs(frames);
    for (unsigned int i = 0; i < frames; i++) ptrs[i] = src.data() + frameBytes * i;
    if (frames == 1) {
        ok = vlImageCreateSingle(W, H, src.data(), &opt);
    } else {
        ok = vlImageCreateMultiple(W, H, frames, 1, 1, ptrs.data(), &opt);
    }
    if (!ok) {
        printf("Create failed: %s\n", vlGetLastError());
        return 6;
    }
    if (!vlImageSave(outPath)) {
        printf("Save failed: %s\n", vlGetLastError());
        return 7;
    }
    printf("wrote %s (%u bytes, %u frames)\n", outPath, vlImageGetSize(), frames);
    return 0;
}
