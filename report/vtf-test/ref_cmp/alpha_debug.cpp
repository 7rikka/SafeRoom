#include <cstdio>
typedef unsigned char u8;
typedef unsigned short u16;
typedef float f32;

extern f32 CompBlock1X(u8* blk, u16 size, u8 ep[2], u8* idx, u8 npoints,
    bool fixedRampPoints, bool useSSE2, int intPrec, int fracPrec, bool fixedRamp);

int main() {
    u8 alpha[16];
    for (int i=0;i<16;i++) alpha[i]=255;
    u8 ep8[2], idx8[16], ep6[2], idx6[16];
    f32 e8 = CompBlock1X(alpha, 16, ep8, idx8, 8, false, true, 8, 0, true);
    f32 e6 = (e8 == 0.f) ? 3.402823466e+38f : CompBlock1X(alpha, 16, ep6, idx6, 6, true, true, 8, 0, true);
    printf("e8=%.9g ep8=[%d,%d] idx8=", (double)e8, ep8[0], ep8[1]);
    for(int i=0;i<16;i++) printf(" %d", idx8[i]);
    printf("\ne6=%.9g ep6=[%d,%d] idx6=", (double)e6, ep6[0], ep6[1]);
    for(int i=0;i<16;i++) printf(" %d", idx6[i]);
    printf("\nchoose=%s\n", (e8 <= e6) ? "8" : "6");
    return 0;
}
