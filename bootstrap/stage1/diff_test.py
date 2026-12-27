#!/usr/bin/env python3
"""Stage 1 与 Stage 0 差分测试（零第三方依赖）。

对覆盖范围内的 (行号, 错误码, 消息) 三元组，比对：
  Stage 0（旧）：linx check --format=json <file>
  Stage 1（新）：linx run bootstrap/stage1/front.linx -- <file>
Stage 1 输出格式为 "<line> <CODE> <message>"。

第一批覆盖：规则层 13 个错误码（模块头 / import / 属性位置）。
第二批覆盖：类型与调用检查 9 个错误码（E-ARITY、E-ARG-TYPE、E-UNDEFINED-VAR、
  E-COND-NOT-BOOL、E-RETURN-TYPE、E-ASSIGN-IMMUTABLE、E-ASSIGN-TYPE、
  E-TYPE-MISMATCH、E-DEP-UNDEFINED），含跨模块 pub fn 与别名导入。
第三批覆盖：成员/索引/方法/迭代/match 9 个错误码（E-NO-FIELD、E-STRUCT-UNKNOWN、
  E-STRUCT-FIELD、E-STRUCT-MISSING、E-INDEX-TYPE、E-NOT-INDEXABLE、
  E-NO-METHOD、E-NOT-ITERABLE、E-MATCH-ARM），含结构体字面量与字段赋值、
  Vec/string 索引、内建与 impl 方法调用、for in、简单 match 与守卫。
第四批覆盖：表达式与构造层 8 个错误码（E-BINOP、E-UNOP、E-TRY-NON-RESULT、
  E-NOT-CALLABLE、E-IF-BRANCH、E-ARRAY-ELEM、E-ARRAY-LEN、E-TUPLE-INDEX），
  含完整优先级（算术/移位/位/比较/逻辑/范围）、一元运算、`?`、调用非函数值、
  if/else 与块表达式、数组字面量/重复、元组字面量与下标、浮点字面量。
第五批覆盖：用户枚举与模式类型/常量初值 3 个错误码（E-ENUM-VARIANT、
  E-PATTERN-TYPE、E-CONST-TYPE），含单元/元组/结构体变体的构造与 match 模式、
  枚举结构体字段字面量、元组/Some/Ok/Err 模式、const/static 初值类型。
第六批（无新增错误码，扩充 5 个夹具深化既有码覆盖面）：类型变量统一与最内层
  不匹配类型对显示、函数类型 `fn(...) -> ...` 与闭包（`|x| ...` / `||`）、
  `let`/`var` 解构（含元组/结构体/枚举/字面量模式与可变解构）、`if let`/`while let`、
  C 风格 `for i := ...` 与 for-in 模式解构、`Some`/`Ok`/`Err`/`Vec::new` 等构造类型、
  match 分支逗号可省略、结构体模式字段检查。
第七批（无新增错误码，扩充 6 个夹具）：泛型函数/结构体/枚举/impl 方法体：
  类型参数刚性（与 `Ty::Param` 的 `T`/`U` 显示一致）、调用点以 fresh 推断变量
  实例化泛型参数、泛型结构体字面量与字段访问及结构体模式替换、泛型枚举构造与
  枚举模式替换、泛型 impl（含具体实例 impl、`impl Trait for T`、方法自身泛型）
  方法体检查与方法调用实例化。
第八批（14 个新增错误码，扩充 6 个夹具）：`.lin` checked 档的最小所有权/借用与
  生命周期检查，含非 Copy 移动与复用（E-MOVE-USE）、循环内移动（E-MOVE-LOOP）、
  借用冲突与不可变借用可变借（E-BORROW-CONFLICT / E-BORROW-MUT-IMMUTABLE）、
  借用期间移动/赋值/使用（E-MOVE-BORROWED / E-MOVE-BORROW / E-ASSIGN-BORROWED /
  E-USE-BORROWED-MUT）、可变接收者方法（E-METHOD-IMMUTABLE）、局部引用逃逸
  （E-BORROW-ESCAPE）与生命周期声明/绑定/来源一致性（E-LIFETIME-*）。

用法：
    python bootstrap/stage1/diff_test.py
"""
import collections
import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LINX = ROOT / "compiler" / "target" / "release" / "linx.exe"
FRONT = ROOT / "bootstrap" / "stage1" / "front.linx"

RULE_CODES = {
    "E-EXT-UNKNOWN", "E-MODULE-NAME", "E-TIER-UNKNOWN", "E-DISC-SET-BY-EXT",
    "E-DISCIPLINE-UNKNOWN", "E-SAFE-ONLY-LIN", "E-ATTR-PLACE", "E-ATTR-UNKNOWN",
    "E-TIER-BASE-NOGC", "E-IMPORT-NO-EXT", "E-UPWARD-IMPORT", "E-IMPORT-PATH",
    "E-IMPORT-READ",
}
TYPE_CODES = {
    "E-ARITY", "E-ARG-TYPE", "E-UNDEFINED-VAR", "E-COND-NOT-BOOL",
    "E-RETURN-TYPE", "E-ASSIGN-IMMUTABLE", "E-ASSIGN-TYPE", "E-TYPE-MISMATCH",
    "E-DEP-UNDEFINED",
}
THIRD_CODES = {
    "E-NO-FIELD", "E-STRUCT-UNKNOWN", "E-STRUCT-FIELD", "E-STRUCT-MISSING",
    "E-INDEX-TYPE", "E-NOT-INDEXABLE", "E-NO-METHOD", "E-NOT-ITERABLE",
    "E-MATCH-ARM",
}
FOURTH_CODES = {
    "E-BINOP", "E-UNOP", "E-TRY-NON-RESULT", "E-NOT-CALLABLE",
    "E-IF-BRANCH", "E-ARRAY-ELEM", "E-ARRAY-LEN", "E-TUPLE-INDEX",
}
FIFTH_CODES = {
    "E-ENUM-VARIANT", "E-PATTERN-TYPE", "E-CONST-TYPE",
}
BORROW_CODES = {
    "E-MOVE-USE", "E-MOVE-BORROW", "E-MOVE-BORROWED", "E-MOVE-LOOP",
    "E-BORROW-CONFLICT", "E-BORROW-MUT-IMMUTABLE", "E-USE-BORROWED-MUT",
    "E-ASSIGN-BORROWED", "E-ASSIGN-IMMUTABLE", "E-METHOD-IMMUTABLE",
    "E-BORROW-ESCAPE", "E-LIFETIME-UNDECLARED", "E-LIFETIME-UNBOUND",
    "E-LIFETIME-MISMATCH",
}
COVERED = RULE_CODES | TYPE_CODES | THIRD_CODES | FOURTH_CODES | FIFTH_CODES | BORROW_CODES

