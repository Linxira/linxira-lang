//! `base` 子集的最小静态类型检查器（v0 原型）
//!
//! 目标：在不引入借用检查、区域或验证器的前提下，先把「明显的类型错误」
//! 在运行前报出来：绑定/赋值类型、函数调用参数与返回值、条件必须为 bool、
//! 字段/方法/变体是否存在、`let` 不可变绑定被赋值、`?` 的使用位置等。
//!
//! 宽松原则：外部模块调用、未知内建、规格表达式（`requires`/`ensures`/`invariant`/
//! `spec fn`/`lemma`）一律用 [`Ty::Any`] 吸收，避免原型阶段误报。

use std::collections::{HashMap, HashSet};

use linx_syntax::ast::*;

use crate::ty::{subst, Infer, Ty};

#[derive(Debug, Clone, PartialEq)]
pub struct TypeDiag {
    pub code: &'static str,
    /// 出错的条目，如 `fn main`、`impl Buffer::push`、`const MAX_ITEMS`。
    pub context: String,
    /// 语句行号（1 起算；0 表示未能定位）。
    pub line: u32,
    pub message: String,
}

#[derive(Clone)]
struct AliasInfo {
    generics: Vec<String>,
    ast: Type,
}

#[derive(Clone)]
struct StructInfo {
    generics: Vec<String>,
    fields: Vec<(String, Ty)>,
}

#[derive(Clone)]
enum VariantKind {
    Unit,
    Tuple(Vec<Ty>),
    Struct(Vec<(String, Ty)>),
}

#[derive(Clone)]
struct EnumInfo {
    generics: Vec<String>,
    variants: Vec<(String, VariantKind)>,
}

#[derive(Clone)]
struct FnInfo {
    generics: Vec<String>,
    params: Vec<Ty>,
    ret: Ty,
}

#[derive(Clone)]
struct MethodInfo {
    generics: Vec<String>,
    params: Vec<Ty>,
    ret: Ty,
    self_ty: Ty,
    /// 是否有 `self` 接收者；没有则是关联函数（如 `Point::new`）。
    has_receiver: bool,
}

/// 一个依赖模块对外可见的签名集合（仅 `pub` 条目）。
#[derive(Clone, Default)]
struct DepExports {
    fns: HashMap<String, FnInfo>,
    consts: HashMap<String, Ty>,
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
}

#[derive(Clone)]
struct Local {
    ty: Ty,
    mutable: bool,
}

struct FnCtx {
    label: String,
    ret: Ty,
    generics: Vec<String>,
}

#[derive(Default)]
struct Env {
    scopes: Vec<HashMap<String, Local>>,
}

impl Env {
    fn new() -> Self {
        Env {
            scopes: vec![HashMap::new()],
        }
    }
    fn push(&mut self) {
        self.scopes.push(HashMap::new());
    }
    fn pop(&mut self) {
        self.scopes.pop();
    }
    fn insert(&mut self, name: String, local: Local) {
        if let Some(s) = self.scopes.last_mut() {
            s.insert(name, local);
        }
    }
    fn get(&self, name: &str) -> Option<&Local> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }
}

/// 对单个模块做类型检查（不解析导入，外部调用按 `Any` 宽松处理）。
pub fn check_module(module: &Module) -> Vec<TypeDiag> {
    check_module_with_deps(module, &[])
}

/// 对单个模块做类型检查，并利用已解析的直接依赖模块导出签名检查跨模块调用。
pub fn check_module_with_deps(module: &Module, deps: &[crate::deps::DepModule]) -> Vec<TypeDiag> {
    let mut c = Checker::new(module);
    c.collect();
    attach_deps(&mut c, deps);
    c.check_items();
    c.diags
}

fn attach_deps(c: &mut Checker, deps: &[crate::deps::DepModule]) {
    for dep in deps {
        let ex = collect_dep_exports(dep);
        for (name, si) in &ex.structs {
            c.structs.entry(name.clone()).or_insert_with(|| si.clone());
        }
        for (name, ei) in &ex.enums {
            c.enums.entry(name.clone()).or_insert_with(|| ei.clone());
        }
        c.deps.insert(dep.name.clone(), ex);
    }
}

/// 推断未标注类型的 `let`/`var` 简单绑定（供 LSP inlay hints）：`(行号 1 起算, 变量名, 类型显示)`。
///
/// 跳过 `Any`/推断变量/`()` 与模式绑定；整数/浮点显示为 `i64`/`f64`。
pub fn infer_binding_hints_with_deps(
    module: &Module,
    deps: &[crate::deps::DepModule],
) -> Vec<(u32, String, String)> {
    let mut c = Checker::new(module);
    c.collect();
    attach_deps(&mut c, deps);
    c.check_items();
    let hints = std::mem::take(&mut c.hints);
    hints
        .into_iter()
        .filter_map(|(line, name, ty)| {
            let t = c.infer.resolve(&ty);
            match t {
                Ty::Any | Ty::Var(_) | Ty::Unit => None,
                Ty::Int => Some((line, name, "i64".to_string())),
                Ty::Float => Some((line, name, "f64".to_string())),
                other => Some((line, name, other.to_string())),
            }
        })
        .collect()
}

/// 单模块版本的 [`infer_binding_hints_with_deps`]。
pub fn infer_binding_hints(module: &Module) -> Vec<(u32, String, String)> {
    infer_binding_hints_with_deps(module, &[])
}

/// 从依赖模块收集 `pub` 导出：函数、常量/静态量、结构体、枚举，并把其中引用的
/// 依赖模块自身类型名限定为 `mod::Type`，避免与其他模块同名类型冲突。
fn collect_dep_exports(dep: &crate::deps::DepModule) -> DepExports {
    let mut dc = Checker::new(&dep.module);
    dc.collect();
    let mut ex = DepExports::default();
    let mut type_names: HashSet<String> = HashSet::new();
    for item in &dep.module.items {
        match &item.kind {
            ItemKind::Struct(s) => {
                type_names.insert(s.name.clone());
            }
            ItemKind::Enum(e) => {
                type_names.insert(e.name.clone());
            }
            _ => {}
        }
    }
    for item in &dep.module.items {
        if !item.is_pub {
            continue;
        }
        match &item.kind {
            ItemKind::Fn(f) => {
                if let Some(info) = dc.fns.get(&f.name).cloned() {
                    ex.fns.insert(f.name.clone(), info);
                }
            }
            ItemKind::Const(c) | ItemKind::Static(c) => {
                if let Some(t) = dc.consts.get(&c.name).cloned() {
                    ex.consts.insert(c.name.clone(), t);
                }
            }
            ItemKind::Struct(s) => {
                if let Some(si) = dc.structs.get(&s.name).cloned() {
                    let si = StructInfo {
                        generics: si.generics,
                        fields: si
                            .fields
                            .iter()
                            .map(|(n, t)| (n.clone(), qualify_dep_ty(t, &dep.name, &type_names)))
                            .collect(),
                    };
                    ex.structs.insert(format!("{}::{}", dep.name, s.name), si);
                }
            }
            ItemKind::Enum(e) => {
                if let Some(ei) = dc.enums.get(&e.name).cloned() {
                    let variants = ei
                        .variants
                        .iter()
                        .map(|(vn, kind)| {
                            let kind = match kind {
                                VariantKind::Unit => VariantKind::Unit,
                                VariantKind::Tuple(ts) => VariantKind::Tuple(
                                    ts.iter()
                                        .map(|t| qualify_dep_ty(t, &dep.name, &type_names))
                                        .collect(),
                                ),
                                VariantKind::Struct(fs) => VariantKind::Struct(
                                    fs.iter()
                                        .map(|(n, t)| {
                                            (n.clone(), qualify_dep_ty(t, &dep.name, &type_names))
                                        })
                                        .collect(),
                                ),
                            };
                            (vn.clone(), kind)
                        })
                        .collect();
                    ex.enums.insert(
                        format!("{}::{}", dep.name, e.name),
                        EnumInfo {
                            generics: ei.generics,
                            variants,
                        },
                    );
                }
            }
            _ => {}
        }
    }
    for info in ex.fns.values_mut() {
        for p in &mut info.params {
            *p = qualify_dep_ty(p, &dep.name, &type_names);
        }
        info.ret = qualify_dep_ty(&info.ret, &dep.name, &type_names);
    }
    for t in ex.consts.values_mut() {
        *t = qualify_dep_ty(t, &dep.name, &type_names);
    }
    ex
}

fn qualify_dep_ty(t: &Ty, dep_name: &str, type_names: &HashSet<String>) -> Ty {
    match t {
        Ty::Named(n, args) => {
            let name = if type_names.contains(n) {
                format!("{dep_name}::{n}")
            } else {
                n.clone()
            };
            Ty::Named(
                name,
                args.iter()
                    .map(|a| qualify_dep_ty(a, dep_name, type_names))
                    .collect(),
            )
        }
        Ty::Param(_) | Ty::Any | Ty::Var(_) | Ty::Unit | Ty::Never | Ty::Bool | Ty::Char
        | Ty::Str | Ty::Int | Ty::Float => t.clone(),
        Ty::Tuple(ts) => Ty::Tuple(
            ts.iter()
                .map(|x| qualify_dep_ty(x, dep_name, type_names))
                .collect(),
        ),
        Ty::Array(x) => Ty::Array(Box::new(qualify_dep_ty(x, dep_name, type_names))),
        Ty::Slice(x) => Ty::Slice(Box::new(qualify_dep_ty(x, dep_name, type_names))),
        Ty::Ref { mutable, inner } => Ty::Ref {
            mutable: *mutable,
            inner: Box::new(qualify_dep_ty(inner, dep_name, type_names)),
        },
        Ty::Ptr { mutable, inner } => Ty::Ptr {
            mutable: *mutable,
            inner: Box::new(qualify_dep_ty(inner, dep_name, type_names)),
        },
        Ty::Fn { params, ret } => Ty::Fn {
            params: params
                .iter()
                .map(|p| qualify_dep_ty(p, dep_name, type_names))
                .collect(),
            ret: Box::new(qualify_dep_ty(ret, dep_name, type_names)),
        },
    }
}

pub struct Checker {
    module: Module,
    aliases: HashMap<String, AliasInfo>,
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    fns: HashMap<String, FnInfo>,
    methods: HashMap<String, HashMap<String, MethodInfo>>,
    consts: HashMap<String, Ty>,
    deps: HashMap<String, DepExports>,
    infer: Infer,
    diags: Vec<TypeDiag>,
    cur: Option<FnCtx>,
    cur_line: u32,
    /// 未标注类型的简单绑定推断结果 `(行号 1 起算, 名字, 类型)`。
    hints: Vec<(u32, String, Ty)>,
}

