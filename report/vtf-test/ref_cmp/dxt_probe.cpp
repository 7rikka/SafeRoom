// Probe: DXT1/DXT5 compress a raw RGBA8888 image exactly like VTFLib does.
// usage: dxt_probe.exe <in.rgba> <w> <h> <dxt1|dxt5|dxt1a> <out.bin>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
#include "Compressonator.h"

int main(int argc, char** argv) {
    if (argc < 6) { printf("usage: dxt_probe <in.rgba> <w> <h> <dxt1|dxt5|dxt1a> <out.bin>\n"); return 1; }
    const char* in = argv[1];
    CMP_DWORD w = (CMP_DWORD)atoi(argv[2]);
    CMP_DWORD h = (CMP_DWORD)atoi(argv[3]);
    const char* mode = argv[4];
    const char* out = argv[5];

    FILE* f = fopen(in, "rb");
    if (!f) { printf("no input\n"); return 2; }
    std::vector<CMP_BYTE> src((size_t)w * h * 4);
    size_t got = fread(src.data(), 1, src.size(), f);
    fclose(f);
    if (got != src.size()) { printf("short input %zu\n", got); return 3; }

    CMP_Texture s = {0};
    s.dwSize = sizeof(s);
    s.dwWidth = w; s.dwHeight = h;
    s.dwPitch = 4 * w;
    s.format = CMP_FORMAT_RGBA_8888;
    s.dwDataSize = s.dwPitch * h;
    s.pData = src.data();

    CMP_CompressOptions opt = {0};
    opt.dwSize = sizeof(opt);
    opt.fquality = 1.0f;
    opt.dwnumThreads = 0;
    opt.bDXT1UseAlpha = (strcmp(mode, "dxt1a") == 0);

    CMP_Texture d = {0};
    d.dwSize = sizeof(d);
    d.dwWidth = w; d.dwHeight = h;
    d.dwPitch = 0;
    d.format = (strcmp(mode, "dxt5") == 0) ? CMP_FORMAT_BC3 : CMP_FORMAT_BC1;
    d.dwDataSize = CMP_CalculateBufferSize(&d);
    std::vector<CMP_BYTE> dst(d.dwDataSize);
    d.pData = dst.data();

    CMP_ERROR st = CMP_ConvertTexture(&s, &d, &opt, NULL);
    if (st != CMP_OK) { printf("convert failed %d\n", (int)st); return 4; }
    FILE* o = fopen(out, "wb");
    fwrite(dst.data(), 1, dst.size(), o);
    fclose(o);
    printf("wrote %s (%u bytes)\n", out, d.dwDataSize);
    return 0;
}