# 负向样例：每条都期望 Stage 0 与 Stage 1 给出完全相同的诊断三元组。
BAD_FIXTURES = {
    # 第一批：规则层
    "bad_module_name.linx": 'module wrong\nfn main() {}\n',
    "bad_ext.linx": 'module bad_ext\nimport "missing.txt"\nfn main() {}\n',
    "upward.lin": 'module upward\nimport "app.linx"\nfn main() {}\n',
    "bad_path.linx": 'module bad_path\nimport "a\\\\b.lin"\nfn main() {}\n',
    "safe_on_linx.linx": 'module safe_on_linx @safe\nfn main() {}\n',
    "tier_base_on_lin.lin": 'module tier_base_on_lin @tier(base)\nfn main() {}\n',
    "tier_unknown.linx": 'module tier_unknown @tier(nope)\nfn main() {}\n',
    "attr_place.linx": 'module attr_place @inline\nfn main() {}\n',
    "attr_unknown.linx": 'module attr_unknown @weird\nfn main() {}\n',
    "disc_on_linx.linx": 'module disc_on_linx @tier(base, discipline=owned)\nfn main() {}\n',
    "disc_unknown.lin": 'module disc_unknown @tier(discipline=magic)\nfn main() {}\n',
    "missing_import.linx": 'module missing_import\nimport "no_such_file.lin"\nfn main() {}\n',
    # 第二批：类型与调用
    "arity.linx": (
        'module arity\nfn add(a: i64, b: i64) -> i64 {\n    return a + b\n}\n'
        'fn main() {\n    let x = add(1)\n    let y = add(1, 2, 3)\n}\n'
    ),
    "argtype.linx": (
        'module argtype\nfn add(a: i64, b: i64) -> i64 {\n    return a + b\n}\n'
        'fn main() {\n    let x = add("s", 2)\n}\n'
    ),
    "undef_use.linx": 'module undef_use\nfn main() {\n    let x = 1\n    println(y)\n}\n',
    "undef_assign.linx": 'module undef_assign\nfn main() {\n    zz = 1\n}\n',
    "cond.linx": (
        'module cond\nfn main() {\n    if 1 {\n        println("a")\n    }\n'
        '    while 0 {\n        break\n    }\n}\n'
    ),
    "cond_string.linx": 'module cond_string\nfn main() {\n    while "s" {\n        break\n    }\n}\n',
    "ret.linx": (
        'module ret\nfn f() -> i64 {\n    return "s"\n}\n'
        'fn g() -> i64 {\n    "s"\n}\nfn main() {\n    let x = f()\n}\n'
    ),
    "ret_unit.linx": 'module ret_unit\nfn f() {\n    return 1\n}\nfn main() {\n    f()\n}\n',
    "assign_immut.linx": (
        'module assign_immut\nfn main() {\n    let x = 1\n    x = 2\n'
        '    x += 1\n}\n'
    ),
    "assign_type.linx": 'module assign_type\nfn main() {\n    var x = 1\n    x = "s"\n}\n',
    "let_type.linx": 'module let_type\nfn main() {\n    let x: i64 = "s"\n}\n',
    "var_type.linx": 'module var_type\nfn main() {\n    var x: i64 = "s"\n}\n',
    "multiline.linx": (
        'module multiline\nfn add(a: i64, b: i64) -> i64 {\n    return a + b\n}\n'
        'fn main() {\n    let x = add(\n        "s",\n        2\n    )\n'
        '    let y = 1\n    y = 2\n}\n'
    ),
    "dep_call.linx": (
        'module dep_call\nimport "helper.lin" as h\nfn main() {\n'
        '    let a = h::yes("s")\n    let b = h::priv_fn(1)\n'
        '    let c = h::yes(1, 2)\n    let d = zzz::unknown(1)\n}\n'
    ),
    # 第三批：结构体字段 / 索引 / 方法 / for / match
    "fields3.linx": (
        'module fields3\nstruct P {\n    x: i64,\n    y: string,\n}\n'
        'fn main() {\n    let p = P { x: 1, y: "a" }\n    let a = p.x\n'
        '    let b = p.z\n    let q = P { x: 1, y: 2 }\n    let r = P { x: 1 }\n'
        '    let s = P { x: 1, y: "a", z: 2 }\n    let t = Q { x: 1 }\n'
        '    let n = 1\n    let m = n.x\n    println("{a} {b} {q} {r} {s} {t} {m}")\n}\n'
    ),
    "field_assign3.linx": (
        'module field_assign3\nstruct P {\n    x: i64,\n}\n'
        'fn main() {\n    let p = P { x: 1 }\n    p.x = 2\n'
        '    var q = P { x: 1 }\n    q.x = "s"\n}\n'
    ),
    "index3.linx": (
        'module index3\nfn main() {\n    let v: Vec<i64> = Vec::new()\n'
        '    let a = v[0]\n    let b = v["s"]\n    let c = 5[0]\n'
        '    let s = "abc"\n    let d = s[1]\n    let e = s["x"]\n'
        '    let f = v[0].len()\n}\n'
    ),
    "method3.linx": (
        'module method3\nstruct P {\n    x: i64,\n}\n'
        'fn main() {\n    let p = P { x: 1 }\n    let a = p.foo()\n'
        '    let s = "abc"\n    let b = s.len()\n    let c = s.nope()\n'
        '    let d = s.split(1)\n    let v: Vec<i64> = Vec::new()\n'
        '    v.push("s")\n    v.push()\n    let e = v.len()\n'
        '    let o: Option<i64> = None\n    let f = o.unwrap()\n'
        '    let g = o.unwrap_or("x")\n}\n'
    ),
    "for3.linx": (
        'module for3\nfn main() {\n    let v: Vec<i64> = Vec::new()\n'
        '    for x in v {\n        let y = x + 1\n    }\n    let n = 5\n'
        '    for z in n {\n        let w = z\n    }\n'
        '    for ch in "abc" {\n        let k = ch\n    }\n}\n'
    ),
    "match3.linx": (
        'module match3\nfn f(v: Option<i64>) -> i64 {\n    match v {\n'
        '        Some(n) => return n,\n        None => return 0,\n    }\n}\n'
        'fn g(v: Option<i64>) -> i64 {\n    match v {\n'
        '        Some(n) => n,\n        None => "s",\n    }\n}\n'
        'fn h(v: Option<i64>) -> i64 {\n    match v {\n'
        '        Some(n) if n => n,\n        None => 0,\n    }\n}\n'
        'fn k(x: i64) -> i64 {\n    match x {\n        1 => 10,\n'
        '        "s" => 20,\n        _ => 30,\n    }\n}\n'
        'fn main() {\n    let a = f(None)\n    let b = g(Some(1))\n'
        '    let c = h(None)\n    let d = k(1)\n}\n'
    ),
    "impl3.linx": (
        'module impl3\nstruct P {\n    x: i64,\n}\nimpl P {\n'
        '    fn get(self) -> i64 {\n        return self.x\n    }\n'
        '    fn bad(self) -> i64 {\n        return "s"\n    }\n}\n'
        'fn main() {\n    let p = P { x: 1 }\n    let a = p.get()\n'
        '    let b = p.missing()\n}\n'
    ),
    # 第四批：表达式与构造层
    "binop4.linx": (
        'module binop4\nfn main() {\n'
        '    let a = 1 + "s"\n    let b = 1.5 + 2\n'
        '    let c = 1 & "s"\n    let d = 1 == "s"\n'
        '    let e = true && 1\n    let f = 1.. "s"\n'
        '    let g = 1 << "s"\n    let h = "a" | "b"\n}\n'
    ),
    "unop4.linx": (
        'module unop4\nfn main() {\n    let a = !5\n'
        '    let b = -"s"\n    let c = !"s"\n'
        '    let d = *5\n    let e = &5\n}\n'
    ),
    "tryop4.linx": (
        'module tryop4\nfn main() {\n    let n = 5\n'
        '    let a = n?\n    let s = "x"\n    let b = s?\n'
        '    let r: Result<i64, string> = Ok(1)\n    let c = r?\n'
        '    let o: Option<i64> = Some(1)\n    let d = o?\n}\n'
    ),
    "notcall4.linx": (
        'module notcall4\nfn main() {\n    let n = 5\n'
        '    let a = n()\n    let s = "x"\n    let b = s(1)\n'
        '    let c = (1)(2)\n    let d = [1, 2](0)\n}\n'
    ),
    "ifbranch4.linx": (
        'module ifbranch4\n'
        'fn f(c: bool) -> i64 {\n    if c { 1 } else { "s" }\n}\n'
        'fn g(c: bool) -> i64 {\n    if c { 1 }\n}\n'
        'fn main() {\n    let x = if true { 1 } else { "s" }\n'
        '    let y = if true { 1 }\n    let z = if 1 { 1 } else { 2 }\n'
        '    let a = { 1 }\n    let b = { "s" }\n'
        '    let c = if true { a } else { b }\n}\n'
    ),
    "array4.linx": (
        'module array4\nfn main() {\n'
        '    let a = [1, "s", 3]\n    let b = [1, 2, 3]\n'
        '    let c = [0; "s"]\n    let d = [0; 3]\n'
        '    let e = ["a", "b"][1]\n    let f = [1, 2][0]\n}\n'
    ),
    "tuple4.linx": (
        'module tuple4\nfn main() {\n    let t = (1, "a")\n'
        '    let a = t.0\n    let b = t.2\n    let c = t.x\n'
        '    let d = 5.0\n}\n'
    ),
    # 浮点方法（第四批补充）：未知方法 / 参数类型 / 参数个数，Stage 0 与 Stage 1 应逐条一致。
    "floatmethod5.linx": (
        'module floatmethod5\n'
        'fn main() {\n'
        '    let x = 4.0\n'
        '    let a = x.sqrt()\n'
        '    let b = x.foo()\n'
        '    let c = x.pow("two")\n'
        '    let d = x.pow()\n'
        '    let e = x.is_nan()\n'
        '}\n'
    ),
    # 用户枚举变体构造 / 字段字面量（第五批）。
    "enum5.linx": (
        'module enum5\nenum E {\n    A,\n    B(i64),\n    C { x: i64 },\n}\n\n'
        'fn main() {\n'
        '    let a = E::Missing\n'
        '    let b = E::A(1)\n'
        '    let c = E::B()\n'
        '    let d = E::B("s")\n'
        '    let e = E::C(1)\n'
        '    let f = E::B { x: 1 }\n'
        '    let g = E::C { x: "s" }\n'
        '    let h = E::C { y: 1 }\n'
        '    let i = E::C { x: 1, z: 2 }\n'
        '    let j = E::A { }\n'
        '}\n'
    ),
    # 枚举变体模式 / 元组与 Option/Result 模式（第五批）。
    "pattern5.linx": (
        'module pattern5\n'
        'enum E {\n    A,\n    B(i64),\n    C { x: i64, y: string },\n}\n\n'
        'fn f(v: E) -> i64 {\n    match v {\n'
        '        E::A => 1,\n'
        '        E::A(x) => 2,\n'
        '        E::B => 3,\n'
        '        E::B(x, y) => 4,\n'
        '        E::B { x } => 5,\n'
        '        E::C(x) => 6,\n'
        '        E::C { x, y, z } => 7,\n'
        '        E::Missing => 8,\n'
        '        _ => 9,\n'
        '    }\n}\n'
        'fn g(v: E) -> i64 {\n    match v {\n'
        '        E::C { x: "s", y } => 1,\n'
        '        E::C { x: 1, y } => 2,\n'
        '        E::B(n) => n,\n'
        '        _ => 0,\n'
        '    }\n}\n'
    ),
    "tuple5.linx": (
        'module tuple5\n'
        'fn a(p: (i64, string)) -> i64 {\n    match p {\n        (x, y) => 1,\n    }\n}\n'
        'fn b(x: i64) -> i64 {\n    match x {\n        (y, z) => 1,\n        _ => 0,\n    }\n}\n'
        'fn c(p: (i64, string)) -> i64 {\n    match p {\n'
        '        (x, y, z) => 1,\n        _ => 0,\n    }\n}\n'
        'fn d(x: i64) -> i64 {\n    match x {\n'
        '        Some(y) => 1,\n        Ok(n) => 2,\n        Err(e) => 3,\n        _ => 4,\n'
        '    }\n}\n'
        'fn e(o: Option<i64>) -> i64 {\n    match o {\n'
        '        Some(a, b) => 1,\n        None => 0,\n    }\n}\n'
    ),
    # const/static 初值类型（第五批）。
    "const5.linx": (
        'module const5\n'
        'const A: i64 = "s"\n'
        'const B: string = 1\n'
        'const C: i64 = A + 1\n'
        'const D: i64 = B\n'
        'const F: i64 = 1 + "s"\n'
        'const G: i64 = missing_name\n'
        'static H: bool = 1 < 2\n'
        'fn main() {\n'
        '    let x = A\n    let y = C\n    let z = H\n'
        '    println("{x} {y} {z}")\n}\n'
    ),
    # Map/Set 内建方法（第五批补充）：未知方法 / 参数类型 / 参数个数，双端逐条一致。
    "mapmethod5.linx": (
        'module mapmethod5\n'
        'fn main() {\n'
        '    var m: Map<string, i64> = Map::new()\n'
        '    m.insert("a", 1)\n'
        '    let a = m.get("a").unwrap_or(0)\n'
        '    let b = m.foo()\n'
        '    let c = m.insert("a")\n'
        '    let d = m.insert(1, 2)\n'
        '    let e = m.get(1)\n'
        '    let f = m.contains(2)\n'
        '    var s: Set<i64> = Set::new()\n'
        '    s.insert(1)\n'
        '    let g = s.push(2)\n'
        '    let h = s.insert("x")\n'
        '    let i = s.contains("x")\n'
        '    let j: Vec<i64> = s.to_vec()\n'
        '}\n'
    ),
    # 第六批：闭包 / 函数类型 / 类型变量统一与最内层不匹配对。
    "closures6.linx": (
        'module closures6\n'
        'fn take(f: fn(i64) -> i64) -> i64 {\n    return f(1)\n}\n'
        'fn main() {\n'
        '    let cap = 10\n'
        '    let add = |x| x + cap\n'
        '    let a = add(1)\n'
        '    let b = add("s")\n'
        '    let c = add(1, 2)\n'
        '    let zero = || 42\n'
        '    let d = zero(1)\n'
        '    let e = take(|y: i64| y * 2)\n'
        '    let g = take(|y: string| y)\n'
        '    let h = take(|y| y)\n'
        '    let i = h(1)\n'
        '    let j = h("s")\n'
        '    let k = take(5)\n'
        '    let m: fn(i64) -> string = add\n'
        '    let n = add(2)(3)\n'
        '    let p = 1(2)\n'
        '    let q = |x: i64| x + true\n'
        '    println("{a} {b} {c} {d} {e} {g} {i} {j} {k} {m} {n} {p} {q}")\n}\n'
    ),
    # 第六批：C 风格 for 循环、循环变量作用域与类型、步进表达式。
    "forc6.linx": (
        'module forc6\n'
        'fn main() {\n'
        '    for i := 0; i < 3; i += 1 {\n        let a = i + 1\n'
        '        i = 4\n        i = "s"\n    }\n'
        '    for j := "s"; j; j += 1 {\n        break\n    }\n'
        '    for k := 0; k < 3; k += 1 {\n        let b = zz\n    }\n'
        '    let c = i\n'
        '    for m := 0; q < 3; m += 1 {\n        break\n    }\n'
        '    for n in 0..3 {\n        let d = n + 1\n    }\n'
        '    let e = n\n'
        '}\n'
    ),
    # 第六批：if let / while let 的模式绑定与分支类型。
    "ifwhilelet6.linx": (
        'module ifwhilelet6\n'
        'fn main() {\n'
        '    let o: Option<i64> = Some(1)\n'
        '    if let Some(x) = o {\n        let a = x + 1\n    }\n'
        '    if let Some(x, y) = o {\n        let q1 = x\n    }\n'
        '    if let Some(x) = 5 {\n        let q2 = x\n    }\n'
        '    let r1 = if let Some(v) = o { v } else { "s" }\n'
        '    let r2 = if let Some(v) = o { v }\n'
        '    while let Some(x) = o {\n        let q3 = x + 1\n    }\n'
        '    while let (a, b) = 1 {\n        let q4 = a\n    }\n'
        '    while let Some(x, y) = o {\n        let q5 = x\n    }\n'
        '    let w = x\n'
        '    let z = q1\n'
        '    let r = if let Some(v) = o { v } else if let Some(v2) = o { v2 } else { 0 }\n'
        '    println("{r1} {r2} {w} {z} {r}")\n}\n'
    ),
    # 第六批：let / var 解构绑定、结构体与枚举及字面量模式、for-in 模式解构。
    "patterns6.linx": (
        'module patterns6\n'
        'struct P {\n    x: i64,\n    y: string,\n}\n'
        'enum E {\n    A,\n    B(i64),\n    C { x: i64, y: string },\n}\n'
        'fn main() {\n'
        '    let p = P { x: 1, y: "s" }\n'
        '    let P { x, y } = p\n'
        '    let P { x: q1, z } = p\n'
        '    let Q { x } = p\n'
        '    let (a, b) = (1, "s")\n'
        '    let (c, d) = 1\n'
        '    let (e, f, g) = (1, 2)\n'
        '    let 1 = "s"\n'
        '    let Some(v) = 5\n'
        '    let Ok(v2) = Some(1)\n'
        '    let Err(e2) = Some(1)\n'
        '    var (m, n) = (1, "s")\n'
        '    m = 2\n    n = 3\n'
        '    let (i1, j1) = (1, "s")\n'
        '    i1 = 4\n'
        '    let P { x: 2, y: 3 } = p\n'
        '    let P { x: 1, y: "s" } = p\n'
        '    for (u, w) in [(1, "a")] {\n        let k = u\n    }\n'
        '    for (u2, w2) in [(1, "a")] {\n        let k2 = u2 + "s"\n    }\n'
        '    let z2 = z\n'
        '    println("{x} {y} {a} {b} {k} {k2} {z2}")\n'
        '}\n'
    ),
    # 第七批：泛型函数（类型参数刚性与调用点 fresh 推断变量实例化）。
    "genericfn7.linx": (
        'module genericfn7\n'
        'fn id<T>(x: T) -> T {\n    return x\n}\n'
        'fn bad<T>(x: T) -> i64 {\n    return x\n}\n'
        'fn pick<T>(a: T, b: T) -> T {\n    return a\n}\n'
        'fn two<T, U>(a: T, b: U) -> T {\n    return b\n}\n'
        'fn addone<T>(x: T) -> T {\n    return x + 1\n}\n'
        'fn main() {\n'
        '    let a = id(1)\n'
        '    let b = id("s")\n'
        '    let c = pick(1, "s")\n'
        '    let d = pick(1, 2)\n'
        '    let e: i64 = b\n'
        '    let f = id(1, 2)\n'
        '    let g = two(1, "s")\n'
        '    let h = addone("s")\n'
        '}\n'
    ),
    # 第七批：泛型结构体字面量/字段访问与泛型参数替换。
    "genericstruct7.linx": (
        'module genericstruct7\n'
        'struct Box<T> {\n    v: T,\n}\n'
        'struct Pair<A, B> {\n    a: A,\n    b: B,\n}\n'
        'fn unbox<T>(b: Box<T>) -> T {\n    return b.v\n}\n'
        'fn main() {\n'
        '    let b = Box { v: 1 }\n'
        '    let a = b.v\n'
        '    let x = b.v + "s"\n'
        '    let p = Pair { a: 1, b: "s" }\n'
        '    let y = p.a + "s"\n'
        '    let z = p.c\n'
        '    let q = Box { w: 3 }\n'
        '    let r = Box { }\n'
        '    let t = Box { v: "s" }\n'
        '    let u = t.v + 1\n'
        '    let w = unbox(Box { v: 2 })\n'
        '    let w2: string = w\n'
        '    let w3 = unbox(5)\n'
        '}\n'
    ),
    # 第七批：泛型 impl（含具体实例 impl）方法体检查与方法调用实例化。
    "genericimpl7.linx": (
        'module genericimpl7\n'
        'struct Box<T> {\n    v: T,\n}\n'
        'impl<T> Box<T> {\n'
        '    fn get(self) -> T {\n        return self.v\n    }\n'
        '    fn bad(self) -> i64 {\n        return self.v\n    }\n'
        '    fn put(&mut self, x: T) {\n        self.v = x\n        self.v = 1\n    }\n'
        '    fn same(self, x: T) -> T {\n        return x\n    }\n}\n'
        'impl Box<i64> {\n'
        '    fn only_i64(self) -> i64 {\n        return self.v\n    }\n'
        '    fn nope(self) -> string {\n        return self.v\n    }\n}\n'
        'fn main() {\n'
        '    let b = Box { v: 1 }\n'
        '    let a = b.get()\n'
        '    let c: string = a\n'
        '    let d = b.same("s")\n'
        '    let e = b.same(1, 2)\n'
        '    let f = b.only_i64()\n'
        '    let g = b.only_i64() + "s"\n'
        '    var h = Box { v: "s" }\n'
        '    h.put(1)\n'
        '    h.put("s")\n'
        '    let i = h.get()\n'
        '    let j = h.only_i64()\n'
        '}\n'
    ),
    # 第七批：泛型枚举构造/字段字面量与模式绑定替换。
    "genericenum7.linx": (
        'module genericenum7\n'
        'enum Maybe<T> {\n    Nothing,\n    Just(T),\n    Wrap { v: T },\n}\n'
        'fn get_or<T>(m: Maybe<T>, d: T) -> T {\n    match m {\n'
        '        Maybe::Nothing => d,\n        Maybe::Just(x) => x,\n'
        '        Maybe::Wrap { v } => v,\n    }\n}\n'
        'fn main() {\n'
        '    let a = Maybe::Just(1)\n'
        '    let b: Maybe<string> = Maybe::Just("s")\n'
        '    let c = Maybe::Just(1)\n'
        '    let d: Maybe<string> = c\n'
        '    let e = Maybe::Nothing\n'
        '    let f: Maybe<i64> = Maybe::Nothing\n'
        '    let g = Maybe::Wrap { v: 1 }\n'
        '    let h = Maybe::Wrap { v: "s" }\n'
        '    let j = get_or(Maybe::Just(1), 2)\n'
        '    let k: Maybe<i64> = Maybe::Just("s")\n'
        '    let l = Maybe::Just(1, 2)\n'
        '    let m: Maybe<i64> = Maybe::Just(1)\n'
        '    match m {\n'
        '        Maybe::Just(v) => { let s = v + "s" }\n'
        '        Maybe::Wrap { v } => { let s2 = v + "s" }\n'
        '        Maybe::Nothing => {}\n'
        '    }\n'
        '}\n'
    ),
    # 第七批：泛型方法自身类型参数、trait impl 泛型、嵌套泛型与函数类型泛型。
    "genericadv7.linx": (
        'module genericadv7\n'
        'struct Box<T> {\n    v: T,\n}\n'
        'enum Maybe<T> {\n    Nothing,\n    Just(T),\n    Wrap { v: T },\n}\n'
        'trait Show {\n    fn show(self) -> string;\n}\n'
        'impl<T> Show for Box<T> {\n'
        '    fn show(self) -> string {\n        return "box"\n    }\n}\n'
        'impl<T> Box<T> {\n'
        '    fn map_it<U>(self, x: U) -> U {\n        return x\n    }\n'
        '    fn swap(self, other: Box<T>) -> Box<T> {\n        return other\n    }\n}\n'
        'fn pair<T>(x: T) -> (T, T) {\n    return (x, x)\n}\n'
        'fn twice<T>(x: T) -> T {\n    return id(x)\n}\n'
        'fn id<U>(x: U) -> U {\n    return x\n}\n'
        'fn apply<T>(f: fn(T) -> T, x: T) -> T {\n    return f(x)\n}\n'
        'fn wrap2<T>(x: T) -> Box<Box<T>> {\n    return Box { v: Box { v: x } }\n}\n'
        'fn main() {\n'
        '    let b = Box { v: 1 }\n'
        '    let t = b.map_it("s")\n'
        '    let t2: i64 = b.map_it("s")\n'
        '    let b2 = b.swap(Box { v: 2 })\n'
        '    let b3 = b.swap(Box { v: "s" })\n'
        '    let p = pair(1)\n'
        '    let p2: (i64, string) = p\n'
        '    let w = twice("s")\n'
        '    let w2: i64 = w\n'
        '    let a = apply(|n: i64| n + 1, 2)\n'
        '    let a2 = apply(|s: string| s + "x", "y")\n'
        '    let a3 = apply(|n: i64| n + 1, "y")\n'
        '    let n = wrap2(1)\n'
        '    let nv = n.v.v\n'
        '    let nv2 = n.v.v + "s"\n'
        '    let m = Maybe::Just(Box { v: 2 })\n'
        '    let mv = m\n'
        '    match mv {\n'
        '        Maybe::Just(bx) => { let q = bx.v + "s" }\n'
        '        _ => {}\n'
        '    }\n'
        '    let s = b.show()\n'
        '    let s2: i64 = s\n'
        '}\n'
    ),
    # 第八批：借用/移动/生命周期
    "borrow_move.lin": 'module bmove\nstruct P {\n    s: string,\n    n: i64,\n}\nfn use_owned(p: P) {\n    let _ = p\n}\nfn take_str(s: string) -> string {\n    return s\n}\nfn main() {\n    let s = "hello"\n    let t = s\n    let u = s.len()\n    println("{t} {u}")\n    let a = take_str(s)\n    println("{a}")\n    let v: Vec<i64> = Vec::new()\n    let w = v\n    let z = v.len()\n    println("{w:?} {z}")\n    let p = P { s: "x", n: 1 }\n    let q = p\n    let k = p.s\n    println("{q.s} {k}")\n}\n',
    # 第八批：借用/移动/生命周期
    "borrow_borrow.lin": 'module bborrow\nstruct P {\n    n: i64,\n}\nimpl P {\n    fn bump(&mut self) {\n        self.n += 1\n    }\n    fn get(self) -> i64 {\n        return self.n\n    }\n}\nfn by_ref(x: &i64) -> i64 {\n    return *x\n}\nfn main() {\n    var x = 1\n    let r = &x\n    let y = &mut x\n    println("{r} {y}")\n    var a = 1\n    let r2 = &a\n    a = 2\n    println("{r2} {a}")\n    var b = 1\n    let r3 = &mut b\n    let c = b\n    println("{r3} {c}")\n    let d = 1\n    let r4 = &mut d\n    println("{r4}")\n    var p = P { n: 1 }\n    p.bump()\n    println("{p.n}")\n    let q = P { n: 2 }\n    q.bump()\n    println("{q.n}")\n    var e = 1\n    let r5 = &mut e\n    let f = e + 1\n    println("{r5} {f}")\n    var g: Vec<i64> = Vec::new()\n    let r6 = &g\n    let h = g\n    println("{r6:?} {h:?}")\n    let m = g\n    println("{m:?}")\n}\n',
    # 第八批：借用/移动/生命周期
    "borrow_life.lin": 'module blife\nfn bad_ret<\'a>(x: &\'a i64) -> &\'b i64 {\n    return x\n}\nfn unbound(x: &i64) -> &\'a i64 {\n    return x\n}\nfn escape() -> &i64 {\n    var x = 1\n    return &x\n}\nfn escape_tmp() -> &i64 {\n    return &1\n}\nfn mismatch<\'a, \'b>(x: &\'a i64, y: &\'b i64) -> &\'b i64 {\n    return x\n}\nfn valid<\'a>(x: &\'a i64) -> &\'a i64 {\n    return x\n}\nfn main() {\n    var z = 5\n    let r = valid(&z)\n    println("{r}")\n}\n',
    # 第八批：借用/移动/生命周期
    "borrow_loop.lin": 'module bloop\nfn main() {\n    let v: Vec<i64> = Vec::new()\n    for i in 0..3 {\n        let w = v\n        println("{w:?} {i}")\n    }\n    var k = 1\n    let r = &k\n    r = &k\n    println("{r}")\n}\n',
    # 第八批：借用/移动/生命周期
    "borrow_more.lin": 'module bmore\nstruct P {\n    n: i64,\n}\nimpl P {\n    fn bump(&mut self) {\n        self.n += 1\n    }\n}\nfn unbound2<\'a>(x: &i64) -> &\'a i64 {\n    return x\n}\nfn param_undeclared(x: &\'a i64) -> i64 {\n    return *x\n}\nfn main() {\n    let s = "hello"\n    let t = s\n    let r = &s\n    println("{t} {r}")\n    var p = P { n: 1 }\n    let rp = &p\n    p.bump()\n    p.n = 2\n    println("{rp} {p.n}")\n}\n',
}

