

//

//   cl /O2 /EHsc /MD harness.cpp Compressonator_MT.lib /Fe:harness.exe

//   harness.exe <out_prefix>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
#include "Compressonator.h"


static unsigned int g_seed = 0x13579BDFu;
static unsigned int rnd() {
    g_seed = g_seed * 1664525u + 1013904223u;
    return g_seed;
}

int main(int argc, char** argv) {
    const char* prefix = argc > 1 ? argv[1] : "golden";

    const int N = 64;
    const int W = 8, H = 8;
    const int PIX = W * 4, PIXH = H * 4;
    (void)N;

    std::vector<unsigned char> src(PIX * PIXH * 4);

    for (int by = 0; by < H; by++) {
        for (int bx = 0; bx < W; bx++) {
            int block = by * W + bx;
            for (int y = 0; y < 4; y++) {
                for (int x = 0; x < 4; x++) {
                    unsigned int px = bx * 4 + x, py = by * 4 + y;
                    size_t o = (py * PIX + px) * 4;
                    unsigned char r, g, b, a;
                    switch (block % 8) {
                    case 0: r=g=b=0;   a=255; break;
                    case 1: r=g=b=255; a=255; break;
                    case 2: r=(unsigned char)(x*85); g=(unsigned char)(y*85); b=(unsigned char)((x+y)*42); a=255; break;
                    case 3: r=255; g=0; b=0; a=(x&1)?255:0; break;
                    case 4: r=(unsigned char)rnd(); g=(unsigned char)rnd(); b=(unsigned char)rnd(); a=255; break;
                    case 5: r=(unsigned char)rnd(); g=(unsigned char)rnd(); b=(unsigned char)rnd(); a=(unsigned char)rnd(); break;
                    case 6: r=g=b=(unsigned char)(rnd()&0xff); a=128; break;
                    default:r=(unsigned char)(rnd()%4)*85; g=(unsigned char)(rnd()%4)*85; b=(unsigned char)(rnd()%4)*85; a=(x==0&&y==0)?0:255; break;
                    }
                    src[o+0]=r; src[o+1]=g; src[o+2]=b; src[o+3]=a;
                }
            }
        }
    }


    {
        char path[512];
        snprintf(path, sizeof(path), "%s_src.bin", prefix);
        FILE* f = fopen(path, "wb");
        fwrite(src.data(), 1, src.size(), f);
        fclose(f);
        printf("wrote %s (%zu bytes)\n", path, src.size());
    }

    auto compress = [&](CMP_FORMAT fmt, const char* suffix, unsigned int dxt1UseAlpha) {
        CMP_Texture srcTex = {};
        srcTex.dwSize = sizeof(srcTex);
        srcTex.dwWidth = PIX;
        srcTex.dwHeight = PIXH;
        srcTex.dwPitch = 4 * PIX;
        srcTex.format = CMP_FORMAT_RGBA_8888;
        srcTex.dwDataSize = PIX * PIXH * 4;
        srcTex.pData = src.data();

        CMP_CompressOptions opt = {};
        opt.dwSize = sizeof(opt);
        opt.fquality = 1.0f;
        opt.dwnumThreads = 0;
        opt.bDXT1UseAlpha = dxt1UseAlpha;

        CMP_Texture dstTex = {};
        dstTex.dwSize = sizeof(dstTex);
        dstTex.dwWidth = PIX;
        dstTex.dwHeight = PIXH;
        dstTex.dwPitch = 0;
        dstTex.format = fmt;
        dstTex.dwDataSize = CMP_CalculateBufferSize(&dstTex);
        std::vector<unsigned char> dst(dstTex.dwDataSize);
        dstTex.pData = dst.data();

        CMP_ERROR e = CMP_ConvertTexture(&srcTex, &dstTex, &opt, NULL);
        if (e != CMP_OK) { printf("CMP_ConvertTexture failed: %d\n", (int)e); return 1; }

        char path[512];
        snprintf(path, sizeof(path), "%s%s", prefix, suffix);
        FILE* f = fopen(path, "wb");
        fwrite(dst.data(), 1, dst.size(), f);
        fclose(f);
        printf("wrote %s (%u bytes, %u blocks)\n", path, dstTex.dwDataSize, dstTex.dwDataSize/8);
        return 0;
    };

    if (compress(CMP_FORMAT_BC1, "_bc1.bin", 0)) return 1;
    if (compress(CMP_FORMAT_BC1, "_bc1a.bin", 1)) return 1;
    if (compress(CMP_FORMAT_BC3, "_bc3.bin", 0)) return 1;
    return 0;
}
