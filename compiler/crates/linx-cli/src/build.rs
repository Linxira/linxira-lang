//! `linx build --emit=c`：最小 C 后端（base 子集标量/字符串/结构体/控制流/函数/println）。
//!
//! 目的：打通"语法/类型检查 → 本机可编译 C 产物"的最小构建链路，作为后续
//! 真实后端（C/LLVM/自举）的骨架。支持标量 `i64`/`string`/`struct` 值类型与
//! `void` 函数、`let/var`、赋值（含字段）、`while`/`if`/`for`/`loop`/`return`、
//! 用户函数调用、结构体字面量与字段访问、字符串拼接/比较/`.len()` 与
//! `println(整数|字符串|插值|字段)`；其它构造返回 `E-BUILD-UNSUPPORTED`，不会静默生成错误代码。

use std::collections::HashMap;
use std::fs;
use std::process::ExitCode;

use linx_syntax::ast::*;
use linx_syntax::parse;

pub(crate) fn cmd_build(args: &[String]) -> ExitCode {
    let mut emit = "c".to_string();
    let mut gc = "off".to_string();
    let mut out: Option<String> = None;
    let mut files: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(v) = a.strip_prefix("--emit=") {
            emit = v.to_string();
        } else if let Some(v) = a.strip_prefix("--gc=") {
            gc = v.to_string();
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
            eprintln!("error[E-PARSE] {file}:{}:{}: {}", d.line, d.col, d.message);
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
    if gc != "mark-sweep" && gc != "off" {
        return usage(&format!("不支持的 --gc={gc}（C 后端支持 mark-sweep / off）"));
    }
    match generate_c(&module, &gc) {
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
    eprintln!("error: {msg}\n\n用法: linx build [--emit=c] [--gc=mark-sweep|off] [-o <out.c>] <文件.lin|.linx>");
    ExitCode::from(2)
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

#[derive(Clone, Debug, PartialEq, Eq)]
enum CType {
    Int,
    Float,
    Str,
    Struct(String),
    Enum(String),
    VecI64,
    VecStr,
    ArrayI64(usize),
    OptionI64,
    OptionStr,
    ResultI64Str,
    MapStrI64,
}

#[derive(Clone)]
struct StructInfo {
    fields: Vec<(String, CType)>,
}

impl StructInfo {
    fn field(&self, name: &str) -> Option<&CType> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, t)| t)
    }
}

#[derive(Clone)]
enum VariantKind {
    Unit,
    /// 按位置绑定的载荷类型（`E::V(a, b)`）；空列表等价于 Unit 载荷。
    Tuple(Vec<CType>),
    /// 按字段名绑定的载荷（`E::V { a, b }`）。
    Struct(Vec<(String, CType)>),
}

impl VariantKind {
    fn has_payload(&self) -> bool {
        match self {
            VariantKind::Unit => false,
            VariantKind::Tuple(ts) => !ts.is_empty(),
            VariantKind::Struct(fs) => !fs.is_empty(),
        }
    }
}

#[derive(Clone)]
struct EnumInfo {
    variants: Vec<(String, VariantKind)>,
}

fn c_type(t: &CType) -> String {
    match t {
        CType::Int => "int64_t".to_string(),
        CType::Float => "double".to_string(),
        CType::Str => "const char*".to_string(),
        CType::Struct(name) | CType::Enum(name) => name.clone(),
        CType::VecI64 => "LinxVec".to_string(),
        CType::VecStr => "LinxVecStr".to_string(),
        CType::ArrayI64(_) => "int64_t*".to_string(),
        CType::OptionI64 => "LinxOptionI64".to_string(),
        CType::OptionStr => "LinxOptionStr".to_string(),
        CType::ResultI64Str => "LinxResultI64Str".to_string(),
        CType::MapStrI64 => "LinxMapStrI64".to_string(),
    }
}

fn resolve_type(
    t: &Type,
    structs: &HashMap<String, StructInfo>,
    enums: &HashMap<String, EnumInfo>,
) -> Result<CType, String> {
    match t {
        Type::Named { path, args } if path == "Vec" && args.len() == 1 => {
            match resolve_type(&args[0], structs, enums)? {
                CType::Int => Ok(CType::VecI64),
                CType::Str => Ok(CType::VecStr),
                other => Err(format!(
                    "C 后端 Vec 目前支持 Vec<i64>/Vec<string>，得到 Vec<{}>",
                    c_type(&other)
                )),
            }
        }
        Type::Named { path, args } if path == "Option" && args.len() == 1 => {
            match resolve_type(&args[0], structs, enums)? {
                CType::Int => Ok(CType::OptionI64),
                CType::Str => Ok(CType::OptionStr),
                other => Err(format!(
                    "C 后端 Option 目前支持 Option<i64>/Option<string>，得到 Option<{}>",
                    c_type(&other)
                )),
            }
        }
        Type::Named { path, args } if path == "Map" && args.len() == 2 => {
            match (
                resolve_type(&args[0], structs, enums)?,
                resolve_type(&args[1], structs, enums)?,
            ) {
                (CType::Str, CType::Int) => Ok(CType::MapStrI64),
                (a, b) => Err(format!(
                    "C 后端 Map 目前支持 Map<string, i64>，得到 Map<{}, {}>",
                    c_type(&a),
                    c_type(&b)
                )),
            }
        }
        Type::Named { path, args } if path == "Result" && args.len() == 2 => {
            match (
                resolve_type(&args[0], structs, enums)?,
                resolve_type(&args[1], structs, enums)?,
            ) {
                (CType::Int, CType::Str) => Ok(CType::ResultI64Str),
                (a, b) => Err(format!(
                    "C 后端 Result 目前支持 Result<i64, string>，得到 Result<{}, {}>",
                    c_type(&a),
                    c_type(&b)
                )),
            }
        }
        Type::Array(inner, len_expr) => {
            if resolve_type(inner, structs, enums)? != CType::Int {
                return Err("C 后端数组只支持 [i64; N]".to_string());
            }
            if let Expr::Int(s) = len_expr.as_ref() {
                if let Ok(n) = s.parse::<usize>() {
                    if n > 0 {
                        return Ok(CType::ArrayI64(n));
                    }
                }
            }
            Err("C 后端数组只支持常量正整数长度 [i64; N]".to_string())
        }
        Type::Named { path, args } if args.is_empty() => {
            if matches!(path.as_str(), "i64" | "i32" | "isize" | "int") {
                Ok(CType::Int)
            } else if matches!(path.as_str(), "f64" | "f32" | "float") {
                Ok(CType::Float)
            } else if matches!(path.as_str(), "string" | "String") {
                Ok(CType::Str)
            } else if structs.contains_key(path) {
                Ok(CType::Struct(path.clone()))
            } else if enums.contains_key(path) {
                Ok(CType::Enum(path.clone()))
            } else {
                Err(format!(
                    "C 后端暂不支持类型 `{path}`（仅 i64/string/struct/enum）"
                ))
            }
        }
        other => Err(format!("C 后端暂不支持类型 {other:?}")),
    }
}

