use std::path::{Path, PathBuf};

use linx_syntax::parse;
use linx_types::check_module;

fn codes(src: &str) -> Vec<&'static str> {
    let m = parse(src).expect("测试样例应当能解析");
    check_module(&m).into_iter().map(|d| d.code).collect()
}

fn assert_ok(src: &str) {
    let c = codes(src);
    assert!(c.is_empty(), "不应有类型错误，实际：{c:?}");
}

fn assert_has(src: &str, code: &str) {
    let c = codes(src);
    assert!(c.contains(&code), "期望包含 `{code}`，实际：{c:?}");
}

fn collect_examples(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("读取 examples 目录") {
        let p = entry.expect("目录项").path();
        if p.is_dir() {
            collect_examples(&p, out);
        } else if matches!(
            p.extension().and_then(|e| e.to_str()),
            Some("lin") | Some("linx")
        ) {
            out.push(p);
        }
    }
}

#[test]
fn all_examples_type_check() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples");
    let mut files = Vec::new();
    collect_examples(&dir, &mut files);
    files.sort();
    assert!(files.len() >= 10, "示例文件数量异常：{}", files.len());
    for f in &files {
        let src = std::fs::read_to_string(f).expect("读取示例");
        let m = parse(&src).unwrap_or_else(|e| panic!("{}: 解析失败：{e}", f.display()));
        let diags = check_module(&m);
        assert!(
            diags.is_empty(),
            "{}: 不应有类型错误，实际：{diags:?}",
            f.display()
        );
    }
}

#[test]
fn generic_type_args_are_structured() {
    // `Chan<i64>` 解析为 Named { path: "Chan", args: [i64] }，而不是塞进 path 字符串
    let m = parse("module m\nfn f(ch: Chan<i64>) {}\n").expect("parse");
    let f = m
        .items
        .iter()
        .find_map(|i| match &i.kind {
            linx_syntax::ast::ItemKind::Fn(f) => Some(f),
            _ => None,
        })
        .expect("fn");
    let ty = match &f.params[0].kind {
        linx_syntax::ast::ParamKind::Normal { ty, .. } => ty,
        _ => panic!("应为首个普通参数"),
    };
    match ty {
        linx_syntax::ast::Type::Named { path, args } => {
            assert_eq!(path, "Chan");
            assert_eq!(args.len(), 1);
        }
        other => panic!("应为 Named 类型，得到 {other:?}"),
    }
}

#[test]
fn hello_world_passes() {
    assert_ok("module hello\nfn main() {\n    print(\"hello world\")\n}\n");
}

#[test]
fn rejects_let_type_mismatch() {
    assert_has(
        "module m\nfn main() { let x: i64 = \"no\" }\n",
        "E-TYPE-MISMATCH",
    );
}

#[test]
fn rejects_wrong_arg_type_and_arity() {
    let src = "module m\nfn add(a: i64, b: i64) -> i64 { return a + b }\nfn main() { let s = add(1, \"two\") }\n";
    assert_has(src, "E-ARG-TYPE");
    let src =
        "module m\nfn add(a: i64, b: i64) -> i64 { return a + b }\nfn main() { let s = add(1) }\n";
    assert_has(src, "E-ARITY");
}

#[test]
fn rejects_non_bool_condition() {
    assert_has(
        "module m\nfn main() { if 1 { println(\"x\") } }\n",
        "E-COND-NOT-BOOL",
    );
}

#[test]
fn rejects_assign_to_immutable() {
    let src = "module m\nfn main() {\n    let k = 10\n    k = 20\n}\n";
    assert_has(src, "E-ASSIGN-IMMUTABLE");
    assert_ok("module m\nfn main() {\n    var k = 10\n    k = 20\n}\n");
}

#[test]
fn rejects_wrong_return_type() {
    assert_has(
        "module m\nfn f() -> i64 { return \"x\" }\n",
        "E-RETURN-TYPE",
    );
    assert_has("module m\nfn f() -> i64 { \"x\" }\n", "E-RETURN-TYPE");
}

#[test]
fn rejects_undefined_var() {
    assert_has("module m\nfn main() { println(nope) }\n", "E-UNDEFINED-VAR");
}

