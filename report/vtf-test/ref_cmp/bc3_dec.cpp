// Probe: decode the 16x16 BC3 mip of our generated VTF with the same
// Compressonator call VTFLib uses (DecompressDXTn -> CMP_ConvertTexture).
#include <cstdio>
#include <cstring>
#include <vector>
#include "Compressonator.h"

int main(int argc, char** argv) {
    const char* in = argc > 1 ? argv[1] : "D:/s/report/vtf-test/ref_cmp/bc3_16x16.bin";
    const char* out = argc > 2 ? argv[2] : "D:/s/report/vtf-test/ref_cmp/cmp_dec_16x16_rgba.bin";
    int w = argc > 3 ? atoi(argv[3]) : 16;
    int h = argc > 4 ? atoi(argv[4]) : 16;

    FILE* f = fopen(in, "rb");
    if (!f) { printf("no input\n"); return 1; }
    std::vector<unsigned char> src(w * h);  // BC3 = 1 byte/pixel
    size_t got = fread(src.data(), 1, src.size(), f);
    fclose(f);
    printf("read %zu bytes for %dx%d BC3\n", got, w, h);

    CMP_Texture s = {};
    s.dwSize = sizeof(s);
    s.dwWidth = w;
    s.dwHeight = h;
    s.dwPitch = 0;
    s.format = CMP_FORMAT_BC3;
    s.dwDataSize = CMP_CalculateBufferSize(&s);
    s.pData = src.data();

    std::vector<unsigned char> dst(w * h * 4);
    CMP_Texture d = {};
    d.dwSize = sizeof(d);
    d.dwWidth = w;
    d.dwHeight = h;
    d.dwPitch = 4 * w;
    d.format = CMP_FORMAT_RGBA_8888;
    d.dwDataSize = (CMP_DWORD)dst.size();
    d.pData = dst.data();

    CMP_CompressOptions opt = {};
    opt.dwSize = sizeof(opt);
    opt.fquality = 1.0f;
    opt.dwnumThreads = 0;
    opt.bDXT1UseAlpha = false;

    CMP_ERROR e = CMP_ConvertTexture(&s, &d, &opt, NULL);
    if (e != CMP_OK) { printf("convert failed %d\n", (int)e); return 2; }
    FILE* o = fopen(out, "wb");
    fwrite(dst.data(), 1, dst.size(), o);
    fclose(o);
    printf("wrote %s (%zu bytes)\n", out, dst.size());
    return 0;
}
