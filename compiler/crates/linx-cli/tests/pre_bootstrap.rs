//! RFC 0004 §4 Stage 0 验收清单（自举前基线）的自动化直接证据。
//!
//! 对应目标：「语法丰富 + 自举前全部内容开发完，然后尝试第一次自举编译器（不做编译器自建）」。
//! 本文件把 RFC 0004 §4 的验收条款逐条落为可执行断言，避免只凭文字声明。

use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_linx")
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn collect_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            collect_sources(&p, out);
        } else if matches!(p.extension().and_then(|s| s.to_str()), Some("lin" | "linx")) {
            out.push(p);
        }
    }
}

/// RFC 0004 §4 Stage 0：「全部示例 `linx check` 通过」。
#[test]
fn acceptance_all_examples_pass_check() {
    let examples = root().join("examples");
    let mut files = Vec::new();
    collect_sources(&examples, &mut files);
    files.sort();
    assert!(files.len() >= 38, "示例数量异常：{}", files.len());
    let args: Vec<String> = files
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    let out = Command::new(bin()).arg("check").args(&args).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "存在未通过 check 的示例：\nstdout={stdout}\nstderr={stderr}"
    );
    assert_eq!(stdout.lines().filter(|l| l.starts_with("ok ")).count(), files.len());
}

/// RFC 0004 §4 Stage 0：「`linx run` 可运行双档基本形式」。
#[test]
fn acceptance_dual_tier_run_basic_forms() {
    let r = root();
    for gc in ["mark-sweep", "generational", "off"] {
        let out = Command::new(bin())
            .args(["run", &format!("--gc={gc}"), "examples/hello.linx"])
            .current_dir(&r)
            .output()
            .unwrap();
        assert!(out.status.success(), "--gc={gc}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("hello"),
            "--gc={gc} 输出异常"
        );
    }
    let out = Command::new(bin())
        .args(["run", "--gc=off", "examples/forms/nogc/f11_control_ext.lin"])
        .current_dir(&r)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!String::from_utf8_lossy(&out.stdout).is_empty());
}

