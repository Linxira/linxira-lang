//! `linx build --emit=c`：最小 C 后端（base 子集标量/控制流/函数/println）。
//!
//! 目的：打通"语法/类型检查 → 本机可编译 C 产物"的最小构建链路，作为后续
//! 真实后端（C/LLVM/自举）的骨架。仅支持标量 `i64`/`void` 函数与
//! `let/var`、赋值、`while`、`return`、用户函数调用和 `println(整数表达式|字符串字面量)`；
//! 其它构造返回 `E-BUILD-UNSUPPORTED`，不会静默生成错误代码。

use std::collections::HashMap;
use std::fs;
use std::process::ExitCode;

use linx_syntax::ast::*;
use linx_syntax::parse;

pub(crate) fn cmd_build(args: &[String]) -> ExitCode {
    let mut emit = "c".to_string();
    let mut out: Option<String> = None;
    let mut files: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(v) = a.strip_prefix("--emit=") {
            emit = v.to_string();
        } else if a == "-o" {
            i += 1;
            match args.get(i) {
                Some(v) => out = Some(v.clone()),
                None => return usage("-o 缺少输出路径"),
            }
        } else if a.starts_with("--") {
            return usage(&format!("未知选项 `{a}`"));
        } else {
            files.push(a.clone());
        }
        i += 1;
    }
    if emit != "c" {
        return usage(&format!("不支持的 --emit={emit}（当前支持 c）"));
    }
    let Some(file) = files.first() else {
        return usage("缺少输入文件");
    };
    if files.len() > 1 {
        return usage("当前一次只接受一个输入文件");
    }
    let src = match fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error[E-READ] 无法读取 {file}: {e}");
            return ExitCode::from(1);
        }
    };
    let module = match parse(&src) {
        Ok(m) => m,
        Err(d) => {
            eprintln!(
                "error[E-PARSE] {file}:{}:{}: {}",
                d.line, d.col, d.message
            );
            return ExitCode::from(1);
        }
    };
    // 构建前先走与 `linx check` 同源的分析（语法/规则/类型/借用），避免生成带错代码。
    let diags = crate::analyze_source(file, &src);
    if let Some(d) = diags.first() {
        eprintln!(
            "error[E-BUILD-CHECK] {}:{}:{}: {} ({})",
            file, d.line, d.col, d.message, d.code
        );
        return ExitCode::from(1);
    }
    match generate_c(&module) {
        Ok(c) => {
            if let Some(path) = out {
                if let Err(e) = fs::write(&path, c) {
                    eprintln!("error[E-WRITE] 无法写入 {path}: {e}");
                    return ExitCode::from(1);
                }
                println!("built {file} -> {path} (c)");
            } else {
                print!("{c}");
            }
            ExitCode::SUCCESS
        }
        Err(msg) => {
            eprintln!("error[E-BUILD-UNSUPPORTED] {file}: {msg}");
            ExitCode::from(1)
        }
    }
}

fn usage(msg: &str) -> ExitCode {
    eprintln!("error: {msg}\n\n用法: linx build [--emit=c] [-o <out.c>] <文件.lin|.linx>");
    ExitCode::from(2)
}

fn is_int_ty(t: &Type) -> bool {
    matches!(t, Type::Named { path, args, .. } if args.is_empty() && matches!(path.as_str(), "i64" | "i32" | "isize" | "int"))
}

