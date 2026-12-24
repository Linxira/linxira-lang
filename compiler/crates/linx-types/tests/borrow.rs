//! `.lin` checked 档最小所有权/借用检查的单元与示例测试。

use std::path::{Path, PathBuf};

use linx_syntax::parse;
use linx_types::check_borrow;

fn codes(src: &str) -> Vec<&'static str> {
    let m = parse(src).expect("测试样例应当能解析");
    check_borrow(&m).into_iter().map(|d| d.code).collect()
}

fn assert_has(src: &str, code: &str) {
    let c = codes(src);
    assert!(c.contains(&code), "期望包含 `{code}`，实际：{c:?}");
}

fn assert_ok(src: &str) {
    let c = codes(src);
    assert!(c.is_empty(), "不应有借用错误，实际：{c:?}");
}

#[test]
fn moving_non_copy_value_then_using_it_is_rejected() {
    assert_has(
        r#"module m @safe
fn main() {
    let s = "hello"
    let t = s
    let n = s.len()
    println("{t} {n}")
}
"#,
        "E-MOVE-USE",
    );
}

#[test]
fn copy_values_can_be_used_repeatedly() {
    assert_ok(
        r#"module m @safe
fn main() {
    let x = 1
    let y = x
    let z = x + y
    var data = [1, 2, 3]
    let copy = data
    println("{x} {y} {z} {copy:?} {data:?}")
}
"#,
    );
}

#[test]
fn shared_and_mutable_borrows_conflict() {
    assert_has(
        r#"module m @safe
fn main() {
    var x = 1
    let r = &x
    let y = &mut x
    println("{r} {y}")
}
"#,
        "E-BORROW-CONFLICT",
    );
    assert_has(
        r#"module m @safe
fn main() {
    var x = 1
    let r = &mut x
    let y = &x
    println("{r} {y}")
}
"#,
        "E-BORROW-CONFLICT",
    );
}

#[test]
fn borrow_rules_cover_assign_move_and_mut_use() {
    assert_has(
        r#"module m @safe
fn main() {
    var x = 1
    let r = &x
    x = 2
    println("{r} {x}")
}
"#,
        "E-ASSIGN-BORROWED",
    );
    assert_has(
        r#"module m @safe
fn main() {
    var v: Vec<i64> = Vec::new()
    let r = &v
    let w = v
    println("{r:?} {w:?}")
}
"#,
        "E-MOVE-BORROWED",
    );
    assert_has(
        r#"module m @safe
fn main() {
    var x = 1
    let r = &mut x
    let y = x
    println("{r} {y}")
}
"#,
        "E-USE-BORROWED-MUT",
    );
}

#[test]
fn mutability_requirements_are_reported() {
    assert_has(
        r#"module m @safe
fn main() {
    let x = 1
    let r = &mut x
    println("{r}")
}
"#,
        "E-BORROW-MUT-IMMUTABLE",
    );
    assert_has(
        r#"module m @safe
fn main() {
    let v: Vec<i64> = Vec::new()
    v.push(1)
    println("{v:?}")
}
"#,
        "E-METHOD-IMMUTABLE",
    );
    assert_has(
        r#"module m @safe
fn main() {
    let data = [0, 0, 0]
    data[0] = 1
    println("{data:?}")
}
"#,
        "E-ASSIGN-IMMUTABLE",
    );
}

#[test]
fn move_inside_loop_is_rejected() {
    assert_has(
        r#"module m @safe
fn main() {
    let v: Vec<i64> = Vec::new()
    for i in 0..3 {
        let w = v
        println("{w:?} {i}")
    }
}
"#,
        "E-MOVE-LOOP",
    );
}

#[test]
fn borrows_end_at_block_scope() {
    let src = r#"module m @safe
fn main() {
    var x = 1
    {
        let r = &mut x
        x = 2
        println("{r} {x}")
    }
    x = 3
    println("{x}")
}
"#;
    let diags = check_borrow(&parse(src).unwrap());
    let conflicts: Vec<_> = diags
        .iter()
        .filter(|d| d.code == "E-ASSIGN-BORROWED")
        .collect();
    assert_eq!(conflicts.len(), 1, "只应在块内报一次借用冲突：{diags:?}");
    assert_eq!(conflicts[0].line, 6);
}

#[test]
fn mutable_reference_allows_writing_through_it() {
    assert_ok(
        r#"module m @safe
fn fill(xs: &mut [i64], v: i64) {
    var i = 0
    while i < xs.len() {
        xs[i] = v
        i += 1
    }
}
fn main() {
    var data = [0, 0, 0]
    fill(&mut data, 7)
    {
        let r = &mut data
        r[0] = 9
        println("{r:?}")
    }
    data[1] = 8
    println("{data:?}")
}
"#,
    );
}

