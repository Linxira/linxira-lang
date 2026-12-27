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
    std::fs::write(&bad, "module build_bad\nstruct P { x: i64 }\nimpl P { fn get(&self) -> i64 { return self.x } }\nfn main() {}\n").unwrap();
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

#[test]
fn build_supports_unit_and_payload_enums_with_match() {
    let dir = std::env::temp_dir().join(format!("linx_build_enum_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_enum.linx");
    std::fs::write(
        &src,
        r#"module build_enum

enum Color { Red, Green, Blue }

enum Shape {
    Dot,
    Circle(i64),
    Rect { w: i64, h: i64 },
}

fn color_code(c: Color) -> i64 {
    return match c {
        Color::Red => 1,
        Color::Green => 2,
        Color::Blue => 3,
    }
}

fn area(s: Shape) -> i64 {
    return match s {
        Shape::Dot => 0,
        Shape::Circle(r) if r > 10 => r * 100,
        Shape::Circle(r) => r * r,
        Shape::Rect { w, h } => w * h,
    }
}

fn label(s: Shape) -> string {
    return match s {
        Shape::Dot => "dot",
        Shape::Circle(r) => "circle",
        Shape::Rect { w, h } => "rect",
    }
}

fn main() {
    let c = Color::Green
    let n = color_code(c)
    println("color={n}")
    let s1 = Shape::Circle(3)
    let a1 = area(s1)
    let s2 = Shape::Rect { w: 2, h: 5 }
    let a2 = area(s2)
    let s3 = Shape::Circle(12)
    let a3 = area(s3)
    let s4 = Shape::Dot
    let a4 = area(s4)
    let t = label(s2)
    println("areas={a1},{a2},{a3},{a4} label={t}")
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
        "typedef struct Color {",
        "#define Color_Green 1",
        "typedef struct Shape {",
        "int64_t tag;",
        "union {",
        "int64_t f0;",
        "int64_t w;",
        "} Shape;",
        "#define Shape_Rect 2",
        "((Shape){ .tag = Shape_Circle, .u = { .Circle = { .f0 = 3 } } })",
        "((Color){ .tag = Color_Green })",
        "(__m0).u.Circle.f0",
        "(__m0).u.Rect.w",
    ] {
        assert!(c.contains(needle), "缺少 `{needle}`：\n{c}");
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
            let got = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
            assert_eq!(got.trim(), "color=2\nareas=9,10,1200,0 label=rect");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_vec_i64_core_methods() {
    let dir = std::env::temp_dir().join(format!("linx_build_vec_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_vec.linx");
    std::fs::write(
        &src,
        r#"module build_vec

fn main() {
    var v: Vec<i64> = Vec::new()
    v.push(5)
    v.push(1)
    v.push(3)
    v[1] = 7
    v[0] += 2
    v.sort()
    let n = v.len()
    let has = v.contains(7)
    let empty = v.is_empty()
    var sum = 0
    for x in v {
        sum += x
    }
    let idx = 1
    let got = v[idx]
    println("n={n} has={has} empty={empty} sum={sum} got={got}")
    v.clear()
    let len2 = v.len()
    println("cleared={len2}")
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
        "typedef struct LinxVec { int64_t* data; size_t len; size_t cap; } LinxVec;",
        "static void linx_vec_push(LinxVec* v, int64_t x)",
        "static void linx_vec_sort(LinxVec* v)",
        "LinxVec v = linx_vec_new();",
        "linx_vec_set(&(v), (int64_t)(1), 7);",
        "linx_vec_set(&(v), (int64_t)(0), linx_vec_get(&(v), (int64_t)(0)) + (2));",
        "for (size_t __vi",
        "int64_t x = (v).data[",
        "linx_vec_len(&(v))",
        "linx_vec_contains(&(v), 7)",
        "linx_vec_is_empty(&(v))",
        "linx_vec_clear(&(v))",
    ] {
        assert!(c.contains(needle), "缺少 `{needle}`：\n{c}");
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
            let got = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
            assert_eq!(
                got.trim(),
                "n=3 has=1 empty=0 sum=17 got=7\ncleared=0"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_i64_arrays_index_and_for_in() {
    let dir = std::env::temp_dir().join(format!("linx_build_arr_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_arr.linx");
    std::fs::write(
        &src,
        r#"module build_arr

fn main() {
    let fixed = [10, 20, 30, 40]
    var sum = 0
    for x in fixed {
        sum += x
    }
    var zeros = [0; 3]
    zeros[1] = 7
    zeros[2] += 5
    let n = fixed.len()
    let v = fixed[2]
    let z1 = zeros[1]
    let z2 = zeros[2]
    let zlen = zeros.len()
    println("sum={sum} n={n} v={v} z1={z1} z2={z2} zlen={zlen}")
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
        "int64_t fixed[4] = { 10, 20, 30, 40 };",
        "int64_t zeros[3] = { 0, 0, 0 };",
        "((zeros)[(int64_t)(1)]) = 7;",
        "((zeros)[(int64_t)(2)]) += 5;",
        "for (size_t __ai",
        "int64_t x = (fixed)[",
        "int64_t n = ((int64_t)4);",
        "int64_t v = ((fixed)[(int64_t)(2)]);",
        "int64_t zlen = ((int64_t)3);",
    ] {
        assert!(c.contains(needle), "缺少 `{needle}`：\n{c}");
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
            let got = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
            assert_eq!(
                got.trim(),
                "sum=100 n=4 v=30 z1=7 z2=5 zlen=3"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_option_i64_and_vec_option_methods() {
    let dir = std::env::temp_dir().join(format!("linx_build_opt_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_opt.linx");
    std::fs::write(
        &src,
        r#"module build_opt

fn pick(flag: i64) -> Option<i64> {
    if flag != 0 {
        return Some(7)
    }
    return None
}

fn main() {
    var v: Vec<i64> = Vec::new()
    v.push(3)
    v.push(9)
    let a = v.get(1).unwrap_or(0)
    let b = v.get(5).unwrap_or(-1)
    let c = v.first().unwrap_or(0)
    let popped = v.pop()
    let p = popped.unwrap_or(0)
    let empty = v.is_empty()
    let m = match popped {
        Some(x) => x + 100,
        None => -1,
    }
    let s1 = pick(1).is_some()
    let s2 = pick(0).is_none()
    let n = pick(0).unwrap_or(5)
    let empty_opt: Option<i64> = None
    let e = empty_opt.unwrap_or(42)
    println("a={a} b={b} c={c} p={p} empty={empty} m={m} s1={s1} s2={s2} n={n} e={e}")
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
        "typedef struct LinxOptionI64 { int64_t tag; int64_t val; } LinxOptionI64;",
        "static LinxOptionI64 linx_some_i64(int64_t v)",
        "static LinxOptionI64 linx_vec_pop(LinxVec* v)",
        "static LinxOptionI64 linx_vec_get_opt(const LinxVec* v, int64_t i)",
        "linx_vec_get_opt(&(v), (int64_t)(1))",
        "linx_option_unwrap_or(",
        "linx_vec_first(&(v))",
        "linx_vec_pop(&(v))",
        "linx_option_is_some(",
        "linx_option_is_none(",
        "((__m0).tag != 0)",
        "((__m0).tag == 0)",
        "(__m0).val",
    ] {
        assert!(c.contains(needle), "缺少 `{needle}`：\n{c}");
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
            let got = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
            assert_eq!(
                got.trim(),
                "a=9 b=-1 c=3 p=9 empty=0 m=109 s1=1 s2=1 n=5 e=42"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_array_params_generic_containers_and_result() {
    let dir = std::env::temp_dir().join(format!("linx_build_gen_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_gen.linx");
    std::fs::write(
        &src,
        r#"module build_gen

fn sum_arr(a: [i64; 4]) -> i64 {
    var s = 0
    for x in a {
        s += x
    }
    return s + a.len()
}

fn parse_num(s: string) -> Result<i64, string> {
    if s == "bad" {
        return Err("bad number")
    }
    return Ok(7)
}

fn wrapped(s: string) -> Result<i64, string> {
    let n = parse_num(s)?
    return Ok(n * 2)
}

fn main() {
    let arr = [1, 2, 3, 4]
    let sa = sum_arr(arr)
    var vs: Vec<string> = Vec::new()
    vs.push("alpha")
    vs.push("beta")
    vs[0] = "Alpha"
    let joined = vs[0] + "/" + vs[1]
    let has = vs.contains("beta")
    let first = vs.first().unwrap_or("none")
    let popped = vs.pop()
    let p = popped.unwrap_or("empty")
    var words = ""
    for w in vs {
        words = words + w
    }
    let opt: Option<string> = Some("hi")
    let o = opt.unwrap_or("no")
    let m = match opt {
        Some(x) => x + "!",
        None => "none",
    }
    let none_s: Option<string> = None
    let ns = none_s.unwrap_or("fallback")
    let r1 = wrapped("ok")
    let r2 = wrapped("bad")
    let ok1 = r1.is_ok()
    let bad1 = r2.is_err()
    let v1 = r1.unwrap_or(-1)
    let v2 = r2.unwrap_or(-1)
    let rm = match r1 {
        Ok(x) => x + 100,
        Err(e) => -1,
    }
    println("sa={sa} joined={joined} has={has} first={first} p={p} words={words} o={o} m={m} ns={ns}")
    println("ok1={ok1} bad1={bad1} v1={v1} v2={v2} rm={rm}")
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
        "static int64_t sum_arr(int64_t* a)",
        "typedef struct LinxVecStr { const char** data; size_t len; size_t cap; } LinxVecStr;",
        "typedef struct LinxOptionStr { int64_t tag; const char* val; } LinxOptionStr;",
        "typedef struct LinxResultI64Str { int64_t tag; int64_t ok; const char* err; } LinxResultI64Str;",
        "LinxVecStr vs = linx_vec_new_str();",
        "LinxResultI64Str __try",
    ] {
        assert!(c.contains(needle), "缺少 `{needle}`：\n{c}");
    }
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
            let got = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
            assert_eq!(
                got.trim(),
                "sa=14 joined=Alpha/beta has=1 first=Alpha p=beta words=Alpha o=hi m=hi! ns=fallback\nok1=1 bad1=1 v1=14 v2=-1 rm=114"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_gc_mark_sweep_matches_off_semantics() {
    let dir = std::env::temp_dir().join(format!("linx_build_gc_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_gc.linx");
    std::fs::write(
        &src,
        r#"module build_gc

fn main() {
    var kept: Vec<i64> = Vec::new()
    var i = 0
    while i < 2000 {
        var tmp: Vec<i64> = Vec::new()
        var j = 0
        while j < 16 {
            tmp.push(i * 31 + j)
            j += 1
        }
        if i % 20 == 0 {
            kept.push(tmp[0] + tmp[15])
        }
        i += 1
    }
    let n = kept.len()
    let first = kept[0]
    let last = kept[n - 1]
    println("n={n} first={first} last={last}")
}
"#,
    )
    .unwrap();
    let gc_c = dir.join("gc.c");
    let off_c = dir.join("off.c");
    for (gc, path) in [("mark-sweep", &gc_c), ("off", &off_c)] {
        let out = Command::new(bin())
            .args([
                "build",
                "--emit=c",
                &format!("--gc={gc}"),
                "-o",
                path.to_string_lossy().as_ref(),
                src.to_string_lossy().as_ref(),
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let gc_src = std::fs::read_to_string(&gc_c).unwrap();
    assert!(gc_src.contains("linx_gc_collect"), "{gc_src}");
    assert!(gc_src.contains("linx_gc_root(&kept)"), "{gc_src}");
    assert!(gc_src.contains("linx_gc_realloc"), "{gc_src}");
    let off_src = std::fs::read_to_string(&off_c).unwrap();
    assert!(!off_src.contains("linx_gc_collect"), "{off_src}");

    if let Ok(v) = Command::new("gcc").arg("--version").output() {
        if v.status.success() {
            let mut outputs = Vec::new();
            for (i, (c, opt)) in [(&gc_c, "-O0"), (&gc_c, "-O2"), (&off_c, "-O0")]
                .iter()
                .enumerate()
            {
                let exe = dir.join(format!("prog{i}.exe"));
                let cc = Command::new("gcc")
                    .args(["-std=c11", opt, c.to_string_lossy().as_ref(), "-o", exe.to_string_lossy().as_ref()])
                    .output()
                    .unwrap();
                assert!(cc.status.success(), "gcc 失败：{}", String::from_utf8_lossy(&cc.stderr));
                let run = Command::new(&exe).output().unwrap();
                assert!(run.status.success(), "运行失败：{}", String::from_utf8_lossy(&run.stderr));
                outputs.push(String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n").trim().to_string());
            }
            assert_eq!(outputs[0], "n=100 first=15 last=122775");
            assert_eq!(outputs[0], outputs[1]);
            assert_eq!(outputs[0], outputs[2]);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_supports_map_string_i64_with_gc() {
    let dir = std::env::temp_dir().join(format!("linx_build_map_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_map.linx");
    std::fs::write(
        &src,
        r#"module build_map

fn main() {
    var m: Map<string, i64> = Map::new()
    m.insert("a", 1)
    m.insert("b", 2)
    m.insert("a", 10)
    let x = m.get("a").unwrap_or(0)
    let y = m.get("z").unwrap_or(-1)
    let n = m.len()
    let has = m.contains("b")
    m.remove("a")
    let n2 = m.len()
    let x2 = m.get("a").unwrap_or(0)
    let empty = m.is_empty()
    println("x={x} y={y} n={n} has={has} n2={n2} x2={x2} empty={empty}")
}
"#,
    )
    .unwrap();
    let c_path = dir.join("out.c");
    let out = Command::new(bin())
        .args([
            "build",
            "--emit=c",
            "--gc=mark-sweep",
            "-o",
            c_path.to_string_lossy().as_ref(),
            src.to_string_lossy().as_ref(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let c = std::fs::read_to_string(&c_path).unwrap();
    for needle in [
        "typedef struct LinxMapStrI64 {",
        "LinxMapStrI64 m = linx_map_new();",
        "linx_gc_root(&m);",
        "linx_map_insert(&(m), \"a\", 10)",
        "linx_map_get(&(m), \"a\")",
        "linx_map_remove(&(m), \"a\")",
    ] {
        assert!(c.contains(needle), "缺少 `{needle}`：\n{c}");
    }
    if let Ok(v) = Command::new("gcc").arg("--version").output() {
        if v.status.success() {
            let exe = dir.join(if cfg!(windows) { "prog.exe" } else { "prog" });
            let cc = Command::new("gcc")
                .args(["-std=c11", "-O0", c_path.to_string_lossy().as_ref(), "-o", exe.to_string_lossy().as_ref()])
                .output()
                .unwrap();
            assert!(cc.status.success(), "{}", String::from_utf8_lossy(&cc.stderr));
            let run = Command::new(&exe).output().unwrap();
            assert!(run.status.success());
            assert_eq!(
                String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n").trim(),
                "x=10 y=-1 n=2 has=1 n2=1 x2=0 empty=0"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn build_supports_f64_math_and_compound_assign() {
    let dir = std::env::temp_dir().join(format!("linx_build_float_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("build_float.linx");
    std::fs::write(
        &src,
        r#"module build_float

fn poly(x: f64, n: i64) -> f64 {
    var acc = 1.0
    var i = 0
    while i < n {
        acc = acc * x + 1.0
        i += 1
    }
    return acc
}

fn main() {
    var x = 3.7
    let xi = x as i64
    var y = 1.0
    y += 0.5
    y *= 4.0
    y /= 2.0
    var z = 7.5
    z %= 2.0
    let s = 16.0.sqrt()
    let p = 2.0.pow(10)
    let r = (2.5).round() + (2.9).floor() + (2.1).ceil()
    let q = poly(2.0, 3)
    let k = (-3.5).abs()
    let chk = s as i64 + p as i64 + r as i64 + q as i64 + k as i64
    println("{xi} {chk}")
    println(y)
    println(z)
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
    assert!(
        out.status.success(),
        "float C 后端生成失败：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let c = std::fs::read_to_string(&c_path).unwrap();
    for needle in [
        "#include <math.h>",
        "double linx_fmod(double a, double b)",
        "double x = 3.7;",
        "double y = 1.0;",
        "y += 0.5;",
        "y /= 2.0;",
        "z = linx_fmod((z), (2.0));",
        "sqrt(16.0)",
        "pow((2.0), (double)(10))",
        "fabs(-(3.5))",
        "((int64_t)(x))",
    ] {
        assert!(c.contains(needle), "缺少 `{needle}`：\n{c}");
    }
    let run_out = Command::new(bin())
        .args(["run", src.to_string_lossy().as_ref()])
        .output()
        .unwrap();
    assert!(run_out.status.success());
    let interp = String::from_utf8_lossy(&run_out.stdout).replace("\r\n", "\n");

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
                    "-lm",
                ])
                .output()
                .unwrap();
            assert!(
                cc.status.success(),
                "gcc 编译失败：{}",
                String::from_utf8_lossy(&cc.stderr)
            );
            let run = Command::new(&exe).output().unwrap();
            assert!(run.status.success(), "程序运行失败");
            let native = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
            assert_eq!(native, "3 1054\n3\n1.5\n");
            assert_eq!(native, interp, "C 后端与解释器输出应一致");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