/// 收集 `struct` 定义（字段先解析为 C 类型；只支持标量/字符串/其它已声明结构体）。
fn collect_structs(module: &Module) -> Result<HashMap<String, StructInfo>, String> {
    let mut raw: Vec<(&str, &Vec<Field>)> = Vec::new();
    for item in &module.items {
        if let ItemKind::Struct(s) = &item.kind {
            raw.push((s.name.as_str(), &s.fields));
        }
    }
    let mut structs: HashMap<String, StructInfo> = HashMap::new();
    for (name, _) in &raw {
        structs.insert((*name).to_string(), StructInfo { fields: Vec::new() });
    }
    // 可能需要多轮才能解析前向结构体引用；限制轮数避免自引用死循环。
    let no_enums: HashMap<String, EnumInfo> = HashMap::new();
    let mut pending = raw;
    for _ in 0..64 {
        if pending.is_empty() {
            break;
        }
        let mut next_pending = Vec::new();
        let mut progressed = false;
        for (name, fields) in pending {
            let mut resolved = Vec::new();
            let mut ok = true;
            for f in fields {
                match resolve_type(&f.ty, &structs, &no_enums) {
                    Ok(t) => resolved.push((f.name.clone(), t)),
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                structs.insert(name.to_string(), StructInfo { fields: resolved });
                progressed = true;
            } else {
                next_pending.push((name, fields));
            }
        }
        if !progressed {
            let (name, fields) = &next_pending[0];
            let mut msg = format!("结构体 `{name}` 含 C 后端不支持或递归的字段类型：");
            for f in fields.iter() {
                msg.push_str(&format!("{}:{:?} ", f.name, f.ty));
            }
            return Err(msg);
        }
        pending = next_pending;
    }
    if !pending.is_empty() {
        return Err("结构体字段类型解析未收敛".to_string());
    }
    Ok(structs)
}

/// 收集 `enum` 定义：载荷字段解析为 C 类型（标量/字符串/struct/已声明 enum）。
/// 结构体定义先于枚举生成，因此结构体字段暂时不能是 enum 类型。
fn collect_enums(
    module: &Module,
    structs: &HashMap<String, StructInfo>,
) -> Result<HashMap<String, EnumInfo>, String> {
    let mut raw: Vec<(&str, &Vec<Variant>)> = Vec::new();
    let mut enums: HashMap<String, EnumInfo> = HashMap::new();
    for item in &module.items {
        if let ItemKind::Enum(e) = &item.kind {
            raw.push((e.name.as_str(), &e.variants));
            enums.insert(
                e.name.clone(),
                EnumInfo {
                    variants: Vec::new(),
                },
            );
        }
    }
    let mut pending = raw;
    for _ in 0..64 {
        if pending.is_empty() {
            break;
        }
        let mut next_pending = Vec::new();
        let mut progressed = false;
        for (name, variants) in pending {
            let mut resolved_vars = Vec::new();
            let mut ok = true;
            for v in variants {
                let kind = match &v.fields {
                    VariantFields::Unit => VariantKind::Unit,
                    VariantFields::Tuple(types) => {
                        let mut ts = Vec::new();
                        for t in types {
                            match resolve_type(t, structs, &enums) {
                                Ok(ct) => ts.push(ct),
                                Err(_) => {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        VariantKind::Tuple(ts)
                    }
                    VariantFields::Struct(fields) => {
                        let mut fs = Vec::new();
                        for f in fields {
                            match resolve_type(&f.ty, structs, &enums) {
                                Ok(ct) => fs.push((f.name.clone(), ct)),
                                Err(_) => {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        VariantKind::Struct(fs)
                    }
                };
                if !ok {
                    break;
                }
                resolved_vars.push((v.name.clone(), kind));
            }
            if ok {
                enums.insert(
                    name.to_string(),
                    EnumInfo {
                        variants: resolved_vars,
                    },
                );
                progressed = true;
            } else {
                next_pending.push((name, variants));
            }
        }
        if !progressed {
            let (name, variants) = &next_pending[0];
            let mut msg = format!("枚举 `{name}` 含 C 后端不支持的载荷类型：");
            for v in variants.iter() {
                msg.push_str(&format!("{} ", v.name));
            }
            return Err(msg);
        }
        pending = next_pending;
    }
    if !pending.is_empty() {
        return Err("枚举载荷类型解析未收敛".to_string());
    }
    Ok(enums)
}

/// 解析 `Enum::Variant` 或 `mod::Enum::Variant` 变体路径。
fn resolve_variant(g: &Gen, path: &str) -> Option<(String, usize, String, VariantKind)> {
    let (prefix, vname) = path.rsplit_once("::")?;
    let ename = prefix.rsplit("::").next().unwrap_or(prefix);
    let info = g.enums.get(ename)?;
    for (i, (vn, kind)) in info.variants.iter().enumerate() {
        if vn == vname {
            return Some((ename.to_string(), i, vn.clone(), kind.clone()));
        }
    }
    None
}

/// 函数返回类型：None = void。
type FnRet = Option<CType>;

struct Gen {
    gc_enabled: bool,
    /// 当前表达式上下文的期望类型（用于 Some/None/Ok/Err/Vec::new 的泛型实例化）。
    expected: Option<CType>,
    /// 当前函数返回类型（供 return 与 `?` 传播使用）。
    ret: FnRet,
    /// 函数参数类型表（供调用点实参的泛型实例化使用）。
    fn_params: HashMap<String, Vec<CType>>,
    fns: HashMap<String, FnRet>,
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    locals: HashMap<String, CType>,
    next_temp: usize,
}

fn param_list(
    f: &FnItem,
    structs: &HashMap<String, StructInfo>,
    enums: &HashMap<String, EnumInfo>,
) -> Result<Vec<(String, CType)>, String> {
    let mut out = Vec::new();
    for p in &f.params {
        match &p.kind {
            ParamKind::Normal { name, ty } => {
                let ct = resolve_type(ty, structs, enums)?;
                out.push((name.clone(), ct));
            }
            ParamKind::Receiver(_) => {
                return Err(format!("方法 `{}` 含接收者，C 后端暂不支持", f.name))
            }
        }
    }
    Ok(out)
}

fn render_params(params: &[(String, CType)]) -> String {
    if params.is_empty() {
        "void".to_string()
    } else {
        params
            .iter()
            .map(|(n, t)| format!("{} {n}", c_type(t)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// 生成 C 后端可选嵌入的保守式 mark-sweep GC（供 `LinxVec` 数据缓冲使用）。
fn gc_runtime(gc: &str) -> &'static str {
    if gc != "mark-sweep" {
        return "";
    }
    r#"
/* ---- Linxira 精确根表 GC 运行时（--gc=mark-sweep） ---- */
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
typedef struct LinxGcBlock {
    struct LinxGcBlock* next;
    size_t size;
    int mark;
} LinxGcBlock;
static LinxGcBlock* linx_gc_blocks = NULL;
static size_t linx_gc_bytes = 0;
static void** linx_gc_roots = NULL;
static size_t linx_gc_root_count = 0;
static size_t linx_gc_root_cap = 0;
static void linx_gc_collect(void);
/* 登记局部 Vec 变量的地址；两类 Vec 的首字段均为 data 指针。 */
static void linx_gc_root(void* p) {
    size_t i;
    for (i = 0; i < linx_gc_root_count; i++) {
        if (linx_gc_roots[i] == p) return;
    }
    if (linx_gc_root_count == linx_gc_root_cap) {
        size_t cap = linx_gc_root_cap ? linx_gc_root_cap * 2 : 32;
        linx_gc_roots = (void**)realloc(linx_gc_roots, cap * sizeof(void*));
        linx_gc_root_cap = cap;
    }
    linx_gc_roots[linx_gc_root_count++] = p;
}
static void* linx_gc_alloc(size_t n) {
    if (linx_gc_bytes > 64 * 1024) linx_gc_collect();
    LinxGcBlock* b = (LinxGcBlock*)malloc(sizeof(LinxGcBlock) + (n ? n : 1));
    if (!b) return NULL;
    b->next = linx_gc_blocks;
    b->size = n;
    b->mark = 0;
    linx_gc_blocks = b;
    linx_gc_bytes += n;
    return (void*)(b + 1);
}
static void* linx_gc_realloc(void* p, size_t n) {
    if (!p) return linx_gc_alloc(n);
    LinxGcBlock* b = ((LinxGcBlock*)p) - 1;
    /* 先摘除旧块再分配，避免 linx_gc_alloc 触发的回收提前释放正在拷贝的旧块。 */
    LinxGcBlock** link = &linx_gc_blocks;
    while (*link && *link != b) link = &(*link)->next;
    if (*link == b) {
        *link = b->next;
        linx_gc_bytes -= b->size;
    }
    void* q = linx_gc_alloc(n);
    size_t old = b->size < n ? b->size : n;
    if (q && old) memcpy(q, p, old);
    free(b);
    return q;
}
static void linx_gc_collect(void) {
    size_t i;
    LinxGcBlock **link, *b;
    for (b = linx_gc_blocks; b; b = b->next) b->mark = 0;
    for (i = 0; i < linx_gc_root_count; i++) {
        void* data = *(void**)linx_gc_roots[i];
        if (!data) continue;
        for (b = linx_gc_blocks; b; b = b->next) {
            if ((void*)(b + 1) == data) { b->mark = 1; break; }
        }
    }
    link = &linx_gc_blocks;
    while (*link) {
        b = *link;
        if (!b->mark) {
            *link = b->next;
            linx_gc_bytes -= b->size;
            free(b);
        } else {
            link = &b->next;
        }
    }
}
"#
}

pub(crate) fn generate_c(module: &Module, gc: &str) -> Result<String, String> {
    let structs = collect_structs(module)?;
    let enums = collect_enums(module, &structs)?;
    let mut fns: Vec<&FnItem> = Vec::new();
    for item in &module.items {
        match &item.kind {
            ItemKind::Fn(f) => fns.push(f),
            ItemKind::Struct(_) | ItemKind::Enum(_) | ItemKind::Const(_) | ItemKind::Static(_) | ItemKind::TypeAlias(_) => {}
            other => {
                return Err(format!(
                    "C 后端当前只支持函数/结构体/枚举/常量/类型别名，遇到 {}",
                    item_kind_name(other)
                ))
            }
        }
    }
    let mut main_fn: Option<&FnItem> = None;
    let mut proto = String::new();
    proto.push_str(gc_runtime(gc));
    proto.push_str("#include <stdint.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n#include <math.h>\n\n");
    proto.push_str("/* 浮点方法依赖 libm：用 gcc 编译生成代码时请在 Linux 上追加 -lm。 */\n");
    proto.push_str("static double linx_fmod(double a, double b) { return fmod(a, b); }\n");
    proto.push_str("static double linx_signum(double x) { if (x > 0.0) return 1.0; if (x < 0.0) return -1.0; if (x == 0.0) return copysign(1.0, x); return x - x; }\n");
    proto.push_str("static int64_t linx_iabs(int64_t x) { return x < 0 ? -x : x; }\n");
    proto.push_str("static int64_t linx_imin(int64_t a, int64_t b) { return a < b ? a : b; }\n");
    proto.push_str("static int64_t linx_imax(int64_t a, int64_t b) { return a > b ? a : b; }\n");
    proto.push_str("static const char* linx_f64_to_string(double x) { char* b = (char*)malloc(32); snprintf(b, 32, \"%.15g\", x); return b; }\n");
    proto.push_str("static char* linx_concat(const char* a, const char* b) {\n");
    proto.push_str("    size_t la = strlen(a), lb = strlen(b);\n");
    proto.push_str("    char* out = (char*)malloc(la + lb + 1);\n");
    proto.push_str("    memcpy(out, a, la);\n");
    proto.push_str("    memcpy(out + la, b, lb + 1);\n");
    proto.push_str("    return out;\n");
    proto.push_str("}\n\n");
    proto.push_str(if gc == "mark-sweep" {
        "#define GC_REALLOC(p, n) linx_gc_realloc((p), (n))\n"
    } else {
        "#define GC_REALLOC(p, n) realloc((p), (n))\n"
    });
    proto.push_str("typedef struct LinxVec { int64_t* data; size_t len; size_t cap; } LinxVec;\n");
    proto.push_str("static LinxVec linx_vec_new(void) {\n    LinxVec v; v.data = NULL; v.len = 0; v.cap = 0; return v;\n}\n");
    proto.push_str("static void linx_vec_reserve(LinxVec* v, size_t need) {\n");
    proto.push_str("    if (need <= v->cap) return;\n");
    proto.push_str("    size_t cap = v->cap ? v->cap * 2 : 4;\n");
    proto.push_str("    while (cap < need) cap *= 2;\n");
    proto.push_str("    v->data = (int64_t*)GC_REALLOC(v->data, cap * sizeof(int64_t));\n");
    proto.push_str("    v->cap = cap;\n}\n");
    proto.push_str("static void linx_vec_push(LinxVec* v, int64_t x) { linx_vec_reserve(v, v->len + 1); v->data[v->len++] = x; }\n");
    proto.push_str("static int64_t linx_vec_len(const LinxVec* v) { return (int64_t)v->len; }\n");
    proto.push_str("static int64_t linx_vec_is_empty(const LinxVec* v) { return v->len == 0 ? 1 : 0; }\n");
    proto.push_str("static void linx_vec_clear(LinxVec* v) { v->len = 0; }\n");
    proto.push_str("static int64_t linx_vec_get(const LinxVec* v, int64_t i) { return (i >= 0 && (size_t)i < v->len) ? v->data[i] : 0; }\n");
    proto.push_str("static void linx_vec_set(LinxVec* v, int64_t i, int64_t x) { if (i >= 0 && (size_t)i < v->len) v->data[i] = x; }\n");
    proto.push_str("static int64_t linx_vec_contains(const LinxVec* v, int64_t x) { for (size_t i = 0; i < v->len; i++) if (v->data[i] == x) return 1; return 0; }\n");
    proto.push_str("static void linx_vec_sort(LinxVec* v) { for (size_t i = 1; i < v->len; i++) { int64_t key = v->data[i]; size_t j = i; while (j > 0 && v->data[j-1] > key) { v->data[j] = v->data[j-1]; j--; } v->data[j] = key; } }\n");
    proto.push_str("typedef struct LinxOptionI64 { int64_t tag; int64_t val; } LinxOptionI64;\n");
    proto.push_str("static LinxOptionI64 linx_some_i64(int64_t v) { LinxOptionI64 o; o.tag = 1; o.val = v; return o; }\n");
    proto.push_str("static LinxOptionI64 linx_none_i64(void) { LinxOptionI64 o; o.tag = 0; o.val = 0; return o; }\n");
    proto.push_str("static int64_t linx_option_unwrap_or(LinxOptionI64 o, int64_t d) { return o.tag ? o.val : d; }\n");
    proto.push_str("static int64_t linx_option_is_some(LinxOptionI64 o) { return o.tag ? 1 : 0; }\n");
    proto.push_str("static int64_t linx_option_is_none(LinxOptionI64 o) { return o.tag ? 0 : 1; }\n");
    proto.push_str("static LinxOptionI64 linx_vec_pop(LinxVec* v) { return v->len ? linx_some_i64(v->data[--v->len]) : linx_none_i64(); }\n");
    proto.push_str("static LinxOptionI64 linx_vec_first(const LinxVec* v) { return v->len ? linx_some_i64(v->data[0]) : linx_none_i64(); }\n");
    proto.push_str("static LinxOptionI64 linx_vec_get_opt(const LinxVec* v, int64_t i) { return (i >= 0 && (size_t)i < v->len) ? linx_some_i64(v->data[i]) : linx_none_i64(); }\n\n");
    proto.push_str("typedef struct LinxVecStr { const char** data; size_t len; size_t cap; } LinxVecStr;\n");
    proto.push_str("static LinxVecStr linx_vec_new_str(void) { LinxVecStr v; v.data = NULL; v.len = 0; v.cap = 0; return v; }\n");
    proto.push_str("static void linx_vec_reserve_str(LinxVecStr* v, size_t need) { if (need <= v->cap) return; size_t cap = v->cap ? v->cap * 2 : 4; while (cap < need) cap *= 2; v->data = (const char**)realloc(v->data, cap * sizeof(const char*)); v->cap = cap; }\n");
    proto.push_str("static void linx_vec_push_str(LinxVecStr* v, const char* x) { linx_vec_reserve_str(v, v->len + 1); v->data[v->len++] = x; }\n");
    proto.push_str("static int64_t linx_vec_len_str(const LinxVecStr* v) { return (int64_t)v->len; }\n");
    proto.push_str("static int64_t linx_vec_is_empty_str(const LinxVecStr* v) { return v->len == 0 ? 1 : 0; }\n");
    proto.push_str("static void linx_vec_clear_str(LinxVecStr* v) { v->len = 0; }\n");
    proto.push_str("static const char* linx_vec_get_str(const LinxVecStr* v, int64_t i) { return (i >= 0 && (size_t)i < v->len) ? v->data[i] : \"\"; }\n");
    proto.push_str("static int64_t linx_vec_contains_str(const LinxVecStr* v, const char* x) { for (size_t i = 0; i < v->len; i++) if (strcmp(v->data[i], x) == 0) return 1; return 0; }\n");
    proto.push_str("static void linx_vec_set_str(LinxVecStr* v, int64_t i, const char* x) { if (i >= 0 && (size_t)i < v->len) v->data[i] = x; }\n");
    proto.push_str("typedef struct LinxOptionStr { int64_t tag; const char* val; } LinxOptionStr;\n");
    proto.push_str("static LinxOptionStr linx_some_str(const char* v) { LinxOptionStr o; o.tag = 1; o.val = v; return o; }\n");
    proto.push_str("static LinxOptionStr linx_none_str(void) { LinxOptionStr o; o.tag = 0; o.val = \"\"; return o; }\n");
    proto.push_str("static const char* linx_option_unwrap_or_str(LinxOptionStr o, const char* d) { return o.tag ? o.val : d; }\n");
    proto.push_str("static int64_t linx_option_is_some_str(LinxOptionStr o) { return o.tag ? 1 : 0; }\n");
    proto.push_str("static int64_t linx_option_is_none_str(LinxOptionStr o) { return o.tag ? 0 : 1; }\n");
    proto.push_str("static LinxOptionStr linx_vec_pop_str(LinxVecStr* v) { return v->len ? linx_some_str(v->data[--v->len]) : linx_none_str(); }\n");
    proto.push_str("static LinxOptionStr linx_vec_first_str(const LinxVecStr* v) { return v->len ? linx_some_str(v->data[0]) : linx_none_str(); }\n");
    proto.push_str("static LinxOptionStr linx_vec_get_opt_str(const LinxVecStr* v, int64_t i) { return (i >= 0 && (size_t)i < v->len) ? linx_some_str(v->data[i]) : linx_none_str(); }\n");
    proto.push_str("typedef struct LinxResultI64Str { int64_t tag; int64_t ok; const char* err; } LinxResultI64Str;\n");
    proto.push_str("static LinxResultI64Str linx_ok_i64_str(int64_t v) { LinxResultI64Str r; r.tag = 1; r.ok = v; r.err = \"\"; return r; }\n");
    proto.push_str("static LinxResultI64Str linx_err_i64_str(const char* e) { LinxResultI64Str r; r.tag = 0; r.ok = 0; r.err = e; return r; }\n");
    proto.push_str("static int64_t linx_result_is_ok(LinxResultI64Str r) { return r.tag ? 1 : 0; }\n");
    proto.push_str("static int64_t linx_result_is_err(LinxResultI64Str r) { return r.tag ? 0 : 1; }\n");
    proto.push_str("static int64_t linx_result_unwrap_or(LinxResultI64Str r, int64_t d) { return r.tag ? r.ok : d; }\n\n");
    proto.push_str("typedef struct LinxMapEntry { const char* key; int64_t val; } LinxMapEntry;\n");
    proto.push_str("typedef struct LinxMapStrI64 { LinxMapEntry* items; size_t len; size_t cap; } LinxMapStrI64;\n");
    proto.push_str("static LinxMapStrI64 linx_map_new(void) { LinxMapStrI64 m; m.items = NULL; m.len = 0; m.cap = 0; return m; }\n");
    proto.push_str("static int64_t linx_map_find(const LinxMapStrI64* m, const char* key) { for (size_t i = 0; i < m->len; i++) if (strcmp(m->items[i].key, key) == 0) return (int64_t)i; return -1; }\n");
    proto.push_str("static void linx_map_insert(LinxMapStrI64* m, const char* key, int64_t val) { int64_t i = linx_map_find(m, key); if (i >= 0) { m->items[i].val = val; return; } if (m->len == m->cap) { size_t cap = m->cap ? m->cap * 2 : 4; m->items = (LinxMapEntry*)GC_REALLOC(m->items, cap * sizeof(LinxMapEntry)); m->cap = cap; } m->items[m->len].key = key; m->items[m->len].val = val; m->len++; }\n");
    proto.push_str("static int64_t linx_map_len(const LinxMapStrI64* m) { return (int64_t)m->len; }\n");
    proto.push_str("static int64_t linx_map_is_empty(const LinxMapStrI64* m) { return m->len == 0 ? 1 : 0; }\n");
    proto.push_str("static int64_t linx_map_contains(const LinxMapStrI64* m, const char* key) { return linx_map_find(m, key) >= 0 ? 1 : 0; }\n");
    proto.push_str("static LinxOptionI64 linx_map_get(const LinxMapStrI64* m, const char* key) { int64_t i = linx_map_find(m, key); return i >= 0 ? linx_some_i64(m->items[i].val) : linx_none_i64(); }\n");
    proto.push_str("static void linx_map_remove(LinxMapStrI64* m, const char* key) { int64_t i = linx_map_find(m, key); if (i < 0) return; for (size_t j = (size_t)i + 1; j < m->len; j++) m->items[j - 1] = m->items[j]; m->len--; }\n\n");
    // 结构体 typedef 必须先于函数原型（按名字排序保证输出稳定）。
    let mut struct_names: Vec<&String> = structs.keys().collect();
    struct_names.sort();
    for name in &struct_names {
        let info = &structs[*name];
        if info.fields.is_empty() {
            return Err(format!("结构体 `{name}` 为空或字段无法解析"));
        }
        proto.push_str(&format!("typedef struct {name} {{\n"));
        for (fname, fty) in &info.fields {
            proto.push_str(&format!("    {} {fname};\n", c_type(fty)));
        }
        proto.push_str(&format!("}} {name};\n\n"));
    }
    // 枚举：带标签的 struct + 各变体载荷的 union + 标签常量。
    let mut enum_names: Vec<&String> = enums.keys().collect();
    enum_names.sort();
    for name in &enum_names {
        let info = &enums[*name];
        if info.variants.is_empty() {
            return Err(format!("枚举 `{name}` 为空"));
        }
        proto.push_str(&format!("typedef struct {name} {{\n    int64_t tag;\n"));
        if info.variants.iter().any(|(_, k)| k.has_payload()) {
            proto.push_str("    union {\n");
            for (vname, kind) in &info.variants {
                match kind {
                    VariantKind::Unit => {}
                    VariantKind::Tuple(ts) if ts.is_empty() => {}
                    VariantKind::Tuple(ts) => {
                        proto.push_str("        struct {\n");
                        for (i, t) in ts.iter().enumerate() {
                            proto.push_str(&format!("            {} f{i};\n", c_type(t)));
                        }
                        proto.push_str(&format!("        }} {vname};\n"));
                    }
                    VariantKind::Struct(fs) if fs.is_empty() => {}
                    VariantKind::Struct(fs) => {
                        proto.push_str("        struct {\n");
                        for (fname, ft) in fs {
                            proto.push_str(&format!("            {} {fname};\n", c_type(ft)));
                        }
                        proto.push_str(&format!("        }} {vname};\n"));
                    }
                }
            }
            proto.push_str("    } u;\n");
        }
        proto.push_str(&format!("}} {name};\n"));
        for (i, (vname, _)) in info.variants.iter().enumerate() {
            proto.push_str(&format!("#define {name}_{vname} {i}\n"));
        }
        proto.push('\n');
    }
    let mut sigs: HashMap<String, FnRet> = HashMap::new();
    for f in &fns {
        let params = param_list(f, &structs, &enums)?;
        let ret = match &f.ret {
            None => None,
            Some(t) => {
                let rt = resolve_type(t, &structs, &enums)?;
                if matches!(rt, CType::ArrayI64(_)) {
                    return Err(format!(
                        "函数 `{}` 返回数组，C 后端暂不支持",
                        f.name
                    ));
                }
                Some(rt)
            }
        };
        sigs.insert(f.name.clone(), ret.clone());
        if f.name == "main" {
            main_fn = Some(f);
            continue;
        }
        let ret_c = ret.as_ref().map(c_type).unwrap_or_else(|| "void".to_string());
        proto.push_str(&format!(
            "static {ret_c} {}({});\n",
            f.name,
            render_params(&params)
        ));
    }
    proto.push('\n');
    let mut fn_params: HashMap<String, Vec<CType>> = HashMap::new();
    for f in &fns {
        if f.name != "main" {
            fn_params.insert(
                f.name.clone(),
                param_list(f, &structs, &enums)?
                    .into_iter()
                    .map(|(_, t)| t)
                    .collect(),
            );
        }
    }
    let mut body = String::new();
    for f in &fns {
        if f.name == "main" {
            continue;
        }
        body.push_str(&gen_fn(f, &sigs, &structs, &enums, &fn_params, gc == "mark-sweep")?);
        body.push('\n');
    }
    let Some(main) = main_fn else {
        return Err("缺少 `fn main`".to_string());
    };
    if !main.params.is_empty() {
        return Err("C 后端 main 暂不支持参数".to_string());
    }
    body.push_str("int main(void) {\n");
    let mut g = Gen {
        gc_enabled: gc == "mark-sweep",
        expected: None,
        ret: None,
        fn_params,
        fns: sigs,
        structs,
        enums,
        locals: HashMap::new(),
        next_temp: 0,
    };
    let _ = gen_block(&mut g, &main.body, 1, &mut body, &None)?;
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

fn gen_fn(
    f: &FnItem,
    sigs: &HashMap<String, FnRet>,
    structs: &HashMap<String, StructInfo>,
    enums: &HashMap<String, EnumInfo>,
    fn_params: &HashMap<String, Vec<CType>>,
    gc_enabled: bool,
) -> Result<String, String> {
    let ret = sigs.get(&f.name).cloned().unwrap_or(None);
    let params = param_list(f, structs, enums)?;
    let ret_c = ret.as_ref().map(c_type).unwrap_or_else(|| "void".to_string());
    let mut out = format!(
        "static {ret_c} {}({}) {{\n",
        f.name,
        render_params(&params)
    );
    let mut g = Gen {
        gc_enabled,
        expected: None,
        ret: ret.clone(),
        fn_params: fn_params.clone(),
        fns: sigs.clone(),
        structs: structs.clone(),
        enums: enums.clone(),
        locals: HashMap::new(),
        next_temp: 0,
    };
    for (name, ty) in &params {
        g.locals.insert(name.clone(), ty.clone());
        if g.gc_enabled && matches!(ty, CType::VecI64 | CType::VecStr | CType::MapStrI64) {
            out.push_str(&format!("    linx_gc_root(&{name});\n"));
        }
    }
    g.fn_params.insert(f.name.clone(), params.iter().map(|(_, t)| t.clone()).collect());
    gen_block(&mut g, &f.body, 1, &mut out, &ret)?;
    out.push_str("}\n");
    Ok(out)
}

fn gen_block(
    g: &mut Gen,
    b: &Block,
    indent: usize,
    out: &mut String,
    ret: &FnRet,
) -> Result<(), String> {
    for s in &b.stmts {
        gen_stmt(g, &s.stmt, indent, out)?;
    }
    if let Some(t) = &b.tail {
        let is_stmt = matches!(
            t.as_ref(),
            Expr::Return(_)
                | Expr::If { .. }
                | Expr::Loop(_)
                | Expr::Break
                | Expr::Continue
        ) || matches!(
            t.as_ref(),
            Expr::Call { callee, .. } if matches!(callee.as_ref(), Expr::Path(n) if n == "println")
        );
        if is_stmt || ret.is_none() {
            gen_expr_stmt(g, t, indent, out)?;
        } else {
            let v = gen_expr_into_temp(g, t, indent, out)?;
            out.push_str(&format!("{}return {v};\n", "    ".repeat(indent)));
        }
    }
    Ok(())
}

/// 表达式静态类型推断（仅用于 C 代码生成；语义检查已由同源分析完成）。
fn expr_ctype(g: &Gen, e: &Expr) -> Option<CType> {
    match e {
        Expr::Int(_) | Expr::Bool(_) | Expr::Char(_) => Some(CType::Int),
        Expr::Float(_) => Some(CType::Float),
        Expr::Str(_) => Some(CType::Str),
        Expr::Path(name) => {
            if let Some(t) = g.locals.get(name) {
                return Some(t.clone());
            }
            if name == "None" {
                return Some(match g.expected {
                    Some(CType::OptionStr) => CType::OptionStr,
                    _ => CType::OptionI64,
                });
            }
            if let Some((ename, _, _, kind)) = resolve_variant(g, name) {
                if matches!(kind, VariantKind::Unit) {
                    return Some(CType::Enum(ename));
                }
            }
            None
        }
        Expr::Unary { expr, .. } => {
            if expr_ctype(g, expr) == Some(CType::Float) {
                Some(CType::Float)
            } else {
                Some(CType::Int)
            }
        }
        Expr::Binary { op, lhs, rhs } => {
            let lt = expr_ctype(g, lhs);
            let rt = expr_ctype(g, rhs);
            if op == "+" && (lt == Some(CType::Str) || rt == Some(CType::Str)) {
                Some(CType::Str)
            } else if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&" | "||")
            {
                Some(CType::Int)
            } else if lt == Some(CType::Float) || rt == Some(CType::Float) {
                Some(CType::Float)
            } else {
                Some(CType::Int)
            }
        }
        Expr::Cast { ty, .. } => resolve_type(ty, &g.structs, &g.enums).ok(),
        Expr::Call { callee, args } => match callee.as_ref() {
            Expr::Path(name) => {
                if name == "println" {
                    None
                } else if name == "Some" {
                    Some(match g.expected {
                        Some(CType::OptionStr) => CType::OptionStr,
                        _ => CType::OptionI64,
                    })
                } else if name == "Ok" || name == "Err" {
                    Some(CType::ResultI64Str)
                } else if name == "Map::new" {
                    Some(CType::MapStrI64)
                } else if let Some((ename, _, _, _)) = resolve_variant(g, name) {
                    Some(CType::Enum(ename))
                } else if name == "Vec::new" || name == "Vec::with_capacity" {
                    Some(match g.expected {
                        Some(CType::VecStr) => CType::VecStr,
                        _ => CType::VecI64,
                    })
                } else if name == "abs" {
                    args.first().and_then(|a| expr_ctype(g, a)).or(Some(CType::Int))
                } else if matches!(name.as_str(), "sqrt" | "floor" | "ceil" | "round" | "trunc") {
                    Some(CType::Float)
                } else if matches!(name.as_str(), "min" | "max") {
                    let lt = args.first().and_then(|a| expr_ctype(g, a));
                    let rt = args.get(1).and_then(|a| expr_ctype(g, a));
                    Some(if lt == Some(CType::Float) || rt == Some(CType::Float) {
                        CType::Float
                    } else {
                        CType::Int
                    })
                } else {
                    g.fns.get(name).and_then(|r| r.clone())
                }
            }
            _ => None,
        },
        Expr::MethodCall { recv, name, .. } if expr_ctype(g, recv) == Some(CType::Float) => {
            match name.as_str() {
                "to_string" => Some(CType::Str),
                "is_nan" | "is_infinite" | "is_finite" => Some(CType::Int),
                "abs" | "sqrt" | "floor" | "ceil" | "round" | "trunc" | "fract" | "signum"
                | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "exp" | "ln" | "log2"
                | "log10" | "pow" | "min" | "max" | "atan2" | "hypot" => Some(CType::Float),
                _ => None,
            }
        }
        Expr::MethodCall { name, args, .. }
            if matches!(name.as_str(), "len" | "is_empty") && args.is_empty() =>
        {
            Some(CType::Int)
        }
        Expr::MethodCall { name, .. } if name == "contains" => Some(CType::Int),
        Expr::MethodCall { recv, name, args }
            if name == "get" && args.len() == 1 && expr_ctype(g, recv) == Some(CType::MapStrI64) =>
        {
            Some(CType::OptionI64)
        }
        Expr::MethodCall { recv, name, args }
            if name == "unwrap_or" && args.len() == 1 =>
        {
            match expr_ctype(g, recv) {
                Some(CType::OptionStr) => Some(CType::Str),
                _ => Some(CType::Int),
            }
        }
        Expr::MethodCall { name, args, .. }
            if matches!(name.as_str(), "is_some" | "is_none" | "is_ok" | "is_err")
                && args.is_empty() =>
        {
            Some(CType::Int)
        }
        Expr::MethodCall { recv, name, args }
            if (matches!(name.as_str(), "pop" | "first") && args.is_empty())
                || (name == "get" && args.len() == 1) =>
        {
            match expr_ctype(g, recv) {
                Some(CType::VecStr) => Some(CType::OptionStr),
                _ => Some(CType::OptionI64),
            }
        }
        Expr::Index { recv, .. } => match expr_ctype(g, recv) {
            Some(CType::VecStr) => Some(CType::Str),
            Some(CType::VecI64) | Some(CType::ArrayI64(_)) => Some(CType::Int),
            _ => None,
        },
        Expr::Array(elems)
            if !elems.is_empty() && elems.iter().all(|e| expr_ctype(g, e) == Some(CType::Int)) =>
        {
            Some(CType::ArrayI64(elems.len()))
        }
        Expr::ArrayRepeat { value, len }
            if expr_ctype(g, value) == Some(CType::Int) =>
        {
            match len.as_ref() {
                Expr::Int(s) => s.parse::<usize>().ok().filter(|n| *n > 0).map(CType::ArrayI64),
                _ => None,
            }
        }
        Expr::Field { recv, name } => match expr_ctype(g, recv)? {
            CType::Struct(s) => g.structs.get(&s)?.field(name).cloned(),
            _ => None,
        },
        Expr::StructLit { path, .. } => {
            if let Some((ename, _, _, _)) = resolve_variant(g, path) {
                Some(CType::Enum(ename))
            } else if g.structs.contains_key(path) {
                Some(CType::Struct(path.clone()))
            } else {
                None
            }
        }
        Expr::Match { arms, .. } => arms.iter().find_map(|a| expr_ctype(g, &a.body)),
        _ => None,
    }
}

fn emit_binding(
    g: &mut Gen,
    name: &str,
    ty_ann: Option<&Type>,
    init: Option<&Expr>,
    indent: usize,
    out: &mut String,
) -> Result<(), String> {
    let pad = "    ".repeat(indent);
    let kind = if let Some(t) = ty_ann {
        resolve_type(t, &g.structs, &g.enums)?
    } else if let Some(e) = init {
        expr_ctype(g, e).unwrap_or(CType::Int)
    } else {
        CType::Int
    };
    let decl = c_type(&kind);
    match init {
        Some(e) => {
            if let CType::ArrayI64(n) = kind {
                let vals: Vec<String> = match e {
                    Expr::Array(elems) if elems.len() == n => {
                        let mut v = Vec::new();
                        for el in elems {
                            v.push(gen_expr(g, el)?);
                        }
                        v
                    }
                    Expr::ArrayRepeat { value, .. } => {
                        let v = gen_expr(g, value)?;
                        vec![v; n]
                    }
                    other => {
                        return Err(format!(
                            "C 后端数组绑定 `{name}` 需要数组字面量初始化，得到 {other:?}"
                        ))
                    }
                };
                g.locals.insert(name.to_string(), kind);
                out.push_str(&format!(
                    "{pad}int64_t {name}[{n}] = {{ {} }};\n",
                    vals.join(", ")
                ));
                return Ok(());
            }
            let prev_expected = g.expected.replace(kind.clone());
            // 初始化表达式若是 match 等语句化表达式，先降级为语句并取临时变量。
            let expr = gen_expr_into_temp(g, e, indent, out);
            let actual = expr_ctype(g, e);
            g.expected = prev_expected;
            let expr = expr?;
            if let Some(actual) = actual {
                if actual != kind {
                    return Err(format!(
                        "C 后端绑定 `{name}` 的初始化类型与声明不一致（{} vs {}）",
                        c_type(&actual),
                        c_type(&kind)
                    ));
                }
            }
            g.locals.insert(name.to_string(), kind.clone());
            out.push_str(&format!("{pad}{decl} {name} = {expr};\n"));
            if g.gc_enabled && matches!(kind, CType::VecI64 | CType::VecStr | CType::MapStrI64) {
                out.push_str(&format!("{pad}linx_gc_root(&{name});\n"));
            }
        }
        None => {
            g.locals.insert(name.to_string(), kind.clone());
            match kind {
                CType::Int => out.push_str(&format!("{pad}int64_t {name} = 0;\n")),
                CType::Float => out.push_str(&format!("{pad}double {name} = 0.0;\n")),
                CType::Str => return Err("C 后端字符串变量需要初始化表达式".to_string()),
                CType::Struct(_) | CType::Enum(_) => {
                    out.push_str(&format!("{pad}{decl} {name} = {{0}};\n"))
                }
                CType::VecI64 => {
                    out.push_str(&format!("{pad}LinxVec {name} = linx_vec_new();\n"));
                    if g.gc_enabled {
                        out.push_str(&format!("{pad}linx_gc_root(&{name});\n"));
                    }
                }
                CType::ArrayI64(n) => {
                    out.push_str(&format!("{pad}int64_t {name}[{n}] = {{0}};\n"))
                }
                CType::OptionI64 => {
                    out.push_str(&format!("{pad}LinxOptionI64 {name} = linx_none_i64();\n"))
                }
                CType::OptionStr => {
                    out.push_str(&format!("{pad}LinxOptionStr {name} = linx_none_str();\n"))
                }
                CType::VecStr => {
                    out.push_str(&format!("{pad}LinxVecStr {name} = linx_vec_new_str();\n"));
                    if g.gc_enabled {
                        out.push_str(&format!("{pad}linx_gc_root(&{name});\n"));
                    }
                }
                CType::ResultI64Str => {
                    out.push_str(&format!("{pad}LinxResultI64Str {name} = linx_err_i64_str(\"\");\n"))
                }
                CType::MapStrI64 => {
                    out.push_str(&format!("{pad}LinxMapStrI64 {name} = linx_map_new();\n"));
                    if g.gc_enabled {
                        out.push_str(&format!("{pad}linx_gc_root(&{name});\n"));
                    }
                }
            }
        }
    }
    Ok(())
}

/// 生成赋值的左值表达式（变量或字段访问）。
fn gen_lvalue(g: &mut Gen, target: &Expr) -> Result<String, String> {
    match target {
        Expr::Path(name) => {
            if !g.locals.contains_key(name) {
                return Err(format!("赋值目标 `{name}` 不是已声明局部变量"));
            }
            Ok(name.clone())
        }
        Expr::Field { recv, name } => {
            let t = expr_ctype(g, recv)
                .ok_or_else(|| format!("无法推断字段访问 `.{name}` 的接收者类型"))?;
            match t {
                CType::Struct(s) => {
                    let info = g
                        .structs
                        .get(&s)
                        .ok_or_else(|| format!("未知结构体 `{s}`"))?;
                    if info.field(name).is_none() {
                        return Err(format!("结构体 `{s}` 没有字段 `{name}`"));
                    }
                    let base = gen_expr(g, recv)?;
                    Ok(format!("(({base}).{name})"))
                }
                other => Err(format!(
                    "只能对结构体字段赋值，得到 {}",
                    c_type(&other)
                )),
            }
        }
        Expr::Index { recv, index } => {
            if let Some(CType::ArrayI64(_)) = expr_ctype(g, recv) {
                let base = gen_expr(g, recv)?;
                let idx = gen_expr(g, index)?;
                Ok(format!("(({base})[(int64_t)({idx})])"))
            } else {
                Err("C 后端下标赋值仅支持 [i64; N]（Vec<i64> 下标赋值走 vec_set）".to_string())
            }
        }
        _ => Err("C 后端赋值目标仅支持变量、结构体字段或数组元素".to_string()),
    }
}

fn gen_stmt(g: &mut Gen, stmt: &Stmt, indent: usize, out: &mut String) -> Result<(), String> {
    let pad = "    ".repeat(indent);
    match stmt {
        Stmt::Let {
            pat, ty, init, ..
        } => {
            let Pattern::Ident(name) = pat else {
                return Err("C 后端仅支持标识符绑定的 let".to_string());
            };
            emit_binding(g, name, ty.as_ref(), Some(init), indent, out)?;
        }
        Stmt::Var {
            pat, ty, init, ..
        } => {
            let Pattern::Ident(name) = pat else {
                return Err("C 后端仅支持标识符绑定的 var".to_string());
            };
            emit_binding(g, name, ty.as_ref(), init.as_ref(), indent, out)?;
        }
        Stmt::Assign { target, op, value } => {
            if let Expr::Index { recv, index } = target {
                if expr_ctype(g, recv) == Some(CType::VecStr) {
                    let base = gen_expr(g, recv)?;
                    let idx = gen_expr(g, index)?;
                    let val = gen_expr_into_temp(g, value, indent, out)?;
                    return match op.as_str() {
                        "=" => {
                            out.push_str(&format!(
                                "{pad}linx_vec_set_str(&({base}), (int64_t)({idx}), {val});\n"
                            ));
                            Ok(())
                        }
                        _ => Err(format!("C 后端 Vec<string> 下标不支持赋值运算符 `{op}`")),
                    };
                }
                if expr_ctype(g, recv) == Some(CType::VecI64) {
                    let base = gen_expr(g, recv)?;
                    let idx = gen_expr(g, index)?;
                    let val = gen_expr_into_temp(g, value, indent, out)?;
                    match op.as_str() {
                        "=" => out.push_str(&format!(
                            "{pad}linx_vec_set(&({base}), (int64_t)({idx}), {val});\n"
                        )),
                        "+=" | "-=" | "*=" => {
                            let cop = &op[..1];
                            out.push_str(&format!(
                                "{pad}linx_vec_set(&({base}), (int64_t)({idx}), linx_vec_get(&({base}), (int64_t)({idx})) {cop} ({val}));\n"
                            ));
                        }
                        _ => {
                            return Err(format!(
                                "C 后端 Vec 下标不支持赋值运算符 `{op}`"
                            ))
                        }
                    }
                    return Ok(());
                }
            }
            let lv = gen_lvalue(g, target)?;
            let val = gen_expr_into_temp(g, value, indent, out)?;
            if op == "%=" && expr_ctype(g, target) == Some(CType::Float) {
                out.push_str(&format!("{pad}{lv} = linx_fmod(({lv}), ({val}));\n"));
                return Ok(());
            }
            let cop = match op.as_str() {
                "=" => "=",
                "+=" => "+=",
                "-=" => "-=",
                "*=" => "*=",
                "/=" => "/=",
                "%=" => "%=",
                _ => return Err(format!("C 后端不支持赋值运算符 `{op}`")),
            };
            out.push_str(&format!("{pad}{lv} {cop} {val};\n"));
        }
        Stmt::While { cond, body, .. } => {
            let c = gen_expr(g, cond)?;
            out.push_str(&format!("{pad}while ({c}) {{\n"));
            gen_block(g, body, indent + 1, out, &None)?;
            out.push_str(&format!("{pad}}}\n"));
        }
        Stmt::ForIn { pat, iter, body } => {
            let Pattern::Ident(name) = pat else {
                return Err("C 后端 for-in 仅支持标识符循环变量".to_string());
            };
            let vec_str = expr_ctype(g, iter) == Some(CType::VecStr);
            if vec_str || expr_ctype(g, iter) == Some(CType::VecI64) {
                if !matches!(iter, Expr::Path(_)) {
                    return Err("C 后端 for-in 遍历 Vec 仅支持变量路径".to_string());
                }
                let base = gen_expr(g, iter)?;
                let idx = format!("__vi{}", g.next_temp);
                g.next_temp += 1;
                let prev = g.locals.insert(
                    name.clone(),
                    if vec_str { CType::Str } else { CType::Int },
                );
                let decl = if vec_str { "const char*" } else { "int64_t" };
                out.push_str(&format!(
                    "{pad}for (size_t {idx} = 0; {idx} < ({base}).len; {idx}++) {{\n"
                ));
                out.push_str(&format!(
                    "{pad}    {decl} {name} = ({base}).data[{idx}];\n"
                ));
                gen_block(g, body, indent + 1, out, &None)?;
                out.push_str(&format!("{pad}}}\n"));
                match prev {
                    Some(old) => {
                        g.locals.insert(name.clone(), old);
                    }
                    None => {
                        g.locals.remove(name);
                    }
                }
                return Ok(());
            }
            if let Some(CType::ArrayI64(n)) = expr_ctype(g, iter) {
                if !matches!(iter, Expr::Path(_)) {
                    return Err("C 后端 for-in 遍历数组仅支持变量路径".to_string());
                }
                let base = gen_expr(g, iter)?;
                let idx = format!("__ai{}", g.next_temp);
                g.next_temp += 1;
                let prev = g.locals.insert(name.clone(), CType::Int);
                out.push_str(&format!(
                    "{pad}for (size_t {idx} = 0; {idx} < {n}; {idx}++) {{\n"
                ));
                out.push_str(&format!(
                    "{pad}    int64_t {name} = ({base})[{idx}];\n"
                ));
                gen_block(g, body, indent + 1, out, &None)?;
                out.push_str(&format!("{pad}}}\n"));
                match prev {
                    Some(old) => {
                        g.locals.insert(name.clone(), old);
                    }
                    None => {
                        g.locals.remove(name);
                    }
                }
                return Ok(());
            }
            let Expr::Binary { op, lhs, rhs } = iter else {
                return Err("C 后端 for-in 仅支持 `a..b` 范围、Vec<i64> 或 [i64; N] 遍历".to_string());
            };
            if op != ".." && op != "..=" {
                return Err(format!("C 后端 for-in 不支持迭代 `{op}` 表达式"));
            }
            let start = gen_expr(g, lhs)?;
            let end = gen_expr(g, rhs)?;
            let tmp = format!("__end{}", g.next_temp);
            g.next_temp += 1;
            let cmp = if op == "..=" { "<=" } else { "<" };
            // 循环变量只在循环体内可见：保存旧绑定并在结束后恢复。
            let prev = g.locals.insert(name.clone(), CType::Int);
            out.push_str(&format!("{pad}int64_t {tmp} = {end};\n"));
            out.push_str(&format!(
                "{pad}for (int64_t {name} = {start}; {name} {cmp} {tmp}; {name}++) {{\n"
            ));
            gen_block(g, body, indent + 1, out, &None)?;
            out.push_str(&format!("{pad}}}\n"));
            match prev {
                Some(old) => {
                    g.locals.insert(name.clone(), old);
                }
                None => {
                    g.locals.remove(name);
                }
            }
        }
        Stmt::Expr(Expr::Loop(body)) => {
            out.push_str(&format!("{pad}for (;;) {{\n"));
            gen_block(g, body, indent + 1, out, &None)?;
            out.push_str(&format!("{pad}}}\n"));
        }
        Stmt::Expr(e) => {
            gen_expr_stmt(g, e, indent, out)?;
        }
        _ => return Err("C 后端当前只支持 let/var/赋值/while/for/loop/表达式语句".to_string()),
    }
    Ok(())
}

/// 表达式若为 `match` 等需要语句化的构造，先降级为 C 语句并返回保存结果的临时变量；
/// 其它表达式直接生成 C 表达式。
fn gen_expr_into_temp(
    g: &mut Gen,
    e: &Expr,
    indent: usize,
    out: &mut String,
) -> Result<String, String> {
    match e {
        Expr::Match { scrutinee, arms } => gen_match_into(g, scrutinee, arms, indent, out),
        Expr::Try(inner) => {
            let pad = "    ".repeat(indent);
            let tmp = format!("__try{}", g.next_temp);
            g.next_temp += 1;
            let v = gen_expr(g, inner)?;
            if expr_ctype(g, inner) != Some(CType::ResultI64Str) {
                return Err("C 后端 `?` 仅支持 Result<i64, string>".to_string());
            }
            if g.ret != Some(CType::ResultI64Str) {
                return Err("C 后端 `?` 仅在返回 Result<i64, string> 的函数中可用".to_string());
            }
            out.push_str(&format!("{pad}LinxResultI64Str {tmp} = {v};\n"));
            out.push_str(&format!("{pad}if (!({tmp}).tag) return {tmp};\n"));
            Ok(format!("({tmp}).ok"))
        }
        _ => gen_expr(g, e),
    }
}

/// 把一个模式针对 `value_expr` 的匹配条件（标签/字面量）与绑定语句拆出来。
/// 条件在绑定之前求值，绑定语句放进匹配块内，保证 guard 能引用绑定变量。
fn bind_pat(
    g: &mut Gen,
    pat: &Pattern,
    ty: &CType,
    value_expr: &str,
    indent: usize,
    conds: &mut Vec<String>,
    bindings: &mut Vec<String>,
) -> Result<(), String> {
    let pad = "    ".repeat(indent);
    match pat {
        Pattern::Wild => Ok(()),
        Pattern::Ident(name) => {
            g.locals.insert(name.clone(), ty.clone());
            bindings.push(format!(
                "{pad}{} {name} = {value_expr};",
                c_type(ty)
            ));
            if g.gc_enabled && matches!(ty, CType::VecI64 | CType::VecStr | CType::MapStrI64) {
                bindings.push(format!("{pad}linx_gc_root(&{name});"));
            }
            Ok(())
        }
        Pattern::Lit(e) => {
            let v = gen_expr(g, e)?;
            if expr_ctype(g, e) == Some(CType::Str) {
                conds.push(format!("(strcmp(({value_expr}), ({v})) == 0)"));
            } else {
                conds.push(format!("(({value_expr}) == ({v}))"));
            }
            Ok(())
        }
        Pattern::Tuple(_) => Err("C 后端 match 暂不支持元组模式".to_string()),
        Pattern::Variant { path, fields } => {
            if path == "Some" || path == "None" {
                let inner = match ty {
                    CType::OptionI64 => CType::Int,
                    CType::OptionStr => CType::Str,
                    other => {
                        return Err(format!(
                            "C 后端模式 `{path}` 只支持 Option<i64>/Option<string>，得到 {}",
                            c_type(other)
                        ))
                    }
                };
                if path == "Some" {
                    if fields.len() != 1 {
                        return Err("C 后端 Some 模式需要 1 个绑定".to_string());
                    }
                    conds.push(format!("(({value_expr}).tag != 0)"));
                    return bind_pat(
                        g,
                        &fields[0],
                        &inner,
                        &format!("({value_expr}).val"),
                        indent,
                        conds,
                        bindings,
                    );
                }
                if !fields.is_empty() {
                    return Err("C 后端 None 模式不接受绑定".to_string());
                }
                conds.push(format!("(({value_expr}).tag == 0)"));
                return Ok(());
            }
            if path == "Ok" || path == "Err" {
                if *ty != CType::ResultI64Str {
                    return Err(format!(
                        "C 后端模式 `{path}` 只支持 Result<i64, string>，得到 {}",
                        c_type(ty)
                    ));
                }
                let is_ok = path == "Ok";
                conds.push(format!(
                    "(({value_expr}).tag {} 0)",
                    if is_ok { "!=" } else { "==" }
                ));
                if fields.is_empty() {
                    return Ok(());
                }
                if fields.len() != 1 {
                    return Err(format!("C 后端 `{path}` 模式最多 1 个绑定"));
                }
                return bind_pat(
                    g,
                    &fields[0],
                    &if is_ok { CType::Int } else { CType::Str },
                    &format!("({value_expr}).{}", if is_ok { "ok" } else { "err" }),
                    indent,
                    conds,
                    bindings,
                );
            }
            let Some((ename, _idx, vname, kind)) = resolve_variant(g, path) else {
                return Err(format!("C 后端 match 模式引用了未知变体 `{path}`"));
            };
            if let CType::Enum(tn) = ty {
                if tn != &ename {
                    return Err(format!(
                        "C 后端 match 模式枚举不匹配：期望 {tn}，模式是 {ename}::{vname}"
                    ));
                }
            }
            conds.push(format!("(({value_expr}).tag == {ename}_{vname})"));
            match kind {
                VariantKind::Unit => {
                    if !fields.is_empty() {
                        return Err(format!(
                            "C 后端变体 `{path}` 无载荷，但模式给了 {} 个参数",
                            fields.len()
                        ));
                    }
                    Ok(())
                }
                VariantKind::Tuple(ts) => {
                    if fields.len() != ts.len() {
                        return Err(format!(
                            "C 后端变体 `{path}` 模式参数个数不匹配（期望 {}，得到 {}）",
                            ts.len(),
                            fields.len()
                        ));
                    }
                    for (i, (p, t)) in fields.iter().zip(ts.iter()).enumerate() {
                        let field_expr = format!("({value_expr}).u.{vname}.f{i}");
                        bind_pat(g, p, t, &field_expr, indent, conds, bindings)?;
                    }
                    Ok(())
                }
                VariantKind::Struct(fs) => {
                    if fields.len() != fs.len() {
                        return Err(format!(
                            "C 后端变体 `{path}` 模式参数个数不匹配（期望 {}，得到 {}）",
                            fs.len(),
                            fields.len()
                        ));
                    }
                    for (p, (fname, ft)) in fields.iter().zip(fs.iter()) {
                        let field_expr = format!("({value_expr}).u.{vname}.{fname}");
                        bind_pat(g, p, ft, &field_expr, indent, conds, bindings)?;
                    }
                    Ok(())
                }
            }
        }
        Pattern::Struct { path, fields } => {
            let Some((ename, _idx, vname, kind)) = resolve_variant(g, path) else {
                return Err(format!(
                    "C 后端 match 暂不支持结构体模式 `{path}`（仅支持枚举结构体变体）"
                ));
            };
            if let CType::Enum(tn) = ty {
                if tn != &ename {
                    return Err(format!(
                        "C 后端 match 模式枚举不匹配：期望 {tn}，模式是 {ename}::{vname}"
                    ));
                }
            }
            conds.push(format!("(({value_expr}).tag == {ename}_{vname})"));
            match kind {
                VariantKind::Struct(fs) => {
                    for (fname, opt) in fields {
                        let Some((_, ft)) = fs.iter().find(|(n, _)| n == fname) else {
                            return Err(format!(
                                "C 后端枚举 `{ename}` 变体 `{vname}` 没有字段 `{fname}`"
                            ));
                        };
                        let field_expr = format!("({value_expr}).u.{vname}.{fname}");
                        match opt {
                            Some(p) => {
                                bind_pat(g, p, ft, &field_expr, indent, conds, bindings)?
                            }
                            None => bind_pat(
                                g,
                                &Pattern::Ident(fname.clone()),
                                ft,
                                &field_expr,
                                indent,
                                conds,
                                bindings,
                            )?,
                        }
                    }
                    Ok(())
                }
                _ => Err(format!("C 后端变体 `{path}` 不是结构体变体")),
            }
        }
    }
}

/// 把 `match` 表达式降级为 C 语句：保存被匹配值到临时变量，逐臂判断标签/字面量并绑定，
/// 满足 guard 且命中后写入结果临时变量并置完成标志；返回结果临时变量名。
fn gen_match_into(
    g: &mut Gen,
    scrutinee: &Expr,
    arms: &[MatchArm],
    indent: usize,
    out: &mut String,
) -> Result<String, String> {
    let pad = "    ".repeat(indent);
    let pad1 = "    ".repeat(indent + 1);
    let pad2 = "    ".repeat(indent + 2);
    let scrut_expr = gen_expr_into_temp(g, scrutinee, indent, out)?;
    let sty = expr_ctype(g, scrutinee)
        .ok_or_else(|| format!("C 后端无法推断 match 被匹配表达式类型：{scrutinee:?}"))?;
    let stmp = format!("__m{}", g.next_temp);
    g.next_temp += 1;
    let rty = arms
        .iter()
        .find_map(|a| expr_ctype(g, &a.body))
        .unwrap_or(CType::Int);
    let rtmp = format!("__r{}", g.next_temp);
    g.next_temp += 1;
    let dtmp = format!("__d{}", g.next_temp);
    g.next_temp += 1;
    out.push_str(&format!("{pad}{} {stmp} = {scrut_expr};\n", c_type(&sty)));
    out.push_str(&format!("{pad}{} {rtmp} = {{0}};\n", c_type(&rty)));
    out.push_str(&format!("{pad}int64_t {dtmp} = 0;\n"));
    for arm in arms {
        let saved = g.locals.clone();
        let mut conds: Vec<String> = Vec::new();
        let mut bindings: Vec<String> = Vec::new();
        bind_pat(g, &arm.pat, &sty, &stmp, indent + 1, &mut conds, &mut bindings)?;
        let cond = if conds.is_empty() {
            "1".to_string()
        } else {
            conds.join(" && ")
        };
        out.push_str(&format!("{pad}if (!{dtmp} && ({cond})) {{\n"));
        for b in &bindings {
            out.push_str(&format!("{b}\n"));
        }
        if let Some(guard) = &arm.guard {
            let gv = gen_expr(g, guard)?;
            out.push_str(&format!("{pad1}if ({gv}) {{\n"));
            let val = gen_expr_into_temp(g, &arm.body, indent + 2, out)?;
            out.push_str(&format!("{pad2}{rtmp} = {val};\n"));
            out.push_str(&format!("{pad2}{dtmp} = 1;\n"));
            out.push_str(&format!("{pad1}}}\n"));
        } else {
            let val = gen_expr_into_temp(g, &arm.body, indent + 1, out)?;
            out.push_str(&format!("{pad1}{rtmp} = {val};\n"));
            out.push_str(&format!("{pad1}{dtmp} = 1;\n"));
        }
        out.push_str(&format!("{pad}}}\n"));
        g.locals = saved;
    }
    Ok(rtmp)
}

fn gen_expr_stmt(g: &mut Gen, e: &Expr, indent: usize, out: &mut String) -> Result<(), String> {
    let pad = "    ".repeat(indent);
    match e {
        Expr::Match { scrutinee, arms } => {
            let v = gen_match_into(g, scrutinee, arms, indent, out)?;
            out.push_str(&format!("{pad}(void)({v});\n"));
            Ok(())
        }
        Expr::If { cond, then, else_ } => {
            let c = gen_expr(g, cond)?;
            out.push_str(&format!("{pad}if ({c}) {{\n"));
            gen_block(g, then, indent + 1, out, &None)?;
            match else_ {
                None => out.push_str(&format!("{pad}}}\n")),
                Some(el) => match el.as_ref() {
                    Expr::Block(b) => {
                        out.push_str(&format!("{pad}}} else {{\n"));
                        gen_block(g, b, indent + 1, out, &None)?;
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
                    let prev = g.expected.clone();
                    if prev.is_none() {
                        g.expected = g.ret.clone();
                    }
                    let res = gen_expr_into_temp(g, e, indent, out);
                    g.expected = prev;
                    let v = res?;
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
                        other => {
                            match expr_ctype(g, other) {
                                Some(CType::Str) => {
                                    let v = gen_expr(g, other)?;
                                    out.push_str(&format!("{pad}printf(\"%s\\n\", {v});\n"));
                                    return Ok(());
                                }
                                Some(CType::Int) => {
                                    let v = gen_expr(g, other)?;
                                    out.push_str(&format!(
                                        "{pad}printf(\"%lld\\n\", (long long)({v}));\n"
                                    ));
                                    return Ok(());
                                }
                                Some(CType::Float) => {
                                    let v = gen_expr(g, other)?;
                                    out.push_str(&format!(
                                        "{pad}printf(\"%.15g\\n\", (double)({v}));\n"
                                    ));
                                    return Ok(());
                                }
                                Some(CType::Struct(s)) => {
                                    return Err(format!(
                                        "C 后端 println 不支持直接打印结构体 `{s}`（请打印其字段）"
                                    ))
                                }
                                Some(CType::Enum(s)) => {
                                    return Err(format!(
                                        "C 后端 println 不支持直接打印枚举 `{s}`（请 match 后打印）"
                                    ))
                                }
                                Some(CType::VecI64) | Some(CType::VecStr) => {
                                    return Err(
                                        "C 后端 println 暂不支持直接打印 Vec（请打印其元素）"
                                            .to_string(),
                                    )
                                }
                                Some(CType::ArrayI64(_)) => {
                                    return Err(
                                        "C 后端 println 暂不支持直接打印数组（请打印其元素）"
                                            .to_string(),
                                    )
                                }
                                Some(CType::OptionI64) | Some(CType::OptionStr) => {
                                    return Err(
                                        "C 后端 println 暂不支持直接打印 Option（请 unwrap_or 或 match）"
                                            .to_string(),
                                    )
                                }
                                Some(CType::ResultI64Str) => {
                                    return Err(
                                        "C 后端 println 暂不支持直接打印 Result（请 is_ok/unwrap_or 或 match）"
                                            .to_string(),
                                    )
                                }
                                Some(CType::MapStrI64) => {
                                    return Err("C 后端 println 暂不支持直接打印 Map".to_string())
                                }
                                None => {
                                    return Err(format!(
                                        "C 后端无法推断 println 参数类型：{other:?}"
                                    ))
                                }
                            }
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

/// `println("literal {var} ...")`：支持 `{ident}` 与 `{ident.field}` 形式的插值，
/// 生成单条 `printf`（字面量中的 `%` 转义为 `%%`，整数/字符串分别用 `%lld`/`%s`）。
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
            while j < chars.len()
                && (chars[j].is_alphanumeric() || chars[j] == '_' || chars[j] == '.')
            {
                j += 1;
            }
            if j >= chars.len() || chars[j] != '}' || j == start {
                return Err(format!("C 后端仅支持 `{{ident}}` 插值：\"{s}\""));
            }
            let name: String = chars[start..j].iter().collect();
            // 解析 `ident` 或 `ident.field(.field)*` 的局部变量/字段路径。
            let mut parts = name.split('.');
            let root = parts.next().unwrap_or("");
            let mut ty = match g.locals.get(root) {
                Some(t) => t.clone(),
                None => {
                    return Err(format!(
                        "C 后端插值变量 `{root}` 未声明（仅支持局部变量/字段）"
                    ))
                }
            };
            let mut path_expr = root.to_string();
            for seg in parts {
                match &ty {
                    CType::Struct(sn) => {
                        let info = g
                            .structs
                            .get(sn)
                            .ok_or_else(|| format!("未知结构体 `{sn}`"))?;
                        let ft = info
                            .field(seg)
                            .ok_or_else(|| format!("结构体 `{sn}` 没有字段 `{seg}`"))?;
                        ty = ft.clone();
                        path_expr = format!("(({path_expr}).{seg})");
                    }
                    other => {
                        return Err(format!(
                            "插值 `{name}` 中 `.{}` 作用于非结构体 {}",
                            seg,
                            c_type(other)
                        ))
                    }
                }
            }
            match ty {
                CType::Int => {
                    fmt.push_str("%lld");
                    args.push(format!("(long long)({path_expr})"));
                }
                CType::Float => {
                    fmt.push_str("%.15g");
                    args.push(format!("(double)({path_expr})"));
                }
                CType::Str => {
                    fmt.push_str("%s");
                    args.push(path_expr);
                }
                CType::Struct(sn) => {
                    return Err(format!(
                        "C 后端插值不支持直接打印结构体 `{sn}`（请插值其字段）"
                    ))
                }
                CType::Enum(sn) => {
                    return Err(format!(
                        "C 后端插值不支持直接打印枚举 `{sn}`（请 match 后插值）"
                    ))
                }
                CType::VecI64 | CType::VecStr => {
                    return Err(
                        "C 后端插值暂不支持直接打印 Vec（请插值其元素）".to_string()
                    )
                }
                CType::ArrayI64(_) => {
                    return Err(
                        "C 后端插值暂不支持直接打印数组（请插值其元素）".to_string()
                    )
                }
                CType::OptionI64 | CType::OptionStr => {
                    return Err(
                        "C 后端插值暂不支持直接打印 Option（请 unwrap_or 或 match）"
                            .to_string(),
                    )
                }
                CType::ResultI64Str => {
                    return Err(
                        "C 后端插值暂不支持直接打印 Result（请 is_ok/unwrap_or 或 match）"
                            .to_string(),
                    )
                }
                CType::MapStrI64 => {
                    return Err("C 后端插值暂不支持直接打印 Map".to_string())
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
        Expr::Float(s) => Ok(if s.contains('.') || s.contains('e') || s.contains('E') {
            s.clone()
        } else {
            format!("{s}.0")
        }),
        Expr::Bool(b) => Ok(if *b { "1".to_string() } else { "0".to_string() }),
        Expr::Char(c) => Ok((*c as u32).to_string()),
        Expr::Str(lit) => Ok(format!("\"{}\"", c_escape(lit))),
        Expr::Path(name) => {
            if g.locals.contains_key(name) {
                Ok(name.clone())
            } else if name == "None" {
                Ok(match g.expected {
                    Some(CType::OptionStr) => "linx_none_str()",
                    _ => "linx_none_i64()",
                }
                .to_string())
            } else if let Some((ename, _idx, vname, kind)) = resolve_variant(g, name) {
                match kind {
                    VariantKind::Unit => Ok(format!(
                        "(({ename}){{ .tag = {ename}_{vname} }})"
                    )),
                    _ => Err(format!(
                        "C 后端枚举变体 `{name}` 需要载荷，请用构造语法调用"
                    )),
                }
            } else {
                Err(format!("未定义变量 `{name}`（C 后端仅支持局部变量）"))
            }
        }
        Expr::Unary { op, expr } => {
            let v = gen_expr(g, expr)?;
            let cop = match op.as_str() {
                "-" => "-",
                "!" => "!",
                "+" => "+",
                _ => return Err(format!("C 后端不支持一元运算 `{op}`")),
            };
            Ok(format!("{cop}({v})"))
        }
        Expr::Binary { op, lhs, rhs } => {
            let lt = expr_ctype(g, lhs);
            let rt = expr_ctype(g, rhs);
            if op == "+" && (lt == Some(CType::Str) || rt == Some(CType::Str)) {
                let a = gen_expr(g, lhs)?;
                let b = gen_expr(g, rhs)?;
                return Ok(format!("linx_concat({a}, {b})"));
            }
            if (op == "==" || op == "!=") && lt == Some(CType::Str) && rt == Some(CType::Str) {
                let a = gen_expr(g, lhs)?;
                let b = gen_expr(g, rhs)?;
                return Ok(format!(
                    "(strcmp({a}, {b}) {} 0)",
                    if op == "==" { "==" } else { "!=" }
                ));
            }
            let a = gen_expr(g, lhs)?;
            let b = gen_expr(g, rhs)?;
            if op == "%" && (lt == Some(CType::Float) || rt == Some(CType::Float)) {
                return Ok(format!("linx_fmod(({a}), ({b}))"));
            }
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
        Expr::Cast { expr, ty } => {
            let target = resolve_type(ty, &g.structs, &g.enums)?;
            let v = gen_expr(g, expr)?;
            match target {
                CType::Int => Ok(format!("((int64_t)({v}))")),
                CType::Float => Ok(format!("((double)({v}))")),
                other => Err(format!("C 后端不支持转换为 {}", c_type(&other))),
            }
        }
        Expr::Field { recv, name } => {
            let t = expr_ctype(g, recv)
                .ok_or_else(|| format!("无法推断字段访问 `.{name}` 的接收者类型"))?;
            match t {
                CType::Struct(s) => {
                    let info = g
                        .structs
                        .get(&s)
                        .ok_or_else(|| format!("未知结构体 `{s}`"))?;
                    if info.field(name).is_none() {
                        return Err(format!("结构体 `{s}` 没有字段 `{name}`"));
                    }
                    let base = gen_expr(g, recv)?;
                    Ok(format!("(({base}).{name})"))
                }
                other => Err(format!(
                    "字段访问 `.{name}` 的接收者不是结构体（{}）",
                    c_type(&other)
                )),
            }
        }
        Expr::StructLit { path, fields } => {
            if let Some((ename, _idx, vname, kind)) = resolve_variant(g, path) {
                match kind {
                    VariantKind::Struct(fs) => {
                        let mut init = Vec::new();
                        for (fname, opt) in fields {
                            let Some((_, ft)) = fs.iter().find(|(n, _)| n == fname) else {
                                return Err(format!(
                                    "C 后端枚举 `{ename}` 变体 `{vname}` 没有字段 `{fname}`"
                                ));
                            };
                            let val = match opt {
                                Some(e) => gen_expr(g, e)?,
                                None => {
                                    if !g.locals.contains_key(fname) {
                                        return Err(format!(
                                            "枚举变体字面量简写 `{fname}` 需要同名局部变量"
                                        ));
                                    }
                                    fname.clone()
                                }
                            };
                            let _ = ft;
                            init.push(format!(".{fname} = {val}"));
                        }
                        return Ok(format!(
                            "(({ename}){{ .tag = {ename}_{vname}, .u = {{ .{vname} = {{ {} }} }} }})",
                            init.join(", ")
                        ));
                    }
                    VariantKind::Unit => {
                        if !fields.is_empty() {
                            return Err(format!(
                                "C 后端枚举变体 `{path}` 无字段，但字面量给了 {} 个字段",
                                fields.len()
                            ));
                        }
                        return Ok(format!(
                            "(({ename}){{ .tag = {ename}_{vname} }})"
                        ));
                    }
                    VariantKind::Tuple(_) => {
                        return Err(format!(
                            "C 后端枚举变体 `{path}` 是元组变体，请用圆括号构造"
                        ))
                    }
                }
            }
            let Some(info) = g.structs.get(path).cloned() else {
                return Err(format!("C 后端结构体字面量引用了未知结构体 `{path}`"));
            };
            if fields.is_empty() {
                return Ok(format!("({path}){{0}}"));
            }
            let mut parts = Vec::new();
            for (fname, opt) in fields {
                if info.field(fname).is_none() {
                    return Err(format!("结构体 `{path}` 没有字段 `{fname}`"));
                }
                let val = match opt {
                    Some(e) => gen_expr(g, e)?,
                    None => {
                        if !g.locals.contains_key(fname) {
                            return Err(format!(
                                "结构体字面量简写 `{fname}` 需要同名局部变量"
                            ));
                        }
                        fname.clone()
                    }
                };
                parts.push(format!(".{fname} = {val}"));
            }
            Ok(format!("({path}){{ {} }}", parts.join(", ")))
        }
        Expr::Call { callee, args } => {
            let Expr::Path(name) = callee.as_ref() else {
                return Err("C 后端仅支持直接函数调用".to_string());
            };
            if name == "Some" {
                if args.len() != 1 {
                    return Err("Some 需要 1 个参数".to_string());
                }
                let is_str = g.expected == Some(CType::OptionStr);
                let prev = g.expected.take();
                let v = gen_expr(g, &args[0]);
                g.expected = prev;
                let v = v?;
                return Ok(format!(
                    "{}({v})",
                    if is_str { "linx_some_str" } else { "linx_some_i64" }
                ));
            }
            if name == "Ok" || name == "Err" {
                if args.len() != 1 {
                    return Err(format!("{name} 需要 1 个参数"));
                }
                let prev = g.expected.replace(
                    if name == "Ok" { CType::Int } else { CType::Str },
                );
                let v = gen_expr(g, &args[0]);
                g.expected = prev;
                let v = v?;
                return Ok(format!(
                    "{}({v})",
                    if name == "Ok" {
                        "linx_ok_i64_str"
                    } else {
                        "linx_err_i64_str"
                    }
                ));
            }
            if name == "Map::new" {
                if !args.is_empty() {
                    return Err("Map::new 不接受参数".to_string());
                }
                return Ok("linx_map_new()".to_string());
            }
            if name == "Vec::new" {
                if !args.is_empty() {
                    return Err("Vec::new 不接受参数".to_string());
                }
                return Ok(match g.expected {
                    Some(CType::VecStr) => "linx_vec_new_str()",
                    _ => "linx_vec_new()",
                }
                .to_string());
            }
            if name == "Vec::with_capacity" {
                if args.len() != 1 {
                    return Err("Vec::with_capacity 需要 1 个参数".to_string());
                }
                let _ = gen_expr(g, &args[0])?;
                return Ok(match g.expected {
                    Some(CType::VecStr) => "linx_vec_new_str()",
                    _ => "linx_vec_new()",
                }
                .to_string());
            }
            if let Some((ename, _idx, vname, kind)) = resolve_variant(g, name) {
                let mut parts = Vec::new();
                for a in args {
                    parts.push(gen_expr(g, a)?);
                }
                let mut init = vec![format!(".tag = {ename}_{vname}")];
                match kind {
                    VariantKind::Unit => {
                        if !args.is_empty() {
                            return Err(format!(
                                "C 后端枚举变体 `{name}` 无载荷，但给了 {} 个参数",
                                args.len()
                            ));
                        }
                    }
                    VariantKind::Tuple(ts) => {
                        if args.len() != ts.len() {
                            return Err(format!(
                                "C 后端枚举变体 `{name}` 参数个数不匹配（期望 {}，得到 {}）",
                                ts.len(),
                                args.len()
                            ));
                        }
                        if !ts.is_empty() {
                            let fs: Vec<String> = parts
                                .iter()
                                .enumerate()
                                .map(|(i, p)| format!(".f{i} = {p}"))
                                .collect();
                            init.push(format!(
                                ".u = {{ .{vname} = {{ {} }} }}",
                                fs.join(", ")
                            ));
                        }
                    }
                    VariantKind::Struct(fs) => {
                        if args.len() != fs.len() {
                            return Err(format!(
                                "C 后端枚举变体 `{name}` 参数个数不匹配（期望 {}，得到 {}）",
                                fs.len(),
                                args.len()
                            ));
                        }
                        let vals: Vec<String> = fs
                            .iter()
                            .zip(parts.iter())
                            .map(|((fname, _), p)| format!(".{fname} = {p}"))
                            .collect();
                        if !vals.is_empty() {
                            init.push(format!(
                                ".u = {{ .{vname} = {{ {} }} }}",
                                vals.join(", ")
                            ));
                        }
                    }
                }
                return Ok(format!("(({ename}){{ {} }})", init.join(", ")));
            }
            if matches!(name.as_str(), "abs" | "sqrt" | "floor" | "ceil" | "round" | "trunc" | "min" | "max") {
                if (name == "min" || name == "max") && args.len() != 2 {
                    return Err(format!("{name} 需要 2 个参数"));
                }
                if name != "min" && name != "max" && args.len() != 1 {
                    return Err(format!("{name} 需要 1 个参数"));
                }
                let a = gen_expr(g, &args[0])?;
                if name == "min" || name == "max" {
                    let b = gen_expr(g, &args[1])?;
                    let lt = expr_ctype(g, &args[0]);
                    let rt = expr_ctype(g, &args[1]);
                    if lt == Some(CType::Float) || rt == Some(CType::Float) {
                        return Ok(format!(
                            "{}((double)({a}), (double)({b}))",
                            if name == "min" { "fmin" } else { "fmax" }
                        ));
                    }
                    return Ok(format!(
                        "{}({a}, {b})",
                        if name == "min" { "linx_imin" } else { "linx_imax" }
                    ));
                }
                if name == "abs" {
                    return Ok(if expr_ctype(g, &args[0]) == Some(CType::Float) {
                        format!("fabs({a})")
                    } else {
                        format!("linx_iabs({a})")
                    });
                }
                let cname = match name.as_str() {
                    "sqrt" => "sqrt",
                    "floor" => "floor",
                    "ceil" => "ceil",
                    "round" => "round",
                    _ => "trunc",
                };
                return Ok(format!("{cname}((double)({a}))"));
            }
            if !g.fns.contains_key(name) {
                return Err(format!("C 后端不支持调用 `{name}`（仅用户函数）"));
            }
            let ptypes = g.fn_params.get(name).cloned().unwrap_or_default();
            let mut parts = Vec::new();
            for (i, a) in args.iter().enumerate() {
                let prev = g.expected.clone();
                if let Some(t) = ptypes.get(i) {
                    g.expected = Some(t.clone());
                }
                let res = gen_expr(g, a);
                g.expected = prev;
                parts.push(res?);
            }
            Ok(format!("{name}({})", parts.join(", ")))
        }
        Expr::MethodCall { recv, name, args } if expr_ctype(g, recv) == Some(CType::Float) => {
            let v = gen_expr(g, recv)?;
            let mut arg0 = || -> Result<String, String> {
                match args.first() {
                    Some(a) => gen_expr(g, a),
                    None => Err(format!("`{name}` 需要 1 个参数")),
                }
            };
            match name.as_str() {
                "abs" => Ok(format!("fabs({v})")),
                "sqrt" => Ok(format!("sqrt({v})")),
                "floor" => Ok(format!("floor({v})")),
                "ceil" => Ok(format!("ceil({v})")),
                "round" => Ok(format!("round({v})")),
                "trunc" => Ok(format!("trunc({v})")),
                "fract" => Ok(format!("(({v}) - trunc({v}))")),
                "signum" => Ok(format!("linx_signum({v})")),
                "sin" => Ok(format!("sin({v})")),
                "cos" => Ok(format!("cos({v})")),
                "tan" => Ok(format!("tan({v})")),
                "asin" => Ok(format!("asin({v})")),
                "acos" => Ok(format!("acos({v})")),
                "atan" => Ok(format!("atan({v})")),
                "exp" => Ok(format!("exp({v})")),
                "ln" => Ok(format!("log({v})")),
                "log2" => Ok(format!("log2({v})")),
                "log10" => Ok(format!("log10({v})")),
                "pow" => Ok(format!("pow(({v}), (double)({}))", arg0()?)),
                "min" => Ok(format!("fmin(({v}), (double)({}))", arg0()?)),
                "max" => Ok(format!("fmax(({v}), (double)({}))", arg0()?)),
                "atan2" => Ok(format!("atan2(({v}), (double)({}))", arg0()?)),
                "hypot" => Ok(format!("hypot(({v}), (double)({}))", arg0()?)),
                "is_nan" => Ok(format!("isnan({v})")),
                "is_infinite" => Ok(format!("isinf({v})")),
                "is_finite" => Ok(format!("isfinite({v})")),
                "to_string" => Ok(format!("linx_f64_to_string({v})")),
                other => Err(format!("C 后端不支持浮点方法 `{other}`")),
            }
        }
        Expr::MethodCall { recv, name, args } if name == "len" && args.is_empty() => {
            match expr_ctype(g, recv) {
                Some(CType::Str) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("((int64_t)strlen({v}))"))
                }
                Some(CType::VecI64) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_len(&({v}))"))
                }
                Some(CType::VecStr) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_len_str(&({v}))"))
                }
                Some(CType::MapStrI64) => {
                    let m = gen_expr(g, recv)?;
                    Ok(format!("linx_map_len(&({m}))"))
                }
                Some(CType::ArrayI64(n)) => Ok(format!("((int64_t){n})")),
                _ => Err("C 后端 .len() 目前支持字符串、Vec<i64>/Vec<string> 与 [i64; N]".to_string()),
            }
        }
        Expr::MethodCall { recv, name, args } if name == "is_empty" && args.is_empty() => {
            match expr_ctype(g, recv) {
                Some(CType::VecI64) => {
                    let v = gen_expr(g, recv)?;
                    return Ok(format!("linx_vec_is_empty(&({v}))"));
                }
                Some(CType::VecStr) => {
                    let v = gen_expr(g, recv)?;
                    return Ok(format!("linx_vec_is_empty_str(&({v}))"));
                }
                Some(CType::MapStrI64) => {
                    let m = gen_expr(g, recv)?;
                    return Ok(format!("linx_map_is_empty(&({m}))"));
                }
                _ => Err("C 后端 .is_empty() 仅支持 Vec<i64>/Vec<string>".to_string()),
            }
        }
        Expr::MethodCall { recv, name, args } if name == "push" && args.len() == 1 => {
            match expr_ctype(g, recv) {
                Some(CType::VecI64) => {
                    let v = gen_expr(g, recv)?;
                    let x = gen_expr(g, &args[0])?;
                    Ok(format!("linx_vec_push(&({v}), {x})"))
                }
                Some(CType::VecStr) => {
                    let v = gen_expr(g, recv)?;
                    let prev = g.expected.replace(CType::Str);
                    let x = gen_expr(g, &args[0]);
                    g.expected = prev;
                    Ok(format!("linx_vec_push_str(&({v}), {} )", x?))
                }
                _ => Err("C 后端 .push() 仅支持 Vec<i64>/Vec<string>".to_string()),
            }
        }
        Expr::MethodCall { recv, name, args } if name == "contains" && args.len() == 1 => {
            match expr_ctype(g, recv) {
                Some(CType::VecI64) => {
                    let v = gen_expr(g, recv)?;
                    let x = gen_expr(g, &args[0])?;
                    Ok(format!("linx_vec_contains(&({v}), {x})"))
                }
                Some(CType::VecStr) => {
                    let v = gen_expr(g, recv)?;
                    let x = gen_expr(g, &args[0])?;
                    Ok(format!("linx_vec_contains_str(&({v}), {x})"))
                }
                Some(CType::MapStrI64) => {
                    let m = gen_expr(g, recv)?;
                    let k = gen_expr(g, &args[0])?;
                    Ok(format!("linx_map_contains(&({m}), {k})"))
                }
                _ => Err("C 后端 .contains() 仅支持 Vec<i64>/Vec<string>".to_string()),
            }
        }
        Expr::MethodCall { recv, name, args } if name == "sort" && args.is_empty() => {
            if expr_ctype(g, recv) != Some(CType::VecI64) {
                return Err("C 后端 .sort() 仅支持 Vec<i64>".to_string());
            }
            let v = gen_expr(g, recv)?;
            Ok(format!("linx_vec_sort(&({v}))"))
        }
        Expr::MethodCall { recv, name, args } if name == "clear" && args.is_empty() => {
            match expr_ctype(g, recv) {
                Some(CType::VecI64) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_clear(&({v}))"))
                }
                Some(CType::VecStr) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_clear_str(&({v}))"))
                }
                _ => Err("C 后端 .clear() 仅支持 Vec<i64>/Vec<string>".to_string()),
            }
        }
        Expr::MethodCall { recv, name, args } if name == "insert" && args.len() == 2 => {
            if expr_ctype(g, recv) != Some(CType::MapStrI64) {
                return Err("C 后端 .insert() 仅支持 Map<string, i64>".to_string());
            }
            let m = gen_expr(g, recv)?;
            let prev = g.expected.replace(CType::Str);
            let k = gen_expr(g, &args[0]);
            g.expected = prev;
            let k = k?;
            let v = gen_expr(g, &args[1])?;
            Ok(format!("linx_map_insert(&({m}), {k}, {v})"))
        }
        Expr::MethodCall { recv, name, args } if name == "get" && args.len() == 1 => {
            if expr_ctype(g, recv) == Some(CType::MapStrI64) {
                let m = gen_expr(g, recv)?;
                let k = gen_expr(g, &args[0])?;
                return Ok(format!("linx_map_get(&({m}), {k})"));
            }
            if expr_ctype(g, recv) != Some(CType::VecI64) && expr_ctype(g, recv) != Some(CType::VecStr) {
                return Err("C 后端 .get() 仅支持 Vec / Map".to_string());
            }
            let v = gen_expr(g, recv)?;
            let i = gen_expr(g, &args[0])?;
            let helper = if expr_ctype(g, recv) == Some(CType::VecStr) {
                "linx_vec_get_opt_str"
            } else {
                "linx_vec_get_opt"
            };
            Ok(format!("{helper}(&({v}), (int64_t)({i}))"))
        }
        Expr::MethodCall { recv, name, args } if name == "remove" && args.len() == 1 => {
            if expr_ctype(g, recv) != Some(CType::MapStrI64) {
                return Err("C 后端 .remove() 仅支持 Map<string, i64>".to_string());
            }
            let m = gen_expr(g, recv)?;
            let k = gen_expr(g, &args[0])?;
            Ok(format!("linx_map_remove(&({m}), {k})"))
        }
        Expr::MethodCall { recv, name, args } if name == "pop" && args.is_empty() => {
            match expr_ctype(g, recv) {
                Some(CType::VecI64) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_pop(&({v}))"))
                }
                Some(CType::VecStr) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_pop_str(&({v}))"))
                }
                _ => Err("C 后端 .pop() 仅支持 Vec<i64>/Vec<string>".to_string()),
            }
        }
        Expr::MethodCall { recv, name, args } if name == "first" && args.is_empty() => {
            match expr_ctype(g, recv) {
                Some(CType::VecI64) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_first(&({v}))"))
                }
                Some(CType::VecStr) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_first_str(&({v}))"))
                }
                _ => Err("C 后端 .first() 仅支持 Vec<i64>/Vec<string>".to_string()),
            }
        }
        Expr::MethodCall { recv, name, args } if name == "unwrap_or" && args.len() == 1 => {
            match expr_ctype(g, recv) {
                Some(CType::OptionI64) => {
                    let v = gen_expr(g, recv)?;
                    let d = gen_expr(g, &args[0])?;
                    Ok(format!("linx_option_unwrap_or({v}, {d})"))
                }
                Some(CType::OptionStr) => {
                    let v = gen_expr(g, recv)?;
                    let prev = g.expected.replace(CType::Str);
                    let d = gen_expr(g, &args[0]);
                    g.expected = prev;
                    Ok(format!("linx_option_unwrap_or_str({v}, {} )", d?))
                }
                Some(CType::ResultI64Str) => {
                    let v = gen_expr(g, recv)?;
                    let d = gen_expr(g, &args[0])?;
                    Ok(format!("linx_result_unwrap_or({v}, {d})"))
                }
                _ => Err("C 后端 .unwrap_or() 仅支持 Option<i64>/Option<string>/Result<i64, string>".to_string()),
            }
        }
        Expr::MethodCall { recv, name, args }
            if (name == "is_some" || name == "is_none") && args.is_empty() =>
        {
            let helper = match (expr_ctype(g, recv), name.as_str()) {
                (Some(CType::OptionI64), "is_some") => "linx_option_is_some",
                (Some(CType::OptionI64), "is_none") => "linx_option_is_none",
                (Some(CType::OptionStr), "is_some") => "linx_option_is_some_str",
                (Some(CType::OptionStr), "is_none") => "linx_option_is_none_str",
                _ => return Err(format!("C 后端 .{name}() 仅支持 Option<i64>/Option<string>")),
            };
            let v = gen_expr(g, recv)?;
            Ok(format!("{helper}({v})"))
        }
        Expr::MethodCall { recv, name, args }
            if (name == "is_ok" || name == "is_err") && args.is_empty() =>
        {
            if expr_ctype(g, recv) != Some(CType::ResultI64Str) {
                return Err(format!("C 后端 .{name}() 仅支持 Result<i64, string>"));
            }
            let v = gen_expr(g, recv)?;
            let helper = if name == "is_ok" {
                "linx_result_is_ok"
            } else {
                "linx_result_is_err"
            };
            Ok(format!("{helper}({v})"))
        }
        Expr::Index { recv, index } => {
            let idx = gen_expr(g, index)?;
            match expr_ctype(g, recv) {
                Some(CType::VecI64) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_get(&({v}), (int64_t)({idx}))"))
                }
                Some(CType::VecStr) => {
                    let v = gen_expr(g, recv)?;
                    Ok(format!("linx_vec_get_str(&({v}), (int64_t)({idx}))"))
                }
                Some(CType::ArrayI64(_)) => {
                    let base = gen_expr(g, recv)?;
                    Ok(format!("(({base})[(int64_t)({idx})])"))
                }
                other => Err(format!(
                    "C 后端下标仅支持 Vec<i64>/Vec<string> / [i64; N]，得到 {:?}",
                    other
                )),
            }
        }
        Expr::Array(_) | Expr::ArrayRepeat { .. } => Err(
            "C 后端数组字面量仅支持在 let/var 初始化位置（不支持作为表达式传递）"
                .to_string(),
        ),
        Expr::If { .. } => {
            return Err("C 后端暂不支持 if 表达式（可用 while/条件运算替代）".to_string());
        }
        Expr::Match { .. } => {
            return Err(
                "C 后端 match 表达式仅支持在 let/var/赋值/return/尾表达式/语句位置"
                    .to_string(),
            );
        }
        Expr::Block(b) => {
            let mut tmp = String::new();
            let mut local_g = Gen {
                gc_enabled: g.gc_enabled,
                expected: g.expected.clone(),
                ret: g.ret.clone(),
                fn_params: g.fn_params.clone(),
                fns: g.fns.clone(),
                structs: g.structs.clone(),
                enums: g.enums.clone(),
                locals: g.locals.clone(),
                next_temp: g.next_temp,
            };
            gen_block(&mut local_g, b, 0, &mut tmp, &Some(CType::Int))?;
            Err(format!("C 后端暂不支持块表达式：{tmp}"))
        }
        other => Err(format!("C 后端暂不支持的表达式：{other:?}")),
    }
}
