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