/// 结构化并发与有界 `Chan` 挂起/唤醒（cap=1 背压）端到端。
#[test]
fn acceptance_structured_concurrency_backpressure() {
    let out = Command::new(bin())
        .args(["run", "examples/ringbuf.linx"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "sum of squares = 328350"
    );
}

/// `proved` 最小 LIA 验证与 `.lin` 内核档验收：零信任条目。
#[test]
fn acceptance_proved_kernel_arithmetic() {
    let out = Command::new(bin())
        .args(["verify", "examples/proved_arith.lin"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("proved=7 admitted=0 failed=0 unsupported=0"), "{stdout}");
    assert!(!stdout.contains("trust:"), "{stdout}");
    let q = Command::new(bin())
        .args(["verify", "examples/proved_quant.lin"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(q.status.success(), "{}", String::from_utf8_lossy(&q.stdout));
    assert!(
        String::from_utf8_lossy(&q.stdout).contains("proved=5 admitted=0 failed=0 unsupported=0"),
        "{}",
        String::from_utf8_lossy(&q.stdout)
    );
}

/// 自举前工具链入口齐备（诊断 JSON / C 后端 / LSP / REPL / DAP / 调试 / verify）。
#[test]
fn acceptance_toolchain_entrypoints_present() {
    let out = Command::new(bin()).arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&out.stdout);
    for cmd in [
        "parse", "check", "run", "build", "debug", "repl", "lsp", "dap", "verify",
    ] {
        assert!(help.contains(&format!("linx {cmd}")), "缺少子命令 {cmd}：\n{help}");
    }
    let json = Command::new(bin())
        .args(["check", "--format=json", "examples/hello.linx"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(json.status.success());
    assert_eq!(String::from_utf8_lossy(&json.stdout).trim(), "[]");
}

/// 增量三色 GC 与暂停预算（RFC 0004 §2.1 运行时）。
#[test]
fn acceptance_incremental_gc_pause_budget() {
    let out = Command::new(bin())
        .args(["run", "--gc=incremental", "--gc-stats", "examples/gc_stress.linx"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("policy=incremental"), "{stderr}");
    assert!(stderr.contains("slices=") && stderr.contains("max_pause_us="), "{stderr}");
}

/// C 后端泛型容器/Result/Map/数组传参与精确根表 GC 运行时。
#[test]
fn acceptance_c_backend_generics_map_and_gc() {
    let dir = std::env::temp_dir().join(format!("linx_acc_c_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("acc.linx");
    let c = dir.join("acc.c");
    std::fs::write(
        &src,
        r#"module acc

fn sum_arr(a: [i64; 3]) -> i64 {
    return a[0] + a[1] + a[2]
}

fn main() {
    let arr = [1, 2, 3]
    let s = sum_arr(arr)
    var vs: Vec<string> = Vec::new()
    vs.push("a")
    let first = vs.first().unwrap_or("none")
    var m: Map<string, i64> = Map::new()
    m.insert("k", 7)
    let v = m.get("k").unwrap_or(0)
    let r: Result<i64, string> = Ok(5)
    let n = r.unwrap_or(0)
    println("s={s} first={first} v={v} n={n}")
}
"#,
    )
    .unwrap();
    let out = Command::new(bin())
        .args([
            "build",
            "--emit=c",
            "--gc=mark-sweep",
            "-o",
            c.to_string_lossy().as_ref(),
            src.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c_src = std::fs::read_to_string(&c).unwrap();
    assert!(c_src.contains("linx_gc_collect") && c_src.contains("linx_map_new"), "{c_src}");
    if let Ok(v) = Command::new("gcc").arg("--version").output() {
        if v.status.success() {
            let exe = dir.join(if cfg!(windows) { "acc.exe" } else { "acc" });
            let cc = Command::new("gcc")
                .args(["-std=c11", "-O0", c.to_string_lossy().as_ref(), "-o", exe.to_string_lossy().as_ref()])
                .output()
                .unwrap();
            assert!(cc.status.success(), "{}", String::from_utf8_lossy(&cc.stderr));
            let run = Command::new(&exe).output().unwrap();
            assert!(run.status.success());
            assert_eq!(
                String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n").trim(),
                "s=6 first=a v=7 n=5"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// LSP 无损 CST 与表达式级错误恢复（由 `linx-syntax` CST 单测与 LSP 协议测试覆盖）。
#[test]
fn acceptance_lsp_cst_entrypoint() {
    let out = Command::new(bin()).arg("lsp").arg("--help").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let help = Command::new(bin()).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&help.stdout).contains("linx lsp"));
}

/// 第一次自举编译器试验（非自建）：stage0 编译带载荷枚举与 match 到 C。
#[test]
fn acceptance_stage0_bootstrap_trial() {
    let dir = std::env::temp_dir().join(format!("linx_acc_stage0_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prog = root().join("bootstrap/stage0/tiny_compiler.linx");
    let src = dir.join("prog.linx");
    std::fs::write(
        &src,
        r#"enum Shape { Dot, Circle(i64), Rect { w: i64, h: i64 } }
fn area(s: Shape) -> i64 {
    let a = match s {
        Shape::Dot => 0,
        Shape::Circle(r) => r * r,
        Shape::Rect { w, h } => w * h,
    }
    return a
}
fn main() {
    let s1 = Shape::Circle(3)
    let s2 = Shape::Rect { w: 2, h: 5 }
    let a1 = area(s1)
    let a2 = area(s2)
    print a1 + a2
}
"#,
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["run", prog.to_string_lossy().as_ref(), "--", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c = String::from_utf8_lossy(&out.stdout);
    assert!(c.contains("typedef struct Shape") && c.contains("Shape __ma = s;"), "{c}");
    if let Ok(v) = Command::new("gcc").arg("--version").output() {
        if v.status.success() {
            let c_path = dir.join("prog.c");
            std::fs::write(&c_path, c.as_ref()).unwrap();
            let exe = dir.join("prog.exe");
            let cc = Command::new("gcc")
                .args(["-std=c11", "-O0", c_path.to_string_lossy().as_ref(), "-o", exe.to_string_lossy().as_ref()])
                .output()
                .unwrap();
            assert!(cc.status.success(), "{}", String::from_utf8_lossy(&cc.stderr));
            let run = Command::new(&exe).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "19");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