impl Checker {
    fn new(module: &Module) -> Self {
        Checker {
            module: module.clone(),
            aliases: HashMap::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            fns: HashMap::new(),
            methods: HashMap::new(),
            consts: HashMap::new(),
            deps: HashMap::new(),
            infer: Infer::new(),
            diags: Vec::new(),
            cur: None,
            cur_line: 0,
            hints: Vec::new(),
        }
    }

    // ------------------------------ 类型转换 ------------------------------

    fn ty_from_ast(&self, t: &Type, generics: &[String]) -> Ty {
        self.ty_from_ast_depth(t, generics, 0)
    }

    fn ty_from_ast_depth(&self, t: &Type, generics: &[String], depth: u32) -> Ty {
        if depth > 32 {
            return Ty::Any;
        }
        match t {
            Type::Ref { mutable, inner, .. } => Ty::Ref {
                mutable: *mutable,
                inner: Box::new(self.ty_from_ast_depth(inner, generics, depth + 1)),
            },
            Type::Ptr { mutable, inner } => Ty::Ptr {
                mutable: *mutable,
                inner: Box::new(self.ty_from_ast_depth(inner, generics, depth + 1)),
            },
            Type::Slice(inner) => {
                Ty::Slice(Box::new(self.ty_from_ast_depth(inner, generics, depth + 1)))
            }
            Type::Array(inner, _) => {
                Ty::Array(Box::new(self.ty_from_ast_depth(inner, generics, depth + 1)))
            }
            Type::Tuple(ts) => {
                if ts.is_empty() {
                    Ty::Unit
                } else {
                    Ty::Tuple(
                        ts.iter()
                            .map(|x| self.ty_from_ast_depth(x, generics, depth + 1))
                            .collect(),
                    )
                }
            }
            Type::Never => Ty::Never,
            Type::Fn { params, ret, .. } => Ty::Fn {
                params: params
                    .iter()
                    .map(|p| self.ty_from_ast_depth(p, generics, depth + 1))
                    .collect(),
                ret: Box::new(match ret {
                    Some(r) => self.ty_from_ast_depth(r, generics, depth + 1),
                    None => Ty::Unit,
                }),
            },
            Type::Named { path, args } => {
                let args_ty: Vec<Ty> = args
                    .iter()
                    .map(|a| self.ty_from_ast_depth(a, generics, depth + 1))
                    .collect();
                if generics.iter().any(|g| g == path) {
                    return Ty::Param(path.clone());
                }
                if let Some(alias) = self.aliases.get(path) {
                    let mut map = HashMap::new();
                    for (g, a) in alias.generics.iter().zip(args_ty.iter()) {
                        map.insert(g.clone(), a.clone());
                    }
                    let expanded = self.ty_from_ast_depth(&alias.ast, &alias.generics, depth + 1);
                    return subst(&expanded, &map);
                }
                match path.as_str() {
                    "bool" => Ty::Bool,
                    "char" => Ty::Char,
                    "string" | "String" | "str" => Ty::Str,
                    "f32" | "f64" => Ty::Float,
                    "()" => Ty::Unit,
                    other if Ty::is_int_name(other) => Ty::Int,
                    _ => Ty::Named(path.clone(), args_ty),
                }
            }
        }
    }

    fn current_generics(&self) -> Vec<String> {
        self.cur
            .as_ref()
            .map(|c| c.generics.clone())
            .unwrap_or_default()
    }

    // ------------------------------ 收集声明 ------------------------------

