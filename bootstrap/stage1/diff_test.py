#!/usr/bin/env python3
"""Stage 1 与 Stage 0 差分测试（零第三方依赖）。

对覆盖范围内的错误码与行号，比对：
  Stage 0: linx check --format=json <file>
  Stage 1: linx run bootstrap/stage1/front.linx -- <file>
输出格式为 "<line> <CODE> <message>"。

用法：
    python bootstrap/stage1/diff_test.py
"""
import collections
import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LINX = ROOT / "compiler" / "target" / "release" / "linx.exe"
FRONT = ROOT / "bootstrap" / "stage1" / "front.linx"

COVERED = {
    "E-EXT-UNKNOWN", "E-MODULE-NAME", "E-TIER-UNKNOWN", "E-DISC-SET-BY-EXT",
    "E-DISCIPLINE-UNKNOWN", "E-SAFE-ONLY-LIN", "E-ATTR-PLACE", "E-ATTR-UNKNOWN",
    "E-TIER-BASE-NOGC", "E-IMPORT-NO-EXT", "E-UPWARD-IMPORT", "E-IMPORT-PATH",
    "E-IMPORT-READ",
}


def run(cmd):
    return subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=120)


def stage0(path):
    r = run([str(LINX), "check", "--format=json", str(path)])
    try:
        arr = json.loads(r.stdout)
    except json.JSONDecodeError:
        return collections.Counter(), f"Stage 0 JSON 解析失败: {r.stdout[:200]} {r.stderr[:200]}"
    return collections.Counter(
        (int(d.get("line", 0)), d["code"]) for d in arr if d.get("code") in COVERED
    ), ""


def stage1(path):
    r = run([str(LINX), "run", str(FRONT), "--", str(path)])
    if r.returncode != 0:
        return collections.Counter(), f"Stage 1 运行失败: {r.stderr.strip()[:200]}"
    pairs = []
    for line in r.stdout.splitlines():
        parts = line.split(" ", 2)
        if len(parts) < 2:
            continue
        try:
            ln = int(parts[0])
        except ValueError:
            continue
        if parts[1] in COVERED:
            pairs.append((ln, parts[1]))
    return collections.Counter(pairs), ""


def main():
    if not LINX.exists():
        print("未找到 release linx.exe，请先 cargo build --release", file=sys.stderr)
        return 1

    cases = []
    for p in sorted((ROOT / "examples").rglob("*.lin")) + sorted((ROOT / "examples").rglob("*.linx")):
        cases.append((p.relative_to(ROOT).as_posix(), p))

    tmp = Path(tempfile.mkdtemp(prefix="stage1_diff_"))
    fixtures = {
        "bad_module_name.linx": 'module wrong\nfn main() {}\n',
        "bad_ext.linx": 'module bad_ext\nimport "missing.txt"\nfn main() {}\n',
        "upward.lin": 'module upward\nimport "app.linx"\nfn main() {}\n',
        "bad_path.linx": 'module bad_path\nimport "a\\\\b.lin"\nfn main() {}\n',
        "safe_on_linx.linx": 'module safe_on_linx @safe\nfn main() {}\n',
        "tier_base_on_lin.lin": 'module tier_base_on_lin @tier(base)\nfn main() {}\n',
        "tier_unknown.linx": 'module tier_unknown @tier(nope)\nfn main() {}\n',
        "attr_place.linx": 'module attr_place @inline\nfn main() {}\n',
        "attr_unknown.linx": 'module attr_unknown @weird\nfn main() {}\n',
        "disc_on_linx.linx": 'module disc_on_linx @tier(base, discipline=owned)\nfn main() {}\n',
        "disc_unknown.lin": 'module disc_unknown @tier(discipline=magic)\nfn main() {}\n',
        "missing_import.linx": 'module missing_import\nimport "no_such_file.lin"\nfn main() {}\n',
    }
    for name, src in fixtures.items():
        p = tmp / name
        p.write_text(src, encoding="utf-8")
        cases.append((f"fixture/{name}", p))

    failed = 0
    for label, path in cases:
        c0, e0 = stage0(path)
        c1, e1 = stage1(path)
        if e0 or e1 or c0 != c1:
            failed += 1
            print(f"[FAIL] {label}")
            if e0:
                print("  " + e0)
            if e1:
                print("  " + e1)
            if c0 != c1:
                print(f"  Stage 0: {sorted(c0.items())}")
                print(f"  Stage 1: {sorted(c1.items())}")
        else:
            print(f"[PASS] {label}  ({sum(c0.values())} covered diag)")
    print(f"\n结果：{len(cases) - failed}/{len(cases)} 通过；覆盖码 {len(COVERED)} 个")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
