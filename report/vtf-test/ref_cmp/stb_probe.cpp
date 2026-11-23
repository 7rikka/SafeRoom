// Probe: what exactly does VTFLib's bundled stb_image_resize produce?
// Mirrors CVTFFile::Resize / Create mip loop call signature.
#define STB_IMAGE_RESIZE_IMPLEMENTATION
#include "stb_image_resize.h"

#include <cstdio>
#include <cstdlib>
#include <vector>

int main() {
    FILE* f = fopen("D:/s/report/vtf-test/ref_cmp/golden_g_src.bin", "rb");
    if (!f) { printf("no src\n"); return 1; }
    std::vector<unsigned char> src(32 * 32 * 4);
    fread(src.data(), 1, src.size(), f);
    fclose(f);

    const int outSizes[] = {16, 8, 4, 2, 1};
    const char* tags[] = {"box", "catrom"};
    stbir_filter filters[] = {STBIR_FILTER_BOX, STBIR_FILTER_CATMULLROM};

    for (int fi = 0; fi < 2; fi++) {
        for (int i = 0; i < 5; i++) {
            int d = outSizes[i];
            std::vector<unsigned char> dst(d * d * 4);
            int ok = stbir_resize_uint8_generic(
                src.data(), 32, 32, 0,
                dst.data(), d, d, 0,
                4, 3, 0, STBIR_EDGE_CLAMP, filters[fi], STBIR_COLORSPACE_LINEAR, NULL);
            if (!ok) { printf("resize failed %s %d\n", tags[fi], d); return 2; }
            char path[512];
            snprintf(path, sizeof(path), "D:/s/report/vtf-test/ref_cmp/stb_%s_%d.bin", tags[fi], d);
            FILE* o = fopen(path, "wb");
            fwrite(dst.data(), 1, dst.size(), o);
            fclose(o);
            printf("wrote %s (%d bytes)\n", path, (int)dst.size());
        }
    }
    return 0;
}
