#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>

static double atan_inv(long long k, long long n) {
    double inv = 1.0 / (double)k;
    double sq = inv * inv;
    double term = inv, sum = inv, den = 3.0, sign = -1.0;
    long long i = 1;
    while (i < n) {
        term = term * sq;
        sum += sign * term / den;
        den += 2.0;
        sign = -sign;
        i += 1;
    }
    return sum;
}

static int64_t pi_spigot(long long digits) {
    long long len = 10 * digits / 3;
    int64_t *a = malloc(sizeof(int64_t) * len);
    for (long long i = 0; i < len; i++) a[i] = 2;
    int64_t acc = 0;
    long long nines = 0, predigit = 0;
    for (long long j = 0; j < digits; j++) {
        int64_t q = 0;
        for (long long k = len - 1; k >= 0; k--) {
            int64_t x = 10 * a[k] + q * (k + 1);
            int64_t d = 2 * k + 1;
            a[k] = x % d;
            q = x / d;
        }
        a[0] = q % 10;
        q /= 10;
        if (q == 9) {
            nines += 1;
        } else if (q == 10) {
            acc = (acc * 10 + predigit + 1) % 1000000007;
            for (long long z = 0; z < nines; z++) acc = (acc * 10) % 1000000007;
            nines = 0;
            predigit = 0;
        } else {
            if (j > 0 || predigit != 0) acc = (acc * 10 + predigit) % 1000000007;
            for (long long t = 0; t < nines; t++) acc = (acc * 10 + 9) % 1000000007;
            nines = 0;
            predigit = q;
        }
    }
    acc = (acc * 10 + predigit) % 1000000007;
    free(a);
    return acc;
}

static int64_t sieve(long long limit) {
    uint8_t *comp = calloc(limit + 1, 1);
    for (long long p = 2; p * p <= limit; p++) {
        if (comp[p] == 0) {
            for (long long m = p * p; m <= limit; m += p) comp[m] = 1;
        }
    }
    int64_t count = 0;
    for (long long k = 2; k <= limit; k++) if (comp[k] == 0) count++;
    free(comp);
    return count;
}

static void qs(int64_t *a, long long lo, long long hi) {
    if (lo >= hi) return;
    int64_t pivot = a[(lo + hi) / 2];
    long long i = lo, j = hi;
    while (i <= j) {
        while (a[i] < pivot) i++;
        while (a[j] > pivot) j--;
        if (i <= j) {
            int64_t t = a[i]; a[i] = a[j]; a[j] = t;
            i++; j--;
        }
    }
    if (lo < j) qs(a, lo, j);
    if (i < hi) qs(a, i, hi);
}

static void quicksort_case(void) {
    long long n = 200000;
    int64_t *a = malloc(sizeof(int64_t) * n);
    int64_t x = 1234567;
    for (long long i = 0; i < n; i++) {
        x = (x * 1103515245 + 12345) % 2147483647;
        a[i] = x;
    }
    qs(a, 0, n - 1);
    int sorted = 1;
    for (long long k = 1; k < n; k++) if (a[k-1] > a[k]) sorted = 0;
    int64_t hash = 0;
    for (long long t = 0; t < n; t++) hash = (hash * 31 + a[t]) % 1000000007;
    printf("%d %lld\n", sorted, (long long)hash);
    free(a);
}

static int64_t matmul(long long n) {
    long long size = n * n;
    int64_t *a = malloc(sizeof(int64_t) * size);
    int64_t *b = malloc(sizeof(int64_t) * size);
    int64_t *c = malloc(sizeof(int64_t) * size);
    for (long long i = 0; i < size; i++) {
        a[i] = (i * 37 + 11) % 1009;
        b[i] = (i * 53 + 7) % 1013;
        c[i] = 0;
    }
    for (long long r = 0; r < n; r++)
        for (long long col = 0; col < n; col++) {
            int64_t s = 0;
            for (long long k = 0; k < n; k++) s += a[r*n+k] * b[k*n+col];
            c[r*n+col] = s;
        }
    int64_t hash = 0;
    for (long long t = 0; t < size; t++) hash = (hash * 31 + c[t]) % 1000000007;
    free(a); free(b); free(c);
    return hash;
}

static int64_t mandelbrot(long long w, long long h, long long max_iter) {
    int64_t inside = 0, total = 0;
    for (long long y = 0; y < h; y++) {
        double cy = (double)y * 4.0 / (double)h - 2.0;
        for (long long x = 0; x < w; x++) {
            double cx = (double)x * 3.5 / (double)w - 2.5;
            double zr = 0.0, zi = 0.0;
            long long i = 0; int escaped = 0;
            while (i < max_iter) {
                double zr2 = zr * zr, zi2 = zi * zi;
                if (zr2 + zi2 > 4.0) { escaped = 1; break; }
                zi = 2.0 * zr * zi + cy;
                zr = zr2 - zi2 + cx;
                i++;
            }
            if (!escaped) inside++;
            total += i;
        }
    }
    return inside * 1000000 + total % 1000000;
}

int main(int argc, char **argv) {
    if (argc < 2) return 1;
    if (argv[1][0] == 'm' && argv[1][1] == 'a' && argv[1][3] == 'd') {
        printf("%lld\n", (long long)mandelbrot(240, 240, 300));
    } else if (argv[1][0] == 'm') {
        printf("%lld\n", (long long)matmul(150));
    } else if (argv[1][0] == 'q') {
        quicksort_case();
    } else if (argv[1][0] == 's') {
        printf("%lld\n", (long long)sieve(1000000));
    } else if (argv[1][0] == 'p' && argv[1][1] == 'i' && argv[1][2] == '_' && argv[1][3] == 's') {
        printf("%lld\n", (long long)pi_spigot(600));
    } else if (argv[1][0] == 'p') {
        double pi = 16.0 * atan_inv(5, 2000000) - 4.0 * atan_inv(239, 2000000);
        printf("%lld\n", (long long)(pi * 1000000000.0));
    } else return 1;
    return 0;
}
