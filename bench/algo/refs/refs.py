import math, time, sys

def pi_machin(n=2000000):
    def atan_inv(k, n):
        inv = 1.0 / float(k)
        sq = inv * inv
        term = inv
        s = inv
        i = 1
        den = 3.0
        sign = -1.0
        while i < n:
            term = term * sq
            s += sign * term / den
            den += 2.0
            sign = -sign
            i += 1
        return s
    return 16.0 * atan_inv(5, n) - 4.0 * atan_inv(239, n)

def pi_spigot_digits(digits):
    length = 10 * digits // 3
    a = [2] * length
    out = []
    nines = 0
    predigit = 0
    for j in range(digits):
        q = 0
        for k in range(length - 1, -1, -1):
            x = 10 * a[k] + q * (k + 1)
            d = 2 * k + 1
            a[k] = x % d
            q = x // d
        a[0] = q % 10
        q //= 10
        if q == 9:
            nines += 1
        elif q == 10:
            out.append(predigit + 1)
            out.extend([0] * nines)
            nines = 0
            predigit = 0
        else:
            if j > 0 or predigit != 0:
                out.append(predigit)
            out.extend([9] * nines)
            nines = 0
            predigit = q
    out.append(predigit)
    return out

def pi_checksum(digits):
    acc = 0
    for d in pi_spigot_digits(digits):
        acc = (acc * 10 + d) % 1000000007
    return acc

def sieve(limit=1000000):
    comp = bytearray(limit + 1)
    p = 2
    while p * p <= limit:
        if comp[p] == 0:
            m = p * p
            while m <= limit:
                comp[m] = 1
                m += p
        p += 1
    return sum(1 for k in range(2, limit + 1) if comp[k] == 0)

def quicksort_case(n=200000):
    def qs(a, lo, hi):
        if lo >= hi: return
        pivot = a[(lo + hi) // 2]
        i, j = lo, hi
        while i <= j:
            while a[i] < pivot: i += 1
            while a[j] > pivot: j -= 1
            if i <= j:
                a[i], a[j] = a[j], a[i]
                i += 1; j -= 1
        if lo < j: qs(a, lo, j)
        if i < hi: qs(a, i, hi)
    a = []
    x = 1234567
    for _ in range(n):
        x = (x * 1103515245 + 12345) % 2147483647
        a.append(x)
    qs(a, 0, n - 1)
    s = 1
    for k in range(1, n):
        if a[k-1] > a[k]: s = 0
    h = 0
    for v in a:
        h = (h * 31 + v) % 1000000007
    return f"{s} {h}"

def matmul(n=150):
    size = n * n
    a = [(i * 37 + 11) % 1009 for i in range(size)]
    b = [(i * 53 + 7) % 1013 for i in range(size)]
    c = [0] * size
    for r in range(n):
        for col in range(n):
            s = 0
            for k in range(n):
                s += a[r*n+k] * b[k*n+col]
            c[r*n+col] = s
    h = 0
    for v in c:
        h = (h * 31 + v) % 1000000007
    return h

def mandelbrot(w=240, h=240, max_iter=300):
    inside = 0; total = 0
    for y in range(h):
        cy = float(y) * 4.0 / float(h) - 2.0
        for x in range(w):
            cx = float(x) * 3.5 / float(w) - 2.5
            zr = 0.0; zi = 0.0; i = 0; escaped = 0
            while i < max_iter:
                zr2 = zr * zr; zi2 = zi * zi
                if zr2 + zi2 > 4.0:
                    escaped = 1; break
                zi = 2.0 * zr * zi + cy
                zr = zr2 - zi2 + cx
                i += 1
            if escaped == 0: inside += 1
            total += i
    return inside * 1000000 + total % 1000000

if __name__ == "__main__":
    which = sys.argv[1] if len(sys.argv) > 1 else "all"
    cases = {
        "pi_machin": lambda: str(int(pi_machin() * 1000000000.0)),
        "pi_spigot": lambda: str(pi_checksum(600)),
        "sieve": lambda: str(sieve()),
        "quicksort": quicksort_case,
        "matmul": lambda: str(matmul()),
        "mandelbrot": lambda: str(mandelbrot()),
    }
    names = list(cases) if which == "all" else [which]
    for name in names:
        print(cases[name]())
