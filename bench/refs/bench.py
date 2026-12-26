import sys


def fib(n):
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)


def lcg(n):
    x = 1234567
    for _ in range(n):
        x = (x * 1103515245 + 12345) % 2147483647
    return x


def count_primes(n):
    count = 0
    for k in range(2, n + 1):
        prime = True
        d = 2
        while d * d <= k:
            if k % d == 0:
                prime = False
                break
            d += 1
        if prime:
            count += 1
    return count


def churn(n):
    acc = 0
    for i in range(n):
        v = [i + j for j in range(64)]
        acc += len(v)
    return acc


if __name__ == "__main__":
    arg = sys.argv[1] if len(sys.argv) > 1 else ""
    if arg == "fib":
        print(fib(28))
    elif arg == "lcg":
        print(lcg(20000000))
    elif arg == "primes":
        print(count_primes(100000))
    elif arg == "alloc":
        print(churn(10000))
