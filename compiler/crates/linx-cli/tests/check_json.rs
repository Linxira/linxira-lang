//! `linx check --format=json`：无状态 JSON 诊断入口（与 LSP/文本检查同源）。

use std::process::Command;

fn linx() -> Command {
    Command::new(env!("CARGO_BIN_EXE_linx"))
}

#[test]
fn check_json_clean_example_is_empty_array() {
    let examples = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("examples")
        .join("hello.linx");
    let out = linx()
        .arg("check")
        .arg("--format=json")
        .arg(&examples)
        .output()
        .unwrap();
    assert!(out.status.success(), "干净文件应退出 0：{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.trim(), "[]", "干净文件应输出空数组：{stdout}");
}

#[test]
fn check_json_reports_diagnostics_and_exit_code() {
    let dir = std::env::temp_dir();
    let stem = format!("linx_json_probe_{}", std::process::id());
    let file = dir.join(format!("{stem}.linx"));
    let src = format!("module {stem}\n\nfn main() {{\n    let x: i64 = \"oops\"\n}}\n");
    std::fs::write(&file, &src).unwrap();
    let out = linx()
        .arg("check")
        .arg("--format=json")
        .arg(&file)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    assert_eq!(out.status.code(), Some(1), "有诊断应退出 1：{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.trim_start().starts_with('['), "应输出 JSON 数组：{stdout}");
    for needle in [
        "\"file\":",
        "\"line\":",
        "\"col\":",
        "\"severity\":\"error\"",
        "\"code\":\"E-TYPE-MISMATCH\"",
        "\"message\":",
    ] {
        assert!(stdout.contains(needle), "缺少 {needle}：{stdout}");
    }
}

#[test]
fn check_json_rejects_unknown_format() {
    let out = linx()
        .arg("check")
        .arg("--format=yaml")
        .arg("whatever.linx")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "未知格式应退出 2：{:?}", out);
}
