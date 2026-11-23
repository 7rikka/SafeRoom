#include <cstdio>
#include <cstdlib>
#include <vector>
#include <cmath>
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef float f32;

extern f32 CompRGBBlock(u32* blk, u16 size, u8 R, u8 G, u8 B,
    u8 ep[3][2], u8* idx, u8 npoints, bool sse2, bool b3d, u8 steps,
    f32* weights, bool useAlpha, u8 thresh);

int main(int argc, char** argv) {
    int block_idx = argc > 1 ? atoi(argv[1]) : 13;
    const char* path = argc > 2 ? argv[2] : "";
    int by = block_idx / 8, bx = block_idx % 8;
    int bw = 32, bh = 32;
    std::vector<unsigned char> src;
    FILE* f = fopen(path[0] ? path : "D:/s/report/vtf-test/ref_cmp/golden_g_src.bin", "rb");
    if (!f) { printf("no src\n"); return 1; }
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    src.resize((size_t)sz);
    fread(src.data(), 1, src.size(), f);
    fclose(f);
    // 单块文件按 4x4 处理
    if (sz == 64) { bw = 4; bh = 4; bx = 0; by = 0; }

    u32 pixels[16];
    for (int y=0;y<4;y++) for(int x=0;x<4;x++) {
        int px=bx*4+x, py=by*4+y;
        size_t o=(py*bw+px)*4;
        u32 r=src[o], g=src[o+1], b=src[o+2], a=src[o+3];
        pixels[y*4+x]=(a<<24)|(r<<16)|(g<<8)|b;
    }

    u8 ep3[3][2], idx3[16], ep4[3][2], idx4[16];
    f32 e3=CompRGBBlock(pixels,16,5,6,5,ep3,idx3,3,true,false,1,NULL,false,128);
    f32 e4=(e3==0.f) ? 3.402823466e+38f : CompRGBBlock(pixels,16,5,6,5,ep4,idx4,4,true,false,1,NULL,false,128);
    printf("MAIN block %d e3=%.9g e4=%.9g\n", block_idx, (double)e3, (double)e4);
    printf("MAIN ep3:"); for(int j=0;j<3;j++) printf(" [%d,%d]", ep3[j][0], ep3[j][1]);
    printf("\nMAIN idx3:"); for(int i=0;i<16;i++) printf(" %d", idx3[i]);
    printf("\nMAIN ep4:"); for(int j=0;j<3;j++) printf(" [%d,%d]", ep4[j][0], ep4[j][1]);
    printf("\nMAIN idx4:"); for(int i=0;i<16;i++) printf(" %d", idx4[i]);
    printf("\n");
    return 0;
}