fn c_escape(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CType {
    Int,
    Str,
}

struct Gen {
    fns: HashMap<String, bool>, // 函数名 → 是否返回 int
    locals: HashMap<String, CType>,
    next_temp: usize,
}

pub(crate) fn generate_c(module: &Module) -> Result<String, String> {
    let mut fns: Vec<&FnItem> = Vec::new();
    for item in &module.items {
        match &item.kind {
            ItemKind::Fn(f) => fns.push(f),
            ItemKind::Const(_) | ItemKind::Static(_) | ItemKind::TypeAlias(_) => {}
            other => {
                return Err(format!(
                    "C 后端当前只支持函数/常量/类型别名，遇到 {}",
                    item_kind_name(other)
                ))
            }
        }
    }
    let mut main_fn: Option<&FnItem> = None;
    let mut proto = String::new();
    proto.push_str("#include <stdint.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n\n");
    proto.push_str("static char* linx_concat(const char* a, const char* b) {\n");
    proto.push_str("    size_t la = strlen(a), lb = strlen(b);\n");
    proto.push_str("    char* out = (char*)malloc(la + lb + 1);\n");
    proto.push_str("    memcpy(out, a, la);\n");
    proto.push_str("    memcpy(out + la, b, lb + 1);\n");
    proto.push_str("    return out;\n");
    proto.push_str("}\n\n");
    let mut sigs: HashMap<String, bool> = HashMap::new();
    for f in &fns {
        for p in &f.params {
            match &p.kind {
                ParamKind::Normal { ty, .. } => {
                    if !is_int_ty(ty) {
                        return Err(format!(
                            "函数 `{}` 的参数类型仅支持 i64（当前 C 后端原型）",
                            f.name
                        ));
                    }
                }
                ParamKind::Receiver(_) => {
                    return Err(format!("方法 `{}` 含接收者，C 后端暂不支持", f.name))
                }
            }
        }
        let ret_int = match &f.ret {
            None => false,
            Some(t) if is_int_ty(t) => true,
            Some(_) => {
                return Err(format!(
                    "函数 `{}` 的返回类型仅支持 i64/void（当前 C 后端原型）",
                    f.name
                ))
            }
        };
        sigs.insert(f.name.clone(), ret_int);
        if f.name == "main" {
            main_fn = Some(f);
            continue;
        }
        let params: Vec<String> = f
            .params
            .iter()
            .filter_map(|p| match &p.kind {
                ParamKind::Normal { name, .. } => Some(format!("int64_t {name}")),
                _ => None,
            })
            .collect();
        proto.push_str(&format!(
            "static {} {}({});\n",
            if ret_int { "int64_t" } else { "void" },
            f.name,
            if params.is_empty() { "void".to_string() } else { params.join(", ") }
        ));
    }
    proto.push('\n');
    let mut body = String::new();
    for f in &fns {
        if f.name == "main" {
            continue;
        }
        body.push_str(&gen_fn(f, &sigs)?);
        body.push('\n');
    }
    let Some(main) = main_fn else {
        return Err("缺少 `fn main`".to_string());
    };
    body.push_str("int main(void) {\n");
    let mut g = Gen {
        fns: sigs,
        locals: HashMap::new(),
        next_temp: 0,
    };
    let _ = gen_block(&mut g, &main.body, 1, &mut body, false)?;
    body.push_str("    return 0;\n}\n");
    Ok(format!("{proto}{body}"))
}

fn item_kind_name(k: &ItemKind) -> &'static str {
    match k {
        ItemKind::Struct(_) => "struct",
        ItemKind::Enum(_) => "enum",
        ItemKind::Trait(_) => "trait",
        ItemKind::Impl(_) => "impl",
        ItemKind::ExternBlock(_) => "extern",
        ItemKind::SpecFn(_) => "spec fn",
        ItemKind::Lemma(_) => "lemma",
        _ => "item",
    }
}

fn gen_fn(f: &FnItem, sigs: &HashMap<String, bool>) -> Result<String, String> {
    let ret_int = sigs.get(&f.name).copied().unwrap_or(false);
    let params: Vec<String> = f
        .params
        .iter()
        .filter_map(|p| match &p.kind {
            ParamKind::Normal { name, ty } => {
                let _ = ty;
                Some(format!("int64_t {name}"))
            }
            _ => None,
        })
        .collect();
    let mut out = format!(
        "static {} {}({}) {{\n",
        if ret_int { "int64_t" } else { "void" },
        f.name,
        if params.is_empty() { "void".to_string() } else { params.join(", ") }
    );
    let mut g = Gen {
        fns: sigs.clone(),
        locals: HashMap::new(),
        next_temp: 0,
    };
    // 参数登记为 int 局部
    for p in &f.params {
        if let ParamKind::Normal { name, .. } = &p.kind {
            g.locals.insert(name.clone(), CType::Int);
        }
    }
    gen_block(&mut g, &f.body, 1, &mut out, ret_int)?;
    out.push_str("}\n");
    Ok(out)
}

// 用独立生命周期包装避免把 module 引用塞进 gen_fn 签名（仅生成阶段不需要 module）。
fn gen_block(
    g: &mut Gen,
    b: &Block,
    indent: usize,
    out: &mut String,
    _ret_int: bool,
) -> Result<(), String> {
    for s in &b.stmts {
        gen_stmt(g, &s.stmt, indent, out)?;
    }
    if let Some(t) = &b.tail {
        let is_println = matches!(
            t.as_ref(),
            Expr::Call { callee, .. } if matches!(callee.as_ref(), Expr::Path(n) if n == "println")
        );
        if matches!(t.as_ref(), Expr::Return(_) | Expr::If { .. } | Expr::Loop(_) | Expr::Break | Expr::Continue) || is_println {
            gen_expr_stmt(g, t, indent, out)?;
        } else {
            let v = gen_expr(g, t)?;
            out.push_str(&format!("{}return {v};\n", "    ".repeat(indent)));
        }
    }
    Ok(())
}

