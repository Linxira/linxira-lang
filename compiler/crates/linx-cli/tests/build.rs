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
    std::fs::write(&bad, "module build_bad\nenum E { A }\nfn main() {}\n").unwrap();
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

#[test]
fn build_supports_if_else_and_rejects_type_errors() {
    let dir = std::env::temp_dir().join(format!("linx_build_if_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_if.linx");
    std::fs::write(
        &src,
        "module build_if\n\nfn main() {\n    let x = 3\n    if x > 2 {\n        println(x)\n    } else {\n        println(0)\n    }\n}\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["build", "--emit=c", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("if (((x) > (2))) {"), "{stdout}");
    assert!(stdout.contains("} else {"), "{stdout}");

    // 类型错误在构建前被同源检查拦截
    let bad = dir.join("build_type.linx");
    std::fs::write(
        &bad,
        "module build_type\n\nfn main() {\n    let x: i64 = \"oops\"\n}\n",
    )
    .unwrap();
    let out2 = Command::new(bin())
        .args(["build", "--emit=c", bad.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert_eq!(out2.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out2.stderr).contains("E-BUILD-CHECK"),
        "{}",
        String::from_utf8_lossy(&out2.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_println_integer_interpolation() {
    let dir = std::env::temp_dir().join(format!("linx_build_interp_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_interp.linx");
    std::fs::write(
        &src,
        "module build_interp\n\nfn main() {\n    let n = 3\n    println(\"n={n} pct=100%\")\n}\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["build", "--emit=c", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(
        stdout.contains(r#"printf("n=%lld pct=100%%\n", (long long)(n));"#),
        "{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_for_range_loop_break_continue() {
    let dir = std::env::temp_dir().join(format!("linx_build_for_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_for.linx");
    std::fs::write(
        &src,
        "module build_for\n\nfn main() {\n    var sum = 0\n    for i in 0..4 {\n        if i == 2 {\n            continue\n        }\n        sum += i\n    }\n    println(\"sum={sum}\")\n}\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["build", "--emit=c", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("int64_t __end0 = 4;"), "{stdout}");
    assert!(
        stdout.contains("for (int64_t i = 0; i < __end0; i++) {"),
        "{stdout}"
    );
    assert!(stdout.contains("continue;"), "{stdout}");
    assert!(stdout.contains("sum += i;"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_string_locals_and_interpolation() {
    let dir = std::env::temp_dir().join(format!("linx_build_str_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_str.linx");
    std::fs::write(
        &src,
        "module build_str\n\nfn main() {\n    let s = \"hello\"\n    println(s)\n    println(\"say {s}\")\n}\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["build", "--emit=c", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("const char* s = \"hello\";"), "{stdout}");
    assert!(stdout.contains(r#"printf("%s\n", s);"#), "{stdout}");
    assert!(stdout.contains(r#"printf("say %s\n", s);"#), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_string_concat_and_len() {
    let dir = std::env::temp_dir().join(format!("linx_build_cat_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_cat.linx");
    std::fs::write(
        &src,
        "module build_cat\n\nfn main() {\n    let a = \"ab\"\n    let b = \"cd\"\n    let c = a + b\n    println(c)\n    let n = c.len()\n    println(\"len={n}\")\n}\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["build", "--emit=c", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("static char* linx_concat("), "{stdout}");
    assert!(stdout.contains("const char* c = linx_concat(a, b);"), "{stdout}");
    assert!(stdout.contains(r#"printf("%s\n", c);"#), "{stdout}");
    assert!(stdout.contains("int64_t n = ((int64_t)strlen(c));"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_structs_fields_literals_and_returns() {
    let dir = std::env::temp_dir().join(format!("linx_build_struct_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_struct.linx");
    std::fs::write(
        &src,
        r#"module build_struct

struct Point { x: i64, y: i64 }

fn addp(a: Point, b: Point) -> Point {
    Point { x: a.x + b.x, y: a.y + b.y }
}

fn norm2(p: Point) -> i64 {
    p.x * p.x + p.y * p.y
}

fn main() {
    let a = Point { x: 1, y: 2 }
    var p = addp(a, Point { x: 3, y: 4 })
    p.x = p.x + 10
    let n = norm2(p)
    println("p={p.x},{p.y} norm={n}")
}
"#,
    )
    .unwrap();
    let c_path = dir.join("out.c");
    let out = Command::new(bin())
        .args([
            "build",
            "--emit=c",
            "-o",
            c_path.to_string_lossy().as_ref(),
            src.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stdout={stdout} stderr={stderr}");
    let c = std::fs::read_to_string(&c_path).unwrap();
    for needle in [
        "typedef struct Point {",
        "int64_t x;",
        "int64_t y;",
        "} Point;",
        "static Point addp(Point a, Point b);",
        "static int64_t norm2(Point p);",
        "(Point){ .x = ((((a).x)) + (((b).x))), .y = ((((a).y)) + (((b).y))) }",
        "((p).x) = ((((p).x)) + (10));",
        r#"printf("p=%lld,%lld norm=%lld\n", (long long)(((p).x)), (long long)(((p).y)), (long long)(n));"#,
    ] {
        assert!(c.contains(needle), "缺少 `{needle}`：\n{c}");
    }

    // 如果本机有 C 编译器，实际编译运行验证生成代码语义。
    if let Ok(v) = Command::new("gcc").arg("--version").output() {
        if v.status.success() {
            let exe = dir.join(if cfg!(windows) { "prog.exe" } else { "prog" });
            let cc = Command::new("gcc")
                .args([
                    "-std=c11",
                    "-O0",
                    c_path.to_string_lossy().as_ref(),
                    "-o",
                    exe.to_string_lossy().as_ref(),
                ])
                .output()
                .unwrap();
            assert!(
                cc.status.success(),
                "gcc 编译失败：{}",
                String::from_utf8_lossy(&cc.stderr)
            );
            let run = Command::new(&exe).output().unwrap();
            assert!(run.status.success(), "运行失败");
            assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "p=14,6 norm=232");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
