#include <cstdio>
#include <cstring>
#include <vector>
#include "Compressonator.h"
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef float f32;

// mangled symbols confirmed present in Compressonator_MT.lib
extern f32 CompRGBBlock(u32* blk, u16 size, u8 R, u8 G, u8 B,
    u8 ep[3][2], u8* idx, u8 npoints, bool sse2, bool b3d, u8 steps,
    f32* weights, bool useAlpha, u8 thresh);

static u16 make565(const u8 ep[3][2], int endpoint, int method) {
    (void)method;
    int RC=2, GC=1, BC=0;
    u16 r5 = (u16)(ep[RC][endpoint] >> 3);
    u16 g6 = (u16)(ep[GC][endpoint] >> 2);
    u16 b5 = (u16)(ep[BC][endpoint] >> 3);
    return (u16)((r5 << 11) | (g6 << 5) | b5);
}

static void verify_all_golden_blocks() {
    FILE* fs = fopen("D:/s/report/vtf-test/ref_cmp/golden_g_src.bin", "rb");
    FILE* fg = fopen("D:/s/report/vtf-test/ref_cmp/golden_g_bc1.bin", "rb");
    if (!fs || !fg) { printf("golden files not found\n"); return; }
    std::vector<unsigned char> src(32*32*4), gold(64*8);
    fread(src.data(), 1, src.size(), fs); fclose(fs);
    fread(gold.data(), 1, gold.size(), fg); fclose(fg);

    int mismatches = 0;
    for (int by=0; by<8; by++) for (int bx=0; bx<8; bx++) {
        int block_idx = by*8+bx;
        u32 pixels[16];
        for (int y=0;y<4;y++) for(int x=0;x<4;x++) {
            int px=bx*4+x, py=by*4+y;
            size_t o=(py*32+px)*4;
            u32 r=src[o], g=src[o+1], b=src[o+2], a=src[o+3];
            pixels[y*4+x] = (a<<24)|(r<<16)|(g<<8)|b;
        }
        u8 ep3[3][2], idx3[16], ep4[3][2], idx4[16];
        f32 e3 = CompRGBBlock(pixels,16,5,6,5,ep3,idx3,3,true,false,1,NULL,false,128);
        f32 e4 = (e3==0.0f) ? 3.402823466e+38f : CompRGBBlock(pixels,16,5,6,5,ep4,idx4,4,true,false,1,NULL,false,128);
        int method = (e3 <= e4) ? 0 : 1;
        if (block_idx==13 || block_idx==61) {
            printf("\nDEBUG block %d e3=%.9g e4=%.9g method=%d\n", block_idx, (double)e3, (double)e4, method);
            for(int j=0;j<3;j++) printf(" ep3[%d]=[%d,%d] ep4[%d]=[%d,%d]\n", j, ep3[j][0], ep3[j][1], j, ep4[j][0], ep4[j][1]);
            printf(" idx3:"); for(int i=0;i<16;i++) printf(" %d", idx3[i]);
            printf("\n idx4:"); for(int i=0;i<16;i++) printf(" %d", idx4[i]);
            printf("\n");
        }
        u8 (*ep)[2] = method==0 ? ep3 : ep4;
        u8* idx = method==0 ? idx3 : idx4;
        u16 c0 = make565(ep,0,method), c1 = make565(ep,1,method);
        u32 w0;
        if ((method==1 && c0<=c1) || (method==0 && c0>c1)) w0 = c1 | ((u32)c0<<16);
        else w0 = c0 | ((u32)c1<<16);
        u32 w1 = 0;
        for(int i=0;i<16;i++) w1 |= ((u32)idx[i]) << (2*i);
        u8 ours[8];
        memcpy(ours,&w0,4); memcpy(ours+4,&w1,4);
        u8* exp = gold.data()+block_idx*8;
        if (memcmp(ours,exp,8)!=0) {
            mismatches++;
            printf("direct mismatch block %d method=%d e3=%.1f e4=%.1f ours=%02x%02x%02x%02x%02x%02x%02x%02x exp=%02x%02x%02x%02x%02x%02x%02x%02x\n",
                block_idx,method,e3,e4,
                ours[0],ours[1],ours[2],ours[3],ours[4],ours[5],ours[6],ours[7],
                exp[0],exp[1],exp[2],exp[3],exp[4],exp[5],exp[6],exp[7]);
        }
    }
    printf("direct CompRGBBlock golden mismatches = %d / 64\n", mismatches);
}