fn expr_is_str(g: &Gen, e: &Expr) -> bool {
    match e {
        Expr::Str(_) => true,
        Expr::Binary { op, lhs, rhs } if op == "+" => expr_is_str(g, lhs) || expr_is_str(g, rhs),
        Expr::Path(name) => g.locals.get(name) == Some(&CType::Str),
        _ => false,
    }
}

fn emit_binding(
    g: &mut Gen,
    name: &str,
    init: Option<&Expr>,
    indent: usize,
    out: &mut String,
) -> Result<(), String> {
    let pad = "    ".repeat(indent);
    let kind = init.map_or(CType::Int, |e| {
        if expr_is_str(g, e) {
            CType::Str
        } else {
            CType::Int
        }
    });
    g.locals.insert(name.to_string(), kind);
    match kind {
        CType::Int => {
            let expr = match init {
                Some(e) => gen_expr(g, e)?,
                None => "0".to_string(),
            };
            out.push_str(&format!("{pad}int64_t {name} = {expr};\n"));
        }
        CType::Str => {
            let Some(expr) = init else {
                return Err("C 后端字符串变量需要初始化表达式".to_string());
            };
            let v = gen_expr(g, expr)?;
            out.push_str(&format!("{pad}const char* {name} = {v};\n"));
        }
    }
    Ok(())
}

fn gen_stmt(g: &mut Gen, stmt: &Stmt, indent: usize, out: &mut String) -> Result<(), String> {
    let pad = "    ".repeat(indent);
    match stmt {
        Stmt::Let { pat, init, .. } => {
            let Pattern::Ident(name) = pat else {
                return Err("C 后端仅支持标识符绑定的 let".to_string());
            };
            emit_binding(g, name, Some(init), indent, out)?;
        }
        Stmt::Var { pat, init, .. } => {
            let Pattern::Ident(name) = pat else {
                return Err("C 后端仅支持标识符绑定的 var".to_string());
            };
            emit_binding(g, name, init.as_ref(), indent, out)?;
        }
        Stmt::Assign { target, op, value } => {
            let Expr::Path(name) = target else {
                return Err("C 后端赋值目标仅支持变量".to_string());
            };
            if !g.locals.contains_key(name) {
                return Err(format!("赋值目标 `{name}` 不是已声明局部变量"));
            }
            let val = gen_expr(g, value)?;
            let cop = match op.as_str() {
                "=" => "=",
                "+=" => "+=",
                "-=" => "-=",
                "*=" => "*=",
                _ => return Err(format!("C 后端不支持赋值运算符 `{op}`")),
            };
            out.push_str(&format!("{pad}{name} {cop} {val};\n"));
        }
        Stmt::While { cond, body, .. } => {
            let c = gen_expr(g, cond)?;
            out.push_str(&format!("{pad}while ({c}) {{\n"));
            gen_block(g, body, indent + 1, out, false)?;
            out.push_str(&format!("{pad}}}\n"));
        }
        Stmt::ForIn { pat, iter, body } => {
            let Pattern::Ident(name) = pat else {
                return Err("C 后端 for-in 仅支持标识符循环变量".to_string());
            };
            let Expr::Binary { op, lhs, rhs } = iter else {
                return Err("C 后端 for-in 仅支持 `a..b` / `a..=b` 范围".to_string());
            };
            if op != ".." && op != "..=" {
                return Err(format!("C 后端 for-in 不支持迭代 `{op}` 表达式"));
            }
            let start = gen_expr(g, lhs)?;
            let end = gen_expr(g, rhs)?;
            let tmp = format!("__end{}", g.next_temp);
            g.next_temp += 1;
            let cmp = if op == "..=" { "<=" } else { "<" };
            out.push_str(&format!("{pad}int64_t {tmp} = {end};\n"));
            out.push_str(&format!(
                "{pad}for (int64_t {name} = {start}; {name} {cmp} {tmp}; {name}++) {{\n"
            ));
            g.locals.insert(name.clone(), CType::Int);
            gen_block(g, body, indent + 1, out, false)?;
            out.push_str(&format!("{pad}}}\n"));
        }
        Stmt::Expr(Expr::Loop(body)) => {
            out.push_str(&format!("{pad}for (;;) {{\n"));
            gen_block(g, body, indent + 1, out, false)?;
            out.push_str(&format!("{pad}}}\n"));
        }
        Stmt::Expr(e) => {
            gen_expr_stmt(g, e, indent, out)?;
        }
        _ => return Err("C 后端当前只支持 let/var/赋值/while/表达式语句".to_string()),
    }
    Ok(())
}

