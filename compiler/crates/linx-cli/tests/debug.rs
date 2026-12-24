//! `linx debug` CLI 集成测试（会话快照 / 事件流 / 错误处理）。

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("定位仓库根目录")
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_linx")
}

fn temp_script(name: &str, body: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "linx_debug_test_{}_{}.cmds",
        std::process::id(),
        name
    ));
    fs::write(&path, body).expect("写临时脚本");
    path
}

fn run_debug(name: &str, script_body: &str, extra_args: &[&str]) -> (Output, PathBuf) {
    let script = temp_script(name, script_body);
    let mut cmd = Command::new(bin());
    cmd.current_dir(repo_root());
    cmd.arg("debug");
    for a in extra_args {
        cmd.arg(a);
    }
    cmd.arg("--script").arg(&script);
    cmd.arg("examples/hello.linx");
    let out = cmd.output().expect("运行 linx debug");
    (out, script)
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

#[test]
fn script_hits_breakpoint_and_prints_locals() {
    let (out, script) = run_debug(
        "locals",
        "# 行断点 + 变量查看\n\
         break examples/hello.linx:18\n\
         continue\n\
         print who\n\
         locals\n\
         continue\n",
        &[],
    );
    let _ = fs::remove_file(&script);
    let stdout = stdout_of(&out);
    assert!(
        out.status.success(),
        "exit={:?} stderr={}",
        out.status.code(),
        stderr_of(&out)
    );
    assert!(
        stdout.contains("Breakpoint 1: examples/hello.linx:18"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Breakpoint 1, main at examples/hello.linx:18 (hit 1)"),
        "{stdout}"
    );
    assert!(stdout.contains("  18 |     var sum = 0"), "{stdout}");
    assert!(stdout.contains("\nworld\n"), "{stdout}");
    assert!(stdout.contains("who: string = \"world\""), "{stdout}");
    assert!(stdout.contains("xs: array = [1, 2, 3, 4, 5]"), "{stdout}");
    // 程序在断点之后继续运行到结束
    assert!(stdout.contains("sum = 15"), "{stdout}");
    assert!(stdout.contains("10 / 2 = 5"), "{stdout}");
}

#[test]
fn trace_events_are_pure_ndjson() {
    let (out, script) = run_debug(
        "trace",
        "break examples/hello.linx:18\n\
         continue\n\
         print who\n\
         quit\n",
        &["--trace-events"],
    );
    let _ = fs::remove_file(&script);
    let stdout = stdout_of(&out);
    assert!(out.status.success(), "stderr={}", stderr_of(&out));
    for line in stdout.lines() {
        assert!(
            line.starts_with('{') && line.ends_with('}'),
            "非 NDJSON 行: {line}\n全部输出:\n{stdout}"
        );
    }
    assert!(stdout.contains("\"event\":\"session-started\""), "{stdout}");
    assert!(stdout.contains("\"event\":\"output\""), "{stdout}");
    assert!(stdout.contains("\"text\":\"hello, world\\n\""), "{stdout}");
    assert!(
        stdout.contains(
            "\"event\":\"breakpoint-hit\",\"id\":1,\"hits\":1,\"fn\":\"main\",\"file\":\"examples/hello.linx\",\"line\":18"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("\"event\":\"eval\",\"expr\":\"who\",\"value\":\"world\""),
        "{stdout}"
    );
    assert!(
        stdout.contains("\"event\":\"exited\",\"code\":0"),
        "{stdout}"
    );
    // quit 之后目标程序不再继续，不应出现后续输出
    assert!(!stdout.contains("sum = 15"), "{stdout}");
}

#[test]
fn step_into_and_backtrace_and_args() {
    let (out, script) = run_debug(
        "step",
        "break examples/hello.linx:25\n\
         continue\n\
         step\n\
         bt\n\
         args\n\
         quit\n",
        &[],
    );
    let _ = fs::remove_file(&script);
    let stdout = stdout_of(&out);
    assert!(out.status.success(), "stderr={}", stderr_of(&out));
    assert!(
        stdout.contains("Breakpoint 1, main at examples/hello.linx:25 (hit 1)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("divide at examples/hello.linx:6"),
        "{stdout}"
    );
    assert!(
        stdout.contains("> #0  divide  [.linx · base]  at examples/hello.linx:6"),
        "{stdout}"
    );
    assert!(
        stdout.contains("  #1  main  [.linx · base]  at examples/hello.linx:25"),
        "{stdout}"
    );
    assert!(stdout.contains("a: i64 = 10  (var)"), "{stdout}");
    assert!(stdout.contains("b: i64 = 2  (var)"), "{stdout}");
    assert!(!stdout.contains("10 / 2 = 5"), "{stdout}");
}

#[test]
fn conditional_breakpoint_and_hits() {
    let (out, script) = run_debug(
        "cond",
        "break examples/hello.linx:20 if x > 2\n\
         continue\n\
         print x\n\
         continue\n\
         print x\n\
         continue\n\
         print x\n\
         continue\n",
        &[],
    );
    let _ = fs::remove_file(&script);
    let stdout = stdout_of(&out);
    assert!(out.status.success(), "stderr={}", stderr_of(&out));
    assert!(
        stdout.contains("Breakpoint 1: examples/hello.linx:20 if x > 2"),
        "{stdout}"
    );
    assert!(stdout.contains("(hit 1)"), "{stdout}");
    assert!(stdout.contains("(hit 2)"), "{stdout}");
    assert!(stdout.contains("(hit 3)"), "{stdout}");
    for v in ["3", "4", "5"] {
        assert!(
            stdout.lines().any(|l| l == v),
            "缺少 print 输出 {v}:\n{stdout}"
        );
    }
    assert!(stdout.contains("sum = 15"), "{stdout}");
}

#[test]
fn script_error_exits_2_unless_keep_going() {
    let body = "break examples/hello.linx:18\n\
                continue\n\
                bogus\n\
                continue\n";
    let (out, script) = run_debug("err", body, &[]);
    let _ = fs::remove_file(&script);
    assert_eq!(out.status.code(), Some(2), "stdout={}", stdout_of(&out));
    let stdout = stdout_of(&out);
    assert!(stdout.contains("error: 未知命令 `bogus`"), "{stdout}");
    assert!(!stdout.contains("sum = 15"), "{stdout}");

    let (out2, script2) = run_debug("err_keep", body, &["--keep-going"]);
    let _ = fs::remove_file(&script2);
    let stdout2 = stdout_of(&out2);
    assert!(out2.status.success(), "stderr={}", stderr_of(&out2));
    assert!(stdout2.contains("error: 未知命令 `bogus`"), "{stdout2}");
    assert!(stdout2.contains("sum = 15"), "{stdout2}");
}

#[test]
fn stop_on_entry_and_tui_renders_five_panes() {
    let (out, script) = run_debug("entry", "print 1 + 2\nquit\n", &["--stop-on-entry"]);
    let _ = fs::remove_file(&script);
    let stdout = stdout_of(&out);
    assert!(out.status.success(), "stderr={}", stderr_of(&out));
    assert!(
        stdout.contains("Entered main at examples/hello.linx:13"),
        "{stdout}"
    );
    assert!(stdout.lines().any(|l| l == "3"), "{stdout}");

    let out = Command::new(bin())
        .current_dir(repo_root())
        .args(["debug", "--ui=tui", "--stop-on-entry", "examples/hello.linx"])
        .output()
        .expect("运行 linx debug");
    assert!(out.status.success(), "stderr={}", stderr_of(&out));
    let tui = stdout_of(&out);
    for pane in ["源码 ·", "变量 / 监视", "调用栈", "断点", "Entered main"] {
        assert!(tui.contains(pane), "TUI 输出缺少 `{pane}`：\n{tui}");
    }
    assert!(tui.contains("命令 (help"), "{tui}");
}

#[test]
fn print_rejects_side_effects_without_allow_call() {
    let (out, script) = run_debug(
        "impure",
        "break examples/hello.linx:25\n\
         continue\n\
         print divide(10, 2)\n\
         continue\n",
        &[],
    );
    let _ = fs::remove_file(&script);
    let stdout = stdout_of(&out);
    assert_eq!(out.status.code(), Some(2), "stdout={stdout}");
    assert!(stdout.contains("可能有副作用"), "{stdout}");
    assert!(stdout.contains("--allow-call"), "{stdout}");
}