#[test]
fn method_receiver_kinds_are_respected() {
    // `&self` 可多次调用且不移动接收者；`&mut self` 要求 var 接收者
    assert_ok(
        r#"module m @safe
struct Counter {
    n: i64,
}
impl Counter {
    fn new() -> Counter {
        return Counter { n: 0 }
    }
    fn get(&self) -> i64 {
        return self.n
    }
    fn bump(&mut self) {
        self.n += 1
    }
}
fn main() {
    var c = Counter::new()
    c.bump()
    let a = c.get()
    let b = c.get()
    println("{a} {b}")
}
"#,
    );
    assert_has(
        r#"module m @safe
struct Counter {
    n: i64,
}
impl Counter {
    fn bump(&mut self) {
        self.n += 1
    }
}
fn main() {
    let c = Counter { n: 0 }
    c.bump()
    println("{c.n}")
}
"#,
        "E-METHOD-IMMUTABLE",
    );
}

fn collect_lin(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("读取 examples") {
        let p = entry.expect("目录项").path();
        if p.is_dir() {
            collect_lin(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("lin") {
            out.push(p);
        }
    }
}

#[test]
fn all_lin_examples_pass_borrow_check() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples");
    let mut files = Vec::new();
    collect_lin(&dir, &mut files);
    files.sort();
    assert!(files.len() >= 10, "示例数量异常：{}", files.len());
    for f in &files {
        let src = std::fs::read_to_string(f).expect("读取示例");
        let m = parse(&src).unwrap_or_else(|e| panic!("{}: 解析失败：{e}", f.display()));
        let diags = check_borrow(&m);
        assert!(
            diags.is_empty(),
            "{}: 不应有借用错误，实际：{diags:?}",
            f.display()
        );
    }
}

#[test]
fn nll_releases_borrow_after_last_use() {
    assert_ok(
        r#"module m @safe
fn main() {
    var data = [1, 2, 3]
    let r = &data
    let n = r.len()
    data[0] = 9
    println("{n} {data:?}")
}
"#,
    );
}

#[test]
fn escaping_borrow_keeps_borrow_alive() {
    assert_has(
        r#"module m @safe
struct Holder { f: &i64 }
fn main() {
    var data = [1, 2, 3]
    let r = &data
    let h = Holder { f: r }
    data[0] = 9
    println("{h.f}")
}
"#,
        "E-ASSIGN-BORROWED",
    );
}

#[test]
fn loop_and_while_let_pass_borrow_check() {
    assert_ok(
        r#"module m @safe
fn main() {
    var stack = [1, 2, 3]
    var sum = 0
    while let Some(x) = stack.pop() {
        sum += x
    }
    var i = 0
    loop {
        i += 1
        if i == 2 {
            continue
        }
        if i >= 3 {
            break
        }
    }
    println("{sum} {i} {stack.len()}")
}
"#,
    );
}

#[test]
fn partial_field_move_allows_other_fields() {
    assert_ok(
        r#"module m @safe
struct Bag { name: string, count: i64 }
fn main() {
    let b = Bag { name: "x", count: 1 }
    let n = b.name
    let c = b.count
    println("{n} {c}")
}
"#,
    );
}

#[test]
fn partial_field_move_rejects_reuse_and_whole_use() {
    assert_has(
        r#"module m @safe
struct Bag { name: string, count: i64 }
fn main() {
    let b = Bag { name: "x", count: 1 }
    let n = b.name
    let m = b.name
    println("{n} {m}")
}
"#,
        "E-MOVE-USE",
    );
    assert_has(
        r#"module m @safe
struct Bag { name: string, count: i64 }
fn main() {
    let b = Bag { name: "x", count: 1 }
    let n = b.name
    let z = b
    println("{n} {z.count}")
}
"#,
        "E-MOVE-USE",
    );
}

#[test]
fn returning_reference_to_local_is_rejected() {
    assert_has(
        r#"module m @safe
fn bad() -> &i64 {
    let v = 1
    return &v
}
"#,
        "E-BORROW-ESCAPE",
    );
    assert_has(
        r#"module m @safe
fn bad() -> Option<&i64> {
    let v = 1
    return Some(&v)
}
"#,
        "E-BORROW-ESCAPE",
    );
}

#[test]
fn returning_borrow_through_call_is_tracked() {
    assert_has(
        r#"module m @safe
fn id<'a>(x: &'a i64) -> &'a i64 {
    return x
}
fn bad() -> &i64 {
    let v = 1
    let r = id(&v)
    return r
}
"#,
        "E-BORROW-ESCAPE",
    );
}

#[test]
fn lifetime_parameters_are_checked() {
    assert_ok(
        r#"module m @safe
fn pick<'a>(x: &'a i64, y: &'a i64) -> &'a i64 {
    return x
}
fn forward<'a>(x: &'a i64) -> &'a i64 {
    x
}
"#,
    );
    assert_has(
        r#"module m @safe
fn bad(x: &'a i64) -> &'a i64 {
    return x
}
"#,
        "E-LIFETIME-UNDECLARED",
    );
    assert_has(
        r#"module m @safe
fn bad<'a>(x: &i64) -> &'a i64 {
    return x
}
"#,
        "E-LIFETIME-UNBOUND",
    );
    assert_has(
        r#"module m @safe
fn bad<'a, 'b>(x: &'b i64) -> &'a i64 {
    return x
}
"#,
        "E-LIFETIME-MISMATCH",
    );
}
