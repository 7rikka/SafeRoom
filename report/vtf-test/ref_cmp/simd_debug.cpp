#include <cstdio>
#include <xmmintrin.h>
#include <emmintrin.h>

static void dump(const char* name, __m128 v) {
    float x[4];
    _mm_store_ps(x, v);
    printf("%-10s [%.1f %.1f %.1f %.1f]\n", name, x[0], x[1], x[2], x[3]);
}

int main() {
    // ramp errors for 4 ramp points
    float ramp[4] = { 10.f, 5.f, 8.f, 3.f };
    // four colors have different distance vectors
    float c[4][4] = {
        { 1.f, 2.f, 3.f, 4.f },
        { 4.f, 1.f, 2.f, 3.f },
        { 2.f, 4.f, 1.f, 3.f },
        { 3.f, 2.f, 4.f, 1.f },
    };
    __m128 r = _mm_load_ps(ramp);
    __m128 Min = _mm_setzero_ps();

    for (int ci = 0; ci < 4; ci++) {
        __m128 c4 = _mm_load_ps(c[ci]);
        __m128 err = _mm_add_ps(c4, r);
        __m128 min;
        if (ci == 0) {
            min = _mm_shuffle_ps(err, _mm_setzero_ps(), _MM_SHUFFLE(3,3,3,2));
            err = _mm_min_ps(min, err);
            min = _mm_shuffle_ps(err, _mm_setzero_ps(), _MM_SHUFFLE(3,3,3,1));
            Min = _mm_min_ps(min, err);
        } else if (ci == 1) {
            min = _mm_shuffle_ps(err, _mm_setzero_ps(), _MM_SHUFFLE(3,3,3,2));
            err = _mm_min_ps(min, err);
            min = _mm_shuffle_ps(err, _mm_setzero_ps(), _MM_SHUFFLE(3,3,0,3));
            Min = _mm_add_ps(Min, _mm_min_ps(min, err));
        } else if (ci == 2) {
            min = _mm_shuffle_ps(_mm_setzero_ps(), err, _MM_SHUFFLE(1,0,3,3));
            err = _mm_min_ps(min, err);
            min = _mm_shuffle_ps(_mm_setzero_ps(), err, _MM_SHUFFLE(0,3,3,3));
            Min = _mm_add_ps(Min, _mm_min_ps(min, err));
        } else {
            min = _mm_shuffle_ps(_mm_setzero_ps(), err, _MM_SHUFFLE(1,0,3,3));
            err = _mm_min_ps(min, err);
            min = _mm_shuffle_ps(_mm_setzero_ps(), err, _MM_SHUFFLE(2,0,3,3));
            Min = _mm_add_ps(Min, _mm_min_ps(min, err));
        }
        char name[32];
        snprintf(name, sizeof(name), "Min after c%d", ci);
        dump(name, Min);
    }
    return 0;
}
