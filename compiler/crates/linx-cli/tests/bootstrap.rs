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
    assert!(stdout.contains("int64_t a = 2;"), "{stdout}");
    assert!(stdout.contains("int64_t b = 3;"), "{stdout}");
    assert!(
        stdout.contains("(a + (b * 2))"),
        "应把 let/print 语句与表达式按优先级降为 C：{stdout}"
    );
}

#[test]
fn stage0_compiler_reads_source_file_from_args() {
    let dir = std::env::temp_dir().join(format!("linx_stage0_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let expr = dir.join("expr.txt");
    std::fs::write(&expr, "1 + 2 * 3\n").unwrap();
    let prog = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../bootstrap/stage0/tiny_compiler.linx");
    let out = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args([
            "run",
            prog.to_string_lossy().as_ref(),
            "--",
            expr.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("((1 + (2 * 3)))"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stage0_compiles_functions_control_flow_and_expressions() {
    let dir = std::env::temp_dir().join(format!("linx_stage0_ctrl_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prog = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../bootstrap/stage0/tiny_compiler.linx");
    let src = dir.join("prog.linx");
    std::fs::write(
        &src,
        r#"fn fib(n: i64) -> i64 {
    if n <= 1 {
        return n
    }
    return fib(n - 1) + fib(n - 2)
}

fn sign(x: i64) -> i64 {
    if x < 0 {
        return -1
    } else if x == 0 {
        return 0
    } else {
        return 1
    }
}

fn main() {
    var i = 0
    var sum = 0
    while i < 10 {
        sum += fib(i)
        i += 1
    }
    var acc = 0
    for k in 0..4 {
        if k == 2 {
            continue
        }
        acc += sign(k - 2)
    }
    print sum + acc * 100
}
"#,
    )
    .unwrap();
    let c_path = dir.join("prog.c");
    let out = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args([
            "run",
            prog.to_string_lossy().as_ref(),
            "--",
            src.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    std::fs::write(&c_path, stdout.as_ref()).unwrap();
    for needle in [
        "#include <stdint.h>",
        "static int64_t fib(int64_t n);",
        "static int64_t sign(int64_t x);",
        "return (fib((n - 1)) + fib((n - 2)));",
        "} else {",
        "for (int64_t k = 0; k < 4; k++) {",
        "continue;",
        "sum += fib(i);",
    ] {
        assert!(stdout.contains(needle), "缺少 `{needle}`：\n{stdout}");
    }
    // 有 C 编译器时用 gcc 实测语义：fib 前 10 项和 = 88；sign(k-2) 在 k=0,1,3 为 -1,-1,+1 => acc=-1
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
            assert!(run.status.success());
            assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "-12");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stage0_compiles_structs_fields_and_literals() {
    let dir = std::env::temp_dir().join(format!("linx_stage0_struct_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prog = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../bootstrap/stage0/tiny_compiler.linx");
    let src = dir.join("prog.linx");
    std::fs::write(
        &src,
        r#"struct Point {
    x: i64,
    y: i64
}

fn sum(p: Point) -> i64 {
    return p.x + p.y
}

fn main() {
    let a = Point { x: 2, y: 3 }
    let x = 4
    let y = 5
    let b = Point { x, y }
    var flag = 1
    var extra = 0
    if flag > 0 {
        extra = 10
    }
    let s = sum(a) + b.x * b.y + extra
    print s
}
"#,
    )
    .unwrap();
    let c_path = dir.join("prog.c");
    let out = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args([
            "run",
            prog.to_string_lossy().as_ref(),
            "--",
            src.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    std::fs::write(&c_path, stdout.as_ref()).unwrap();
    for needle in [
        "typedef struct Point {",
        "int64_t x;",
        "} Point;",
        "static int64_t sum(Point p);",
        "Point a = (Point){ .x = 2, .y = 3 };",
        "Point b = (Point){ .x = x, .y = y };",
        "if ((flag > 0)) {",
        "return (p.x + p.y);",
    ] {
        assert!(stdout.contains(needle), "缺少 `{needle}`：\n{stdout}");
    }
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
            assert!(run.status.success());
            assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "35");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stage0_compiles_unit_enums() {
    let dir = std::env::temp_dir().join(format!("linx_stage0_enum_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prog = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../bootstrap/stage0/tiny_compiler.linx");
    let src = dir.join("prog.linx");
    std::fs::write(
        &src,
        r#"enum Color { Red, Green, Blue }

fn code(c: Color) -> i64 {
    if c == Color::Red {
        return 1
    }
    if c == Color::Green {
        return 2
    }
    return 3
}

fn main() {
    let c = Color::Green
    let n = code(c)
    print n
}
"#,
    )
    .unwrap();
    let c_path = dir.join("prog.c");
    let out = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args([
            "run",
            prog.to_string_lossy().as_ref(),
            "--",
            src.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    std::fs::write(&c_path, stdout.as_ref()).unwrap();
    for needle in [
        "typedef enum Color { Color_Red, Color_Green, Color_Blue } Color;",
        "static int64_t code(Color c);",
        "if ((c == Color_Red)) {",
        "if ((c == Color_Green)) {",
        "Color c = Color_Green;",
        "int64_t n = code(c);",
    ] {
        assert!(stdout.contains(needle), "缺少 `{needle}`：\n{stdout}");
    }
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
            assert!(run.status.success());
            assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "2");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stage0_compiles_payload_enums_and_match() {
    let dir = std::env::temp_dir().join(format!("linx_stage0_match_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prog = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../bootstrap/stage0/tiny_compiler.linx");
    let src = dir.join("prog.linx");
    std::fs::write(
        &src,
        r#"enum Shape {
    Dot,
    Circle(i64),
    Rect { w: i64, h: i64 }
}

fn area(s: Shape) -> i64 {
    let a = match s {
        Shape::Dot => 0,
        Shape::Circle(r) if r > 10 => r * 100,
        Shape::Circle(r) => r * r,
        Shape::Rect { w, h } => w * h,
    }
    return a
}

fn main() {
    let s1 = Shape::Circle(3)
    let s2 = Shape::Rect { w: 2, h: 5 }
    let s3 = Shape::Circle(12)
    let s4 = Shape::Dot
    let a1 = area(s1)
    let a2 = area(s2)
    let a3 = area(s3)
    let a4 = area(s4)
    print a1 + a2 + a3 + a4
}
"#,
    )
    .unwrap();
    let c_path = dir.join("prog.c");
    let out = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args([
            "run",
            prog.to_string_lossy().as_ref(),
            "--",
            src.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    for needle in [
        "typedef struct Shape {",
        "int64_t tag;",
        "union {",
        "#define Shape_Circle 1",
        "Shape __ma = s;",
        "int64_t r = (__ma).u.Circle.f0;",
        "int64_t w = (__ma).u.Rect.w;",
        "((Shape){ .tag = Shape_Circle, .u = { .Circle = { .f0 = 3 } } })",
    ] {
        assert!(stdout.contains(needle), "缺少 `{needle}`：\n{stdout}");
    }
    std::fs::write(&c_path, stdout.as_ref()).unwrap();
    if let Ok(v) = Command::new("gcc").arg("--version").output() {
        if v.status.success() {
            let exe = dir.join(if cfg!(windows) { "prog.exe" } else { "prog" });
            let cc = Command::new("gcc")
                .args(["-std=c11", "-O0", c_path.to_string_lossy().as_ref(), "-o", exe.to_string_lossy().as_ref()])
                .output()
                .unwrap();
            assert!(cc.status.success(), "gcc 编译失败：{}", String::from_utf8_lossy(&cc.stderr));
            let run = Command::new(&exe).output().unwrap();
            assert!(run.status.success());
            assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "1219");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stage0_reports_arity_and_annotation_mismatches() {
    let dir = std::env::temp_dir().join(format!("linx_stage0_chk_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prog = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../bootstrap/stage0/tiny_compiler.linx");
    let src = dir.join("prog.linx");
    std::fs::write(
        &src,
        r#"fn f(x: i64) -> i64 {
    return x
}
fn main() {
    let n: i64 = "oops"
    let m = f(1, 2)
    print m
}
"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_linx"))
        .args([
            "run",
            prog.to_string_lossy().as_ref(),
            "--",
            src.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("// error: call f expects 1 args, got 2"), "{stdout}");
    assert!(stdout.contains("// error: type mismatch: i64 binding from string literal"), "{stdout}");
    assert!(!stdout.contains("#include"), "检查失败时不应输出 C：{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}