# 正向样例：合法代码必须零诊断（验证新前端不会误报）。
GOOD_FIXTURES = {
    "valid_simple.linx": (
        'module valid_simple\n'
        'fn add(a: i64, b: i64) -> i64 {\n    return a + b\n}\n'
        'fn fact(n: i64) -> i64 {\n    if n <= 1 {\n        return 1\n    }\n'
        '    return n * fact(n - 1)\n}\n'
        'fn pick(c: bool) -> i64 {\n    if c {\n        return 1\n'
        '    } else if false {\n        return 2\n    } else {\n        return 3\n    }\n}\n'
        'fn loops(n: i64) -> i64 {\n    var s = 0\n    var i = 0\n'
        '    while i < n {\n        i = i + 1\n        if i % 2 == 0 {\n'
        '            continue\n        }\n        s = s + i\n'
        '        if s > 100 {\n            break\n        }\n    }\n    return s\n}\n'
        'fn texts(a: string, b: string) -> string {\n    let c = a + b\n    return c\n}\n'
        'fn main() {\n    let x = add(1, fact(4))\n    let y = pick(x > 3)\n'
        '    let z = loops(10)\n    let t = texts("a", "b")\n'
        '    println("{x} {y} {z} {t}")\n}\n'
    ),
    "hostile_constructs.linx": (
        'module hostile_constructs\n'
        'struct P {\n    x: i64,\n    y: i64,\n}\n'
        'enum E {\n    A,\n    B(i64),\n}\n'
        'fn use_match(v: Option<i64>) -> i64 {\n    match v {\n'
        '        Some(n) => return n,\n        None => return 0,\n    }\n}\n'
        'fn with_for(xs: Vec<i64>) -> i64 {\n    var s = 0\n'
        '    for x in xs {\n        s += x\n    }\n    return s\n}\n'
        'fn method_call(s: string) -> i64 {\n    return s.len()\n}\n'
        'fn generic_id<T>(x: T) -> T {\n    return x\n}\n'
        'fn main() {\n    let p = P { x: 1, y: 2 }\n    let a = generic_id(1)\n'
        '    let n = method_call("abc")\n    println("{p.x} {a} {n}")\n}\n'
    ),
    "good_third.linx": (
        'module good_third\ntype Num = i64\n'
        'struct P {\n    x: Num,\n    y: string,\n}\nimpl P {\n'
        '    fn get(self) -> i64 {\n        return self.x\n    }\n'
        '    fn bump(&mut self, n: i64) {\n        self.x = self.x + n\n    }\n}\n'
        'fn make(x: i64) -> P {\n    return P { x: x, y: "ok" }\n}\n'
        'fn pick(v: Option<i64>) -> i64 {\n    match v {\n'
        '        Some(n) if n > 0 => n,\n        Some(_) => 0,\n        None => 1,\n    }\n}\n'
        'fn sum(xs: Vec<i64>) -> i64 {\n    var s = 0\n'
        '    for x in xs {\n        s += x\n    }\n    return s\n}\n'
        'fn main() {\n    var p = P { x: 1, y: "a" }\n    let q = make(2)\n'
        '    let a = p.x\n    p.x = 3\n    p.bump(2)\n    let b = p.get()\n'
        '    let c = q.get()\n    let v: Vec<i64> = Vec::new()\n'
        '    v.push(1)\n    v.push(2)\n    let d = v[0]\n    let e = v.len()\n'
        '    let t = "ab cd"\n    let f = t.len()\n    let g = t.split(" ")\n'
        '    let o: Option<i64> = Some(3)\n    let h = o.unwrap()\n'
        '    let r = pick(Some(a))\n    let r2 = pick(None)\n    let s = sum(v)\n'
        '    let ch = "abc"[1]\n'
        '    println("{a} {b} {c} {d} {e} {f} {g} {h} {r} {r2} {s} {ch}")\n}\n'
    ),
    "good_fourth.linx": (
        'module good_fourth\n'
        'fn classify(n: i64) -> i64 {\n'
        '    let x = if n > 0 { n } else { 0 }\n'
        '    let y = if n % 2 == 0 { 1 } else { 2 }\n'
        '    let z = {\n        let a = x + y\n        a * 2\n    }\n'
        '    return z\n}\n'
        'fn pick(c: bool) -> i64 {\n    if c { return 1 } else { 2 }\n}\n'
        'fn tail_if(c: bool) -> i64 {\n    if c { 1 } else { 2 }\n}\n'
        'fn main() {\n    let a = [1, 2, 3]\n    let b = [0; 4]\n'
        '    let c = a[1..3]\n    let d = (1, "two", true)\n'
        '    let e = d.0\n    let f = d.1\n'
        '    let r: Result<i64, string> = Ok(1)\n    let v = r?\n'
        '    let o: Option<i64> = Some(2)\n    let w = o?\n'
        '    let x = classify(3)\n    let p1 = pick(x > 0)\n'
        '    let p2 = tail_if(false)\n'
        '    let bits = (x & 0x0f) << 1\n    let q = x >> 1\n'
        '    let flag = x > 0 && bits != 0\n'
        '    let t = "ab cd"\n    let sl = t[1..3]\n'
        '    var total = 0\n    for i in 0..3 {\n        total += i\n    }\n'
        '    println("{e} {f} {v} {w} {p1} {p2} {bits} {q} {flag} {sl} {total} {c:?} {b:?}")\n}\n'
    ),
    # 枚举构造/匹配与常量（第五批）：合法代码必须零诊断。
    "good_enum_const.linx": (
        'module good_enum_const\n'
        'enum Shape {\n    Dot,\n    Circle(i64),\n    Rect { w: i64, h: i64 },\n}\n'
        'const MAX: i64 = 100\n'
        'static LABEL: string = "shape"\n'
        'type Len = i64\n'
        'const LIM: Len = MAX + 1\n'
        'fn area(s: Shape) -> i64 {\n    match s {\n'
        '        Shape::Dot => 0,\n'
        '        Shape::Circle(r) => 3 * r * r,\n'
        '        Shape::Rect { w, h } => w * h,\n'
        '    }\n}\n'
        'fn kind(s: Shape) -> string {\n    match s {\n'
        '        Shape::Dot => "dot",\n'
        '        Shape::Circle(r) if r > 5 => "big {r}",\n'
        '        Shape::Circle(_) => "circle",\n'
        '        Shape::Rect { w: _, h } => "rect {h}",\n'
        '    }\n}\n'
        'fn show(o: Option<i64>) -> i64 {\n    match o {\n'
        '        Some(n) => n,\n        None => 0,\n    }\n}\n'
        'fn res(r: Result<i64, string>) -> i64 {\n    match r {\n'
        '        Ok(n) => n,\n        Err(_) => -1,\n    }\n}\n'
        'fn main() {\n'
        '    let shapes = [Shape::Dot, Shape::Circle(2), Shape::Rect { w: 3, h: 7 }]\n'
        '    var total = 0\n'
        '    for s in shapes {\n        total += area(s)\n    }\n'
        '    let a = Shape::Circle(LIM)\n'
        '    let msg = kind(Shape::Dot)\n'
        '    let r: Result<i64, string> = Ok(5)\n'
        '    let o: Option<i64> = Some(7)\n'
        '    println("{total} {msg} {LABEL} {LIM} {MAX} {show(o)} {res(r)}")\n}\n'
    ),
    # 浮点方法、数值内建与 as 转换：合法代码必须零诊断。
    "good_float.linx": (
        'module good_float\n'
        'fn atan_inv(k: i64, n: i64) -> f64 {\n'
        '    let inv = 1.0 / k as f64\n    let sq = inv * inv\n'
        '    var term = inv\n    var sum = inv\n    var i = 1\n'
        '    var den = 3.0\n    var sign = -1.0\n'
        '    while i < n {\n        term = term * sq\n'
        '        sum += sign * term / den\n        den += 2.0\n'
        '        sign = -sign\n        i += 1\n    }\n    return sum\n}\n'
        'fn main() {\n    let x = 4.0\n    let g = x.sqrt()\n'
        '    let p = x.pow(2.0)\n    let f = x.floor()\n    let c = x.ceil()\n'
        '    let r = round(2.5)\n    let a = abs(-3.5)\n    let mn = min(2.5, 1.0)\n'
        '    let nan = x.is_nan()\n    let fin = x.is_finite()\n'
        '    let i = 3.7 as i64\n    let y = (2.5) as f64\n'
        '    let pi = 16.0 * atan_inv(5, 50) - 4.0 * atan_inv(239, 50)\n'
        '    println("{g} {p} {f} {c} {r} {a} {mn} {nan} {fin} {i} {y} {pi}")\n}\n'
    ),
    "good_map_set.linx": (
        'module good_map_set\n'
        'fn main() {\n'
        '    var m: Map<string, i64> = Map::new()\n'
        '    m.insert("a", 1)\n'
        '    m.insert("b", 2)\n'
        '    let x = m.get("a").unwrap_or(0)\n'
        '    let b = m.contains_key("b")\n'
        '    let n = m.len()\n'
        '    let ks: Vec<string> = m.keys()\n'
        '    let vs: Vec<i64> = m.values()\n'
        '    m.remove("a")\n'
        '    let e = m.is_empty()\n'
        '    var s: Set<i64> = Set::new()\n'
        '    s.insert(1)\n'
        '    s.insert(2)\n'
        '    let c = s.contains(1)\n'
        '    s.remove(2)\n'
        '    let v: Vec<i64> = s.to_vec()\n'
        '    s.clear()\n'
        '    println("{x} {b} {n} {ks[0]} {vs[0]} {e} {c} {v[0]} {m.len()} {s.len()}")\n'
        '}\n'
    ),
    # 第六批：闭包/函数类型、let/var 解构、if let/while let、C 风格 for、结构体模式。
    "good_closures_patterns.linx": (
        'module good_closures_patterns\n'
        'struct P {\n    x: i64,\n    y: string,\n}\n'
        'enum E {\n    A,\n    B(i64),\n    C { x: i64, y: string },\n}\n'
        'fn apply(f: fn(i64) -> i64, v: i64) -> i64 {\n    return f(v)\n}\n'
        'fn main() {\n'
        '    let p = P { x: 1, y: "s" }\n'
        '    let P { x, y } = p\n'
        '    let (a, b) = (1, "s")\n'
        '    let add = |n: i64| n + x\n'
        '    let m = apply(add, 2)\n'
        '    let make = || |v: i64| v + 1\n'
        '    let inc = make()\n'
        '    let r = inc(3)\n'
        '    let o: Option<i64> = Some(4)\n'
        '    if let Some(v) = o {\n        let k = v + 1\n    }\n'
        '    while let Some(v) = o {\n        break\n    }\n'
        '    let sh = E::C { x: 1, y: "s" }\n'
        '    match sh {\n'
        '        E::C { x: cx, y: cy } => { let z = cx }\n'
        '        E::B(n) => { let z2 = n }\n'
        '        E::A => {}\n'
        '        _ => {}\n'
        '    }\n'
        '    for i := 0; i < 3; i += 1 {\n        let t = i + m\n    }\n'
        '    for (u, v2) in [(1, "a")] {\n        let t2 = u\n    }\n'
        '    let _ = (a, b, y, r)\n'
        '}\n'
    ),
    # 第七批：泛型函数/结构体/枚举/impl 方法体与 trait impl 的合法代码零诊断。
    "good_generics.linx": (
        'module good_generics\n'
        'struct Box<T> {\n    v: T,\n}\n'
        'struct Pair<A, B> {\n    a: A,\n    b: B,\n}\n'
        'enum Maybe<T> {\n    Nothing,\n    Just(T),\n    Wrap { v: T },\n}\n'
        'impl<T> Box<T> {\n'
        '    fn get(self) -> T {\n        return self.v\n    }\n'
        '    fn same(self, x: T) -> T {\n        return x\n    }\n'
        '    fn map_it<U>(self, x: U) -> U {\n        return x\n    }\n}\n'
        'trait Empty {\n    fn tag(self) -> string;\n}\n'
        'impl<T> Empty for Box<T> {\n'
        '    fn tag(self) -> string {\n        return "box"\n    }\n}\n'
        'fn id<T>(x: T) -> T {\n    return x\n}\n'
        'fn pick<T>(a: T, b: T) -> T {\n    return a\n}\n'
        'fn two<T, U>(a: T, b: U) -> T {\n    return a\n}\n'
        'fn unbox<T>(b: Box<T>) -> T {\n    return b.v\n}\n'
        'fn wrap<T>(x: T) -> Box<T> {\n    return Box { v: x }\n}\n'
        'fn nest<T>(x: T) -> Box<Box<T>> {\n    return Box { v: Box { v: x } }\n}\n'
        'fn pair<T>(x: T) -> (T, T) {\n    return (x, x)\n}\n'
        'fn get_or<T>(m: Maybe<T>, d: T) -> T {\n    match m {\n'
        '        Maybe::Nothing => d,\n        Maybe::Just(x) => x,\n'
        '        Maybe::Wrap { v } => v,\n    }\n}\n'
        'fn apply<T>(f: fn(T) -> T, x: T) -> T {\n    return f(x)\n}\n'
        'fn main() {\n'
        '    let b = Box { v: 1 }\n'
        '    let p = Pair { a: 1, b: "s" }\n'
        '    let a = b.get()\n'
        '    let c = unbox(Box { v: "s" })\n'
        '    let d = pick(1, 2)\n'
        '    let e = two(1, "s")\n'
        '    let f = wrap(3)\n'
        '    let g = nest("x")\n'
        '    let h = pair(true)\n'
        '    let m: Maybe<i64> = Maybe::Just(1)\n'
        '    let n = get_or(m, 0)\n'
        '    let o = Maybe::Nothing\n'
        '    let q: Maybe<string> = Maybe::Wrap { v: "s" }\n'
        '    let r = apply(|x: i64| x + 1, 1)\n'
        '    let s = b.map_it("ok")\n'
        '    let t = b.same(2)\n'
        '    match q {\n'
        '        Maybe::Just(v) => { let z = v.len() }\n'
        '        Maybe::Wrap { v } => { let z2 = v.len() }\n'
        '        Maybe::Nothing => {}\n'
        '    }\n'
        '    let box2 = Box { v: Box { v: 1 } }\n'
        '    let deep = box2.v.v\n'
        '    let Box { v: bv } = b\n'
        '    let q2 = Pair { a: Box { v: 2 }, b: "s" }\n'
        '    let _ = (a, b, c, d, e, f, g, h, m, n, o, p, q, r, s, t, deep, bv, q2.a.v)\n'
        '}\n'
    ),
    # 第八批：合法借用/移动/生命周期零诊断。
    "good_borrows.lin": 'module good_borrows\nstruct P {\n    n: i64,\n}\nimpl P {\n    fn bump(&mut self) {\n        self.n += 1\n    }\n    fn get(self) -> i64 {\n        return self.n\n    }\n}\nfn borrow_mut(x: &mut i64) {\n    *x = *x + 1\n}\nfn pick<\'a>(x: &\'a i64, y: &\'a i64) -> &\'a i64 {\n    if *x > *y {\n        return x\n    }\n    return y\n}\nfn main() {\n    var a = 1\n    let r = &a\n    let v = *r + 2\n    var b = 3\n    borrow_mut(&mut b)\n    var p = P { n: 1 }\n    p.bump()\n    let q = P { n: 2 }\n    let n = q.get()\n    let s = "hello"\n    let t = s.len()\n    let u: Vec<i64> = Vec::new()\n    let mut_v = u.len()\n    let z = p.n + n + t + mut_v + v + b\n    println("{z}")\n}\n',
}

