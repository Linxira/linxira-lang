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
