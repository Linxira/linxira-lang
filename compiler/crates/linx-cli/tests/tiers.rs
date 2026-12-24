//! 双档 CLI 行为：`.lin` 可运行/可调试且固定无 GC；`.linx` 可选 GC 策略。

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

#[test]
fn run_lin_uses_no_gc_and_linx_uses_gc() {
    let ng = linx(&[
        "run",
        "--gc-stats",
        "examples/forms/nogc/f05_collections_strings.lin",
    ]);
    assert!(ng.status.success(), "{}", stderr(&ng));
    assert!(stdout(&ng).contains("trim=Linxira,Lang joined=a-b-c"), "{}", stdout(&ng));
    assert!(stderr(&ng).contains("policy=off collections=0"), "{}", stderr(&ng));

    let gc = linx(&["run", "--gc-stats", "examples/forms/gc/f05_collections_strings.linx"]);
    assert!(gc.status.success(), "{}", stderr(&gc));
    assert_eq!(stdout(&gc), stdout(&ng), "双档输出应一致");
    assert!(stderr(&gc).contains("policy=mark-sweep"), "{}", stderr(&gc));
    assert!(stderr(&gc).contains("allocs="), "{}", stderr(&gc));
}

#[test]
fn run_lin_rejects_gc_policy_flag() {
    let out = linx(&[
        "run",
        "--gc=mark-sweep",
        "examples/forms/nogc/f01_values.lin",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).is_empty(), "不应有程序输出：{}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("E-RUN-GC-POLICY"), "{err}");
    assert!(err.contains("无 GC 档"), "{err}");
}

#[test]
fn run_lin_still_checks_types_and_rules() {
    let dir = std::env::temp_dir();
    let path = dir.join(format!("linx_tiers_bad_{}.lin", std::process::id()));
    fs::write(
        &path,
        "module linx_tiers_bad\n\nimport \"other.linx\"\n\nfn main() {\n    let x: i64 = \"oops\"\n}\n",
    )
    .unwrap();
    let out = linx(&["run", path.to_str().unwrap()]);
    let _ = fs::remove_file(&path);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("E-UPWARD-IMPORT"), "{err}");
    assert!(err.contains("E-TYPE-MISMATCH"), "{err}");
}

#[test]
fn debug_works_on_lin_with_checked_tier_label() {
    let script = std::env::temp_dir().join(format!(
        "linx_tiers_debug_{}.cmds",
        std::process::id()
    ));
    fs::write(
        &script,
        "break examples/forms/nogc/f01_values.lin:18\n\
         continue\n\
         bt\n\
         print a\n\
         quit\n",
    )
    .unwrap();
    let out = linx(&[
        "debug",
        "--script",
        script.to_str().unwrap(),
        "examples/forms/nogc/f01_values.lin",
    ]);
    let _ = fs::remove_file(&script);
    let text = stdout(&out);
    assert!(out.status.success(), "stderr={}\nstdout={text}", stderr(&out));
    assert!(text.contains("Breakpoint 1, main at examples/forms/nogc/f01_values.lin:18"), "{text}");
    assert!(text.contains("[.lin · checked]"), "调用栈应标注 .lin · checked：{text}");
    assert!(text.lines().any(|l| l == "7"), "print a 应输出 7：{text}");
}

#[test]
fn debug_lin_rejects_gc_flag() {
    let out = linx(&[
        "debug",
        "--gc=mark-sweep",
        "examples/forms/nogc/f01_values.lin",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("E-DEBUG-GC-POLICY"), "{}", stderr(&out));
}

#[test]
fn generational_gc_is_selectable_and_reported() {
    let out = linx(&[
        "run",
        "--gc=generational",
        "--gc-stats",
        "examples/gc_stress.linx",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("kept = 2000"), "{}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("policy=generational"), "{err}");
    assert!(err.contains("minor="), "{err}");
    assert!(err.contains("major="), "{err}");
    assert!(err.contains("promoted="), "{err}");

    let lin = linx(&[
        "run",
        "--gc=generational",
        "examples/forms/nogc/f01_values.lin",
    ]);
    assert_eq!(lin.status.code(), Some(1));
    assert!(stderr(&lin).contains("E-RUN-GC-POLICY"), "{}", stderr(&lin));
}
