// Probe: dump VTFLib's decoded mip0 and its thumbnail resize result.
// usage: thumb_probe.exe <in.vtf> <thumbW> <thumbH> <outPrefix>
#include <cstdio>
#include <cstdlib>
#include <vector>
#include "VTFFile.h"

using namespace VTFLib;

int main(int argc, char** argv) {
    if (argc < 5) { printf("usage: thumb_probe <in.vtf> <tw> <th> <outPrefix>\n"); return 1; }
    const char* in = argv[1];
    vlUInt tw = (vlUInt)atoi(argv[2]);
    vlUInt th = (vlUInt)atoi(argv[3]);
    const char* prefix = argv[4];

    CVTFFile f;
    if (!f.Load(in)) { printf("load failed\n"); return 2; }

    vlUInt w = f.GetWidth(), h = f.GetHeight();
    VTFImageFormat fmt = f.GetFormat();
    vlUInt mips = f.GetMipmapCount();
    printf("w=%u h=%u mips=%u fmt=%d\n", w, h, mips, (int)fmt);

    std::vector<vlByte> dec((size_t)w * h * 4);
    if (!CVTFFile::ConvertToRGBA8888(f.GetData(0, 0, 0, 0), dec.data(), w, h, fmt)) {
        printf("decode failed\n"); return 3;
    }
    char path[512];
    snprintf(path, sizeof(path), "%s_dec.rgba", prefix);
    FILE* o = fopen(path, "wb"); fwrite(dec.data(), 1, dec.size(), o); fclose(o);

    std::vector<vlByte> thumb((size_t)tw * th * 4);
    if (!CVTFFile::Resize(dec.data(), thumb.data(), w, h, tw, th, MIPMAP_FILTER_CATROM, vlFalse)) {
        printf("resize failed\n"); return 4;
    }
    snprintf(path, sizeof(path), "%s_resize.rgba", prefix);
    o = fopen(path, "wb"); fwrite(thumb.data(), 1, thumb.size(), o); fclose(o);

    // 参考文件的缩略图解码成 RGBA，便于直接对照压缩结果
    if (f.GetHasThumbnail()) {
        vlUInt lw = f.GetThumbnailWidth(), lh = f.GetThumbnailHeight();
        VTFImageFormat lf = f.GetThumbnailFormat();
        printf("thumb %ux%u fmt=%d\n", lw, lh, (int)lf);
        std::vector<vlByte> td((size_t)lw * lh * 4);
        if (CVTFFile::ConvertToRGBA8888(f.GetThumbnailData(), td.data(), lw, lh, lf)) {
            snprintf(path, sizeof(path), "%s_refthumb.rgba", prefix);
            o = fopen(path, "wb"); fwrite(td.data(), 1, td.size(), o); fclose(o);
        }
    }
    printf("ok\n");
    return 0;
}
