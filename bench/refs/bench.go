package main

import (
	"fmt"
	"os"
)

func fib(n int64) int64 {
	if n < 2 {
		return n
	}
	return fib(n-1) + fib(n-2)
}
func lcg(n int64) int64 {
	var x int64 = 1234567
	var i int64
	for i = 0; i < n; i++ {
		x = (x*1103515245 + 12345) % 2147483647
	}
	return x
}
func countPrimes(n int64) int64 {
	var count int64
	for k := int64(2); k <= n; k++ {
		prime := true
		for d := int64(2); d*d <= k; d++ {
			if k%d == 0 {
				prime = false
				break
			}
		}
		if prime {
			count++
		}
	}
	return count
}
func churn(n int64) int64 {
	var acc int64
	for i := int64(0); i < n; i++ {
		v := make([]int64, 0, 64)
		for j := int64(0); j < 64; j++ {
			v = append(v, i+j)
		}
		acc += int64(len(v))
	}
	return acc
}
func main() {
	if len(os.Args) < 2 {
		return
	}
	var r int64
	switch os.Args[1] {
	case "fib":
		r = fib(28)
	case "lcg":
		r = lcg(20000000)
	case "primes":
		r = countPrimes(100000)
	case "alloc":
		r = churn(10000)
	default:
		return
	}
	fmt.Println(r)
}
