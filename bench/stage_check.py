#!/usr/bin/env python3
"""阶段性验收检测与时间戳归档（零第三方依赖）。

每次运行采集 ISO 时间戳、阶段标签、git 提交/分支/脏状态，记录每项检测的
通过情况与耗时，归档到 bench/results/stage_<timestamp>_<stage>_<sha>.json。

用法：
    python bench/stage_check.py --stage stage0
    python bench/stage_check.py --stage perf-slot
"""
import argparse
import json
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from run import ROOT, BENCH, archive_meta, archive_name, find_linx, run_cmd


def check(name, cmd, timeout=900, ok_codes=(0,)):
    t0 = time.perf_counter()
    r = run_cmd(cmd, timeout=timeout)
    dt = (time.perf_counter() - t0) * 1000
    out = (r.stdout + "\n" + r.stderr).strip()
    passed = r.returncode in ok_codes
    summary = out[-8000:]
    return {
        "name": name,
        "command": [str(c) for c in cmd],
        "pass": passed,
        "exit_code": r.returncode,
        "ms": round(dt, 2),
        "tests_passed": sum(int(x) for x in re.findall(r"test result: ok\. (\d+) passed", out)),
        "summary": summary,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--stage", default="stage0")
    ap.add_argument("--linx", default=None)
    ap.add_argument("--json", default=None)
    ap.add_argument("--no-archive", action="store_true")
    args = ap.parse_args()

    meta = archive_meta(args.stage)
    linx = find_linx(args.linx)
    print(f"timestamp: {meta['timestamp']}  |  stage: {meta['stage']}  |  "
          f"git: {meta['git']['short']} ({'dirty' if meta['git']['dirty'] else 'clean'})",
          flush=True)
    if not linx:
        print("未找到 linx 可执行文件", file=sys.stderr)
        return 1

    cargo = ["cargo", "+stable-x86_64-pc-windows-gnu", "test", "--offline",
             "--manifest-path", str(ROOT / "compiler" / "Cargo.toml")]
    checks = []
    checks.append(check("cargo test (全量，含 pre_bootstrap 阶段验收)", cargo, timeout=1200))

    examples = sorted((ROOT / "examples").rglob("*.lin")) + sorted((ROOT / "examples").rglob("*.linx"))
    checks.append(check(f"linx check 全部示例 ({len(examples)} 个)",
                        [linx, "check"] + [str(p) for p in examples]))
    checks.append(check("linx check --format=json (无状态入口)",
                        [linx, "check", "--format=json", str(ROOT / "examples" / "hello.linx")]))
    proved = ["proved_arith.lin", "proved_quant.lin", "proved_loop.lin"]
    for p in proved:
        checks.append(check(f"linx verify {p}",
                            [linx, "verify", str(ROOT / "examples" / p)]))
    cases = sorted((BENCH / "cases").glob("*.linx"))
    checks.append(check(f"linx check 基准源码 ({len(cases)} 个)",
                        [linx, "check"] + [str(p) for p in cases]))
    diff_test = ROOT / "bootstrap" / "stage1" / "diff_test.py"
    if diff_test.exists():
        checks.append(check("Stage 1 与 Stage 0 差分测试", [sys.executable, str(diff_test)]))

    payload = {
        "meta": meta,
        "linx": linx,
        "checks": checks,
        "all_pass": all(c["pass"] for c in checks),
        "tests_passed": sum(c.get("tests_passed", 0) for c in checks),
    }
    for c in checks:
        status = "PASS" if c["pass"] else "FAIL"
        extra = f" ({c['tests_passed']} tests)" if c.get("tests_passed") else ""
        print(f"  [{status}] {c['name']}{extra}  {c['ms']:.0f} ms", flush=True)
        if not c["pass"]:
            print("      " + c["summary"].replace("\n", "\n      ")[:600], flush=True)

    outputs = []
    if args.json:
        p = Path(args.json)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        outputs.append(p)
    if not args.no_archive:
        p = BENCH / "results" / archive_name("stage", args.stage, meta)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
        outputs.append(p)
    for p in outputs:
        print(f"已归档 {p}")
    return 0 if payload["all_pass"] else 1


if __name__ == "__main__":
    sys.exit(main())
