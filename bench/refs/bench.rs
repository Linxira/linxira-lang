use std::env;

fn fib(n: i64) -> i64 {
    if n < 2 { return n; }
    fib(n - 1) + fib(n - 2)
}
fn lcg(n: i64) -> i64 {
    let mut x: i64 = 1234567;
    let mut i: i64 = 0;
    while i < n {
        x = (x * 1103515245 + 12345) % 2147483647;
        i += 1;
    }
    x
}
fn count_primes(n: i64) -> i64 {
    let mut count = 0;
    let mut k = 2;
    while k <= n {
        let mut prime = true;
        let mut d = 2;
        while d * d <= k {
            if k % d == 0 { prime = false; break; }
            d += 1;
        }
        if prime { count += 1; }
        k += 1;
    }
    count
}
fn churn(n: i64) -> i64 {
    let mut acc = 0;
    for i in 0..n {
        let mut v: Vec<i64> = Vec::with_capacity(64);
        for j in 0..64 { v.push(i + j); }
        acc += v.len() as i64;
    }
    acc
}
fn main() {
    let arg = env::args().nth(1).unwrap_or_default();
    let r = match arg.as_str() {
        "fib" => fib(28),
        "lcg" => lcg(20000000),
        "primes" => count_primes(100000),
        "alloc" => churn(10000),
        _ => return,
    };
    println!("{}", r);
}
