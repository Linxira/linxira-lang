//! `linx build --emit=c` 最小 C 后端测试。

use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_linx")
}

const SRC: &str = r#"module build_scalar

fn add(a: i64, b: i64) -> i64 {
    return a + b
}

fn main() {
    var sum = 0
    var i = 1
    while i <= 3 {
        sum = add(sum, i)
        i += 1
    }
    println(sum)
}
"#;

#[test]
fn build_emits_c_for_scalar_subset() {
    let dir = std::env::temp_dir().join(format!("linx_build_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_scalar.linx");
    std::fs::write(&src, SRC).unwrap();
    let out = Command::new(bin())
        .args(["build", "--emit=c", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stdout={stdout} stderr={stderr}");
    for needle in [
        "#include <stdint.h>",
        "static int64_t add(int64_t a, int64_t b);",
        "static int64_t add(int64_t a, int64_t b) {",
        "return ((a) + (b));",
        "int main(void) {",
        "int64_t sum = 0;",
        "while (((i) <= (3))) {",
        "sum = add(sum, i);",
        "i += 1;",
        "printf(\"%lld\\n\", (long long)(sum));",
    ] {
        assert!(stdout.contains(needle), "缺少 `{needle}`：\n{stdout}");
    }

    // -o 写入文件
    let out_path = dir.join("out.c");
    let out2 = Command::new(bin())
        .args([
            "build",
            "--emit=c",
            "-o",
            out_path.to_string_lossy().as_ref(),
            src.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    assert!(out2.status.success(), "{}", String::from_utf8_lossy(&out2.stderr));
    let written = std::fs::read_to_string(&out_path).unwrap();
    assert!(written.contains("int main(void)"), "{written}");

    // 不支持的构造给出明确错误（不静默生成错误代码）
    let bad = dir.join("build_bad.linx");
    std::fs::write(&bad, "module build_bad\nstruct P { x: i64 }\nfn main() {}\n").unwrap();
    let out3 = Command::new(bin())
        .args(["build", "--emit=c", bad.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert_eq!(out3.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out3.stderr).contains("E-BUILD-UNSUPPORTED"),
        "{}",
        String::from_utf8_lossy(&out3.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
