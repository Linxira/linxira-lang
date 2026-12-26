#!/usr/bin/env python3
"""Linxira 性能基准驱动：统一编译、结果校验、计时与分档判定（零第三方依赖）。

用法：
    python bench/run.py                     # 默认 3 次中位数，全部负载与实现
    python bench/run.py --repeats 1         # 快速摸底
    python bench/run.py --cases fib,lcg     # 只跑指定负载
    python bench/run.py --gc=generational   # 指定解释器的 GC 策略
    python bench/run.py --json bench/results/latest.json
"""
import argparse
import datetime
import json
import math
import os
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BENCH = ROOT / "bench"
CASES = BENCH / "cases"
REFS = BENCH / "refs"
BUILD = BENCH / ".build"

EXPECTED = {
    "fib": "317811",
    "lcg": "1508343959",
    "primes": "9592",
    "alloc": "640000",
}

# 分档判据：几何平均相对倍率 <= 阈值
TIERS = [
    ("Go 档", "Go", 1.5),
    ("Java 档", "Java", 1.5),
    ("C 档", "C", 1.5),
    ("Rust/C 终档", "C", 1.2),
]


def run_cmd(cmd, timeout=600):
    return subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=timeout)


def archive_meta(stage):
    """采集可追溯元数据：时间戳、阶段标签、git 提交与工作区状态。"""
    ts = datetime.datetime.now().astimezone().isoformat(timespec="seconds")
    commit = run_cmd(["git", "rev-parse", "HEAD"]).stdout.strip()
    branch = run_cmd(["git", "rev-parse", "--abbrev-ref", "HEAD"]).stdout.strip()
    dirty = bool(run_cmd(["git", "status", "--porcelain"]).stdout.strip())
    return {
        "timestamp": ts,
        "stage": stage,
        "git": {
            "commit": commit,
            "short": commit[:12],
            "branch": branch,
            "dirty": dirty,
        },
    }


def archive_name(prefix, stage, meta):
    stamp = meta["timestamp"].replace(":", "").replace("+", "_")
    return f"{prefix}_{stamp}_{stage}_{meta['git']['short']}.json"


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


def find_rustc():
    if shutil.which("rustc"):
        r = run_cmd(["rustc", "-O", str(REFS / "bench.rs"), "-o", str(BUILD / "probe_rs.exe")])
        if r.returncode == 0:
            return ["rustc", "-O"]
    if shutil.which("rustc"):
        r = run_cmd(["rustc", "+stable-x86_64-pc-windows-gnu", "-O",
                     str(REFS / "bench.rs"), "-o", str(BUILD / "probe_rs.exe")])
        if r.returncode == 0:
            return ["rustc", "+stable-x86_64-pc-windows-gnu", "-O"]
    return None