int main() {
    verify_all_golden_blocks();
    u32 blk[16];
    for (int y=0;y<4;y++) for(int x=0;x<4;x++) {
        unsigned r=x*85,g=y*85,b=(x+y)*42,a=255;
        blk[y*4+x] = r | (g<<8) | (b<<16) | (a<<24);
    }
    f32 Bin[64][4];
    for(int i=0;i<16;i++){
        Bin[i][2]=(f32)((blk[i]&0xff0000)>>16);
        Bin[i][1]=(f32)((blk[i]&0xff00)>>8);
        Bin[i][0]=(f32)(blk[i]&0xff);
        Bin[i][3]=255.f;
    }
    f32 Rpt[64]; for(int i=0;i<16;i++) Rpt[i]=1.f;

    u8 ep3[3][2], idx3[16];
    f32 e3 = CompRGBBlock(blk, 16, 5,6,5, ep3, idx3, 3, true, false, 1, NULL, false, (u8)128);
    printf("npoints=3 err=%.1f ep:", e3);
    for(int j=0;j<3;j++) printf(" [%d,%d]", ep3[j][0], ep3[j][1]);
    printf("\n idx3:"); for(int i=0;i<16;i++) printf(" %d", idx3[i]);

    u8 ep[3][2], idx[16];
    f32 e = CompRGBBlock(blk, 16, 5,6,5, ep, idx, 4, true, false, 1, NULL, false, (u8)128);
    printf("\nnpoints=4 err=%.1f ep:", e);
    for(int j=0;j<3;j++) printf(" [%d,%d]", ep[j][0], ep[j][1]);
    printf("\n idx4:"); for(int i=0;i<16;i++) printf(" %d", idx[i]);
    printf("\n");

    // Corrected direct CompRGBBlock: codec expects DWORD layout AARRGGBB
    // (low byte B, byte1 G, byte2 R, high byte A), matching BGRA8888 bytes in memory.
    u32 blk2[16];
    for (int y=0;y<4;y++) for(int x=0;x<4;x++) {
        unsigned r=x*85,g=y*85,b=(x+y)*42,a=255;
        blk2[y*4+x] = (a<<24) | (r<<16) | (g<<8) | b;
    }
    u8 ep3b[3][2], idx3b[16], ep4b[3][2], idx4b[16];
    f32 err3b = CompRGBBlock(blk2, 16, 5,6,5, ep3b, idx3b, 3, true, false, 1, NULL, false, (u8)128);
    f32 err4b = (err3b == 0.0f) ? 3.402823466e+38f : CompRGBBlock(blk2, 16, 5,6,5, ep4b, idx4b, 4, true, false, 1, NULL, false, (u8)128);
    int method = (err3b <= err4b) ? 0 : 1;
    u8 (*epSel)[2] = method == 0 ? ep3b : ep4b;
    auto cc = [](u8 r5,u8 g6,u8 b5)->u16 { return (u16)((r5<<11)|(g6<<5)|b5); };
    u16 c0 = cc(epSel[2][0]>>3, epSel[1][0]>>2, epSel[0][0]>>3);
    u16 c1 = cc(epSel[2][1]>>3, epSel[1][1]>>2, epSel[0][1]>>3);
    u32 word;
    if ((method==1 && c0<=c1) || (method==0 && c0>c1)) word = c1 | ((u32)c0<<16);
    else word = c0 | ((u32)c1<<16);
    printf("\ncorrected direct err3=%.1f err4=%.1f method=%d word=%08x bytes=%02x%02x%02x%02x\n",
           err3b, err4b, method, word,
           (unsigned)(word&0xff),(unsigned)((word>>8)&0xff),
           (unsigned)((word>>16)&0xff),(unsigned)((word>>24)&0xff));

    // also compress via CMP_ConvertTexture (same as harness) on 4x4
    CMP_Texture srcTex = {}; srcTex.dwSize=sizeof(srcTex);
    srcTex.dwWidth=4; srcTex.dwHeight=4; srcTex.dwPitch=16;
    srcTex.format=CMP_FORMAT_RGBA_8888; srcTex.dwDataSize=64;
    // build raw RGBA bytes
    unsigned char raw[64];
    for(int i=0;i<16;i++){ raw[i*4+0]=(unsigned char)(blk[i]&0xff); raw[i*4+1]=(unsigned char)((blk[i]>>8)&0xff); raw[i*4+2]=(unsigned char)((blk[i]>>16)&0xff); raw[i*4+3]=(unsigned char)((blk[i]>>24)&0xff); }
    srcTex.pData=raw;
    CMP_CompressOptions opt={}; opt.dwSize=sizeof(opt); opt.fquality=1.0f; opt.dwnumThreads=0;
    CMP_Texture dstTex={}; dstTex.dwSize=sizeof(dstTex); dstTex.dwWidth=4; dstTex.dwHeight=4;
    dstTex.format=CMP_FORMAT_BC1; dstTex.dwDataSize=CMP_CalculateBufferSize(&dstTex);
    unsigned char dst[8]; dstTex.pData=dst;
    CMP_ERROR ce=CMP_ConvertTexture(&srcTex,&dstTex,&opt,NULL);
    printf("\nCMP_ConvertTexture BC1 err=%d w0=%02x%02x%02x%02x\n",(int)ce,dst[3],dst[2],dst[1],dst[0]);
    return 0;
}
