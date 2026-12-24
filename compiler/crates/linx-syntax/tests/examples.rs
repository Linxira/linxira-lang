use std::fs;
use std::path::{Path, PathBuf};

use linx_syntax::parse;

fn collect_lan_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|e| panic!("读取目录 {} 失败: {e}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap();
        let p = entry.path();
        if p.is_dir() {
            collect_lan_files(&p, out);
        } else if matches!(
            p.extension().and_then(|e| e.to_str()),
            Some("lin") | Some("linx")
        ) {
            out.push(p);
        }
    }
}

#[test]
fn all_examples_parse_and_module_name_matches_file_stem() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples");
    let mut files = Vec::new();
    collect_lan_files(&examples, &mut files);
    files.sort();
    assert!(!files.is_empty(), "没有找到任何 .lin/.linx 示例");

    let mut failures = Vec::new();
    for file in &files {
        let src = fs::read_to_string(file).unwrap();
        match parse(&src) {
            Ok(module) => {
                let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if module.name != stem {
                    failures.push(format!(
                        "{}: 模块名 `{}` != 文件名主干 `{stem}`",
                        file.display(),
                        module.name
                    ));
                }
            }
            Err(d) => failures.push(format!("{}: {d}", file.display())),
        }
    }
    assert!(
        failures.is_empty(),
        "示例解析失败：\n{}",
        failures.join("\n")
    );
    eprintln!("已解析 {} 个示例文件", files.len());
}

#[test]
fn parses_nested_generics_and_shift_operator() {
    let src = r#"
module nested
fn f(xs: Vec<Vec<u8>>) -> Result<(), string> {
    let x = 1 << 2 >> 1
    return Ok(())
}
"#;
    let m = parse(src).expect("应能解析嵌套泛型与移位运算符");
    assert_eq!(m.name, "nested");
    assert_eq!(m.items.len(), 1);
}

#[test]
fn module_attrs_only_on_header_line() {
    let src = "module m @tier(checked) @safe\n@inline\nfn f() {}\n";
    let m = parse(src).unwrap();
    assert_eq!(m.attrs.len(), 2, "模块属性只有 @tier 与 @safe");
    assert_eq!(m.items.len(), 1);
    assert_eq!(m.items[0].attrs.len(), 1, "换行后的 @inline 属于条目");
    assert_eq!(m.items[0].attrs[0].name, "inline");
}

#[test]
fn rejects_bare_unsafe_block() {
    let err = parse("module m\nfn f() { unsafe { } }\n").unwrap_err();
    assert!(err.message.contains("`[`"), "错误信息应提示缺少契约: {err}");
}

#[test]
fn rejects_let_mut_binding() {
    // 语言的绑定只有 let（不可变）与 var（可变）
    assert!(parse("module m\nfn f() { let mut x = 1 }\n").is_err());
}

#[test]
fn accepts_unsafe_contract_and_while_specs() {
    let src = r#"
module m
pub unsafe[pre: i < xs.len(), post: result == xs[i]]
fn get(xs: &[i32], i: usize) -> i32 {
    unsafe[pre: i < xs.len()] {
        return xs[i]
    }
}
fn loop_with_specs(xs: &[i32]) -> i32 {
    var i = 0
    while i < xs.len()
        invariant i <= xs.len()
        decreases xs.len() - i
    {
        i += 1
    }
    return i
}
"#;
    let m = parse(src).expect("应能解析带契约的 unsafe 与带规格的 while");
    assert_eq!(m.items.len(), 2);
}

#[test]
fn recovering_parser_collects_multiple_item_errors_and_keeps_later_items() {
    let src = "module rec\n\nfn broken() -> i64 {\n    let x = @\n}\n\nfn good(a: i64) -> i64 {\n    return a + 1\n}\n\nfn also_bad() {\n    while {\n    }\n}\n\nstruct S { x: i64 }\n";
    // 严格解析仍只返回首个错误
    assert!(linx_syntax::parse(src).is_err());
    let (m, diags) = linx_syntax::parse_recovering(src);
    let m = m.expect("模块头合法时应返回部分模块");
    assert!(diags.len() >= 2, "应收集到多个语法错误：{diags:?}");
    let fns: Vec<&str> = m
        .items
        .iter()
        .filter_map(|i| match &i.kind {
            linx_syntax::ast::ItemKind::Fn(f) => Some(f.name.as_str()),
            _ => None,
        })
        .collect();
    assert!(fns.contains(&"good"), "合法条目应保留：{fns:?}");
    assert!(fns.contains(&"broken"), "出错函数本身应保留（仅丢弃出错语句）：{fns:?}");
    let broken = m
        .items
        .iter()
        .find_map(|i| match &i.kind {
            linx_syntax::ast::ItemKind::Fn(f) if f.name == "broken" => Some(f),
            _ => None,
        })
        .unwrap();
    assert!(broken.body.stmts.is_empty(), "出错语句 `let x = @` 应被丢弃");
    let good = m
        .items
        .iter()
        .find_map(|i| match &i.kind {
            linx_syntax::ast::ItemKind::Fn(f) if f.name == "good" => Some(f),
            _ => None,
        })
        .unwrap();
    assert!(good.body.tail.is_some(), "合法函数体（尾表达式 return）应保留");
    assert!(
        m.items
            .iter()
            .any(|i| matches!(&i.kind, linx_syntax::ast::ItemKind::Struct(s) if s.name == "S")),
        "后续结构体应被解析"
    );
    assert!(
        diags[0].line >= 3 && diags[0].line <= 4,
        "首个错误应定位到出错语句附近：{:?}",
        diags[0]
    );
}

#[test]
fn recovering_parser_recovers_inside_block_and_keeps_later_statements() {
    let src = "module rec_stmt\n\nfn main() {\n    let a = 1\n    let bad = @\n    let b = a + 1\n    println(\"{b}\")\n}\n\nfn helper() -> i64 {\n    return 2\n}\n";
    assert!(linx_syntax::parse(src).is_err());
    let (m, diags) = linx_syntax::parse_recovering(src);
    let m = m.expect("应返回部分模块");
    assert!(diags.len() >= 1, "应报告块内语法错误：{diags:?}");
    let main_f = m
        .items
        .iter()
        .find_map(|i| match &i.kind {
            linx_syntax::ast::ItemKind::Fn(f) if f.name == "main" => Some(f),
            _ => None,
        })
        .expect("含语法错误的 main 仍应保留");
    assert_eq!(
        main_f.body.stmts.len(),
        2,
        "出错语句被丢弃，其余 let a / let b 应保留：{:?}",
        main_f.body.stmts
    );
    assert!(main_f.body.tail.is_some(), "尾表达式 println 应保留");
    assert!(
        m.items
            .iter()
            .any(|i| matches!(&i.kind, linx_syntax::ast::ItemKind::Fn(f) if f.name == "helper")),
        "后续函数应保留"
    );
}

#[test]
fn recovering_parser_handles_invalid_import_line_and_continues() {
    let src = "module rec2\n\nimport bad_syntax\n\nfn ok() -> i64 {\n    return 7\n}\n";
    let (m, diags) = linx_syntax::parse_recovering(src);
    let m = m.expect("应返回部分模块");
    assert!(!diags.is_empty(), "应报告 import 语法错误");
    assert!(
        m.items
            .iter()
            .any(|i| matches!(&i.kind, linx_syntax::ast::ItemKind::Fn(f) if f.name == "ok")),
        "后续函数应被解析"
    );
}
