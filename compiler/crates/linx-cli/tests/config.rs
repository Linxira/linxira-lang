//! `linx.toml` 的 GC 策略联动测试。

use std::io::Write;
use std::process::{Command, Stdio};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_linx")
}

fn run_in(dir: &std::path::Path, args: &[&str], stdin: &str) -> std::process::Output {
    let mut child = Command::new(bin())
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("启动 linx");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn linx_toml_gc_policy_is_used_and_cli_overrides() {
    let dir = std::env::temp_dir().join(format!("linx_cfg_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("linx.toml"),
        "[runtime]\n# 注释\ngc = \"generational\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("main.linx"),
        "module main\n\nfn main() {\n    println(\"ok\")\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("app.lin"),
        "module app @safe\n\nfn main() {\n    println(\"lin\")\n}\n",
    )
    .unwrap();

    let out = run_in(&dir, &["run", "--gc-stats", "main.linx"], "");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stdout={stdout} stderr={stderr}");
    assert!(stdout.contains("ok"), "{stdout}");
    assert!(
        stderr.contains("policy=generational"),
        "应使用 linx.toml 的 generational：{stderr}"
    );

    let out = run_in(
        &dir,
        &["run", "--gc=mark-sweep", "--gc-stats", "main.linx"],
        "",
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(
        stderr.contains("policy=mark-sweep"),
        "显式 --gc 应覆盖配置：{stderr}"
    );

    // `.lin` 仍固定无 GC，配置不会改变档位语义
    let out = run_in(&dir, &["run", "--gc-stats", "app.lin"], "");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stdout={stdout} stderr={stderr}");
    assert!(stderr.contains("policy=off"), "{stderr}");

    // REPL 从当前目录的 linx.toml 取默认策略
    let out = run_in(&dir, &["repl", "--gc-stats"], ":gc\n:q\n");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(
        stderr.contains("policy=generational"),
        "REPL 应读取当前目录的 linx.toml：{stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