fn gen_expr_stmt(g: &mut Gen, e: &Expr, indent: usize, out: &mut String) -> Result<(), String> {
    let pad = "    ".repeat(indent);
    match e {
        Expr::If { cond, then, else_ } => {
            let c = gen_expr(g, cond)?;
            out.push_str(&format!("{pad}if ({c}) {{\n"));
            gen_block(g, then, indent + 1, out, false)?;
            match else_ {
                None => out.push_str(&format!("{pad}}}\n")),
                Some(el) => match el.as_ref() {
                    Expr::Block(b) => {
                        out.push_str(&format!("{pad}}} else {{\n"));
                        gen_block(g, b, indent + 1, out, false)?;
                        out.push_str(&format!("{pad}}}\n"));
                    }
                    Expr::If { .. } => {
                        // else if 链：转成 `else { <if 语句> }`
                        out.push_str(&format!("{pad}}} else {{\n"));
                        gen_expr_stmt(g, el, indent + 1, out)?;
                        out.push_str(&format!("{pad}}}\n"));
                    }
                    other => {
                        return Err(format!(
                            "C 后端 else 分支仅支持块或 else if，得到 {other:?}"
                        ))
                    }
                },
            }
            Ok(())
        }
        Expr::Return(opt) => {
            match opt {
                Some(e) => {
                    let v = gen_expr(g, e)?;
                    out.push_str(&format!("{pad}return {v};\n"));
                }
                None => out.push_str(&format!("{pad}return;\n")),
            }
            Ok(())
        }
        Expr::Break => {
            out.push_str(&format!("{pad}break;\n"));
            Ok(())
        }
        Expr::Continue => {
            out.push_str(&format!("{pad}continue;\n"));
            Ok(())
        }
        Expr::Call { callee, args } => {
            if let Expr::Path(name) = callee.as_ref() {
                if name == "println" {
                    let Some(a) = args.first() else {
                        return Err("println 缺少参数".to_string());
                    };
                    if args.len() != 1 {
                        return Err("C 后端 println 仅支持 1 个参数".to_string());
                    }
                    match a {
                        Expr::Str(s) => {
                            return gen_println_str(g, s, indent, out);
                        }
                        Expr::Path(name) if g.locals.get(name) == Some(&CType::Str) => {
                            out.push_str(&format!("{pad}puts({name});\n"));
                            return Ok(());
                        }
                        other if expr_is_str(g, other) => {
                            let v = gen_expr(g, other)?;
                            out.push_str(&format!("{pad}printf(\"%s\\n\", {v});\n"));
                            return Ok(());
                        }
                        other => {
                            let v = gen_expr(g, other)?;
                            out.push_str(&format!(
                                "{pad}printf(\"%lld\\n\", (long long)({v}));\n"
                            ));
                            return Ok(());
                        }
                    }
                }
            }
            let call = gen_expr(g, e)?;
            out.push_str(&format!("{pad}{call};\n"));
            Ok(())
        }
        other => {
            let v = gen_expr(g, other)?;
            out.push_str(&format!("{pad}(void)({v});\n"));
            Ok(())
        }
    }
}


