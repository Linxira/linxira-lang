//! 所有权/借用检查与跨模块类型解析的 CLI 端到端测试。

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("定位仓库根目录")
}

fn linx(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_linx"))
        .current_dir(repo_root())
        .args(args)
        .output()
        .expect("运行 linx")
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "linx_cli_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).expect("创建临时目录");
    dir
}

fn write(dir: &PathBuf, name: &str, src: &str) -> String {
    let p = dir.join(name);
    fs::write(&p, src).expect("写入临时文件");
    p.to_string_lossy().into_owned()
}

#[test]
fn ownership_example_checks_and_runs() {
    let chk = linx(&["check", "examples/ownership.lin"]);
    assert!(chk.status.success(), "{}", stderr(&chk));
    assert!(stdout(&chk).contains("ok examples/ownership.lin"), "{}", stdout(&chk));

    let run = linx(&["run", "examples/ownership.lin"]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(
        stdout(&run),
        "data=[7, 7, 7]\nborrow=7\nmoved=7\nscoped=[9, 7, 7]\nafter=[9, 8, 7]\n"
    );
}

#[test]
fn move_error_blocks_lin_but_not_base_linx() {
    let dir = temp_dir("move");
    let body = r#"fn main() {
    let s = "hello"
    let t = s
    let n = s.len()
    println("{t} {n}")
}
"#;
    let lin = write(&dir, "bad.lin", &format!("module bad @safe\n\n{body}"));
    let out = linx(&["check", &lin]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("E-MOVE-USE"), "{err}");
    assert!(err.contains(":6:"), "应定位到使用已移动变量的行：{err}");

    // 同一个程序在 .linx（base 档，带 GC）不启用所有权/借用检查
    let linx_base = write(&dir, "bad.linx", &format!("module bad\n\n{body}"));
    let out = linx(&["check", &linx_base]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("ok"), "{}", stdout(&out));

    // .linx 显式选择 checked 层级时同样启用借用检查
    let linx_checked = write(
        &dir,
        "bad_checked.linx",
        &format!("module bad_checked @tier(checked)\n\n{body}"),
    );
    let out = linx(&["check", &linx_checked]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(stderr(&out).contains("E-MOVE-USE"), "{}", stderr(&out));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cross_module_signatures_are_checked_end_to_end() {
    let dir = temp_dir("deps");
    write(
        &dir,
        "a.lin",
        r#"module a @safe

pub const LIMIT: i64 = 10

pub fn add(x: i64, y: i64) -> i64 {
    return x + y
}
"#,
    );
    let b_bad = write(
        &dir,
        "b.lin",
        r#"module b @safe

import "a.lin" as m

fn main() {
    let n: i64 = m::add("oops", 2)
    let t: i64 = m::LIMIT + 1
    println("{n} {t}")
}
"#,
    );
    let out = linx(&["check", &b_bad]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("E-ARG-TYPE"), "{err}");
    assert!(err.contains("m::add"), "诊断应指明跨模块调用：{err}");

    let b_ok = write(
        &dir,
        "b_ok.lin",
        r#"module b_ok @safe

import "a.lin" as m

fn main() {
    let n: i64 = m::add(1, 2)
    let t: i64 = m::LIMIT + 1
    println("{n} {t}")
}
"#,
    );
    let out = linx(&["check", &b_ok]);
    assert!(out.status.success(), "{}", stderr(&out));

    let b_missing = write(
        &dir,
        "b_missing.lin",
        "module b_missing @safe\n\nimport \"nope.lin\"\n\nfn main() {\n    println(\"x\")\n}\n",
    );
    let out = linx(&["check", &b_missing]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(stderr(&out).contains("E-IMPORT-READ"), "{}", stderr(&out));
    let _ = fs::remove_dir_all(&dir);
}