def prepare(linx, cases, c_gcs):
    BUILD.mkdir(exist_ok=True)
    tools = {}
    # 解释器校验副本：C 后端暂不支持 println，基准源码 main 只计算结果；
    # 这里为解释器追加一行 println("{r}") 以校验结果一致性（仅一次输出，不影响计算计时）。
    for case in cases:
        src = (CASES / f"{case}.linx").read_text(encoding="utf-8")
        idx = src.rfind("}")
        (BUILD / f"{case}.linx").write_text(
            src[:idx] + '    println("{r}")\n' + src[idx:], encoding="utf-8")
    gcc = shutil.which("gcc")
    rustc = find_rustc()
    go = shutil.which("go")
    javac = shutil.which("javac")
    java = shutil.which("java")
    if gcc:
        r = run_cmd([gcc, "-O2", "-std=c11", str(REFS / "bench.c"), "-o", str(BUILD / "ref_c.exe")])
        if r.returncode == 0:
            tools["C -O2"] = [str(BUILD / "ref_c.exe")]
    if rustc:
        r = run_cmd(rustc + [str(REFS / "bench.rs"), "-o", str(BUILD / "ref_rs.exe")])
        if r.returncode == 0:
            tools["Rust -O"] = [str(BUILD / "ref_rs.exe")]
    # Go 常见安装路径不一定在 PATH
    if not go:
        for p in [r"C:\Program Files\Go\bin\go.exe", "/usr/local/go/bin/go"]:
            if Path(p).exists():
                go = p
                break
    if go:
        r = run_cmd([go, "build", "-o", str(BUILD / "ref_go.exe"), str(REFS / "bench.go")])
        if r.returncode == 0:
            tools["Go"] = [str(BUILD / "ref_go.exe")]
    if javac and java:
        r = run_cmd([javac, "-d", str(BUILD), str(REFS / "Bench.java")])
        if r.returncode == 0:
            tools["Java"] = [java, "-cp", str(BUILD), "Bench"]
    tools["Python"] = [sys.executable, str(REFS / "bench.py")]

    if linx and gcc:
        for cgc in c_gcs:
            label = f"Linx→C({cgc})"
            for case in cases:
                c_src = BUILD / f"linx_{case}_{cgc}.c"
                c_exe = BUILD / f"linx_{case}_{cgc}.exe"
                r = run_cmd([linx, "build", "--emit=c", f"--gc={cgc}",
                             "-o", str(c_src), str(CASES / f"{case}.linx")])
                if r.returncode != 0:
                    print(f"  [warn] Linx→C 生成失败 {case}/{cgc}: {r.stderr.strip()}", file=sys.stderr)
                    continue
                src = c_src.read_text(encoding="utf-8")
                tail = "    return 0;\n}\n"
                if src.count(tail) != 1:
                    print(f"  [warn] Linx→C main 结构变化 {case}，跳过", file=sys.stderr)
                    continue
                # 仅追加输出以暴露结果并防止死代码消除；计算代码完全由 linx 生成
                src = "#include <stdio.h>\n" + src.replace(
                    tail, '    printf("%lld\\n", (long long)r);\n    return 0;\n}\n')
                c_src.write_text(src, encoding="utf-8")
                r = run_cmd([gcc, "-O2", "-std=c11", str(c_src), "-o", str(c_exe)])
                if r.returncode == 0:
                    tools.setdefault(label, {})[case] = [str(c_exe)]
    return tools


def measure(cmd, repeats, case, name, gc_stats=False):
    times = []
    out = None
    stats = ""
    # 预热一次，排除进程/文件缓存冷启动噪声
    warm = list(cmd)
    if gc_stats and "linx" in warm[0] and "run" in warm:
        warm.insert(2, "--gc-stats")
    run_cmd(warm, timeout=900)
    for _ in range(repeats):
        c = list(cmd)
        if gc_stats and "linx" in c[0] and "run" in c:
            c.insert(2, "--gc-stats")
        t0 = time.perf_counter()
        r = run_cmd(c, timeout=900)
        dt = time.perf_counter() - t0
        if r.returncode != 0:
            return None, f"退出码 {r.returncode}: {r.stderr.strip()[:160]}", ""
        times.append(dt)
        out = r.stdout.strip()
        stats = r.stderr.strip()
    return statistics.median(times), out, stats


