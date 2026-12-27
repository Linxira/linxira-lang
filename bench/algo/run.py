#!/usr/bin/env python3
"""Linxira 真实算法基准子套件（bench/algo，零第三方依赖）。

与 bench/run.py 的四道纯计算微基准互补：这里选的是日常工程里真正会写的
算法题（算 π 小数、素数筛、原地快排、矩阵乘、复数迭代），每道题同时考察
**语法/库覆盖面** 与 **执行路径吞吐**：
  - `linx run` 解释器（mark-sweep / off）—— 看 AST/VM 两条实现路径的真实落点；
  - `linx run` 无 GC 档 `.lin`（@tier(checked)，nogc 子目录）—— 验证 checked 借用规则；
  - `linx build --emit=c` 生成 C 再 `gcc -O2` —— 看原生后端的覆盖与档位；
  - `C -O2` / `Python` 参考实现（refs/refs.c、refs/refs.py）同源同算法。

用法：
    python bench/algo/run.py                       # 3 次中位数，带时间戳归档
    python bench/algo/run.py --repeats 1 --no-archive
    python bench/algo/run.py --cases sieve,matmul --interp-gcs mark-sweep
"""
import argparse
import datetime
import json
import math
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ALGO = ROOT / "bench" / "algo"
CASES = ALGO / "cases"
REFS = ALGO / "refs"
BUILD = ALGO / ".build"
RESULTS = ROOT / "bench" / "results"

EXPECTED = {
    "pi_machin": "3141592653",
    "pi_spigot": "26257547",
    "sieve": "78498",
    "quicksort": "1 842197877",
    "matmul": "127099788",
    "mandelbrot": "6272070828",
}
NOGC_CASES = {"pi_machin": "pi_machin", "sieve": "sieve", "quicksort": "quicksort"}


def run_cmd(cmd, timeout=900):
    return subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=timeout)


def archive_meta(stage):
    ts = datetime.datetime.now().astimezone().isoformat(timespec="seconds")
    commit = run_cmd(["git", "rev-parse", "HEAD"]).stdout.strip()
    branch = run_cmd(["git", "rev-parse", "--abbrev-ref", "HEAD"]).stdout.strip()
    dirty = bool(run_cmd(["git", "status", "--porcelain"]).stdout.strip())
    return {
        "timestamp": ts,
        "stage": stage,
        "git": {"commit": commit, "short": commit[:12], "branch": branch, "dirty": dirty},
    }


def archive_name(stage, meta):
    stamp = meta["timestamp"].replace(":", "").replace("+", "_")
    return f"algo_{stamp}_{stage}_{meta['git']['short']}.json"


def find_linx(explicit=None):
    if explicit:
        return str(Path(explicit).resolve())
    for p in [
        ROOT / "compiler" / "target" / "release" / "linx.exe",
        ROOT / "compiler" / "target" / "release" / "linx",
        ROOT / "compiler" / "target" / "debug" / "linx.exe",
        ROOT / "compiler" / "target" / "debug" / "linx",
    ]:
        if p.exists():
            return str(p)
    return shutil.which("linx")


def prepare(linx, cases, c_backend):
    BUILD.mkdir(parents=True, exist_ok=True)
    tools = {}
    build_errors = {}
    gcc = shutil.which("gcc")
    tools["Python"] = [sys.executable, str(REFS / "refs.py")]
    if gcc:
        exe = BUILD / "refs_c.exe"
        r = run_cmd([gcc, "-O2", "-std=c11", str(REFS / "refs.c"), "-o", str(exe)])
        if r.returncode == 0:
            tools["C -O2"] = [str(exe)]
    if linx and c_backend:
        for case in cases:
            if not gcc:
                break
            c_src = BUILD / f"{case}.c"
            c_exe = BUILD / f"{case}_gen.exe"
            r = run_cmd([linx, "build", "--emit=c", "-o", str(c_src), str(CASES / f"{case}.linx")])
            if r.returncode != 0:
                build_errors[case] = r.stderr.strip().splitlines()[0] if r.stderr.strip() else "build failed"
                continue
            r = run_cmd([gcc, "-O2", "-std=c11", str(c_src), "-o", str(c_exe), "-lm"])
            if r.returncode == 0:
                tools.setdefault("Linx→C", {})[case] = [str(c_exe)]
            else:
                build_errors[case] = "gcc: " + r.stderr.strip()[:200]
    return tools, build_errors