    fn collect(&mut self) {
        let items = self.module.items.clone();
        for item in &items {
            if let ItemKind::TypeAlias(a) = &item.kind {
                self.aliases.insert(
                    a.name.clone(),
                    AliasInfo {
                        generics: generic_names(&a.generics),
                        ast: a.ty.clone(),
                    },
                );
            }
        }
        for item in &items {
            match &item.kind {
                ItemKind::Struct(s) => {
                    let g = generic_names(&s.generics);
                    let fields: Vec<(String, Ty)> = s
                        .fields
                        .iter()
                        .map(|f| (f.name.clone(), self.ty_from_ast(&f.ty, &g)))
                        .collect();
                    self.structs.insert(
                        s.name.clone(),
                        StructInfo {
                            generics: g,
                            fields,
                        },
                    );
                }
                ItemKind::Enum(e) => {
                    let g = generic_names(&e.generics);
                    let variants: Vec<(String, VariantKind)> = e
                        .variants
                        .iter()
                        .map(|v| {
                            let kind = match &v.fields {
                                VariantFields::Unit => VariantKind::Unit,
                                VariantFields::Tuple(ts) => VariantKind::Tuple(
                                    ts.iter().map(|t| self.ty_from_ast(t, &g)).collect(),
                                ),
                                VariantFields::Struct(fs) => VariantKind::Struct(
                                    fs.iter()
                                        .map(|f| (f.name.clone(), self.ty_from_ast(&f.ty, &g)))
                                        .collect(),
                                ),
                            };
                            (v.name.clone(), kind)
                        })
                        .collect();
                    self.enums.insert(
                        e.name.clone(),
                        EnumInfo {
                            generics: g,
                            variants,
                        },
                    );
                }
                ItemKind::Const(c) | ItemKind::Static(c) => {
                    let t = self.ty_from_ast(&c.ty, &[]);
                    self.consts.insert(c.name.clone(), t);
                }
                ItemKind::Fn(f) => {
                    let g = generic_names(&f.generics);
                    let params: Vec<Ty> = f
                        .params
                        .iter()
                        .filter_map(|p| match &p.kind {
                            ParamKind::Normal { ty, .. } => Some(self.ty_from_ast(ty, &g)),
                            ParamKind::Receiver(_) => None,
                        })
                        .collect();
                    let ret = f
                        .ret
                        .as_ref()
                        .map(|t| self.ty_from_ast(t, &g))
                        .unwrap_or(Ty::Unit);
                    self.fns.insert(
                        f.name.clone(),
                        FnInfo {
                            generics: g,
                            params,
                            ret,
                        },
                    );
                }
                ItemKind::ExternBlock(b) => {
                    for e in &b.items {
                        let params: Vec<Ty> = e
                            .params
                            .iter()
                            .filter_map(|p| match &p.kind {
                                ParamKind::Normal { ty, .. } => Some(self.ty_from_ast(ty, &[])),
                                ParamKind::Receiver(_) => None,
                            })
                            .collect();
                        let ret = e
                            .ret
                            .as_ref()
                            .map(|t| self.ty_from_ast(t, &[]))
                            .unwrap_or(Ty::Unit);
                        self.fns.insert(
                            e.name.clone(),
                            FnInfo {
                                generics: Vec::new(),
                                params,
                                ret,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        // impl 方法
        for item in &items {
            if let ItemKind::Impl(im) = &item.kind {
                let impl_g = generic_names(&im.generics);
                let self_ty = self.ty_from_ast(&im.self_ty, &impl_g);
                let self_name = match &self_ty {
                    Ty::Named(n, _) => n.clone(),
                    _ => continue,
                };
                for m in &im.methods {
                    let mut g = impl_g.clone();
                    g.extend(generic_names(&m.f.generics));
                    let params: Vec<Ty> =
                        m.f.params
                            .iter()
                            .filter_map(|p| match &p.kind {
                                ParamKind::Normal { ty, .. } => Some(self.ty_from_ast(ty, &g)),
                                ParamKind::Receiver(_) => None,
                            })
                            .collect();
                    let ret =
                        m.f.ret
                            .as_ref()
                            .map(|t| self.ty_from_ast(t, &g))
                            .unwrap_or(Ty::Unit);
                    self.methods.entry(self_name.clone()).or_default().insert(
                        m.f.name.clone(),
                        MethodInfo {
                            generics: g,
                            params,
                            ret,
                            self_ty: self_ty.clone(),
                            has_receiver: m
                                .f
                                .params
                                .iter()
                                .any(|p| matches!(p.kind, ParamKind::Receiver(_))),
                        },
                    );
                }
            }
        }
    }

    // ------------------------------ 检查条目 ------------------------------

    fn check_items(&mut self) {
        let items = self.module.items.clone();
        for item in &items {
            match &item.kind {
                ItemKind::Fn(f) => {
                    let g = generic_names(&f.generics);
                    let ret = f
                        .ret
                        .as_ref()
                        .map(|t| self.ty_from_ast(t, &g))
                        .unwrap_or(Ty::Unit);
                    self.check_fn(f, g, ret, None, format!("fn {}", f.name));
                }
                ItemKind::Impl(im) => {
                    let impl_g = generic_names(&im.generics);
                    let self_ty = self.ty_from_ast(&im.self_ty, &impl_g);
                    let self_name = match &self_ty {
                        Ty::Named(n, _) => n.clone(),
                        _ => continue,
                    };
                    for m in &im.methods {
                        let mut g = impl_g.clone();
                        g.extend(generic_names(&m.f.generics));
                        let ret =
                            m.f.ret
                                .as_ref()
                                .map(|t| self.ty_from_ast(t, &g))
                                .unwrap_or(Ty::Unit);
                        self.check_fn(
                            &m.f,
                            g,
                            ret,
                            Some(self_ty.clone()),
                            format!("impl {self_name}::{}", m.f.name),
                        );
                    }
                }
                ItemKind::Const(c) | ItemKind::Static(c) => {
                    let declared = self.ty_from_ast(&c.ty, &[]);
                    self.cur = Some(FnCtx {
                        label: format!("const {}", c.name),
                        ret: declared.clone(),
                        generics: Vec::new(),
                    });
                    let mut env = Env::new();
                    let init = self.infer_expr(&c.value, &mut env);
                    self.expect(
                        &declared,
                        &init,
                        "E-CONST-TYPE",
                        &format!("常量 `{}` 的初始值", c.name),
                    );
                    self.cur = None;
                }
                // 规格函数与引理由验证器负责；本阶段不检查其内部
                ItemKind::SpecFn(_) | ItemKind::Lemma(_) => {}
                _ => {}
            }
        }
    }

    fn check_fn(
        &mut self,
        f: &FnItem,
        generics: Vec<String>,
        ret: Ty,
        self_ty: Option<Ty>,
        label: String,
    ) {
        let mut env = Env::new();
        for p in &f.params {
            match &p.kind {
                ParamKind::Receiver(recv) => {
                    let st = self_ty.clone().unwrap_or(Ty::Any);
                    env.insert(
                        "self".to_string(),
                        Local {
                            ty: st,
                            mutable: recv.contains("mut"),
                        },
                    );
                }
                ParamKind::Normal { name, ty } => {
                    let t = self.ty_from_ast(ty, &generics);
                    env.insert(
                        name.clone(),
                        Local {
                            ty: t,
                            mutable: false,
                        },
                    );
                }
            }
        }
        self.cur = Some(FnCtx {
            label,
            ret: ret.clone(),
            generics,
        });
        self.cur_line = f.line;
        let body_ty = self.check_block(&f.body, &mut env);
        if f.body.tail.is_some() {
            self.expect(&ret, &body_ty, "E-RETURN-TYPE", "函数体尾表达式");
        }
        self.cur = None;
    }

    // ------------------------------ 诊断辅助 ------------------------------

    fn diag(&mut self, code: &'static str, msg: impl Into<String>) {
        let context = self
            .cur
            .as_ref()
            .map(|c| c.label.clone())
            .unwrap_or_default();
        self.diags.push(TypeDiag {
            code,
            context,
            line: self.cur_line,
            message: msg.into(),
        });
    }

    fn expect(&mut self, expected: &Ty, found: &Ty, code: &'static str, what: &str) {
        let e = self.infer.resolve(expected);
        let f = self.infer.resolve(found);
        if let Err((l, r)) = self.infer.unify(&e, &f) {
            self.diag(code, format!("{what}：期望 `{l}`，得到 `{r}`"));
        }
    }

    fn fresh_vars(&mut self, n: usize) -> Vec<Ty> {
        (0..n).map(|_| self.infer.fresh()).collect()
    }

    fn strip_ref(&self, t: &Ty) -> Ty {
        match self.infer.resolve(t) {
            Ty::Ref { inner, .. } => self.strip_ref(&inner),
            other => other,
        }
    }

    fn check_call_args(&mut self, name: &str, params: &[Ty], arg_tys: &[Ty]) {
        if arg_tys.len() != params.len() {
            self.diag(
                "E-ARITY",
                format!(
                    "调用 `{name}` 需要 {} 个参数，给了 {} 个",
                    params.len(),
                    arg_tys.len()
                ),
            );
            return;
        }
        for (i, (a, p)) in arg_tys.iter().zip(params.iter()).enumerate() {
            let what = format!("调用 `{name}` 的第 {} 个参数", i + 1);
            self.expect(p, a, "E-ARG-TYPE", &what);
        }
    }

    fn infer_args(&mut self, args: &[Expr], env: &mut Env) -> Vec<Ty> {
        args.iter().map(|a| self.infer_expr(a, env)).collect()
    }

    // ------------------------------ 语句与块 ------------------------------

    fn check_block(&mut self, b: &Block, env: &mut Env) -> Ty {
        env.push();
        for s in &b.stmts {
            self.cur_line = s.line;
            self.check_stmt(&s.stmt, env);
        }
        let ty = match &b.tail {
            Some(e) => {
                if let Some(line) = b.tail_line {
                    self.cur_line = line;
                }
                self.infer_expr(e, env)
            }
            None => Ty::Unit,
        };
        env.pop();
        ty
    }

    fn check_stmt(&mut self, s: &Stmt, env: &mut Env) {
        match s {
            Stmt::Let { pat, ty, init, .. } => {
                let init_ty = self.infer_expr(init, env);
                let bind_ty = match ty {
                    Some(ast) => {
                        let g = self.current_generics();
                        let ann = self.ty_from_ast(ast, &g);
                        self.expect(&ann, &init_ty, "E-TYPE-MISMATCH", "`let` 绑定的初始值");
                        ann
                    }
                    None => init_ty,
                };
                if ty.is_none() {
                    if let Pattern::Ident(name) = pat {
                        if name != "_" {
                            let t = self.infer.resolve(&bind_ty);
                            self.hints.push((self.cur_line, name.clone(), t));
                        }
                    }
                }
                self.bind_pattern(pat, &bind_ty, false, env);
            }
            Stmt::Var { pat, ty, init, .. } => {
                let bind_ty = match init {
                    Some(e) => {
                        let init_ty = self.infer_expr(e, env);
                        match ty {
                            Some(ast) => {
                                let g = self.current_generics();
                                let ann = self.ty_from_ast(ast, &g);
                                self.expect(
                                    &ann,
                                    &init_ty,
                                    "E-TYPE-MISMATCH",
                                    "`var` 绑定的初始值",
                                );
                                ann
                            }
                            None => init_ty,
                        }
                    }
                    None => match ty {
                        Some(ast) => {
                            let g = self.current_generics();
                            self.ty_from_ast(ast, &g)
                        }
                        None => Ty::Any,
                    },
                };
                if ty.is_none() {
                    if let Pattern::Ident(name) = pat {
                        if name != "_" {
                            let t = self.infer.resolve(&bind_ty);
                            self.hints.push((self.cur_line, name.clone(), t));
                        }
                    }
                }
                self.bind_pattern(pat, &bind_ty, true, env);
            }
            Stmt::Assign { target, op, value } => {
                let rhs = self.infer_expr(value, env);
                let base_op = if op == "=" {
                    None
                } else {
                    Some(op.trim_end_matches('='))
                };
                match target {
                    Expr::Path(name) => {
                        if let Some(local) = env.get(name).cloned() {
                            if !local.mutable {
                                self.diag(
                                    "E-ASSIGN-IMMUTABLE",
                                    format!("`{name}` 是不可变绑定（`let`）；需要修改请改用 `var`"),
                                );
                            }
                            if let Some(bop) = base_op {
                                let res = self.binop_type(bop, &local.ty, &rhs, true);
                                self.expect(
                                    &local.ty,
                                    &res,
                                    "E-ASSIGN-TYPE",
                                    &format!("`{op}` 赋值的结果"),
                                );
                            } else {
                                self.expect(
                                    &local.ty,
                                    &rhs,
                                    "E-ASSIGN-TYPE",
                                    &format!("对 `{name}` 的赋值"),
                                );
                            }
                        } else if self.consts.contains_key(name) {
                            self.diag("E-ASSIGN-IMMUTABLE", format!("`{name}` 是常量，不能赋值"));
                        } else {
                            self.diag("E-UNDEFINED-VAR", format!("未定义的变量 `{name}`"));
                        }
                    }
                    Expr::Field { recv, name } => {
                        if let Expr::Path(base_name) = recv.as_ref() {
                            if let Some(local) = env.get(base_name) {
                                if !local.mutable {
                                    self.diag(
                                        "E-ASSIGN-IMMUTABLE",
                                        format!(
                                            "`{base_name}` 是不可变绑定，不能修改其字段 `{name}`"
                                        ),
                                    );
                                }
                            }
                        }
                        let tt = self.infer_expr(target, env);
                        if let Some(bop) = base_op {
                            let res = self.binop_type(bop, &tt, &rhs, true);
                            self.expect(&tt, &res, "E-ASSIGN-TYPE", &format!("`{op}` 赋值的结果"));
                        } else {
                            self.expect(
                                &tt,
                                &rhs,
                                "E-ASSIGN-TYPE",
                                &format!("字段 `{name}` 的赋值"),
                            );
                        }
                    }
                    _ => {
                        let tt = self.infer_expr(target, env);
                        if let Some(bop) = base_op {
                            let res = self.binop_type(bop, &tt, &rhs, true);
                            self.expect(&tt, &res, "E-ASSIGN-TYPE", &format!("`{op}` 赋值的结果"));
                        } else {
                            self.expect(&tt, &rhs, "E-ASSIGN-TYPE", "赋值");
                        }
                    }
                }
            }
            Stmt::While { cond, body, .. } => {
                let ct = self.infer_expr(cond, env);
                self.expect(&Ty::Bool, &ct, "E-COND-NOT-BOOL", "while 条件");
                self.check_block(body, env);
            }
            Stmt::WhileLet { pat, value, body } => {
                let vt = self.infer_expr(value, env);
                env.push();
                self.bind_pattern(pat, &vt, false, env);
                self.check_block(body, env);
                env.pop();
            }
            Stmt::ForIn { pat, iter, body } => {
                let it = self.infer_expr(iter, env);
                let elem = self.iter_elem(&it);
                env.push();
                self.bind_pattern(pat, &elem, false, env);
                self.check_block(body, env);
                env.pop();
            }
            Stmt::ForC {
                init_name,
                init,
                cond,
                step,
                body,
                ..
            } => {
                env.push();
                let init_ty = self.infer_expr(init, env);
                if !init_name.is_empty() {
                    env.insert(
                        init_name.clone(),
                        Local {
                            ty: init_ty,
                            mutable: true,
                        },
                    );
                }
                let ct = self.infer_expr(cond, env);
                self.expect(&Ty::Bool, &ct, "E-COND-NOT-BOOL", "for 条件");
                let _ = self.infer_expr(step, env);
                self.check_block(body, env);
                env.pop();
            }
            Stmt::Expr(e) => {
                let _ = self.infer_expr(e, env);
            }
        }
    }

    fn iter_elem(&mut self, t: &Ty) -> Ty {
        let t = self.strip_ref(t);
        match self.infer.resolve(&t) {
            Ty::Array(e) | Ty::Slice(e) => *e,
            Ty::Named(n, args)
                if matches!(n.as_str(), "Vec" | "Chan" | "Range" | "Option") && args.len() == 1 =>
            {
                args[0].clone()
            }
            Ty::Str => Ty::Char,
            Ty::Any | Ty::Var(_) => Ty::Any,
            other => {
                self.diag(
                    "E-NOT-ITERABLE",
                    format!("`for` 的迭代对象不可迭代：`{other}`"),
                );
                Ty::Any
            }
        }
    }

    // ------------------------------ 模式绑定 ------------------------------

    fn bind_pattern(&mut self, pat: &Pattern, ty: &Ty, mutable: bool, env: &mut Env) {
        match pat {
            Pattern::Wild => {}
            Pattern::Ident(name) => {
                if name != "_" {
                    env.insert(
                        name.clone(),
                        Local {
                            ty: ty.clone(),
                            mutable,
                        },
                    );
                }
            }
            Pattern::Lit(e) => {
                let lt = self.infer_expr(e, env);
                self.expect(ty, &lt, "E-PATTERN-TYPE", "模式字面量");
            }
            Pattern::Tuple(pats) => {
                let r = self.infer.resolve(ty);
                match r {
                    Ty::Tuple(elems) if elems.len() == pats.len() => {
                        for (p, t) in pats.iter().zip(elems.iter()) {
                            self.bind_pattern(p, t, mutable, env);
                        }
                    }
                    Ty::Any | Ty::Var(_) => {
                        for p in pats {
                            self.bind_pattern(p, &Ty::Any, mutable, env);
                        }
                    }
                    Ty::Unit if pats.is_empty() => {}
                    other => {
                        self.diag(
                            "E-PATTERN-TYPE",
                            format!("元组模式需要元组类型，得到 `{other}`"),
                        );
                        for p in pats {
                            self.bind_pattern(p, &Ty::Any, mutable, env);
                        }
                    }
                }
            }
            Pattern::Variant { path, fields } => {
                self.bind_variant_pattern(path, fields, ty, mutable, env);
            }
            Pattern::Struct { path, fields } => {
                self.bind_struct_pattern(path, fields, ty, mutable, env);
            }
        }
    }

    fn option_elem(&mut self, ty: &Ty, what: &str) -> Ty {
        match self.infer.resolve(ty) {
            Ty::Named(n, args) if n == "Option" && args.len() == 1 => args[0].clone(),
            Ty::Any => Ty::Any,
            Ty::Var(_) => {
                let inner = self.infer.fresh();
                let opt = Ty::named("Option", vec![inner.clone()]);
                let _ = self.infer.unify(ty, &opt);
                inner
            }
            other => {
                self.diag(
                    "E-PATTERN-TYPE",
                    format!("{what}：期望 `Option<_>`，得到 `{other}`"),
                );
                Ty::Any
            }
        }
    }

    fn result_elems(&mut self, ty: &Ty, what: &str) -> (Ty, Ty) {
        match self.infer.resolve(ty) {
            Ty::Named(n, args) if n == "Result" && args.len() == 2 => {
                (args[0].clone(), args[1].clone())
            }
            Ty::Any => (Ty::Any, Ty::Any),
            Ty::Var(_) => {
                let t = self.infer.fresh();
                let e = self.infer.fresh();
                let res = Ty::named("Result", vec![t.clone(), e.clone()]);
                let _ = self.infer.unify(ty, &res);
                (t, e)
            }
            other => {
                self.diag(
                    "E-PATTERN-TYPE",
                    format!("{what}：期望 `Result<_, _>`，得到 `{other}`"),
                );
                (Ty::Any, Ty::Any)
            }
        }
    }

    fn bind_variant_pattern(
        &mut self,
        path: &str,
        fields: &[Pattern],
        ty: &Ty,
        mutable: bool,
        env: &mut Env,
    ) {
        match path {
            "Some" => {
                let inner = self.option_elem(ty, "`Some` 模式");
                if fields.len() != 1 {
                    self.diag("E-PATTERN-TYPE", "`Some` 模式需要 1 个字段");
                }
                for p in fields {
                    self.bind_pattern(p, &inner, mutable, env);
                }
            }
            "None" => {
                let fresh = self.infer.fresh();
                let opt = Ty::named("Option", vec![fresh]);
                self.expect(ty, &opt, "E-PATTERN-TYPE", "`None` 模式");
                if !fields.is_empty() {
                    self.diag("E-PATTERN-TYPE", "`None` 模式不接受字段");
                }
            }
            "Ok" | "Err" => {
                let (t, e) = self.result_elems(ty, &format!("`{path}` 模式"));
                let inner = if path == "Ok" { t } else { e };
                if fields.len() != 1 {
                    self.diag("E-PATTERN-TYPE", format!("`{path}` 模式需要 1 个字段"));
                }
                for p in fields {
                    self.bind_pattern(p, &inner, mutable, env);
                }
            }
            _ => {
                if let Some((enum_name, variant)) = self.split_enum_variant(path) {
                    let existing = match self.infer.resolve(ty) {
                        Ty::Named(n, args) if n == enum_name => Some(args),
                        _ => None,
                    };
                    match self.instantiate_variant_with(&enum_name, &variant, existing.as_deref()) {
                        Ok((kind, evars)) => {
                            if existing.is_none() {
                                let enum_ty = Ty::Named(enum_name.clone(), evars);
                                let _ = self.infer.unify(ty, &enum_ty);
                            }
                            match kind {
                                VariantKind::Unit => {
                                    if !fields.is_empty() {
                                        self.diag(
                                            "E-PATTERN-TYPE",
                                            format!("单元变体 `{path}` 不接受字段"),
                                        );
                                    }
                                }
                                VariantKind::Tuple(ts) => {
                                    if ts.len() != fields.len() {
                                        self.diag(
                                            "E-PATTERN-TYPE",
                                            format!(
                                                "变体 `{path}` 需要 {} 个字段，模式给了 {} 个",
                                                ts.len(),
                                                fields.len()
                                            ),
                                        );
                                    }
                                    for (p, t) in fields.iter().zip(ts.iter()) {
                                        self.bind_pattern(p, t, mutable, env);
                                    }
                                    for p in fields.iter().skip(ts.len()) {
                                        self.bind_pattern(p, &Ty::Any, mutable, env);
                                    }
                                }
                                VariantKind::Struct(fs) => {
                                    for (p, (_, t)) in fields.iter().zip(fs.iter()) {
                                        self.bind_pattern(p, t, mutable, env);
                                    }
                                }
                            }
                        }
                        Err(msg) => {
                            self.diag("E-ENUM-VARIANT", msg);
                            for p in fields {
                                self.bind_pattern(p, &Ty::Any, mutable, env);
                            }
                        }
                    }
                } else {
                    for p in fields {
                        self.bind_pattern(p, &Ty::Any, mutable, env);
                    }
                }
            }
        }
    }

    fn bind_struct_pattern(
        &mut self,
        path: &str,
        fields: &[(String, Option<Pattern>)],
        ty: &Ty,
        mutable: bool,
        env: &mut Env,
    ) {
        if let Some((enum_name, variant)) = self.split_enum_variant(path) {
            let existing = match self.infer.resolve(ty) {
                Ty::Named(n, args) if n == enum_name => Some(args),
                _ => None,
            };
            match self.instantiate_variant_with(&enum_name, &variant, existing.as_deref()) {
                Ok((VariantKind::Struct(fs), _)) => {
                    for (fname, sub) in fields {
                        let fty = match fs.iter().find(|(n, _)| n == fname) {
                            Some((_, t)) => t.clone(),
                            None => {
                                self.diag(
                                    "E-STRUCT-FIELD",
                                    format!("变体 `{path}` 没有字段 `{fname}`"),
                                );
                                Ty::Any
                            }
                        };
                        match sub {
                            Some(p) => self.bind_pattern(p, &fty, mutable, env),
                            None => self.bind_pattern(
                                &Pattern::Ident(fname.clone()),
                                &fty,
                                mutable,
                                env,
                            ),
                        }
                    }
                }
                Ok(_) => {
                    self.diag("E-PATTERN-TYPE", format!("`{path}` 不是结构体变体"));
                }
                Err(msg) => {
                    self.diag("E-ENUM-VARIANT", msg);
                }
            }
            return;
        }
        let sinfo = match self.structs.get(path).cloned() {
            Some(s) => s,
            None => {
                self.diag("E-STRUCT-UNKNOWN", format!("未知结构体 `{path}`"));
                return;
            }
        };
        let args = match self.infer.resolve(ty) {
            Ty::Named(n, args) if n == path && args.len() == sinfo.generics.len() => args,
            _ => self.fresh_vars(sinfo.generics.len()),
        };
        let map: HashMap<String, Ty> = sinfo
            .generics
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        for (fname, sub) in fields {
            let fty = match sinfo.fields.iter().find(|(n, _)| n == fname) {
                Some((_, t)) => subst(t, &map),
                None => {
                    self.diag(
                        "E-STRUCT-FIELD",
                        format!("结构体 `{path}` 没有字段 `{fname}`"),
                    );
                    Ty::Any
                }
            };
            match sub {
                Some(p) => self.bind_pattern(p, &fty, mutable, env),
                None => self.bind_pattern(&Pattern::Ident(fname.clone()), &fty, mutable, env),
            }
        }
    }

    /// 把 `Enum::Variant` 或 `mod::Enum::Variant` 解析为登记的枚举键（本模块为
    /// `Enum`，依赖模块为 `mod::Enum`）与变体名。
    fn split_enum_variant(&self, path: &str) -> Option<(String, String)> {
        let (prefix, variant) = path.rsplit_once("::")?;
        if self.enums.contains_key(prefix) {
            Some((prefix.to_string(), variant.to_string()))
        } else {
            None
        }
    }

    fn instantiate_variant_with(
        &mut self,
        enum_name: &str,
        variant: &str,
        existing: Option<&[Ty]>,
    ) -> Result<(VariantKind, Vec<Ty>), String> {
        let e = self
            .enums
            .get(enum_name)
            .cloned()
            .ok_or_else(|| format!("未知枚举 `{enum_name}`"))?;
        let (_, kind) = e
            .variants
            .iter()
            .find(|(n, _)| n == variant)
            .cloned()
            .ok_or_else(|| format!("枚举 `{enum_name}` 没有变体 `{variant}`"))?;
        let args: Vec<Ty> = match existing {
            Some(a) if a.len() == e.generics.len() => a.to_vec(),
            _ => self.fresh_vars(e.generics.len()),
        };
        let map: HashMap<String, Ty> = e
            .generics
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        let kind = match kind {
            VariantKind::Unit => VariantKind::Unit,
            VariantKind::Tuple(ts) => {
                VariantKind::Tuple(ts.iter().map(|t| subst(t, &map)).collect())
            }
            VariantKind::Struct(fs) => VariantKind::Struct(
                fs.iter()
                    .map(|(n, t)| (n.clone(), subst(t, &map)))
                    .collect(),
            ),
        };
        Ok((kind, args))
    }

    // ------------------------------ 表达式 --------------------------------

    fn infer_expr(&mut self, e: &Expr, env: &mut Env) -> Ty {
        match e {
            Expr::Int(_) => Ty::Int,
            Expr::Float(_) => Ty::Float,
            Expr::Str(_) => Ty::Str,
            Expr::Char(_) => Ty::Char,
            Expr::Bool(_) => Ty::Bool,
            Expr::Unit => Ty::Unit,
            Expr::Path(name) => self.infer_path(name, env),
            Expr::Unary { op, expr } => {
                let t = self.infer_expr(expr, env);
                match op.as_str() {
                    "!" => {
                        let r = self.infer.resolve(&t);
                        match r {
                            Ty::Bool => Ty::Bool,
                            Ty::Int => Ty::Int,
                            Ty::Any | Ty::Var(_) => Ty::Any,
                            other => {
                                self.diag("E-UNOP", format!("`!` 不能用于 `{other}`"));
                                Ty::Any
                            }
                        }
                    }
                    "-" => {
                        let r = self.infer.resolve(&t);
                        match r {
                            Ty::Int => Ty::Int,
                            Ty::Float => Ty::Float,
                            Ty::Any | Ty::Var(_) => Ty::Any,
                            other => {
                                self.diag("E-UNOP", format!("`-` 不能用于 `{other}`"));
                                Ty::Any
                            }
                        }
                    }
                    "&" => Ty::Ref {
                        mutable: false,
                        inner: Box::new(t),
                    },
                    "&mut" => Ty::Ref {
                        mutable: true,
                        inner: Box::new(t),
                    },
                    "*" => {
                        let r = self.infer.resolve(&t);
                        match r {
                            Ty::Ref { inner, .. } | Ty::Ptr { inner, .. } => *inner,
                            Ty::Any | Ty::Var(_) => Ty::Any,
                            other => {
                                self.diag("E-UNOP", format!("`*` 不能解引用 `{other}`"));
                                Ty::Any
                            }
                        }
                    }
                    _ => Ty::Any,
                }
            }
            Expr::Binary { op, lhs, rhs } => {
                let l = self.infer_expr(lhs, env);
                let r = self.infer_expr(rhs, env);
                self.binop_type(op, &l, &r, true)
            }
            Expr::Cast { expr, ty } => {
                let _ = self.infer_expr(expr, env);
                let g = self.current_generics();
                self.ty_from_ast(ty, &g)
            }
            Expr::Call { callee, args } => match callee.as_ref() {
                Expr::Path(p) => self.infer_call_path(p, args, env),
                other => {
                    let ct = self.infer_expr(other, env);
                    let arg_tys = self.infer_args(args, env);
                    let r = self.infer.resolve(&ct);
                    if let Ty::Fn { params, ret } = r {
                        self.check_call_args("函数值", &params, &arg_tys);
                        *ret
                    } else if matches!(r, Ty::Any | Ty::Var(_)) {
                        Ty::Any
                    } else {
                        self.diag("E-NOT-CALLABLE", format!("类型 `{r}` 不能被调用"));
                        Ty::Any
                    }
                }
            },
            Expr::MethodCall { recv, name, args } => {
                let rt = self.infer_expr(recv, env);
                let arg_tys = self.infer_args(args, env);
                self.check_method_call(&rt, name, &arg_tys)
            }
            Expr::Field { recv, name } => {
                let rt = self.infer_expr(recv, env);
                let base = self.strip_ref(&rt);
                if let Ty::Named(tn, args) = &base {
                    if let Some(s) = self.structs.get(tn).cloned() {
                        if let Some((_, fty)) = s.fields.iter().find(|(n, _)| n == name) {
                            let map: HashMap<String, Ty> = s
                                .generics
                                .iter()
                                .cloned()
                                .zip(args.iter().cloned())
                                .collect();
                            return subst(fty, &map);
                        }
                        self.diag("E-NO-FIELD", format!("结构体 `{tn}` 没有字段 `{name}`"));
                        return Ty::Any;
                    }
                    // 内建/未知具名类型：宽松
                    return Ty::Any;
                }
                match base {
                    Ty::Any | Ty::Var(_) => Ty::Any,
                    other => {
                        self.diag("E-NO-FIELD", format!("类型 `{other}` 没有字段 `{name}`"));
                        Ty::Any
                    }
                }
            }
            Expr::TupleIndex { recv, index } => {
                let rt = self.infer_expr(recv, env);
                let base = self.strip_ref(&rt);
                if let Ty::Tuple(elems) = base {
                    if let Ok(i) = index.parse::<usize>() {
                        if let Some(t) = elems.get(i) {
                            return t.clone();
                        }
                        self.diag(
                            "E-TUPLE-INDEX",
                            format!("元组下标 {i} 越界（长度 {}）", elems.len()),
                        );
                    }
                    return Ty::Any;
                }
                Ty::Any
            }
            Expr::Index { recv, index } => {
                let rt = self.infer_expr(recv, env);
                let it = self.infer_expr(index, env);
                let base = self.strip_ref(&rt);
                let is_range = matches!(self.infer.resolve(&it), Ty::Named(n, _) if n == "Range")
                    || matches!(index.as_ref(), Expr::Binary { op, .. } if op == ".." || op == "..=");
                if !is_range {
                    self.expect(&Ty::Int, &it, "E-INDEX-TYPE", "索引");
                }
                match base {
                    Ty::Array(e) | Ty::Slice(e) => {
                        if is_range {
                            Ty::Slice(e)
                        } else {
                            *e
                        }
                    }
                    Ty::Named(n, args) if n == "Vec" && args.len() == 1 => {
                        if is_range {
                            Ty::Slice(Box::new(args[0].clone()))
                        } else {
                            args[0].clone()
                        }
                    }
                    Ty::Str => {
                        if is_range {
                            Ty::Str
                        } else {
                            Ty::Char
                        }
                    }
                    Ty::Any | Ty::Var(_) => Ty::Any,
                    other => {
                        self.diag("E-NOT-INDEXABLE", format!("类型 `{other}` 不能被索引"));
                        Ty::Any
                    }
                }
            }
            Expr::Try(inner) => {
                let t = self.infer_expr(inner, env);
                match self.infer.resolve(&t) {
                    Ty::Named(n, args) if n == "Result" && args.len() == 2 => args[0].clone(),
                    Ty::Named(n, args) if n == "Option" && args.len() == 1 => args[0].clone(),
                    Ty::Any | Ty::Var(_) => Ty::Any,
                    other => {
                        self.diag(
                            "E-TRY-NON-RESULT",
                            format!("`?` 只能用于 `Result` 或 `Option`，得到 `{other}`"),
                        );
                        Ty::Any
                    }
                }
            }
            Expr::Block(b) => self.check_block(b, env),
            Expr::Loop(b) => {
                self.check_block(b, env);
                Ty::Unit
            }
            Expr::If { cond, then, else_ } => {
                let ct = self.infer_expr(cond, env);
                self.expect(&Ty::Bool, &ct, "E-COND-NOT-BOOL", "if 条件");
                let then_ty = self.check_block(then, env);
                match else_ {
                    Some(e) => {
                        let else_ty = self.infer_expr(e, env);
                        self.expect(&then_ty, &else_ty, "E-IF-BRANCH", "if/else 分支类型不一致");
                        self.infer.resolve(&then_ty)
                    }
                    None => {
                        self.expect(
                            &Ty::Unit,
                            &then_ty,
                            "E-IF-BRANCH",
                            "无 else 的 if 分支应为 `()`",
                        );
                        Ty::Unit
                    }
                }
            }
            Expr::IfLet {
                pat,
                value,
                then,
                else_,
            } => {
                let vt = self.infer_expr(value, env);
                env.push();
                self.bind_pattern(pat, &vt, false, env);
                let then_ty = self.check_block(then, env);
                env.pop();
                match else_ {
                    Some(e) => {
                        let else_ty = self.infer_expr(e, env);
                        self.expect(
                            &then_ty,
                            &else_ty,
                            "E-IF-BRANCH",
                            "if let/else 分支类型不一致",
                        );
                        self.infer.resolve(&then_ty)
                    }
                    None => {
                        self.expect(
                            &Ty::Unit,
                            &then_ty,
                            "E-IF-BRANCH",
                            "无 else 的 if let 分支应为 `()`",
                        );
                        Ty::Unit
                    }
                }
            }
            Expr::Match { scrutinee, arms } => {
                let st = self.infer_expr(scrutinee, env);
                let mut result: Option<Ty> = None;
                for arm in arms {
                    env.push();
                    self.bind_pattern(&arm.pat, &st, false, env);
                    if let Some(g) = &arm.guard {
                        let gt = self.infer_expr(g, env);
                        self.expect(&Ty::Bool, &gt, "E-COND-NOT-BOOL", "match 守卫");
                    }
                    let bt = self.infer_expr(&arm.body, env);
                    env.pop();
                    match &result {
                        None => result = Some(bt),
                        Some(r) => {
                            self.expect(r, &bt, "E-MATCH-ARM", "match 分支类型不一致");
                        }
                    }
                }
                result.unwrap_or(Ty::Unit)
            }
            Expr::Array(elems) => {
                if elems.is_empty() {
                    return Ty::Array(Box::new(self.infer.fresh()));
                }
                let first = self.infer_expr(&elems[0], env);
                for e in &elems[1..] {
                    let t = self.infer_expr(e, env);
                    self.expect(&first, &t, "E-ARRAY-ELEM", "数组元素类型不一致");
                }
                Ty::Array(Box::new(self.infer.resolve(&first)))
            }
            Expr::ArrayRepeat { value, len } => {
                let vt = self.infer_expr(value, env);
                let lt = self.infer_expr(len, env);
                self.expect(&Ty::Int, &lt, "E-ARRAY-LEN", "数组重复长度");
                Ty::Array(Box::new(vt))
            }
            Expr::Tuple(elems) => {
                if elems.is_empty() {
                    Ty::Unit
                } else {
                    Ty::Tuple(self.infer_args(elems, env))
                }
            }
            Expr::StructLit { path, fields } => self.infer_struct_lit(path, fields, env),
            Expr::Unsafe { body, .. } => self.check_block(body, env),
            Expr::Scope(b) => self.check_block(b, env),
            Expr::Spawn(inner) => {
                let _ = self.infer_expr(inner, env);
                Ty::Unit
            }
            Expr::Quant { .. } => Ty::Any,
            Expr::Closure { params, body } => {
                env.push();
                let mut ptys = Vec::new();
                let g = self.current_generics();
                for (name, opt_ty) in params {
                    let t = match opt_ty {
                        Some(ast) => self.ty_from_ast(ast, &g),
                        None => self.infer.fresh(),
                    };
                    env.insert(
                        name.clone(),
                        Local {
                            ty: t.clone(),
                            mutable: false,
                        },
                    );
                    ptys.push(t);
                }
                let rt = self.infer_expr(body, env);
                env.pop();
                Ty::Fn {
                    params: ptys,
                    ret: Box::new(rt),
                }
            }
            Expr::Return(opt) => {
                let t = match opt {
                    Some(e) => self.infer_expr(e, env),
                    None => Ty::Unit,
                };
                let ret = self.cur.as_ref().map(|c| c.ret.clone());
                if let Some(ret) = ret {
                    self.expect(&ret, &t, "E-RETURN-TYPE", "return 表达式");
                }
                Ty::Never
            }
            Expr::Break | Expr::Continue => Ty::Never,
        }
    }

    fn infer_struct_lit(
        &mut self,
        path: &str,
        fields: &[(String, Option<Expr>)],
        env: &mut Env,
    ) -> Ty {
        // 本模块或已解析依赖模块的结构体（依赖模块以 `mod::Type` 注册）
        if let Some(sinfo) = self.structs.get(path).cloned() {
            return self.infer_named_struct_lit(path, &sinfo, fields, env);
        }
        if let Some((enum_name, variant)) = self.split_enum_variant(path) {
            match self.instantiate_variant_with(&enum_name, &variant, None) {
                Ok((VariantKind::Struct(fs), evars)) => {
                    let mut provided: HashSet<String> = HashSet::new();
                    for (fname, val) in fields {
                        provided.insert(fname.clone());
                        let fty = match fs.iter().find(|(n, _)| n == fname) {
                            Some((_, t)) => t.clone(),
                            None => {
                                self.diag(
                                    "E-STRUCT-FIELD",
                                    format!("变体 `{path}` 没有字段 `{fname}`"),
                                );
                                Ty::Any
                            }
                        };
                        let vt = match val {
                            Some(e) => self.infer_expr(e, env),
                            None => self.infer_path(fname, env),
                        };
                        self.expect(&fty, &vt, "E-TYPE-MISMATCH", &format!("字段 `{fname}`"));
                    }
                    for (fname, _) in &fs {
                        if !provided.contains(fname) {
                            self.diag("E-STRUCT-MISSING", format!("`{path}` 缺少字段 `{fname}`"));
                        }
                    }
                    return Ty::Named(enum_name, evars);
                }
                Ok(_) => {
                    self.diag("E-STRUCT-FIELD", format!("`{path}` 不是结构体变体"));
                    for (_, v) in fields {
                        if let Some(e) = v {
                            let _ = self.infer_expr(e, env);
                        }
                    }
                    return Ty::Any;
                }
                Err(msg) => {
                    self.diag("E-ENUM-VARIANT", msg);
                    for (_, v) in fields {
                        if let Some(e) = v {
                            let _ = self.infer_expr(e, env);
                        }
                    }
                    return Ty::Any;
                }
            }
        }
        self.diag("E-STRUCT-UNKNOWN", format!("未知结构体 `{path}`"));
        for (_, v) in fields {
            if let Some(e) = v {
                let _ = self.infer_expr(e, env);
            }
        }
        Ty::Any
    }

    fn infer_named_struct_lit(
        &mut self,
        path: &str,
        sinfo: &StructInfo,
        fields: &[(String, Option<Expr>)],
        env: &mut Env,
    ) -> Ty {
        let args = self.fresh_vars(sinfo.generics.len());
        let map: HashMap<String, Ty> = sinfo
            .generics
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        let mut provided: HashSet<String> = HashSet::new();
        for (fname, val) in fields {
            provided.insert(fname.clone());
            let fty = match sinfo.fields.iter().find(|(n, _)| n == fname) {
                Some((_, t)) => subst(t, &map),
                None => {
                    self.diag(
                        "E-STRUCT-FIELD",
                        format!("结构体 `{path}` 没有字段 `{fname}`"),
                    );
                    Ty::Any
                }
            };
            let vt = match val {
                Some(e) => self.infer_expr(e, env),
                None => self.infer_path(fname, env),
            };
            self.expect(&fty, &vt, "E-TYPE-MISMATCH", &format!("字段 `{fname}`"));
        }
        for (fname, _) in &sinfo.fields {
            if !provided.contains(fname) {
                self.diag(
                    "E-STRUCT-MISSING",
                    format!("结构体 `{path}` 缺少字段 `{fname}`"),
                );
            }
        }
        Ty::Named(path.to_string(), args)
    }

    fn infer_path(&mut self, name: &str, env: &mut Env) -> Ty {
        if let Some(l) = env.get(name) {
            return l.ty.clone();
        }
        if let Some(t) = self.consts.get(name) {
            return t.clone();
        }
        match name {
            "None" => return Ty::named("Option", vec![self.infer.fresh()]),
            "Some" | "Ok" | "Err" => return Ty::Any,
            _ => {}
        }
        let clean = strip_turbofish(name);
        if let Some((enum_name, variant)) = self.split_enum_variant(&clean) {
            if let Some(e) = self.enums.get(&enum_name).cloned() {
                if let Some((_, kind)) = e.variants.iter().find(|(n, _)| *n == variant) {
                    if matches!(kind, VariantKind::Unit) {
                        let vars = self.fresh_vars(e.generics.len());
                        return Ty::Named(enum_name, vars);
                    }
                    // 元组变体作为值：暂按 Any 宽松处理
                    return Ty::Any;
                }
                self.diag(
                    "E-ENUM-VARIANT",
                    format!("枚举 `{enum_name}` 没有变体 `{variant}`"),
                );
                return Ty::Any;
            }
        }
        if let Some((enum_name, variant)) = clean.split_once("::") {
            // 依赖模块的导出常量（`mod::CONST`）
            if let Some(dep) = self.deps.get(enum_name) {
                if let Some(t) = dep.consts.get(variant) {
                    return t.clone();
                }
            }
            // 模块限定路径（外部模块 / 类型 / 函数值）→ 宽松
            return Ty::Any;
        }
        if self.fns.contains_key(clean.as_str()) {
            return Ty::Any; // 函数作为值暂不检查
        }
        self.diag("E-UNDEFINED-VAR", format!("未定义的变量 `{name}`"));
        Ty::Any
    }

    fn infer_call_path(&mut self, path: &str, args: &[Expr], env: &mut Env) -> Ty {
        // 0) 局部变量（闭包）
        if let Some(local) = env.get(path).cloned() {
            let ft = self.infer.resolve(&local.ty);
            if let Ty::Fn { params, ret } = ft {
                let arg_tys = self.infer_args(args, env);
                self.check_call_args(path, &params, &arg_tys);
                return *ret;
            }
            let _ = self.infer_args(args, env);
            self.diag(
                "E-NOT-CALLABLE",
                format!("`{path}` 的类型是 `{}`，不能调用", local.ty),
            );
            return Ty::Any;
        }
        let clean = strip_turbofish(path);
        // 1) 内建函数
        match clean.as_str() {
            "println" | "print" | "eprintln" => {
                let _ = self.infer_args(args, env);
                return Ty::Unit;
            }
            "panic" => {
                let _ = self.infer_args(args, env);
                return Ty::Never;
            }
            "assert" => {
                let ts = self.infer_args(args, env);
                if let Some(t) = ts.first() {
                    self.expect(&Ty::Bool, t, "E-ARG-TYPE", "`assert` 的条件");
                }
                return Ty::Unit;
            }
            "min" | "max" => {
                let ts = self.infer_args(args, env);
                if ts.len() >= 2 {
                    self.expect(&ts[0], &ts[1], "E-ARG-TYPE", "`min`/`max` 的参数");
                }
                return ts
                    .first()
                    .map(|t| self.infer.resolve(t))
                    .filter(|t| matches!(t, Ty::Int | Ty::Float))
                    .unwrap_or(Ty::Any);
            }
            "abs" => {
                let ts = self.infer_args(args, env);
                if ts.is_empty() {
                    self.diag("E-ARITY", "`abs` 需要 1 个参数");
                    return Ty::Any;
                }
                let t = self.infer.resolve(&ts[0]);
                if matches!(t, Ty::Int | Ty::Float) {
                    return t;
                }
                if !matches!(t, Ty::Any | Ty::Var(_)) {
                    self.diag("E-ARG-TYPE", format!("`abs` 的参数：期望数值，得到 `{t}`"));
                }
                return Ty::Any;
            }
            "sqrt" | "floor" | "ceil" | "round" | "trunc" => {
                let ts = self.infer_args(args, env);
                if ts.is_empty() {
                    self.diag("E-ARITY", format!("`{clean}` 需要 1 个参数"));
                    return Ty::Float;
                }
                let t = self.infer.resolve(&ts[0]);
                if !matches!(t, Ty::Int | Ty::Float | Ty::Any | Ty::Var(_)) {
                    self.diag(
                        "E-ARG-TYPE",
                        format!("`{clean}` 的参数：期望数值，得到 `{t}`"),
                    );
                }
                return Ty::Float;
            }
            "Some" => {
                let ts = self.infer_args(args, env);
                if ts.len() != 1 {
                    self.diag(
                        "E-ARITY",
                        format!("`Some` 需要 1 个参数，给了 {} 个", ts.len()),
                    );
                    return Ty::Any;
                }
                return Ty::named("Option", vec![ts[0].clone()]);
            }
            "Ok" => {
                let ts = self.infer_args(args, env);
                if ts.len() != 1 {
                    self.diag(
                        "E-ARITY",
                        format!("`Ok` 需要 1 个参数，给了 {} 个", ts.len()),
                    );
                    return Ty::Any;
                }
                let e = self.infer.fresh();
                return Ty::named("Result", vec![ts[0].clone(), e]);
            }
            "Err" => {
                let ts = self.infer_args(args, env);
                if ts.len() != 1 {
                    self.diag(
                        "E-ARITY",
                        format!("`Err` 需要 1 个参数，给了 {} 个", ts.len()),
                    );
                    return Ty::Any;
                }
                let t = self.infer.fresh();
                return Ty::named("Result", vec![t, ts[0].clone()]);
            }
            "Vec::new" => {
                if !args.is_empty() {
                    self.diag("E-ARITY", "`Vec::new` 不接受参数");
                }
                return Ty::named("Vec", vec![self.infer.fresh()]);
            }
            "Map::new" => {
                if !args.is_empty() {
                    self.diag("E-ARITY", "`Map::new` 不接受参数");
                }
                let k = self.infer.fresh();
                let v = self.infer.fresh();
                return Ty::named("Map", vec![k, v]);
            }
            "Set::new" => {
                if !args.is_empty() {
                    self.diag("E-ARITY", "`Set::new` 不接受参数");
                }
                return Ty::named("Set", vec![self.infer.fresh()]);
            }
            "Vec::with_capacity" => {
                let ts = self.infer_args(args, env);
                if let Some(t) = ts.first() {
                    self.expect(&Ty::Int, t, "E-ARG-TYPE", "`Vec::with_capacity` 的容量");
                }
                return Ty::named("Vec", vec![self.infer.fresh()]);
            }
            "Chan::new" => {
                let ts = self.infer_args(args, env);
                if let Some(t) = ts.first() {
                    self.expect(&Ty::Int, t, "E-ARG-TYPE", "`Chan::new` 的容量");
                }
                return Ty::named("Chan", vec![self.infer.fresh()]);
            }
            "String::new" => {
                if !args.is_empty() {
                    self.diag("E-ARITY", "`String::new` 不接受参数");
                }
                return Ty::Str;
            }
            "String::from" => {
                let ts = self.infer_args(args, env);
                if let Some(t) = ts.first() {
                    self.expect(&Ty::Str, t, "E-ARG-TYPE", "`String::from` 的参数");
                }
                return Ty::Str;
            }
            "args" => {
                if !args.is_empty() {
                    self.diag("E-ARITY", "`args` 不接受参数");
                }
                return Ty::named("Vec", vec![Ty::Str]);
            }
            "read_file" => {
                let ts = self.infer_args(args, env);
                if ts.len() != 1 {
                    self.diag("E-ARITY", "`read_file` 需要 1 个参数");
                } else {
                    self.expect(&Ty::Str, &ts[0], "E-ARG-TYPE", "`read_file` 的路径");
                }
                return Ty::named("Result", vec![Ty::Str, Ty::Str]);
            }
            "write_file" => {
                let ts = self.infer_args(args, env);
                if ts.len() != 2 {
                    self.diag("E-ARITY", "`write_file` 需要 2 个参数");
                } else {
                    self.expect(&Ty::Str, &ts[0], "E-ARG-TYPE", "`write_file` 的路径");
                    self.expect(&Ty::Str, &ts[1], "E-ARG-TYPE", "`write_file` 的内容");
                }
                return Ty::named("Result", vec![Ty::Unit, Ty::Str]);
            }
            _ => {}
        }
        // 2) 枚举变体构造（本模块 `E::V` 或依赖 `mod::E::V`）
        if let Some((enum_name, variant)) = self.split_enum_variant(&clean) {
            let arg_tys = self.infer_args(args, env);
            return match self.instantiate_variant_with(&enum_name, &variant, None) {
                Ok((kind, evars)) => {
                    match kind {
                        VariantKind::Unit => {
                            if !arg_tys.is_empty() {
                                self.diag("E-ARITY", format!("单元变体 `{clean}` 不接受参数"));
                            }
                        }
                        VariantKind::Tuple(ts) => {
                            self.check_call_args(&clean, &ts, &arg_tys);
                        }
                        VariantKind::Struct(_) => {
                            self.diag(
                                "E-ARITY",
                                format!("结构体变体 `{clean}` 需要用 `{clean} {{ ... }}` 构造"),
                            );
                        }
                    }
                    Ty::Named(enum_name, evars)
                }
                Err(msg) => {
                    self.diag("E-ENUM-VARIANT", msg);
                    Ty::Any
                }
            };
        }
        // 3) 模块限定调用（关联函数 / 依赖导出函数）
        if let Some((enum_name, variant)) = clean.split_once("::") {
            // 关联函数（无 self 接收者的 impl 方法），如 `Pair::new(1, "one")`
            if let Some(m) = self
                .methods
                .get(enum_name)
                .and_then(|ms| ms.get(variant))
                .cloned()
            {
                if !m.has_receiver {
                    let arg_tys = self.infer_args(args, env);
                    let vars = self.fresh_vars(m.generics.len());
                    let map: HashMap<String, Ty> = m
                        .generics
                        .iter()
                        .cloned()
                        .zip(vars.iter().cloned())
                        .collect();
                    let params: Vec<Ty> = m.params.iter().map(|p| subst(p, &map)).collect();
                    let ret = subst(&m.ret, &map);
                    self.check_call_args(clean.as_str(), &params, &arg_tys);
                    return ret;
                }
            }
            // 依赖模块导出的函数（`mod::fn`）
            if let Some(dep) = self.deps.get(enum_name).cloned() {
                if let Some(info) = dep.fns.get(variant).cloned() {
                    let arg_tys = self.infer_args(args, env);
                    let vars = self.fresh_vars(info.generics.len());
                    let map: HashMap<String, Ty> = info
                        .generics
                        .iter()
                        .cloned()
                        .zip(vars.iter().cloned())
                        .collect();
                    let params: Vec<Ty> = info.params.iter().map(|p| subst(p, &map)).collect();
                    let ret = subst(&info.ret, &map);
                    self.check_call_args(clean.as_str(), &params, &arg_tys);
                    return ret;
                }
                // `mod::Type::new` 等依赖模块类型的关联函数：暂不导出方法签名，保持宽松
                if !variant.contains("::") {
                    self.diag(
                        "E-DEP-UNDEFINED",
                        format!("模块 `{enum_name}` 没有导出函数 `{variant}`"),
                    );
                }
            }
            // 外部模块限定调用（无法解析的模块）→ 宽松
            let _ = self.infer_args(args, env);
            return Ty::Any;
        }
        // 3) 本模块函数
        if let Some(info) = self.fns.get(clean.as_str()).cloned() {
            let arg_tys = self.infer_args(args, env);
            let vars = self.fresh_vars(info.generics.len());
            let map: HashMap<String, Ty> = info
                .generics
                .iter()
                .cloned()
                .zip(vars.iter().cloned())
                .collect();
            let params: Vec<Ty> = info.params.iter().map(|p| subst(p, &map)).collect();
            let ret = subst(&info.ret, &map);
            self.check_call_args(clean.as_str(), &params, &arg_tys);
            return ret;
        }
        // 4) 未知函数（未定义或外部）→ 宽松，但仍检查实参
        let _ = self.infer_args(args, env);
        Ty::Any
    }

    fn binop_type(&mut self, op: &str, l: &Ty, r: &Ty, report: bool) -> Ty {
        let lr = self.infer.resolve(l);
        let rr = self.infer.resolve(r);
        let is_any = |t: &Ty| matches!(t, Ty::Any | Ty::Var(_));
        match op {
            "+" | "-" | "*" | "/" | "%" => {
                if is_any(&lr) && is_any(&rr) {
                    return Ty::Any;
                }
                if is_any(&lr) {
                    if matches!(rr, Ty::Int | Ty::Float) {
                        let _ = self.infer.unify(&lr, &rr);
                        return rr;
                    }
                    return Ty::Any;
                }
                if is_any(&rr) {
                    if matches!(lr, Ty::Int | Ty::Float) {
                        let _ = self.infer.unify(&rr, &lr);
                        return lr;
                    }
                    return Ty::Any;
                }
                if lr == rr && matches!(lr, Ty::Int | Ty::Float) {
                    return lr;
                }
                if matches!(lr, Ty::Str) && matches!(rr, Ty::Str) && op == "+" {
                    return Ty::Str;
                }
                if report {
                    self.diag(
                        "E-BINOP",
                        format!("`{op}` 的操作数类型不匹配：`{lr}` 与 `{rr}`"),
                    );
                }
                Ty::Any
            }
            "&" | "|" | "^" | "<<" | ">>" => {
                for t in [&lr, &rr] {
                    if !is_any(t) && !matches!(t, Ty::Int) && report {
                        self.diag("E-BINOP", format!("`{op}` 需要整数操作数，得到 `{t}`"));
                    }
                }
                Ty::Int
            }
            "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                if let Err((a, b)) = self.infer.unify(&lr, &rr) {
                    if report {
                        self.diag("E-BINOP", format!("`{op}` 两侧类型不一致：`{a}` 与 `{b}`"));
                    }
                }
                Ty::Bool
            }
            "&&" | "||" => {
                for t in [&lr, &rr] {
                    if !is_any(t) && !matches!(t, Ty::Bool) && report {
                        self.diag("E-BINOP", format!("`{op}` 需要 bool 操作数，得到 `{t}`"));
                    }
                }
                Ty::Bool
            }
            ".." | "..=" => {
                if let Err((a, b)) = self.infer.unify(&lr, &rr) {
                    if report {
                        self.diag(
                            "E-BINOP",
                            format!("范围 `{op}` 两端类型不一致：`{a}` 与 `{b}`"),
                        );
                    }
                }
                let elem = self.infer.resolve(&lr);
                Ty::named("Range", vec![elem])
            }
            _ => Ty::Any,
        }
    }

    // ------------------------------ 方法调用 ------------------------------

    fn check_method_call(&mut self, recv_ty: &Ty, name: &str, arg_tys: &[Ty]) -> Ty {
        let resolved = self.infer.resolve(recv_ty);
        let base = match &resolved {
            Ty::Ref { inner, .. } => self.infer.resolve(inner),
            other => other.clone(),
        };
        // 1) 用户定义方法
        if let Ty::Named(tn, _) = &base {
            if let Some(m) = self.methods.get(tn).and_then(|ms| ms.get(name)).cloned() {
                let vars = self.fresh_vars(m.generics.len());
                let map: HashMap<String, Ty> = m
                    .generics
                    .iter()
                    .cloned()
                    .zip(vars.iter().cloned())
                    .collect();
                let self_ty = subst(&m.self_ty, &map);
                let params: Vec<Ty> = m.params.iter().map(|p| subst(p, &map)).collect();
                let ret = subst(&m.ret, &map);
                let _ = self.infer.unify(&self_ty, &base);
                self.check_call_args(name, &params, arg_tys);
                return ret;
            }
        }
        // 2) 内建方法
        match &base {
            Ty::Named(n, args) if n == "Vec" => {
                let elem = args.first().cloned().unwrap_or(Ty::Any);
                self.seq_method(name, &elem, arg_tys)
            }
            Ty::Named(n, args) if n == "Map" => {
                let k = args.first().cloned().unwrap_or(Ty::Any);
                let v = args.get(1).cloned().unwrap_or(Ty::Any);
                self.map_method(name, &k, &v, arg_tys)
            }
            Ty::Named(n, args) if n == "Set" => {
                let elem = args.first().cloned().unwrap_or(Ty::Any);
                self.set_method(name, &elem, arg_tys)
            }
            Ty::Array(e) | Ty::Slice(e) => self.seq_method(name, e, arg_tys),
            Ty::Str => self.str_method(name, arg_tys),
            Ty::Named(n, args) if n == "Chan" => {
                let elem = args.first().cloned().unwrap_or(Ty::Any);
                self.chan_method(name, &elem, arg_tys)
            }
            Ty::Named(n, args) if n == "Option" => {
                let elem = args.first().cloned().unwrap_or(Ty::Any);
                self.option_method(name, &elem, arg_tys)
            }
            Ty::Named(n, args) if n == "Result" => {
                let ok = args.first().cloned().unwrap_or(Ty::Any);
                let err = args.get(1).cloned().unwrap_or(Ty::Any);
                self.result_method(name, &ok, &err, arg_tys)
            }
            Ty::Int => match name {
                "abs" | "pow" | "min" | "max" | "count_ones" => Ty::Int,
                "to_string" => Ty::Str,
                _ => Ty::Any,
            },
            Ty::Float => self.float_method(name, arg_tys),
            Ty::Bool => match name {
                "to_string" => Ty::Str,
                _ => Ty::Any,
            },
            // 裸指针运算（`add`/`sub`/`read`/`write` 等）留到 unsafe 契约阶段细化
            Ty::Ptr { .. } => Ty::Any,
            Ty::Any | Ty::Var(_) => Ty::Any,
            Ty::Named(n, _) if matches!(n.as_str(), "Range" | "Seq") => Ty::Any,
            other => {
                self.diag("E-NO-METHOD", format!("类型 `{other}` 没有方法 `{name}`"));
                Ty::Any
            }
        }
    }

    /// 浮点内建方法（`f64`/`f32` 统一按 `f64` 语义）。
    fn float_method(&mut self, name: &str, arg_tys: &[Ty]) -> Ty {
        match name {
            "abs" | "sqrt" | "floor" | "ceil" | "round" | "trunc" | "fract" | "signum"
            | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "exp" | "ln" | "log2"
            | "log10" => Ty::Float,
            "pow" | "min" | "max" | "atan2" | "hypot" => {
                if arg_tys.is_empty() {
                    self.diag("E-ARITY", format!("`{name}` 需要 1 个参数"));
                } else {
                    let a = self.infer.resolve(&arg_tys[0]);
                    if !matches!(a, Ty::Float | Ty::Int | Ty::Any | Ty::Var(_)) {
                        self.diag(
                            "E-ARG-TYPE",
                            format!("`{name}` 的参数：期望 `浮点数`，得到 `{a}`"),
                        );
                    }
                }
                Ty::Float
            }
            "is_nan" | "is_infinite" | "is_finite" => Ty::Bool,
            "to_string" => Ty::Str,
            _ => {
                self.diag("E-NO-METHOD", format!("类型 `浮点数` 没有方法 `{name}`"));
                Ty::Any
            }
        }
    }

    /// 固定参数个数的内建方法：不匹配时报告 `E-ARITY` 并返回 `false`。
    fn expect_arity(&mut self, name: &str, want: usize, arg_tys: &[Ty]) -> bool {
        if arg_tys.len() == want {
            return true;
        }
        let msg = if want == 0 {
            format!("`{name}` 不接受参数")
        } else {
            format!("`{name}` 需要 {want} 个参数")
        };
        self.diag("E-ARITY", msg);
        false
    }

    /// `Map<K, V>` 内建方法：`len`/`is_empty`/`clear`/`insert`/`get`/`remove`/`contains`/`keys`/`values`。
    fn map_method(&mut self, name: &str, key: &Ty, val: &Ty, arg_tys: &[Ty]) -> Ty {
        match name {
            "len" => {
                self.expect_arity(name, 0, arg_tys);
                Ty::Int
            }
            "is_empty" => {
                self.expect_arity(name, 0, arg_tys);
                Ty::Bool
            }
            "clear" => {
                self.expect_arity(name, 0, arg_tys);
                Ty::Unit
            }
            "contains" | "contains_key" => {
                if self.expect_arity(name, 1, arg_tys) {
                    self.expect(key, &arg_tys[0], "E-ARG-TYPE", &format!("`{name}` 的键"));
                }
                Ty::Bool
            }
            "insert" => {
                if self.expect_arity(name, 2, arg_tys) {
                    self.expect(key, &arg_tys[0], "E-ARG-TYPE", "`insert` 的键");
                    self.expect(val, &arg_tys[1], "E-ARG-TYPE", "`insert` 的值");
                }
                Ty::Unit
            }
            "get" => {
                if self.expect_arity(name, 1, arg_tys) {
                    self.expect(key, &arg_tys[0], "E-ARG-TYPE", "`get` 的键");
                }
                Ty::named("Option", vec![val.clone()])
            }
            "remove" => {
                if self.expect_arity(name, 1, arg_tys) {
                    self.expect(key, &arg_tys[0], "E-ARG-TYPE", "`remove` 的键");
                }
                Ty::Unit
            }
            "keys" => {
                self.expect_arity(name, 0, arg_tys);
                Ty::named("Vec", vec![key.clone()])
            }
            "values" => {
                self.expect_arity(name, 0, arg_tys);
                Ty::named("Vec", vec![val.clone()])
            }
            _ => {
                let disp = match (self.infer.resolve(key), self.infer.resolve(val)) {
                    (Ty::Var(_), _) | (_, Ty::Var(_)) | (Ty::Any, _) | (_, Ty::Any) => {
                        "Map".to_string()
                    }
                    _ => Ty::named("Map", vec![key.clone(), val.clone()]).to_string(),
                };
                self.diag("E-NO-METHOD", format!("类型 `{disp}` 没有方法 `{name}`"));
                Ty::Any
            }
        }
    }

    /// `Set<T>` 内建方法：`len`/`is_empty`/`clear`/`insert`/`remove`/`contains`/`to_vec`。
    fn set_method(&mut self, name: &str, elem: &Ty, arg_tys: &[Ty]) -> Ty {
        match name {
            "len" => {
                self.expect_arity(name, 0, arg_tys);
                Ty::Int
            }
            "is_empty" => {
                self.expect_arity(name, 0, arg_tys);
                Ty::Bool
            }
            "clear" => {
                self.expect_arity(name, 0, arg_tys);
                Ty::Unit
            }
            "contains" => {
                if self.expect_arity(name, 1, arg_tys) {
                    self.expect(elem, &arg_tys[0], "E-ARG-TYPE", "`contains` 的参数");
                }
                Ty::Bool
            }
            "insert" => {
                if self.expect_arity(name, 1, arg_tys) {
                    self.expect(elem, &arg_tys[0], "E-ARG-TYPE", "`insert` 的参数");
                }
                Ty::Unit
            }
            "remove" => {
                if self.expect_arity(name, 1, arg_tys) {
                    self.expect(elem, &arg_tys[0], "E-ARG-TYPE", "`remove` 的参数");
                }
                Ty::Unit
            }
            "to_vec" => {
                self.expect_arity(name, 0, arg_tys);
                Ty::named("Vec", vec![elem.clone()])
            }
            _ => {
                let disp = match self.infer.resolve(elem) {
                    Ty::Var(_) | Ty::Any => "Set".to_string(),
                    _ => Ty::named("Set", vec![elem.clone()]).to_string(),
                };
                self.diag("E-NO-METHOD", format!("类型 `{disp}` 没有方法 `{name}`"));
                Ty::Any
            }
        }
    }

    fn seq_method(&mut self, name: &str, elem: &Ty, arg_tys: &[Ty]) -> Ty {
        match name {
            "len" | "capacity" => Ty::Int,
            "is_empty" => Ty::Bool,
            "push" => {
                if let Some(a) = arg_tys.first() {
                    self.expect(elem, a, "E-ARG-TYPE", "`push` 的参数");
                } else {
                    self.diag("E-ARITY", "`push` 需要 1 个参数");
                }
                Ty::Unit
            }
            "pop" | "first" | "last" | "get" => Ty::named("Option", vec![elem.clone()]),
            "remove" => elem.clone(),
            "contains" => {
                if let Some(a) = arg_tys.first() {
                    self.expect(elem, a, "E-ARG-TYPE", "`contains` 的参数");
                }
                Ty::Bool
            }
            "copy_from_slice" | "clear" | "push_str" | "sort" | "reverse" | "insert" | "swap"
            | "truncate" | "resize" | "extend" | "fill" => Ty::Unit,
            "clone" | "to_vec" => Ty::named("Vec", vec![elem.clone()]),
            "join" => Ty::Str,
            _ => Ty::Any,
        }
    }

    fn str_method(&mut self, name: &str, arg_tys: &[Ty]) -> Ty {
        match name {
            "len" => Ty::Int,
            "split" => {
                if let Some(a) = arg_tys.first() {
                    let r = self.infer.resolve(a);
                    if !matches!(r, Ty::Str | Ty::Char | Ty::Any | Ty::Var(_)) {
                        self.diag(
                            "E-ARG-TYPE",
                            format!("`split` 的参数：期望 `string` 或 `char`，得到 `{r}`"),
                        );
                    }
                }
                Ty::named("Vec", vec![Ty::Str])
            }
            "parse_i64" => Ty::named("Result", vec![Ty::Int, Ty::Str]),
            "parse_f64" => Ty::named("Result", vec![Ty::Float, Ty::Str]),
            "as_bytes" => Ty::Array(Box::new(Ty::Int)),
            "to_string" | "trim" | "trim_start" | "trim_end" | "to_lowercase" | "to_uppercase"
            | "as_str" | "repeat" | "slice" | "replace" => Ty::Str,
            "is_empty" | "contains" | "starts_with" | "ends_with" => Ty::Bool,
            "find" => Ty::named("Option", vec![Ty::Int]),
            "char_at" => Ty::named("Option", vec![Ty::Char]),
            "lines" | "split_whitespace" => Ty::named("Vec", vec![Ty::Str]),
            "chars" => Ty::named("Vec", vec![Ty::Char]),
            _ => Ty::Any,
        }
    }

    fn chan_method(&mut self, name: &str, elem: &Ty, arg_tys: &[Ty]) -> Ty {
        match name {
            "send" => {
                if let Some(a) = arg_tys.first() {
                    self.expect(elem, a, "E-ARG-TYPE", "`send` 的参数");
                } else {
                    self.diag("E-ARITY", "`send` 需要 1 个参数");
                }
                Ty::Unit
            }
            "recv" => elem.clone(),
            "close" => Ty::Unit,
            "len" | "capacity" => Ty::Int,
            "is_empty" => Ty::Bool,
            _ => Ty::Any,
        }
    }

    fn option_method(&mut self, name: &str, elem: &Ty, arg_tys: &[Ty]) -> Ty {
        match name {
            "unwrap" | "expect" => elem.clone(),
            "is_some" | "is_none" => Ty::Bool,
            "unwrap_or" => {
                if let Some(a) = arg_tys.first() {
                    self.expect(elem, a, "E-ARG-TYPE", "`unwrap_or` 的参数");
                }
                elem.clone()
            }
            "ok_or" => {
                let e = arg_tys.first().cloned().unwrap_or(Ty::Any);
                Ty::named("Result", vec![elem.clone(), e])
            }
            "clone" => Ty::named("Option", vec![elem.clone()]),
            _ => Ty::Any,
        }
    }

    fn result_method(&mut self, name: &str, ok: &Ty, err: &Ty, arg_tys: &[Ty]) -> Ty {
        match name {
            "unwrap" | "expect" => ok.clone(),
            "is_ok" | "is_err" => Ty::Bool,
            "unwrap_or" => {
                if let Some(a) = arg_tys.first() {
                    self.expect(ok, a, "E-ARG-TYPE", "`unwrap_or` 的参数");
                }
                ok.clone()
            }
            "ok" => Ty::named("Option", vec![ok.clone()]),
            "err" => Ty::named("Option", vec![err.clone()]),
            _ => Ty::Any,
        }
    }
}

fn generic_names(g: &Generics) -> Vec<String> {
    g.params
        .iter()
        .filter_map(|p| match p {
            GenericParam::Type { name, .. } => Some(name.clone()),
            GenericParam::Lifetime(_) => None,
        })
        .collect()
}

/// 去掉路径里的 turbofish 段：`Chan::<i64>::new` → `Chan::new`。
fn strip_turbofish(path: &str) -> String {
    let chars: Vec<char> = path.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if i + 2 < chars.len() && chars[i] == ':' && chars[i + 1] == ':' && chars[i + 2] == '<' {
            let mut depth = 0i32;
            let mut j = i + 2;
            while j < chars.len() {
                match chars[j] {
                    '<' => depth += 1,
                    '>' => {
                        depth -= 1;
                        if depth == 0 {
                            j += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            i = j;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}