#[test]
fn rejects_unknown_field_and_method() {
    let src =
        "module m\nstruct P { x: i64 }\nfn main() {\n    let p = P { x: 1 }\n    println(p.y)\n}\n";
    assert_has(src, "E-NO-FIELD");
    let src =
        "module m\nstruct P { x: i64 }\nfn main() {\n    let p = P { x: 1 }\n    p.nope()\n}\n";
    assert_has(src, "E-NO-METHOD");
}

#[test]
fn rejects_struct_literal_missing_field() {
    let src = "module m\nstruct P { x: i64, y: i64 }\nfn main() {\n    let p = P { x: 1 }\n}\n";
    assert_has(src, "E-STRUCT-MISSING");
}

#[test]
fn rejects_unknown_enum_variant() {
    let src = "module m\nenum E { A, B(i64) }\nfn main() {\n    let e = E::C\n}\n";
    assert_has(src, "E-ENUM-VARIANT");
}

#[test]
fn rejects_bad_try_and_match_arm() {
    let src = "module m\nfn main() {\n    let x = 1?\n}\n";
    assert_has(src, "E-TRY-NON-RESULT");
    let src = "module m\nfn main() {\n    let x = match 1 { 0 => \"a\", _ => 2 }\n}\n";
    assert_has(src, "E-MATCH-ARM");
}

#[test]
fn generic_fn_instantiates_per_call() {
    assert_ok(
        "module m\nfn id<T>(x: T) -> T { return x }\nfn main() {\n    let a = id(1)\n    let b = id(\"s\")\n}\n",
    );
    assert_has(
        "module m\nfn id<T>(x: T) -> T { return x }\nfn main() {\n    let a: i64 = id(\"s\")\n}\n",
        "E-TYPE-MISMATCH",
    );
}

#[test]
fn option_result_flow_checks() {
    assert_ok(
        "module m\nfn f(x: Option<i64>) -> i64 {\n    match x {\n        Some(v) => return v,\n        None => return 0,\n    }\n}\n",
    );
    assert_ok(
        "module m\nfn f(x: i64) -> Result<i64, string> {\n    if x < 0 { return Err(\"neg\") }\n    return Ok(x)\n}\n",
    );
    assert_has(
        "module m\nfn f(x: i64) -> Result<i64, string> {\n    if x < 0 { return Err(1) }\n    return Ok(x)\n}\n",
        "E-RETURN-TYPE",
    );
}

#[test]
fn map_and_set_methods_are_checked() {
    assert_ok(
        "module m\nfn main() {\n    var m: Map<string, i64> = Map::new()\n    m.insert(\"a\", 1)\n    let x = m.get(\"a\").unwrap_or(0)\n    let b = m.contains_key(\"a\")\n    let ks: Vec<string> = m.keys()\n    let vs: Vec<i64> = m.values()\n    var s: Set<i64> = Set::new()\n    s.insert(1)\n    let c = s.contains(1)\n    let v: Vec<i64> = s.to_vec()\n}\n",
    );
    assert_has(
        "module m\nfn main() {\n    var m: Map<string, i64> = Map::new()\n    m.insert(1, 1)\n}\n",
        "E-ARG-TYPE",
    );
    assert_has(
        "module m\nfn main() {\n    var m: Map<string, i64> = Map::new()\n    m.insert(\"a\")\n}\n",
        "E-ARITY",
    );
    assert_has(
        "module m\nfn main() {\n    var m: Map<string, i64> = Map::new()\n    let g: Option<string> = m.get(\"a\")\n}\n",
        "E-TYPE-MISMATCH",
    );
    assert_has(
        "module m\nfn main() {\n    var s: Set<i64> = Set::new()\n    s.push(1)\n}\n",
        "E-NO-METHOD",
    );
    assert_has(
        "module m\nfn main() {\n    var s: Set<i64> = Set::new()\n    s.contains(\"x\")\n}\n",
        "E-ARG-TYPE",
    );
    assert_has(
        "module m\nfn main() {\n    let m = Map::new(1)\n}\n",
        "E-ARITY",
    );
}