HELPER_SRC = (
    'module helper\n'
    'pub fn yes(a: i64) -> i64 {\n    return a\n}\n'
    'fn priv_fn(a: i64) -> i64 {\n    return a\n}\n'
)


def run(cmd):
    return subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=120)


def norm_msg(msg):
    """文件路径分隔符跨平台归一化：Windows 上 Stage 0 的 std::fs 错误会显示反斜杠，
    Stage 1 统一用 `/`；仅归一化消息中的路径分隔符，不改变诊断语义。"""
    return msg.replace("\\", "/")


def stage0(path):
    r = run([str(LINX), "check", "--format=json", str(path)])
    try:
        arr = json.loads(r.stdout)
    except json.JSONDecodeError:
        return collections.Counter(), f"Stage 0 JSON 解析失败: {r.stdout[:200]} {r.stderr[:200]}"
    return collections.Counter(
        (int(d.get("line", 0)), d["code"], norm_msg(d.get("message", "")))
        for d in arr if d.get("code") in COVERED
    ), ""


def stage1(path):
    r = run([str(LINX), "run", str(FRONT), "--", str(path)])
    if r.returncode != 0:
        return collections.Counter(), f"Stage 1 运行失败: {r.stderr.strip()[:300]}"
    triples = []
    for line in r.stdout.splitlines():
        parts = line.split(" ", 2)
        if len(parts) < 3:
            continue
        try:
            ln = int(parts[0])
        except ValueError:
            continue
        if parts[1] in COVERED:
            triples.append((ln, parts[1], norm_msg(parts[2])))
    return collections.Counter(triples), ""


