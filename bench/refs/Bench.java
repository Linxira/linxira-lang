public class Bench {
    static long fib(long n) {
        if (n < 2) return n;
        return fib(n - 1) + fib(n - 2);
    }
    static long lcg(long n) {
        long x = 1234567;
        for (long i = 0; i < n; i++) {
            x = (x * 1103515245L + 12345L) % 2147483647L;
        }
        return x;
    }
    static long countPrimes(long n) {
        long count = 0;
        for (long k = 2; k <= n; k++) {
            boolean prime = true;
            for (long d = 2; d * d <= k; d++) {
                if (k % d == 0) { prime = false; break; }
            }
            if (prime) count++;
        }
        return count;
    }
    static long churn(long n) {
        long acc = 0;
        for (long i = 0; i < n; i++) {
            long[] v = new long[64];
            for (int j = 0; j < 64; j++) v[j] = i + j;
            acc += v.length;
        }
        return acc;
    }
    public static void main(String[] args) {
        if (args.length < 1) return;
        long r;
        switch (args[0]) {
            case "fib": r = fib(28); break;
            case "lcg": r = lcg(20000000); break;
            case "primes": r = countPrimes(100000); break;
            case "alloc": r = churn(10000); break;
            default: return;
        }
        System.out.println(r);
    }
}
