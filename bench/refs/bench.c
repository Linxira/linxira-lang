#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static int64_t fib(int64_t n) {
    if (n < 2) return n;
    return fib(n - 1) + fib(n - 2);
}
static int64_t lcg(int64_t n) {
    int64_t x = 1234567;
    for (int64_t i = 0; i < n; i++) {
        x = (x * 1103515245 + 12345) % 2147483647;
    }
    return x;
}
static int64_t count_primes(int64_t n) {
    int64_t count = 0;
    for (int64_t k = 2; k <= n; k++) {
        int prime = 1;
        for (int64_t d = 2; d * d <= k; d++) {
            if (k % d == 0) { prime = 0; break; }
        }
        if (prime) count++;
    }
    return count;
}
static int64_t churn(int64_t n) {
    int64_t acc = 0;
    for (int64_t i = 0; i < n; i++) {
        int64_t *v = (int64_t *)malloc(64 * sizeof(int64_t));
        for (int64_t j = 0; j < 64; j++) v[j] = i + j;
        acc += 64;
        free(v);
    }
    return acc;
}
int main(int argc, char **argv) {
    if (argc < 2) return 1;
    if (strcmp(argv[1], "fib") == 0) printf("%lld\n", (long long)fib(28));
    else if (strcmp(argv[1], "lcg") == 0) printf("%lld\n", (long long)lcg(20000000));
    else if (strcmp(argv[1], "primes") == 0) printf("%lld\n", (long long)count_primes(100000));
    else if (strcmp(argv[1], "alloc") == 0) printf("%lld\n", (long long)churn(10000));
    else return 1;
    return 0;
}