def measure(cmd, repeats, gc_stats=False):
    warm = list(cmd)
    if gc_stats and "run" in warm:
        warm.insert(2, "--gc-stats")
    run_cmd(warm)
    times, out, stats = [], "", ""
    for _ in range(repeats):
        c = list(cmd)
        if gc_stats and "run" in c:
            c.insert(2, "--gc-stats")
        t0 = time.perf_counter()
        r = run_cmd(c)
        dt = time.perf_counter() - t0
        if r.returncode != 0:
            return None, (r.stderr.strip() or r.stdout.strip())[:200], ""
        times.append(dt)
        out = r.stdout.strip()
        stats = r.stderr.strip()
    return statistics.median(times) * 1000.0, out, stats


def geo_mean(xs):
    return math.exp(sum(math.log(x) for x in xs) / len(xs)) if xs else float("inf")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--repeats", type=int, default=3)
    ap.add_argument("--cases", default=",".join(EXPECTED))
    ap.add_argument("--interp-gcs", default="mark-sweep,off")
    ap.add_argument("--no-c-backend", action="store_true")
    ap.add_argument("--linx", default=None)
    ap.add_argument("--stage", default="algo-baseline")
    ap.add_argument("--no-archive", action="store_true")
    ap.add_argument("--gc-stats", action="store_true")
    ap.add_argument("--json", default=None)
    args = ap.parse_args()

    meta = archive_meta(args.stage)
    cases = [c.strip() for c in args.cases.split(",") if c.strip()]
    linx = find_linx(args.linx)
    if not linx:
        print("未找到 linx 可执行文件，请先 cargo build --release 或传 --linx", file=sys.stderr)
        return 1
    print(f"timestamp: {meta['timestamp']}  |  stage: {meta['stage']}  |  "
          f"git: {meta['git']['short']} ({'dirty' if meta['git']['dirty'] else 'clean'})", flush=True)
    print(f"linx: {linx}  |  repeats: {args.repeats}", flush=True)

    tools, build_errors = prepare(linx, cases, not args.no_c_backend)
    gcs = [g.strip() for g in args.interp_gcs.split(",") if g.strip()]
    for gc in gcs:
        tools[f"Linx 解释({gc})"] = {c: [linx, "run", f"--gc={gc}", str(CASES / f"{c}.linx")] for c in cases}
    nogc = {c: [linx, "run", str(CASES / "nogc" / f"{fname}.lin")] for c, fname in NOGC_CASES.items() if c in cases}
    if nogc:
        tools["Linx 无GC(.lin)"] = nogc

    results = {c: {} for c in cases}
    for case in cases:
        print(f"\n=== {case} (expected {EXPECTED[case]}) ===", flush=True)
        for name, spec in tools.items():
            cmd = spec.get(case) if isinstance(spec, dict) else spec + [case]
            if not cmd:
                msg = build_errors.get(case)
                if name == "Linx→C":
                    print(f"  {name:20s} UNSUPPORTED  {msg or '未生成'}", flush=True)
                    results[case][name] = {"ms": None, "unsupported": msg or "未生成"}
                continue
            ms, out, stats = measure(cmd, args.repeats, args.gc_stats)
            if ms is None:
                print(f"  {name:20s} FAIL  {out}", flush=True)
                results[case][name] = {"ms": None, "error": out}
                continue
            ok = out == EXPECTED[case]
            print(f"  {name:20s} {ms:10.2f} ms   out={out} {'OK' if ok else 'MISMATCH'}", flush=True)
            if args.gc_stats and stats and name.startswith("Linx"):
                for line in stats.splitlines():
                    print(f"      {line}", flush=True)
            results[case][name] = {"ms": round(ms, 2), "out": out, "ok": ok}

    ref_cols = [k for k in ("C -O2", "Python") if k in tools]
    summary = {}
    print("\n=== 几何平均倍率 ===", flush=True)
    for name in tools:
        if name in ("C -O2", "Python"):
            continue
        row = {}
        for ref in ref_cols:
            rs = [results[c][name]["ms"] / results[c][ref]["ms"]
                  for c in cases
                  if results[c].get(name, {}).get("ms") and results[c].get(ref, {}).get("ms")]
            if rs:
                row[f"vs_{ref}"] = round(geo_mean(rs), 2)
        summary[name] = row
        print(f"  {name:20s}  vs C={row.get('vs_C -O2', float('nan')):8.2f}x   "
              f"vs Python={row.get('vs_Python', float('nan')):8.2f}x", flush=True)

    payload = {
        "meta": meta,
        "linx": linx,
        "repeats": args.repeats,
        "cases": cases,
        "expected": {c: EXPECTED[c] for c in cases},
        "results": results,
        "summary": summary,
        "unsupported": build_errors,
    }
    outputs = []
    if args.json:
        p = Path(args.json)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        outputs.append(p)
    if not args.no_archive:
        p = RESULTS / archive_name(args.stage, meta)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        outputs.append(p)
    for p in outputs:
        print(f"已归档 {p}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
