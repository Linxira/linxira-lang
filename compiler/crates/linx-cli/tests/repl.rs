//! `linx repl`：管道输入下的持久求值、条目定义与 `:` 命令。

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run_repl(args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_linx"))
        .arg("repl")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn repl_persists_bindings_expressions_and_items() {
    let input = "\
let x = 10
x + 5
var y = x * 2
y += 1
y
fn twice(n: i64) -> i64 { return n * 2 }
twice(y)
struct P { x: i64, y: i64 }
impl P { fn sum(&self) -> i64 { return self.x + self.y } }
let p = P { x: 3, y: 4 }
p.sum()
println(\"out: {y}\")
";
    let out = run_repl(&[], input);
    assert!(out.status.success(), "REPL 应退出 0：{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    for needle in [
        "x = 10",
        "15",
        "y = 20",
        "21",
        "defined: twice",
        "42",
        "defined: P",
        "defined: P::sum",
        "p = P { x: 3, y: 4 }",
        "7",
        "out: 21",
    ] {
        assert!(stdout.contains(needle), "REPL 输出缺少 `{needle}`：\n{stdout}");
    }
}

#[test]
fn repl_meta_commands_and_errors_continue() {
    let input = "\
let a = [1, 2, 3]
:vars
1 / 0
2 + 2
:clear
:vars
:gc
:help
:q
9 + 9
";
    let out = run_repl(&[], input);
    assert!(out.status.success(), "REPL 出错不应改变退出码：{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("a = [1, 2, 3]"), "{stdout}");
    assert!(stdout.contains("4"), "错误后应继续求值：{stdout}");
    assert!(stdout.contains("bindings cleared"), "{stdout}");
    assert!(stdout.contains("(no bindings)"), "{stdout}");
    assert!(stdout.contains("[gc] policy=mark-sweep"), "{stdout}");
    assert!(stdout.contains("REPL 命令"), "{stdout}");
    assert!(stderr.contains("整数除以零"), "{stderr}");
    assert!(!stdout.contains("18"), ":q 后不应继续求值：{stdout}");
}

#[test]
fn repl_gc_strategy_and_script_flag() {
    let input = "\
let a = [1, 2, 3]
let b = a.len()
:gc
b
";
    let out = run_repl(&["--gc=generational", "--gc-stats"], input);
    assert!(out.status.success(), "{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("b = 3"), "{stdout}");
    assert!(stderr.contains("policy=generational"), "{stderr}");
    assert!(stderr.contains("minor="), "{stderr}");
    assert!(stdout.contains("policy=generational"), "{stdout}");

    // --script 读取文件
    let dir = std::env::temp_dir();
    let script = dir.join(format!("linx_repl_{}.cmds", std::process::id()));
    std::fs::write(&script, "let n = 6\nn * 7\n:q\n").unwrap();
    let out = run_repl(&["--script", script.to_str().unwrap()], "");
    let _ = std::fs::remove_file(&script);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("42"), "script 模式应执行文件内容：{stdout}");

    let bad = run_repl(&["--gc=bogus"], "1\n");
    assert_eq!(bad.status.code(), Some(2), "未知 GC 策略应退出 2");
}

#[test]
fn repl_multiline_history_complete_and_load() {
    let dir = std::env::temp_dir();
    let lib = dir.join(format!("linx_repl_load_{}.linx", std::process::id()));
    std::fs::write(
        &lib,
        "fn add(\n    a: i64,\n    b: i64,\n) -> i64 {\n    return a + b\n}\nlet base = 10\n",
    )
    .unwrap();
    let input = format!(
        "let x = (1 +\n2)\nx * 3\n:history\n:complete ba\n:load {}\nadd(base, 5)\n:complete ba\n:q\n",
        lib.to_string_lossy()
    );
    let out = run_repl(&[], &input);
    let _ = std::fs::remove_file(&lib);
    assert!(out.status.success(), "{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    for needle in [
        "x = 3",
        "9",
        "1  let x = (1 + 2)",
        "loaded ",
        "defined: add",
        "base = 10",
        "15",
        "base",
    ] {
        assert!(stdout.contains(needle), "REPL 多行/加载输出缺少 `{needle}`：\n{stdout}");
    }
}