def geo_mean(xs):
    return math.exp(sum(math.log(x) for x in xs) / len(xs)) if xs else float("inf")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--repeats", type=int, default=3)
    ap.add_argument("--cases", default=",".join(EXPECTED))
    ap.add_argument("--gc", default="mark-sweep",
                    choices=["mark-sweep", "generational", "incremental", "off"])
    ap.add_argument("--interp-gcs", default="",
                    help="逗号分隔的解释器 GC 策略列表，默认仅当前 --gc 与 off")
    ap.add_argument("--c-gcs", default="off,mark-sweep",
                    help="逗号分隔的 C 后端 GC 策略列表")
    ap.add_argument("--linx", default=None)
    ap.add_argument("--json", default=None)
    ap.add_argument("--stage", default="stage0",
                    help="阶段标签，如 stage0 / perf-slot / stage1，写入归档")
    ap.add_argument("--no-archive", action="store_true")
    ap.add_argument("--gc-stats", action="store_true")
    args = ap.parse_args()

    meta = archive_meta(args.stage)
    cases = [c.strip() for c in args.cases.split(",") if c.strip()]
    linx = find_linx(args.linx)
    if not linx:
        print("未找到 linx 可执行文件，请先 cargo build --release 或传 --linx", file=sys.stderr)
        return 1
    print(f"timestamp: {meta['timestamp']}  |  stage: {meta['stage']}  |  "
          f"git: {meta['git']['short']} ({'dirty' if meta['git']['dirty'] else 'clean'})", flush=True)
    print(f"linx: {linx}  |  gc: {args.gc}  |  repeats: {args.repeats}", flush=True)

    c_gcs = [g.strip() for g in args.c_gcs.split(",") if g.strip()]
    tools = prepare(linx, cases, c_gcs)
    gcs = [g.strip() for g in args.interp_gcs.split(",") if g.strip()]
    if not gcs:
        gcs = [args.gc] if args.gc == "off" else [args.gc, "off"]
    for gc in gcs:
        tools[f"Linx 解释({gc})"] = {
            c: [linx, "run", f"--gc={gc}", str(BUILD / f"{c}.linx")] for c in cases
        }

    results = {}
    for case in cases:
        print(f"\n=== {case} (expected {EXPECTED.get(case, '?' )}) ===", flush=True)
        results[case] = {}
        for name, spec in tools.items():
            cmd = spec.get(case) if isinstance(spec, dict) else spec + [case]
            if not cmd:
                continue
            med, out, stats = measure(cmd, args.repeats, case, name, args.gc_stats)
            if med is None:
                print(f"  {name:22s} FAIL  {out}", flush=True)
                results[case][name] = {"ms": None, "out": out}
                continue
            ok = (EXPECTED.get(case) is None or out == EXPECTED[case])
            print(f"  {name:22s} {med*1000:10.2f} ms   out={out} {'OK' if ok else 'MISMATCH'}", flush=True)
            if args.gc_stats and stats:
                for line in stats.splitlines():
                    print(f"      {line}", flush=True)
            results[case][name] = {"ms": med * 1000, "out": out, "ok": ok}

    print("\n=== 相对 C -O2 倍率（几何平均） ===", flush=True)
    ratios = {}
    for name in tools:
        rs = [results[c][name]["ms"] / results[c]["C -O2"]["ms"]
              for c in cases
              if results[c].get(name, {}).get("ms") and results[c].get("C -O2", {}).get("ms")]
        if rs:
            ratios[name] = geo_mean(rs)
            print(f"  {name:22s} {ratios[name]:8.2f}x", flush=True)

    c_targets = [k for k in ratios if k.startswith("Linx→C(")]
    c_best = min(c_targets, key=lambda k: ratios[k]) if c_targets else None
    tiers = {}
    for target in ["Linx 解释(" + args.gc + ")", c_best]:
        if not target or target not in ratios:
            continue
        print(f"\n{target} 分档判定：", flush=True)
        tiers[target] = {}
        for label, ref, limit in TIERS:
            if ref in ratios:
                rel = ratios[target] / ratios[ref]
                tiers[target][label] = {
                    "ratio": round(rel, 3), "limit": limit, "pass": rel <= limit}
                print(f"  {label:12s}: {rel:7.2f}x {ref}  (阈值 {limit}x) -> "
                      f"{'达标' if rel <= limit else '未达标'}", flush=True)

    payload = {
        "meta": meta,
        "linx": linx,
        "gc": args.gc,
        "repeats": args.repeats,
        "cases": cases,
        "results": results,
        "ratios": ratios,
        "tiers": tiers,
    }
    outputs = []
    if args.json:
        p = Path(args.json)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        outputs.append(p)
    if not args.no_archive:
        p = BENCH / "results" / archive_name("bench", args.stage, meta)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        outputs.append(p)
    for p in outputs:
        print(f"已归档 {p}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
