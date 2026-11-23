// Probe: decode BC1/BC3 to RGBA8888 exactly like VTFLib (CMP_ConvertTexture).
// usage: dec_probe.exe <in.bin> <w> <h> <bc1|bc3> <out.rgba>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
#include "Compressonator.h"

int main(int argc, char** argv) {
    if (argc < 6) { printf("usage: dec_probe <in> <w> <h> <bc1|bc3> <out>\n"); return 1; }
    const char* in = argv[1];
    int w = atoi(argv[2]), h = atoi(argv[3]);
    bool bc1 = strcmp(argv[4], "bc1") == 0;
    const char* out = argv[5];

    FILE* f = fopen(in, "rb");
    if (!f) { printf("no input\n"); return 2; }
    std::vector<unsigned char> src((size_t)w * h);
    size_t got = fread(src.data(), 1, src.size(), f);
    fclose(f);
    printf("read %zu bytes for %dx%d %s\n", got, w, h, bc1 ? "BC1" : "BC3");

    CMP_Texture s = {};
    s.dwSize = sizeof(s);
    s.dwWidth = w; s.dwHeight = h; s.dwPitch = 0;
    s.format = bc1 ? CMP_FORMAT_BC1 : CMP_FORMAT_BC3;
    s.dwDataSize = CMP_CalculateBufferSize(&s);
    s.pData = src.data();

    std::vector<unsigned char> dst((size_t)w * h * 4);
    CMP_Texture d = {};
    d.dwSize = sizeof(d);
    d.dwWidth = w; d.dwHeight = h; d.dwPitch = 4 * w;
    d.format = CMP_FORMAT_RGBA_8888;
    d.dwDataSize = (CMP_DWORD)dst.size();
    d.pData = dst.data();

    CMP_CompressOptions opt = {};
    opt.dwSize = sizeof(opt);
    opt.fquality = 1.0f;
    opt.dwnumThreads = 0;
    opt.bDXT1UseAlpha = false;

    CMP_ERROR e = CMP_ConvertTexture(&s, &d, &opt, NULL);
    if (e != CMP_OK) { printf("convert failed %d\n", (int)e); return 3; }

    FILE* o = fopen(out, "wb");
    fwrite(dst.data(), 1, dst.size(), o);
    fclose(o);

    printf("block0 pixels:\n");
    for (int i = 0; i < 16; i++)
        printf("  [%d] %02x %02x %02x %02x\n", i, dst[i*4], dst[i*4+1], dst[i*4+2], dst[i*4+3]);
    return 0;
}