def main():
    if not LINX.exists():
        print("未找到 release linx.exe，请先 cargo build --release", file=sys.stderr)
        return 1

    cases = []
    for p in sorted((ROOT / "examples").rglob("*.lin")) + sorted((ROOT / "examples").rglob("*.linx")):
        cases.append(("example/" + p.relative_to(ROOT).as_posix(), p))

    tmp = Path(tempfile.mkdtemp(prefix="stage1_diff_"))
    (tmp / "helper.lin").write_text(HELPER_SRC, encoding="utf-8")
    for name, src in BAD_FIXTURES.items():
        p = tmp / name
        p.write_text(src, encoding="utf-8")
        cases.append((f"bad/{name}", p))
    for name, src in GOOD_FIXTURES.items():
        p = tmp / name
        p.write_text(src, encoding="utf-8")
        cases.append((f"good/{name}", p))

    failed = 0
    diag_total = 0
    for label, path in cases:
        c0, e0 = stage0(path)
        c1, e1 = stage1(path)
        diag_total += sum(c0.values())
        if e0 or e1 or c0 != c1:
            failed += 1
            print(f"[FAIL] {label}")
            if e0:
                print("  " + e0)
            if e1:
                print("  " + e1)
            if c0 != c1:
                print(f"  Stage 0: {sorted(c0.items())}")
                print(f"  Stage 1: {sorted(c1.items())}")
        else:
            print(f"[PASS] {label}  ({sum(c0.values())} covered diag)")

    n_bad = len(BAD_FIXTURES)
    n_good = len(GOOD_FIXTURES)
    n_ex = len(cases) - n_bad - n_good
    print(
        f"\n结果：{len(cases) - failed}/{len(cases)} 通过"
        f"（示例 {n_ex} / 负向 {n_bad} / 正向 {n_good}）；"
        f"覆盖码 {len(COVERED)} 个（规则层 {len(RULE_CODES)} + 类型层 {len(TYPE_CODES)}"
        f" + 第三批 {len(THIRD_CODES)} + 第四批 {len(FOURTH_CODES)}"
        f" + 第五批 {len(FIFTH_CODES)} + 第八批 {len(BORROW_CODES)}；"
        f"第六批扩充 5 个夹具；第七批扩充 6 个夹具；第八批扩充 6 个夹具）；"
        f"比对三元组 (line, code, message) 共 {diag_total} 条"
    )
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
