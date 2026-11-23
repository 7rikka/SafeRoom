// Compress one 4x4 RGBA block (64 bytes raw RGBA) with the same Compressonator call VTFLib uses.
// usage: block_probe.exe <in64.bin> <bc1|bc3>
#include <cstdio>
#include <cstring>
#include <vector>
#include "Compressonator.h"

int main(int argc, char** argv) {
    const char* in = argc > 1 ? argv[1] : "D:/s/report/vtf-test/ref_cmp/bad_block_dxt1.bin";
    const char* kind = argc > 2 ? argv[2] : "bc1";
    CMP_FORMAT f = strcmp(kind, "bc3") == 0 ? CMP_FORMAT_BC3 : CMP_FORMAT_BC1;

    FILE* fp = fopen(in, "rb");
    if (!fp) { printf("no input\n"); return 1; }
    unsigned char rgba[64];
    if (fread(rgba, 1, 64, fp) != 64) { printf("short\n"); return 1; }
    fclose(fp);

    CMP_Texture s = {};
    s.dwSize = sizeof(s);
    s.dwWidth = 4;
    s.dwHeight = 4;
    s.dwPitch = 16;
    s.format = CMP_FORMAT_RGBA_8888;
    s.dwDataSize = 64;
    s.pData = rgba;

    CMP_CompressOptions opt = {};
    opt.dwSize = sizeof(opt);
    opt.fquality = 1.0f;
    opt.dwnumThreads = 0;
    opt.bDXT1UseAlpha = 0;

    unsigned char dst[16] = {0};
    CMP_Texture d = {};
    d.dwSize = sizeof(d);
    d.dwWidth = 4;
    d.dwHeight = 4;
    d.dwPitch = 0;
    d.format = f;
    d.dwDataSize = CMP_CalculateBufferSize(&d);
    d.pData = dst;

    CMP_ERROR e = CMP_ConvertTexture(&s, &d, &opt, NULL);
    if (e != CMP_OK) { printf("failed %d\n", (int)e); return 2; }
    int n = (f == CMP_FORMAT_BC3) ? 16 : 8;
    printf("%s:", kind);
    for (int i = 0; i < n; i++) printf(" %02x", dst[i]);
    printf("\n");
    return 0;
}
