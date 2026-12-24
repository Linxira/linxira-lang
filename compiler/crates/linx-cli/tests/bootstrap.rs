//! 第一次自举编译器试验（用 Linxira 写的 stage0 微型表达式→C 编译器）。
//! 注意：不是编译器自建；验证 Linxira 能表达递归下降解析与代码生成。

use std::path::Path;
use std::process::Command;

#[test]
fn stage0_tiny_compiler_runs_and_emits_c() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../bootstrap/stage0/tiny_compiler.linx");
    let chk = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args(["check", path.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check 应通过：{}",
        String::from_utf8_lossy(&chk.stderr)
    );
    let out = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args(["run", path.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "run 失败：{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("#include <stdio.h>"), "{stdout}");
    assert!(stdout.contains("int main(void) {"), "{stdout}");
    assert!(
        stdout.contains("((1 + (2 * ((3 - 1)))))"),
        "应把 1 + 2 * (3 - 1) 按优先级降为 C 表达式：{stdout}"
    );
}
