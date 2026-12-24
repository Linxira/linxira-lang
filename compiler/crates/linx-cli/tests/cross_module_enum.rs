//! 跨模块枚举构造/模式匹配的端到端测试（`linx check` + `linx run`）。

use std::process::Command;

#[test]
fn cross_module_enum_runs_and_matches() {
    let dir = std::env::temp_dir().join(format!("linx_enum_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("emod.linx"),
        "module emod\n\npub enum Color { Red, Rgb(i64, i64, i64) }\n",
    )
    .unwrap();
    let main_path = dir.join("euse.linx");
    std::fs::write(
        &main_path,
        "module euse\n\nimport \"emod.linx\"\n\nfn main() {\n    let c = emod::Color::Rgb(1, 2, 3)\n    match c {\n        emod::Color::Red => println(\"red\"),\n        emod::Color::Rgb(a, b, d) => println(\"{a} {b} {d}\"),\n    }\n}\n",
    )
    .unwrap();
    let path = main_path.to_string_lossy().to_string();

    let chk = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args(["check", &path])
        .output()
        .unwrap();
    assert!(chk.status.success(), "check 应通过：{}", String::from_utf8_lossy(&chk.stderr));

    let run = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args(["run", &path])
        .output()
        .unwrap();
    assert!(run.status.success(), "run 应通过：{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "1 2 3");

    let _ = std::fs::remove_dir_all(&dir);
}
