//! 跨模块类型签名解析测试：`check_module_with_deps` 与 `resolve_imports`。

use std::fs;
use std::path::PathBuf;

use linx_syntax::parse;
use linx_types::{check_module_with_deps, resolve_imports, DepModule};

fn dep(name: &str, src: &str) -> DepModule {
    DepModule {
        name: name.to_string(),
        module: parse(src).expect("依赖模块应可解析"),
    }
}

fn codes_with_deps(caller_src: &str, deps: &[DepModule]) -> Vec<&'static str> {
    let m = parse(caller_src).expect("调用方应可解析");
    check_module_with_deps(&m, deps)
        .into_iter()
        .map(|d| d.code)
        .collect()
}

#[test]
fn cross_module_fn_signature_is_checked() {
    let a = dep(
        "a",
        r#"module a @safe
pub fn add(x: i64, y: i64) -> i64 {
    return x + y
}
pub fn greet(name: string) -> string {
    return "hi {name}"
}
"#,
    );
    let ok = r#"module b @safe
import "a.lin"
fn main() {
    let n: i64 = a::add(1, 2)
    let s: string = a::greet("linx")
    println("{n} {s}")
}
"#;
    assert!(
        codes_with_deps(ok, &[a.clone()]).is_empty(),
        "合法跨模块调用不应有诊断"
    );
    let bad = r#"module b @safe
import "a.lin"
fn main() {
    let n: i64 = a::add("one", 2)
    let s: string = a::greet(3)
    println("{n} {s}")
}
"#;
    let c = codes_with_deps(bad, &[a]);
    assert!(c.contains(&"E-ARG-TYPE"), "应检查跨模块实参类型：{c:?}");
}

#[test]
fn missing_dep_export_is_reported() {
    let a = dep(
        "a",
        r#"module a @safe
pub fn f(x: i64) -> i64 { return x }
fn private(x: i64) -> i64 { return x }
"#,
    );
    let src = r#"module b @safe
import "a.lin"
fn main() {
    let x = a::nope()
    let y = a::private(1)
    println("{x} {y}")
}
"#;
    let c = codes_with_deps(src, &[a]);
    let n = c.iter().filter(|x| **x == "E-DEP-UNDEFINED").count();
    assert_eq!(n, 2, "未导出与私有函数都应报错：{c:?}");
}

#[test]
fn dep_consts_and_structs_are_usable_with_qualification() {
    let a = dep(
        "a",
        r#"module a @safe
pub const LIMIT: i64 = 10
pub struct Point {
    x: i64,
    y: i64,
}
"#,
    );
    let ok = r#"module b @safe
import "a.lin"
fn main() {
    let p = a::Point { x: 1, y: 2 }
    let total: i64 = p.x + p.y + a::LIMIT
    println("{total}")
}
"#;
    assert!(
        codes_with_deps(ok, &[a.clone()]).is_empty(),
        "依赖模块结构体/常量应可跨模块使用"
    );
    let bad = r#"module b @safe
import "a.lin"
fn main() {
    let p = a::Point { x: "oops", y: 2 }
    println("{p.x}")
}
"#;
    let c = codes_with_deps(bad, &[a]);
    assert!(c.contains(&"E-TYPE-MISMATCH"), "字段类型应被检查：{c:?}");
}

#[test]
fn generic_dep_fn_is_instantiated() {
    let a = dep(
        "a",
        r#"module a @safe
pub fn first_or(xs: &[i64], fallback: i64) -> i64 {
    if xs.len() == 0 { return fallback }
    return xs[0]
}
"#,
    );
    let ok = r#"module b @safe
import "a.lin"
fn main() {
    let arr = [1, 2, 3]
    let x: i64 = a::first_or(&arr, -1)
    println("{x}")
}
"#;
    assert!(codes_with_deps(ok, &[a.clone()]).is_empty());
    let bad = r#"module b @safe
import "a.lin"
fn main() {
    let arr = [1, 2, 3]
    let x: i64 = a::first_or(&arr, "no")
    println("{x}")
}
"#;
    let c = codes_with_deps(bad, &[a]);
    assert!(c.contains(&"E-ARG-TYPE"), "{c:?}");
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "linx_deps_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).expect("创建临时目录");
    dir
}

#[test]
fn resolve_imports_reads_files_aliases_and_reports_errors() {
    let dir = temp_dir("resolve");
    fs::write(
        dir.join("a.lin"),
        "module a @safe\npub fn f(x: i64) -> i64 { return x }\n",
    )
    .unwrap();
    fs::write(
        dir.join("b.lin"),
        "module b @safe\nimport \"a.lin\" as m\nimport \"missing.lin\"\nfn main() { let x = m::f(1)\n println(\"{x}\") }\n",
    )
    .unwrap();
    fs::write(dir.join("bad.lin"), "module bad @safe\nimport \"broken.lin\"\n").unwrap();
    fs::write(dir.join("broken.lin"), "module broken\nfn ( {\n").unwrap();

    let b_src = fs::read_to_string(dir.join("b.lin")).unwrap();
    let b_mod = parse(&b_src).unwrap();
    let (deps, diags) = resolve_imports(&dir.join("b.lin"), &b_mod);
    assert_eq!(deps.len(), 1, "只应解析到存在的依赖");
    assert_eq!(deps[0].name, "m", "应按 import 别名注册模块名");
    assert!(
        diags.iter().any(|d| d.code == "E-IMPORT-READ" && d.line == 3),
        "缺失的 import 应报 E-IMPORT-READ：{diags:?}"
    );
    assert!(check_module_with_deps(&b_mod, &deps).is_empty());

    let bad_src = fs::read_to_string(dir.join("bad.lin")).unwrap();
    let bad_mod = parse(&bad_src).unwrap();
    let (_, bad_diags) = resolve_imports(&dir.join("bad.lin"), &bad_mod);
    assert!(
        bad_diags.iter().any(|d| d.code == "E-IMPORT-PARSE"),
        "依赖解析失败应报 E-IMPORT-PARSE：{bad_diags:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cross_module_enum_variant_paths_are_checked() {
    let m = dep(
        "emod",
        r#"module emod @safe
pub enum Color { Red, Rgb(i64, i64, i64) }
"#,
    );
    let caller = r#"module euse @safe
import "emod.lin"
fn main() {
    let c = emod::Color::Rgb(1, 2, 3)
    match c {
        emod::Color::Red => println("red"),
        emod::Color::Rgb(a, b, d) => println("{a} {b} {d}"),
    }
}
"#;
    let c = codes_with_deps(caller, &[m]);
    assert!(c.is_empty(), "跨模块枚举构造与模式不应有诊断：{c:?}");
}