/// `println("literal {var} ...")`：仅支持 `{ident}` 形式的整数局部变量插值，
/// 生成单条 `printf`（字面量中的 `%` 转义为 `%%`，变量用 `%lld`）。
fn gen_println_str(g: &Gen, s: &str, indent: usize, out: &mut String) -> Result<(), String> {
    let pad = "    ".repeat(indent);
    if !s.contains('{') && !s.contains('}') {
        out.push_str(&format!("{pad}puts(\"{}\");\n", c_escape(s)));
        return Ok(());
    }
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    let mut fmt = String::new();
    let mut args: Vec<String> = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '{' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                fmt.push('{');
                i += 2;
                continue;
            }
            let start = i + 1;
            let mut j = start;
            while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j >= chars.len() || chars[j] != '}' || j == start {
                return Err(format!("C 后端仅支持 `{{ident}}` 插值：\"{s}\""));
            }
            let name: String = chars[start..j].iter().collect();
            match g.locals.get(&name) {
                Some(CType::Int) => {
                    fmt.push_str("%lld");
                    args.push(format!("(long long)({name})"));
                }
                Some(CType::Str) => {
                    fmt.push_str("%s");
                    args.push(name.clone());
                }
                None => {
                    return Err(format!(
                        "C 后端插值变量 `{name}` 未声明（仅支持局部变量）"
                    ));
                }
            }
            i = j + 1;
            continue;
        }
        if c == '}' && i + 1 < chars.len() && chars[i + 1] == '}' {
            fmt.push('}');
            i += 2;
            continue;
        }
        match c {
            '%' => fmt.push_str("%%"),
            '\\' => fmt.push_str("\\\\"),
            '"' => fmt.push_str("\\\""),
            '\n' => fmt.push_str("\\n"),
            '\t' => fmt.push_str("\\t"),
            '\r' => fmt.push_str("\\r"),
            other => fmt.push(other),
        }
        i += 1;
    }
    fmt.push_str("\\n");
    if args.is_empty() {
        out.push_str(&format!("{pad}printf(\"{fmt}\");\n"));
    } else {
        out.push_str(&format!(
            "{pad}printf(\"{fmt}\", {});\n",
            args.join(", ")
        ));
    }
    Ok(())
}

fn gen_expr(g: &mut Gen, e: &Expr) -> Result<String, String> {
    match e {
        Expr::Int(s) => Ok(s.clone()),
        Expr::Bool(b) => Ok(if *b { "1".to_string() } else { "0".to_string() }),
        Expr::Char(c) => Ok((*c as u32).to_string()),
        Expr::Str(lit) => Ok(format!("\"{}\"", c_escape(lit))),
        Expr::Path(name) => {
            if g.locals.contains_key(name) {
                Ok(name.clone())
            } else {
                Err(format!("未定义变量 `{name}`（C 后端仅支持局部变量）"))
            }
        }
        Expr::Unary { op, expr } => {
            let v = gen_expr(g, expr)?;
            let cop = match op.as_str() {
                "-" => "-",
                "!" => "!",
                _ => return Err(format!("C 后端不支持一元运算 `{op}`")),
            };
            Ok(format!("{cop}({v})"))
        }
        Expr::Binary { op, lhs, rhs } => {
            if op == "+" && (expr_is_str(g, lhs) || expr_is_str(g, rhs)) {
                let a = gen_expr(g, lhs)?;
                let b = gen_expr(g, rhs)?;
                return Ok(format!("linx_concat({a}, {b})"));
            }
            let a = gen_expr(g, lhs)?;
            let b = gen_expr(g, rhs)?;
            let cop = match op.as_str() {
                "+" => "+",
                "-" => "-",
                "*" => "*",
                "/" => "/",
                "%" => "%",
                "==" => "==",
                "!=" => "!=",
                "<" => "<",
                "<=" => "<=",
                ">" => ">",
                ">=" => ">=",
                "&&" => "&&",
                "||" => "||",
                _ => return Err(format!("C 后端不支持二元运算 `{op}`")),
            };
            Ok(format!("(({a}) {cop} ({b}))"))
        }
        Expr::Call { callee, args } => {
            let Expr::Path(name) = callee.as_ref() else {
                return Err("C 后端仅支持直接函数调用".to_string());
            };
            if !g.fns.contains_key(name) {
                return Err(format!("C 后端不支持调用 `{name}`（仅用户函数）"));
            }
            let mut parts = Vec::new();
            for a in args {
                parts.push(gen_expr(g, a)?);
            }
            Ok(format!("{name}({})", parts.join(", ")))
        }
        Expr::MethodCall { recv, name, args } if name == "len" && args.is_empty() => {
            if expr_is_str(g, recv) {
                let v = gen_expr(g, recv)?;
                return Ok(format!("((int64_t)strlen({v}))"));
            }
            Err("C 后端方法调用目前仅支持字符串的 .len()".to_string())
        }
        Expr::If { .. } => {
            return Err("C 后端暂不支持 if 表达式（可用 while/条件运算替代）".to_string());
        }
        Expr::Block(b) => {
            // 简化：块尾表达式或首条语句
            let mut tmp = String::new();
            let mut local_g = Gen {
                fns: g.fns.clone(),
                locals: g.locals.clone(),
                next_temp: g.next_temp,
            };
            gen_block(&mut local_g, b, 0, &mut tmp, true)?;
            Err(format!("C 后端暂不支持块表达式：{tmp}"))
        }
        other => Err(format!("C 后端暂不支持的表达式：{other:?}")),
    }
}
