//! `.lin` checked 档的最小所有权/借用检查（v0 原型）
//!
//! 目标是在类型检查之后、运行之前，用一套**保守但可解释**的规则覆盖无 GC 侧
//! 最容易出错的几类内存问题：
//!
//! 1. 移动语义：非 `Copy` 值（`string`、`Vec`、含非 `Copy` 字段的结构体/枚举等）
//!    按值绑定、传参、返回、放入聚合字面量时视为**移动**；移动后再使用报
//!    `E-MOVE-USE`。
//! 2. 借用冲突：`&T` 可共享，`&mut T` 独占；同一变量同时存在可变借用与其他借用
//!    报 `E-BORROW-CONFLICT`，借用期间移动/赋值报 `E-MOVE-BORROWED` /
//!    `E-ASSIGN-BORROWED`，可变借用期间直接使用报 `E-USE-BORROWED-MUT`。
//! 3. 可变性：`&mut x` 与修改字段/下标/调用 `&mut self` 方法要求 `var` 绑定
//!    （或 `&mut` 参数 / `&mut self`），否则报 `E-BORROW-MUT-IMMUTABLE` /
//!    `E-METHOD-IMMUTABLE` / `E-ASSIGN-IMMUTABLE`。
//! 4. 循环内移动：在循环体内移动外层变量报 `E-MOVE-LOOP`（下一轮会用到已移动的值）。
//!
//! 原型边界（有意保守/简化）：
//! - NLL 近似：按函数内**最后使用行**释放借用；逃逸到闭包/聚合/调用实参/返回/赋值的
//!   变量标记为永不提前释放（仍按词法作用域结束），不做完整
//!   borrowck/生命周期推断；
//! - 引用 `&T`/`&mut T` 视为 `Copy`（借用仍绑定到作用域，因此不会漏报冲突）；
//! - 只做变量级移动，不做字段级部分移动；`match` 模式绑定默认按 `Copy` 宽松处理；
//! - 字符串插值 `"{x}"` 内部的变量引用不在 AST 中，不计入使用点；
//! - 生命周期检查为最小近似：函数返回引用时拒绝逃逸的局部借用（`E-BORROW-ESCAPE`），
//!   检查返回生命周期参数已声明（`E-LIFETIME-UNDECLARED`）、由输入引用绑定
//!   （`E-LIFETIME-UNBOUND`）且与来源一致（`E-LIFETIME-MISMATCH`）；跨函数经调用
//!   返回值传播一次来源（`f(&x)` 的结果视为借用 `x`）；不做区域约束求解；
//! - `proved` 证明义务尚未检查。

use std::collections::{HashMap, HashSet};

use linx_syntax::ast::*;

use crate::check::TypeDiag;
use crate::ty::Ty;

#[derive(Clone)]
struct VarState {
    copy: bool,
    mutable: bool,
    /// 被移动时的行号；`None` 表示仍可用。
    moved: Option<u32>,
    /// 已知的结构体类型名（用于字段级部分移动判断）。
    struct_name: Option<String>,
    /// 已按字段移动的字段 `(字段名, 行号)`。
    moved_fields: Vec<(String, u32)>,
}

/// 引用值的来源（用于返回逃逸与生命周期检查）。
#[derive(Clone)]
struct Origin {
    /// 被借用的基变量名（`&self.x` 记作 `self`）。
    place: String,
    /// 借用的是局部绑定（函数返回后会悬垂）。
    local: bool,
    /// 已知来源引用的生命周期名（不含 `'`）。
    lifetime: Option<String>,
}

#[derive(Clone)]
struct BorrowRec {
    place: String,
    mutable: bool,
    /// 若借用绑定到某个变量（`let r = &x`），记录借用者；临时借用为 `None`。
    borrower: Option<String>,
    line: u32,
    scope: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecvKind {
    Shared,
    Mut,
    Value,
    Mixed,
}

pub struct BorrowChecker<'m> {
    module: &'m Module,
    /// 结构体：泛型名列表 + 字段（名字, 类型）。
    structs: HashMap<String, (Vec<String>, Vec<(String, Type)>)>,
    /// 枚举：泛型名列表 + 每个变体的字段类型列表。
    enums: HashMap<String, (Vec<String>, Vec<Vec<Type>>)>,
    /// 类型别名：泛型名列表 + 目标类型。
    aliases: HashMap<String, (Vec<String>, Type)>,
    consts: HashMap<String, Type>,
    /// 本模块函数：参数类型 + 返回类型。
    fns: HashMap<String, (Vec<Type>, Type)>,
    /// 本模块方法（按名字）：接收者种类 + 返回类型。
    methods: HashMap<String, (RecvKind, Type)>,
    /// 本模块函数/方法（按名字）：参数类型（不含接收者）+ 返回类型。
    method_sigs: HashMap<String, (Vec<Type>, Type)>,
    scopes: Vec<HashMap<String, VarState>>,
    borrows: Vec<BorrowRec>,
    scope_depth: usize,
    /// 变量在函数内的最后使用行（`u32::MAX` = 逃逸，不提前释放）。
    last_use: HashMap<String, u32>,
    /// 当前函数的生命周期参数（不含 `'`）。
    fn_lifetimes: HashSet<String>,
    /// 当前函数的参数类型（含接收者 `self`）。
    param_types: HashMap<String, Type>,
    /// 当前函数返回类型（用于返回引用检查）。
    cur_ret: Option<Type>,
    /// 持有引用/借用的变量来源（`let r = &x` / `let r = f(&x)`）。
    var_origins: HashMap<String, Origin>,
    /// 闭包嵌套深度：闭包内的 `return` 不归属外层函数。
    closure_depth: u32,
    diags: Vec<TypeDiag>,
    cur_label: String,
    cur_line: u32,
}

/// 对 `.lin`（checked 档）模块做最小所有权/借用检查。
pub fn check_borrow(module: &Module) -> Vec<TypeDiag> {
    let mut c = BorrowChecker::new(module);
    c.collect();
    c.check_items();
    c.diags
}

impl<'m> BorrowChecker<'m> {
    fn new(module: &'m Module) -> Self {
        BorrowChecker {
            module,
            structs: HashMap::new(),
            enums: HashMap::new(),
            aliases: HashMap::new(),
            consts: HashMap::new(),
            fns: HashMap::new(),
            methods: HashMap::new(),
            method_sigs: HashMap::new(),
            scopes: vec![HashMap::new()],
            borrows: Vec::new(),
            scope_depth: 0,
            last_use: HashMap::new(),
            fn_lifetimes: HashSet::new(),
            param_types: HashMap::new(),
            cur_ret: None,
            var_origins: HashMap::new(),
            closure_depth: 0,
            diags: Vec::new(),
            cur_label: String::new(),
            cur_line: 0,
        }
    }

    // ------------------------------ 收集声明 ------------------------------

    fn collect(&mut self) {
        let items = &self.module.items;
        for item in items {
            if let ItemKind::TypeAlias(a) = &item.kind {
                self.aliases.insert(
                    a.name.clone(),
                    (generic_names(&a.generics), a.ty.clone()),
                );
            }
        }
        for item in items {
            match &item.kind {
                ItemKind::Struct(s) => {
                    self.structs.insert(
                        s.name.clone(),
                        (
                            generic_names(&s.generics),
                            s.fields
                                .iter()
                                .map(|f| (f.name.clone(), f.ty.clone()))
                                .collect(),
                        ),
                    );
                }
                ItemKind::Enum(e) => {
                    let variants = e
                        .variants
                        .iter()
                        .map(|v| match &v.fields {
                            VariantFields::Unit => Vec::new(),
                            VariantFields::Tuple(ts) => ts.clone(),
                            VariantFields::Struct(fs) => fs.iter().map(|f| f.ty.clone()).collect(),
                        })
                        .collect();
                    self.enums
                        .insert(e.name.clone(), (generic_names(&e.generics), variants));
                }
                ItemKind::Const(c) | ItemKind::Static(c) => {
                    self.consts.insert(c.name.clone(), c.ty.clone());
                }
                ItemKind::Fn(f) => {
                    self.fns.insert(f.name.clone(), fn_sig_types(f));
                }
                ItemKind::ExternBlock(b) => {
                    for e in &b.items {
                        let params: Vec<Type> = e
                            .params
                            .iter()
                            .filter_map(|p| match &p.kind {
                                ParamKind::Normal { ty, .. } => Some(ty.clone()),
                                ParamKind::Receiver(_) => None,
                            })
                            .collect();
                        let ret = e.ret.clone().unwrap_or(Type::Tuple(Vec::new()));
                        self.fns.insert(e.name.clone(), (params, ret));
                    }
                }
                _ => {}
            }
        }
        for item in items {
            if let ItemKind::Impl(im) = &item.kind {
                for m in &im.methods {
                    let kind = receiver_kind(&m.f);
                    let (params, ret) = fn_sig_types(&m.f);
                    self.method_sigs
                        .insert(m.f.name.clone(), (params, ret.clone()));
                    self.methods
                        .entry(m.f.name.clone())
                        .and_modify(|(k, r)| {
                            if *k != kind {
                                *k = RecvKind::Mixed;
                            }
                            *r = ret.clone();
                        })
                        .or_insert((kind, ret));
                }
            }
        }
    }

    // ------------------------------ 诊断与作用域 ------------------------------

    fn diag_at(&mut self, code: &'static str, line: u32, msg: impl Into<String>) {
        self.diags.push(TypeDiag {
            code,
            context: self.cur_label.clone(),
            line,
            message: msg.into(),
        });
    }

    fn push_scope(&mut self) {
        self.scope_depth += 1;
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        let depth = self.scope_depth;
        self.borrows.retain(|b| b.scope < depth);
        self.scopes.pop();
        self.scope_depth = self.scope_depth.saturating_sub(1);
    }

    fn bind_var(&mut self, name: String, state: VarState) {
        if let Some(s) = self.scopes.last_mut() {
            s.insert(name, state);
        }
    }

    fn lookup_var(&self, name: &str) -> Option<&VarState> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    fn lookup_var_mut(&mut self, name: &str) -> Option<&mut VarState> {
        for s in self.scopes.iter_mut().rev() {
            if s.contains_key(name) {
                return s.get_mut(name);
            }
        }
        None
    }

    fn snapshot(&self) -> Vec<HashMap<String, VarState>> {
        self.scopes.clone()
    }

    fn restore(&mut self, snap: &[HashMap<String, VarState>]) {
        self.scopes = snap.to_vec();
    }

    /// 分支汇合：基线上任一分支移动过的外层变量，汇合后视为已移动（保守）。
    fn merge_branches(
        &mut self,
        base: &[HashMap<String, VarState>],
        branches: &[Vec<HashMap<String, VarState>>],
    ) {
        self.scopes = base.to_vec();
        for (idx, bscope) in base.iter().enumerate() {
            for (name, bstate) in bscope {
                let mut moved = bstate.moved;
                let mut fields = bstate.moved_fields.clone();
                for br in branches {
                    if let Some(v) = br.get(idx).and_then(|s| s.get(name)) {
                        if v.moved.is_some() {
                            moved = moved.or(v.moved);
                        }
                        for (f, l) in &v.moved_fields {
                            if !fields.iter().any(|(x, _)| x == f) {
                                fields.push((f.clone(), *l));
                            }
                        }
                    }
                }
                if let Some(v) = self.scopes.get_mut(idx).and_then(|s| s.get_mut(name)) {
                    v.moved = moved;
                    v.moved_fields = fields;
                }
            }
        }
    }

    /// 释放临时借用，以及借用者已移动或已过最后使用点（NLL 近似）的借用记录。
    fn end_of_stmt(&mut self) {
        let cur = self.cur_line;
        let scopes = &self.scopes;
        let last_use = &self.last_use;
        self.borrows.retain(|b| match &b.borrower {
            None => false,
            Some(v) => {
                let moved = scopes
                    .iter()
                    .rev()
                    .find_map(|s| s.get(v))
                    .map_or(false, |st| st.moved.is_some());
                if moved {
                    return false;
                }
                match last_use.get(v) {
                    Some(&last) if last != u32::MAX && cur >= last => false,
                    _ => true,
                }
            }
        });
    }

    fn drop_temp_borrows(&mut self) {
        self.borrows.retain(|b| b.borrower.is_some());
    }

    fn has_any_borrow(&self, place: &str) -> Option<(bool, u32)> {
        self.borrows
            .iter()
            .find(|b| b.place == place)
            .map(|b| (b.mutable, b.line))
    }

    fn has_mut_borrow(&self, place: &str) -> Option<u32> {
        self.borrows
            .iter()
            .find(|b| b.place == place && b.mutable)
            .map(|b| b.line)
    }

    // ------------------------------ 借用/移动操作 ------------------------------

    fn add_borrow(&mut self, place: &str, mutable: bool, borrower: Option<String>, line: u32) {
        let Some(v) = self.lookup_var(place).cloned() else {
            return; // 常量/外部符号：不跟踪
        };
        if let Some(ml) = v.moved {
            self.diag_at(
                "E-MOVE-BORROW",
                line,
                format!("变量 `{place}` 在第 {ml} 行已被移动，不能借用；处理：先重新绑定或改用 `&` 传参"),
            );
            return;
        }
        if mutable && !v.mutable {
            self.diag_at(
                "E-BORROW-MUT-IMMUTABLE",
                line,
                format!("不能可变借用不可变绑定 `{place}`；处理：用 `var {place}` 声明"),
            );
            return;
        }
        if let Some(b) = self
            .borrows
            .iter()
            .find(|b| b.place == place && (mutable || b.mutable))
        {
            let existing = if b.mutable { "可变借用" } else { "不可变借用" };
            let want = if mutable { "可变" } else { "共享" };
            let eline = b.line;
            self.diag_at(
                "E-BORROW-CONFLICT",
                line,
                format!(
                    "变量 `{place}` 在第 {eline} 行已有{existing}，不能再{want}借用；处理：缩小借用作用域，或改用克隆"
                ),
            );
            return;
        }
        self.borrows.push(BorrowRec {
            place: place.to_string(),
            mutable,
            borrower,
            line,
            scope: self.scope_depth,
        });
    }

    fn check_use(&mut self, name: &str, line: u32) {
        let Some(v) = self.lookup_var(name).cloned() else {
            return;
        };
        if let Some(ml) = v.moved {
            self.diag_at(
                "E-MOVE-USE",
                line,
                format!(
                    "变量 `{name}` 在第 {ml} 行已被移动，之后不能再次使用；处理：改用借用 `&{name}` 或 `.clone()`"
                ),
            );
            return;
        }
        if !v.moved_fields.is_empty() {
            let fields: Vec<String> = v.moved_fields.iter().map(|(f, _)| f.clone()).collect();
            self.diag_at(
                "E-MOVE-USE",
                line,
                format!(
                    "结构体 `{name}` 的字段 {} 已被部分移动，不能整体使用；处理：只使用未移动字段或改用借用",
                    fields.join("、")
                ),
            );
            return;
        }
        if let Some(bl) = self.has_mut_borrow(name) {
            self.diag_at(
                "E-USE-BORROWED-MUT",
                line,
                format!(
                    "变量 `{name}` 在第 {bl} 行被可变借用，借用期间不能直接使用；处理：通过引用访问或缩小借用作用域"
                ),
            );
        }
    }

    fn move_var(&mut self, name: &str, line: u32) {
        let Some(v) = self.lookup_var(name).cloned() else {
            return;
        };
        if v.copy {
            self.check_use(name, line);
            return;
        }
        if let Some(ml) = v.moved {
            self.diag_at(
                "E-MOVE-USE",
                line,
                format!(
                    "变量 `{name}` 在第 {ml} 行已被移动，之后不能再次使用；处理：改用借用 `&{name}` 或 `.clone()`"
                ),
            );
            return;
        }
        if !v.moved_fields.is_empty() {
            self.diag_at(
                "E-MOVE-USE",
                line,
                format!(
                    "变量 `{name}` 的字段已被部分移动，不能整体移动；处理：只移动未移动字段或改用借用"
                ),
            );
            return;
        }
        if let Some((_, bl)) = self.has_any_borrow(name) {
            self.diag_at(
                "E-MOVE-BORROWED",
                line,
                format!("变量 `{name}` 在第 {bl} 行被借用，借用期间不能移动；处理：先结束借用或改用克隆"),
            );
            return;
        }
        if let Some(vs) = self.lookup_var_mut(name) {
            vs.moved = Some(line);
        }
    }

    fn struct_field_is_copy(&self, struct_name: &str, field: &str) -> Option<bool> {
        let (_, fields) = self.structs.get(struct_name)?;
        let (_, ty) = fields.iter().find(|(n, _)| n == field)?;
        Some(self.type_is_copy(ty))
    }

    /// 若 `var.field` 是已知结构体的非 Copy 字段，按字段级部分移动处理并返回 true。
    fn try_move_field(&mut self, var: &str, field: &str, line: u32) -> bool {
        let Some(v) = self.lookup_var(var).cloned() else {
            return false;
        };
        let Some(sname) = v.struct_name.clone() else {
            return false;
        };
        let Some(is_copy) = self.struct_field_is_copy(&sname, field) else {
            return false;
        };
        if is_copy {
            return false;
        }
        if let Some(ml) = v.moved {
            self.diag_at(
                "E-MOVE-USE",
                line,
                format!("变量 `{var}` 在第 {ml} 行已被移动，不能移动字段 `{field}`"),
            );
            return true;
        }
        if let Some((_, ml)) = v.moved_fields.iter().find(|(f, _)| f == field).cloned() {
            self.diag_at(
                "E-MOVE-USE",
                line,
                format!(
                    "结构体 `{var}` 的字段 `{field}` 在第 {ml} 行已被移动，之后不能再次使用；处理：改用借用或克隆"
                ),
            );
            return true;
        }
        if let Some((_, bl)) = self.has_any_borrow(var) {
            self.diag_at(
                "E-MOVE-BORROWED",
                line,
                format!("变量 `{var}` 在第 {bl} 行被借用，借用期间不能移动字段 `{field}`"),
            );
            return true;
        }
        if let Some(vs) = self.lookup_var_mut(var) {
            vs.moved_fields.push((field.to_string(), line));
        }
        true
    }

    fn check_value_expr(&mut self, e: &Expr) {
        if let Expr::Path(name) = e {
            if self.lookup_var(name).is_some() {
                self.move_var(name, self.cur_line);
                return;
            }
        }
        if let Expr::Field { recv, name } = e {
            if let Expr::Path(var) = recv.as_ref() {
                if self.try_move_field(var, name, self.cur_line) {
                    return;
                }
            }
        }
        self.check_expr(e);
    }

    fn place_base<'a>(&self, e: &'a Expr) -> Option<&'a str> {
        match e {
            Expr::Path(n) => Some(n.as_str()),
            Expr::Field { recv, .. } | Expr::TupleIndex { recv, .. } => self.place_base(recv),
            Expr::Index { recv, .. } => self.place_base(recv),
            Expr::Unary { op, expr } if op == "*" => self.place_base(expr),
            _ => None,
        }
    }

    /// 检查“位置表达式”内部的子表达式（下标、被解引用的引用），但不把基变量当值使用。
    fn check_place(&mut self, e: &Expr) {
        match e {
            Expr::Path(_) => {}
            Expr::Field { recv, .. } | Expr::TupleIndex { recv, .. } => self.check_place(recv),
            Expr::Index { recv, index } => {
                self.check_place(recv);
                self.check_expr(index);
            }
            Expr::Unary { op, expr } if op == "*" => self.check_expr(expr),
            other => self.check_expr(other),
        }
    }

    fn borrow_from_unary(
        &mut self,
        op: &str,
        inner: &Expr,
        borrower: Option<String>,
        line: u32,
    ) {
        let mutable = op == "&mut";
        self.check_place(inner);
        if let Some(base) = self.place_base(inner).map(|s| s.to_string()) {
            self.add_borrow(&base, mutable, borrower, line);
        } else {
            self.check_expr(inner);
        }
    }

    // ------------------------------ 条目与函数 ------------------------------

    fn check_items(&mut self) {
        let items = self.module.items.clone();
        for item in &items {
            match &item.kind {
                ItemKind::Fn(f) => {
                    self.check_fn(f, format!("fn {}", f.name));
                }
                ItemKind::Impl(im) => {
                    let self_name = match &im.self_ty {
                        Type::Named { path, .. } => path.clone(),
                        _ => "?".to_string(),
                    };
                    for m in &im.methods {
                        self.check_fn(&m.f, format!("impl {self_name}::{}", m.f.name));
                    }
                }
                _ => {}
            }
        }
    }

    fn check_fn(&mut self, f: &FnItem, label: String) {
        self.scopes = vec![HashMap::new()];
        self.borrows.clear();
        self.scope_depth = 0;
        self.cur_label = label;
        self.cur_line = f.line;
        self.last_use.clear();
        self.fn_lifetimes.clear();
        self.param_types.clear();
        self.var_origins.clear();
        self.closure_depth = 0;
        self.cur_ret = f.ret.clone();
        for g in &f.generics.params {
            if let GenericParam::Lifetime(lt) = g {
                self.fn_lifetimes.insert(lt.clone());
            }
        }
        collect_last_uses_block(&f.body, f.line, &mut self.last_use);
        for p in &f.params {
            match &p.kind {
                ParamKind::Receiver(recv) => {
                    let mutable = recv.starts_with("mut ")
                        || (recv.starts_with('&') && recv.contains("mut"));
                    let recv_lt = recv.find('\'').and_then(|i| {
                        let rest = &recv[i + 1..];
                        let name: String = rest
                            .chars()
                            .take_while(|c| c.is_alphanumeric() || *c == '_')
                            .collect();
                        if name.is_empty() { None } else { Some(name) }
                    });
                    self.param_types.insert(
                        "self".to_string(),
                        Type::Ref {
                            lifetime: recv_lt,
                            mutable,
                            inner: Box::new(Type::Named {
                                path: "Self".to_string(),
                                args: Vec::new(),
                            }),
                        },
                    );
                    self.bind_var(
                        "self".to_string(),
                        VarState {
                            copy: true,
                            mutable,
                            moved: None,
                            struct_name: None,
                            moved_fields: Vec::new(),
                        },
                    );
                }
                ParamKind::Normal { name, ty } => {
                    let copy = self.type_is_copy(ty);
                    let mutable = matches!(
                        ty,
                        Type::Ref { mutable: true, .. } | Type::Ptr { mutable: true, .. }
                    );
                    self.param_types.insert(name.clone(), ty.clone());
                    self.bind_var(
                        name.clone(),
                        VarState {
                            copy,
                            mutable,
                            moved: None,
                            struct_name: type_struct_name(ty),
                            moved_fields: Vec::new(),
                        },
                    );
                }
            }
        }
        self.check_fn_lifetimes(f);
        self.check_block(&f.body);
        if let (Some(t), Some(line)) = (&f.body.tail, f.body.tail_line) {
            self.cur_line = line;
            self.check_return_expr(t, line);
        }
    }

    /// 参数/返回类型中的生命周期必须声明；返回生命周期必须由输入引用绑定。
    fn check_fn_lifetimes(&mut self, f: &FnItem) {
        let line = f.line;
        // 参数与接收者上出现的显式生命周期必须在泛型参数中声明（`'static` 除外）。
        let mut seen: Vec<String> = Vec::new();
        for t in self.param_types.values() {
            collect_ref_lifetimes(t, &mut seen);
        }
        seen.sort();
        seen.dedup();
        for lt in &seen {
            if lt != "static" && !self.fn_lifetimes.contains(lt) {
                self.diag_at(
                    "E-LIFETIME-UNDECLARED",
                    line,
                    format!("参数类型使用了未声明的生命周期 `'{lt}`；处理：在函数泛型参数中声明 `'{lt}`"),
                );
            }
        }
        let Some(ret) = &f.ret else { return };
        let Some(Type::Ref { lifetime: Some(rl), .. }) = first_ref_type(ret) else {
            return;
        };
        if rl == "static" {
            return;
        }
        if !self.fn_lifetimes.contains(rl) {
            self.diag_at(
                "E-LIFETIME-UNDECLARED",
                line,
                format!("返回类型使用了未声明的生命周期 `'{rl}`；处理：在函数泛型参数中声明 `'{rl}`"),
            );
            return;
        }
        let bound = self.param_types.values().any(|t| {
            matches!(t, Type::Ref { lifetime: Some(l), .. } if l == rl)
        });
        if !bound {
            self.diag_at(
                "E-LIFETIME-UNBOUND",
                line,
                format!(
                    "返回生命周期 `'{rl}` 没有出现在任何输入引用参数上；处理：为来源参数标注 `&'{rl}` 或缩短返回生命周期"
                ),
            );
        }
    }

    // --------------------- 引用来源、返回逃逸与生命周期 ---------------------

    /// 基变量作为被借用位置时的来源分类。
    fn place_origin(&self, place: &str) -> Option<Origin> {
        if place == "self" {
            let lt = match self.param_types.get("self") {
                Some(Type::Ref { lifetime, .. }) => lifetime.clone(),
                _ => None,
            };
            return Some(Origin {
                place: "self".to_string(),
                local: false,
                lifetime: lt,
            });
        }
        if let Some(pt) = self.param_types.get(place) {
            return match pt {
                Type::Ref { lifetime, .. } => Some(Origin {
                    place: place.to_string(),
                    local: false,
                    lifetime: lifetime.clone(),
                }),
                _ => Some(Origin {
                    place: place.to_string(),
                    local: true,
                    lifetime: None,
                }),
            };
        }
        if self.lookup_var(place).is_some() {
            return Some(Origin {
                place: place.to_string(),
                local: true,
                lifetime: None,
            });
        }
        None
    }

    fn callee_sig(&self, callee: &Expr) -> Option<(Vec<Type>, Type)> {
        let Expr::Path(p) = callee else { return None };
        if let Some(sig) = self.method_sigs.get(p) {
            return Some(sig.clone());
        }
        let base = p.rsplit("::").next().unwrap_or(p.as_str());
        if let Some(sig) = self.fns.get(p) {
            return Some(sig.clone());
        }
        if let Some(sig) = self.method_sigs.get(base) {
            return Some(sig.clone());
        }
        self.fns.get(base).cloned()
    }

    /// 表达式产生的引用来源（`&x`、引用变量、返回引用的调用/方法、`Some(&x)` 等）。
    fn expr_origin(&self, e: &Expr) -> Option<Origin> {
        match e {
            Expr::Unary { op, expr } if op == "&" || op == "&mut" => {
                let base = self.place_base(expr)?;
                self.place_origin(base)
            }
            Expr::Path(name) => {
                if let Some(o) = self.var_origins.get(name) {
                    return Some(o.clone());
                }
                match self.param_types.get(name) {
                    Some(Type::Ref { lifetime, .. }) => Some(Origin {
                        place: name.clone(),
                        local: false,
                        lifetime: lifetime.clone(),
                    }),
                    _ => None,
                }
            }
            Expr::Call { callee, args } => {
                if let Expr::Path(p) = callee.as_ref() {
                    if matches!(p.as_str(), "Some" | "Ok" | "Err") {
                        return args.first().and_then(|a| self.expr_origin(a));
                    }
                }
                let sig = self.callee_sig(callee)?;
                let Type::Ref { .. } = first_ref_type(&sig.1)? else {
                    return None;
                };
                let idx = self.ret_source_index(&sig)?;
                let arg = args.get(idx)?;
                if let Some(o) = self.expr_origin(arg) {
                    return Some(o);
                }
                if let Expr::Path(name) = arg {
                    return self.place_origin(name);
                }
                None
            }
            Expr::MethodCall { recv, name, .. } => {
                let sig = self.method_sigs.get(name)?;
                if first_ref_type(&sig.1).is_none() {
                    return None;
                }
                match recv.as_ref() {
                    Expr::Path(name) => self.place_origin(name),
                    _ => self.expr_origin(recv),
                }
            }
            Expr::Cast { expr, .. } => self.expr_origin(expr),
            _ => None,
        }
    }

    /// 返回引用来自哪个输入参数下标（显式生命周期优先，其次第一个引用参数）。
    fn ret_source_index(&self, sig: &(Vec<Type>, Type)) -> Option<usize> {
        let Some(Type::Ref { lifetime, .. }) = first_ref_type(&sig.1) else {
            return None;
        };
        if let Some(rl) = lifetime {
            if let Some(i) = sig
                .0
                .iter()
                .position(|t| matches!(t, Type::Ref { lifetime: Some(l), .. } if l == rl))
            {
                return Some(i);
            }
        }
        sig.0
            .iter()
            .position(|t| matches!(t, Type::Ref { .. }))
    }

    fn bind_origin_from(&mut self, name: &str, init: Option<&Expr>) {
        match init.and_then(|e| self.expr_origin(e)) {
            Some(o) => {
                self.var_origins.insert(name.to_string(), o);
            }
            None => {
                self.var_origins.remove(name);
            }
        }
    }

    /// 检查 `return e` / 尾表达式 `e`：局部借用不能逃逸，生命周期要与来源一致。
    fn check_return_expr(&mut self, e: &Expr, line: u32) {
        if self.closure_depth > 0 {
            return;
        }
        let Some(ret) = self.cur_ret.clone() else { return };
        let Some(Type::Ref { lifetime: ret_lt, .. }) = first_ref_type(&ret) else {
            return;
        };
        let origin = self.expr_origin(e);
        if let Some(o) = &origin {
            if o.local {
                self.diag_at(
                    "E-BORROW-ESCAPE",
                    line,
                    format!(
                        "返回了对局部变量 `{}` 的引用，函数返回后引用会悬垂；处理：返回拥有所有权的值或让调用方传入引用",
                        o.place
                    ),
                );
                return;
            }
        } else if matches!(e, Expr::Unary { op, .. } if op == "&" || op == "&mut") {
            self.diag_at(
                "E-BORROW-ESCAPE",
                line,
                "返回了对临时值的引用，函数返回后引用会悬垂；处理：把值绑定到调用方持有的变量",
            );
            return;
        }
        if let Some(rl) = ret_lt {
            if rl != "static" && self.fn_lifetimes.contains(rl) {
                if let Some(o) = &origin {
                    if o.lifetime.as_deref() != Some(rl.as_str()) {
                        let shown = o
                            .lifetime
                            .as_ref()
                            .map(|l| format!("'{l}"))
                            .unwrap_or_else(|| "（未标注）".to_string());
                        self.diag_at(
                            "E-LIFETIME-MISMATCH",
                            line,
                            format!(
                                "返回引用的生命周期 `'{rl}` 与来源 `{}` 的借用 {shown} 不一致；处理：为来源参数标注 `'{rl}` 或调整返回生命周期",
                                o.place
                            ),
                        );
                    }
                }
            }
        }
    }

    // ------------------------------ 语句与块 ------------------------------

    fn check_block(&mut self, b: &Block) {
        self.push_scope();
        for s in &b.stmts {
            self.cur_line = s.line;
            self.check_stmt(&s.stmt);
        }
        if let Some(t) = &b.tail {
            if let Some(line) = b.tail_line {
                self.cur_line = line;
            }
            self.check_value_expr(t);
            self.end_of_stmt();
        }
        self.pop_scope();
    }

    fn check_stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let { pat, ty, init, .. } => {
                self.check_binding(pat, ty.as_ref(), Some(init), false);
            }
            Stmt::Var { pat, ty, init, .. } => {
                self.check_binding(pat, ty.as_ref(), init.as_ref(), true);
            }
            Stmt::Assign { target, op, value } => self.check_assign(target, op, value),
            Stmt::While { cond, body, .. } => {
                self.check_expr(cond);
                self.drop_temp_borrows();
                self.check_loop_body(body);
            }
            Stmt::WhileLet { pat, value, body } => {
                self.check_value_expr(value);
                self.drop_temp_borrows();
                self.push_scope();
                self.bind_pattern_simple(pat);
                self.check_loop_body(body);
                self.pop_scope();
            }
            Stmt::ForIn { pat, iter, body } => {
                self.check_value_expr(iter);
                self.drop_temp_borrows();
                self.push_scope();
                self.bind_pattern_simple(pat);
                self.check_loop_body(body);
                self.pop_scope();
            }
            Stmt::ForC {
                init_name,
                init,
                cond,
                step,
                body,
                ..
            } => {
                self.push_scope();
                self.check_expr(init);
                let copy = self.infer_copy(init);
                if !init_name.is_empty() {
                    self.bind_var(
                        init_name.clone(),
                           VarState {
                        copy,
                        mutable: true,
                        moved: None,
                        struct_name: None,
                        moved_fields: Vec::new(),
                    },
                    );
                }
                self.check_expr(cond);
                self.check_expr(step);
                self.drop_temp_borrows();
                self.check_loop_body(body);
                self.pop_scope();
            }
            Stmt::Expr(e) => self.check_expr(e),
        }
        self.end_of_stmt();
    }

    fn check_binding(
        &mut self,
        pat: &Pattern,
        ty: Option<&Type>,
        init: Option<&Expr>,
        mutable: bool,
    ) {
        let line = self.cur_line;
        // 直接绑定借用：`let r = &x` / `var r = &mut x` → 借用持续到块结束
        if let (Pattern::Ident(name), Some(Expr::Unary { op, expr })) = (pat, init) {
            if op == "&" || op == "&mut" {
                let copy = ty.map_or(true, |t| self.type_is_copy(t));
                self.borrow_from_unary(op, expr, Some(name.clone()), line);
                // 通过 `&mut` 引用可以修改所指内容（类似 Rust 中 `r[0] = ...`），
                // 但绑定本身是否可重新赋值仍由类型检查器的 `let`/`var` 规则判定。
                let can_write_through = mutable || op == "&mut";
                self.bind_var(
                    name.clone(),
                    VarState {
                        copy,
                        mutable: can_write_through,
                        moved: None,
                        struct_name: None,
                        moved_fields: Vec::new(),
                    },
                );
                self.bind_origin_from(name, init);
                return;
            }
        }
        let copy = match ty {
            Some(t) => self.type_is_copy(t),
            None => init.map_or(true, |e| self.infer_copy(e)),
        };
        let struct_name = ty.and_then(type_struct_name).or_else(|| match init {
            Some(Expr::StructLit { path, .. }) => Some(path.clone()),
            Some(Expr::Path(n)) => self.lookup_var(n).and_then(|v| v.struct_name.clone()),
            _ => None,
        });
        if let Some(e) = init {
            match pat {
                Pattern::Ident(_) => self.check_value_expr(e),
                _ => {
                    // 解构：若初始化表达式是变量且非 Copy，整体视为移动
                    if let Expr::Path(n) = e {
                        if self.lookup_var(n).map_or(false, |v| !v.copy) {
                            self.move_var(n, line);
                        } else {
                            self.check_expr(e);
                        }
                    } else {
                        self.check_expr(e);
                    }
                }
            }
        }
        self.bind_pattern_with_copy(pat, copy, mutable);
        if let (Pattern::Ident(name), Some(sn)) = (pat, struct_name) {
            if let Some(vs) = self.lookup_var_mut(name) {
                vs.struct_name = Some(sn);
            }
        }
        if let Pattern::Ident(name) = pat {
            self.bind_origin_from(name, init);
        }
    }

    fn bind_pattern_with_copy(&mut self, pat: &Pattern, copy: bool, mutable: bool) {
        match pat {
            Pattern::Ident(name) => {
                if name != "_" {
                    self.bind_var(
                        name.clone(),
                        VarState {
                            copy,
                            mutable,
                            moved: None,
                            struct_name: None,
                            moved_fields: Vec::new(),
                        },
                    );
                }
            }
            Pattern::Wild | Pattern::Lit(_) => {}
            Pattern::Tuple(ps) | Pattern::Variant { fields: ps, .. } => {
                for p in ps {
                    // 元素级 Copy 分类未做：按 Copy 宽松处理，避免误报
                    self.bind_pattern_with_copy(p, true, mutable);
                }
            }
            Pattern::Struct { fields, .. } => {
                for (_, p) in fields {
                    if let Some(p) = p {
                        self.bind_pattern_with_copy(p, true, mutable);
                    }
                }
            }
        }
    }

    fn bind_pattern_simple(&mut self, pat: &Pattern) {
        self.bind_pattern_with_copy(pat, true, false);
    }

    fn check_assign(&mut self, target: &Expr, op: &str, value: &Expr) {
        let line = self.cur_line;
        match target {
            Expr::Path(name) => {
                if let Some(v) = self.lookup_var(name).cloned() {
                    if op != "=" {
                        if let Some(ml) = v.moved {
                            self.diag_at(
                                "E-MOVE-USE",
                                line,
                                format!("变量 `{name}` 在第 {ml} 行已被移动，不能做 `{op}` 赋值"),
                            );
                        }
                    }
                    if let Some((_, bl)) = self.has_any_borrow(name) {
                        self.diag_at(
                            "E-ASSIGN-BORROWED",
                            line,
                            format!("变量 `{name}` 在第 {bl} 行被借用，借用期间不能赋值"),
                        );
                    }
                    // 重新绑定借用：`r = &x` / `r = &mut x`
                    if let Expr::Unary { op: bop, expr } = value {
                        if bop == "&" || bop == "&mut" {
                            self.borrow_from_unary(bop, expr, Some(name.clone()), line);
                            if let Some(vs) = self.lookup_var_mut(name) {
                                vs.moved = None;
                                vs.moved_fields.clear();
                            }
                            self.bind_origin_from(name, Some(value));
                            return;
                        }
                    }
                    self.check_value_expr(value);
                    if let Some(vs) = self.lookup_var_mut(name) {
                        vs.moved = None;
                        vs.moved_fields.clear();
                    }
                    self.bind_origin_from(name, Some(value));
                } else {
                    self.check_expr(value);
                }
            }
            _ => {
                let target_field = match target {
                    Expr::Field { name, .. } => Some(name.clone()),
                    _ => None,
                };
                if let Some(base) = self.place_base(target).map(|s| s.to_string()) {
                    if let Some(v) = self.lookup_var(&base).cloned() {
                        if let Some(ml) = v.moved {
                            self.diag_at(
                                "E-MOVE-USE",
                                line,
                                format!("变量 `{base}` 在第 {ml} 行已被移动，不能修改其字段/元素"),
                            );
                        }
                        if op != "=" {
                            if let Some(fname) = &target_field {
                                if let Some((_, ml)) =
                                    v.moved_fields.iter().find(|(f, _)| f == fname).cloned()
                                {
                                    self.diag_at(
                                        "E-MOVE-USE",
                                        line,
                                        format!(
                                            "结构体 `{base}` 的字段 `{fname}` 在第 {ml} 行已被移动，不能做 `{op}` 赋值"
                                        ),
                                    );
                                }
                            }
                        }
                        if !v.mutable {
                            self.diag_at(
                                "E-ASSIGN-IMMUTABLE",
                                line,
                                format!(
                                    "`{base}` 是不可变绑定，不能修改其字段/元素；处理：用 `var {base}` 声明"
                                ),
                            );
                        }
                        if let Some((_, bl)) = self.has_any_borrow(&base) {
                            self.diag_at(
                                "E-ASSIGN-BORROWED",
                                line,
                                format!("变量 `{base}` 在第 {bl} 行被借用，借用期间不能修改"),
                            );
                        }
                    }
                    self.check_place(target);
                    self.check_value_expr(value);
                    if op == "=" {
                        if let Some(fname) = &target_field {
                            if let Some(vs) = self.lookup_var_mut(&base) {
                                vs.moved_fields.retain(|(f, _)| f != fname);
                            }
                        }
                    }
                } else {
                    self.check_place(target);
                    self.check_value_expr(value);
                }
            }
        }
    }

    fn check_loop_body(&mut self, body: &Block) {
        let before: HashMap<String, (Option<u32>, Vec<(String, u32)>)> = self
            .scopes
            .iter()
            .flat_map(|s| {
                s.iter()
                    .map(|(k, v)| (k.clone(), (v.moved, v.moved_fields.clone())))
            })
            .collect();
        self.check_block(body);
        let after: HashMap<String, (Option<u32>, Vec<(String, u32)>)> = self
            .scopes
            .iter()
            .flat_map(|s| {
                s.iter()
                    .map(|(k, v)| (k.clone(), (v.moved, v.moved_fields.clone())))
            })
            .collect();
        let mut reports = Vec::new();
        for (name, (bm, bf)) in &before {
            if let Some((am, af)) = after.get(name) {
                if bm.is_none() {
                    if let Some(line) = am {
                        reports.push((name.clone(), *line));
                        continue;
                    }
                }
                if let Some((_, line)) = af
                    .iter()
                    .find(|(f, _)| !bf.iter().any(|(x, _)| x == f))
                {
                    reports.push((name.clone(), *line));
                }
            }
        }
        for (name, line) in reports {
            self.diag_at(
                "E-MOVE-LOOP",
                line,
                format!(
                    "变量 `{name}` 在循环体内被移动，下一轮迭代会再次使用已移动的值；处理：在循环内重新绑定、改用借用或克隆"
                ),
            );
        }
    }

    // ------------------------------ 表达式 ------------------------------

    fn check_call_args(&mut self, args: &[Expr]) {
        for a in args {
            self.check_value_expr(a);
        }
    }

    fn method_recv_kind(&self, name: &str) -> Option<RecvKind> {
        self.methods.get(name).map(|(k, _)| *k)
    }

    fn method_mutating(&self, name: &str) -> bool {
        match self.method_recv_kind(name) {
            Some(RecvKind::Mut) => true,
            Some(_) => false,
            None => matches!(
                name,
                "push"
                    | "pop"
                    | "sort"
                    | "reverse"
                    | "clear"
                    | "copy_from_slice"
                    | "push_str"
                    | "insert"
                    | "remove"
                    | "truncate"
                    | "resize"
                    | "swap"
                    | "extend"
                    | "fill"
                    | "set"
                    | "sort_by"
            ),
        }
    }

    fn check_method_call(&mut self, recv: &Expr, name: &str, args: &[Expr]) {
        let line = self.cur_line;
        let mark = self.borrows.len();
        // 先求值实参：保留实参之间的临时借用（如 `f(&x, &mut x)` 冲突）
        self.check_call_args(args);
        // 进入接收者检查前释放实参求值产生的临时借用（近似两阶段借用，允许 `v.push(v.len())`）
        self.borrows.truncate(mark);

        // 按值接收者的方法（`self`）：移动接收者
        if self.method_recv_kind(name) == Some(RecvKind::Value) {
            if let Some(base) = self.place_base(recv).map(|s| s.to_string()) {
                self.move_var(&base, line);
            } else {
                self.check_expr(recv);
            }
            return;
        }

        let mutating = self.method_mutating(name);
        if let Some(base) = self.place_base(recv).map(|s| s.to_string()) {
            if let Some(v) = self.lookup_var(&base).cloned() {
                if let Expr::Field { name: fname, .. } = recv {
                    if let Some((_, ml)) = v
                        .moved_fields
                        .iter()
                        .find(|(f, _)| f == fname)
                        .cloned()
                    {
                        self.diag_at(
                            "E-MOVE-USE",
                            line,
                            format!(
                                "结构体 `{base}` 的字段 `{fname}` 在第 {ml} 行已被移动，不能调用方法 `{name}`"
                            ),
                        );
                    }
                }
                if let Some(ml) = v.moved {
                    self.diag_at(
                        "E-MOVE-USE",
                        line,
                        format!("变量 `{base}` 在第 {ml} 行已被移动，不能调用方法 `{name}`"),
                    );
                }
                if mutating {
                    if !v.mutable {
                        self.diag_at(
                            "E-METHOD-IMMUTABLE",
                            line,
                            format!(
                                "方法 `{name}` 需要可变接收者，但 `{base}` 是不可变绑定；处理：用 `var {base}` 声明"
                            ),
                        );
                    }
                    if let Some((existing_mut, bl)) = self.has_any_borrow(&base) {
                        let kind = if existing_mut { "可变借用" } else { "不可变借用" };
                        self.diag_at(
                            "E-BORROW-CONFLICT",
                            line,
                            format!(
                                "变量 `{base}` 在第 {bl} 行已有{kind}，不能调用需要 `&mut self` 的方法 `{name}`"
                            ),
                        );
                    }
                } else if let Some(bl) = self.has_mut_borrow(&base) {
                    self.diag_at(
                        "E-USE-BORROWED-MUT",
                        line,
                        format!(
                            "变量 `{base}` 在第 {bl} 行被可变借用，借用期间不能调用方法 `{name}`"
                        ),
                    );
                }
            }
            self.check_place(recv);
            if self.lookup_var(&base).is_some() {
                self.borrows.push(BorrowRec {
                    place: base,
                    mutable: mutating,
                    borrower: None,
                    line,
                    scope: self.scope_depth,
                });
            }
        } else {
            self.check_expr(recv);
        }
    }

    fn check_expr(&mut self, e: &Expr) {
        let line = self.cur_line;
        match e {
            Expr::Int(_)
            | Expr::Float(_)
            | Expr::Str(_)
            | Expr::Char(_)
            | Expr::Bool(_)
            | Expr::Unit => {}
            Expr::Path(name) => {
                if self.lookup_var(name).is_some() {
                    self.check_use(name, line);
                }
            }
            Expr::Unary { op, expr } => {
                if op == "&" || op == "&mut" {
                    self.borrow_from_unary(op, expr, None, line);
                } else {
                    self.check_expr(expr);
                }
            }
            Expr::Binary { lhs, rhs, .. } => {
                self.check_expr(lhs);
                self.check_expr(rhs);
            }
            Expr::Cast { expr, .. } => self.check_expr(expr),
            Expr::Call { callee, args } => match callee.as_ref() {
                Expr::Path(p) => {
                    // 闭包变量调用：使用该变量（Copy），不移动
                    if self.lookup_var(p).is_some() {
                        self.check_use(p, line);
                    }
                    self.check_call_args(args);
                }
                other => {
                    self.check_expr(other);
                    self.check_call_args(args);
                }
            },
            Expr::MethodCall { recv, name, args } => self.check_method_call(recv, name, args),
            Expr::Field { recv, name } => {
                if let Expr::Path(var) = recv.as_ref() {
                    if let Some(v) = self.lookup_var(var).cloned() {
                        if let Some(ml) = v.moved {
                            self.diag_at(
                                "E-MOVE-USE",
                                line,
                                format!("变量 `{var}` 在第 {ml} 行已被移动，不能访问字段 `{name}`"),
                            );
                        } else {
                            if let Some((_, ml)) =
                                v.moved_fields.iter().find(|(f, _)| f == name).cloned()
                            {
                                self.diag_at(
                                    "E-MOVE-USE",
                                    line,
                                    format!("结构体 `{var}` 的字段 `{name}` 在第 {ml} 行已被移动"),
                                );
                            }
                            if let Some(bl) = self.has_mut_borrow(var) {
                                self.diag_at(
                                    "E-USE-BORROWED-MUT",
                                    line,
                                    format!(
                                        "变量 `{var}` 在第 {bl} 行被可变借用，借用期间不能读取字段 `{name}`"
                                    ),
                                );
                            }
                        }
                    } else {
                        self.check_expr(recv);
                    }
                } else {
                    self.check_expr(recv);
                }
            }
            Expr::TupleIndex { recv, .. } => self.check_expr(recv),
            Expr::Index { recv, index } => {
                self.check_expr(recv);
                self.check_expr(index);
            }
            Expr::Try(inner) => self.check_expr(inner),
            Expr::Block(b) | Expr::Scope(b) => self.check_block(b),
            Expr::Loop(body) => self.check_loop_body(body),
            Expr::If {
                cond,
                then,
                else_,
            } => {
                self.check_expr(cond);
                self.drop_temp_borrows();
                let base = self.snapshot();
                self.check_block(then);
                let then_state = self.snapshot();
                self.restore(&base);
                let else_state = match else_ {
                    Some(e) => {
                        self.check_expr(e);
                        self.snapshot()
                    }
                    None => base.clone(),
                };
                self.merge_branches(&base, &[then_state, else_state]);
            }
            Expr::IfLet {
                pat,
                value,
                then,
                else_,
            } => {
                self.check_value_expr(value);
                self.drop_temp_borrows();
                let base = self.snapshot();
                self.push_scope();
                self.bind_pattern_simple(pat);
                self.check_block(then);
                self.pop_scope();
                let then_state = self.snapshot();
                self.restore(&base);
                let else_state = match else_ {
                    Some(e) => {
                        self.check_expr(e);
                        self.snapshot()
                    }
                    None => base.clone(),
                };
                self.merge_branches(&base, &[then_state, else_state]);
            }
            Expr::Match { scrutinee, arms } => {
                self.check_value_expr(scrutinee);
                self.drop_temp_borrows();
                let base = self.snapshot();
                let mut states = Vec::new();
                for arm in arms {
                    self.restore(&base);
                    self.push_scope();
                    self.bind_pattern_simple(&arm.pat);
                    if let Some(g) = &arm.guard {
                        self.check_expr(g);
                    }
                    self.check_expr(&arm.body);
                    self.end_of_stmt();
                    self.pop_scope();
                    states.push(self.snapshot());
                }
                self.merge_branches(&base, &states);
            }
            Expr::Array(elems) | Expr::Tuple(elems) => {
                for el in elems {
                    self.check_value_expr(el);
                }
            }
            Expr::ArrayRepeat { value, len } => {
                self.check_value_expr(value);
                self.check_expr(len);
            }
            Expr::StructLit { fields, .. } => {
                for (fname, val) in fields {
                    match val {
                        Some(v) => self.check_value_expr(v),
                        None => {
                            if let Some(v) = self.lookup_var(fname).cloned() {
                                if v.copy {
                                    self.check_use(fname, line);
                                } else {
                                    self.move_var(fname, line);
                                }
                            }
                        }
                    }
                }
            }
            Expr::Unsafe { body, .. } => self.check_block(body),
            Expr::Spawn(inner) => self.check_expr(inner),
            Expr::Quant { .. } => {}
            Expr::Closure { params, body } => {
                self.push_scope();
                self.closure_depth += 1;
                for (name, ty) in params {
                    let copy = ty.as_ref().map_or(true, |t| self.type_is_copy(t));
                    let struct_name = ty.as_ref().and_then(type_struct_name);
                    self.bind_var(
                        name.clone(),
                        VarState {
                            copy,
                            mutable: false,
                            moved: None,
                            struct_name,
                            moved_fields: Vec::new(),
                        },
                    );
                }
                self.check_expr(body);
                self.end_of_stmt();
                self.pop_scope();
                self.closure_depth -= 1;
            }
            Expr::Return(opt) => {
                if let Some(e) = opt {
                    self.check_value_expr(e);
                    self.check_return_expr(e, line);
                }
            }
            Expr::Break | Expr::Continue => {}
        }
    }

    // ------------------------------ Copy 分类 ------------------------------

    fn type_is_copy(&self, t: &Type) -> bool {
        let mut visiting = HashSet::new();
        self.type_is_copy_in(t, &HashMap::new(), &mut visiting, 0)
    }

    fn type_is_copy_in(
        &self,
        t: &Type,
        map: &HashMap<String, Type>,
        visiting: &mut HashSet<String>,
        depth: u32,
    ) -> bool {
        if depth > 24 {
            return false;
        }
        match t {
            // 引用在所有权模型里按 Copy 处理（借用记录绑定到词法作用域，不会漏报冲突）
            Type::Ref { .. } | Type::Ptr { .. } | Type::Never | Type::Fn { .. } => true,
            Type::Slice(_) => false,
            Type::Array(inner, _) => self.type_is_copy_in(inner, map, visiting, depth + 1),
            Type::Tuple(ts) => ts
                .iter()
                .all(|x| self.type_is_copy_in(x, map, visiting, depth + 1)),
            Type::Named { path, args } => {
                if let Some(actual) = map.get(path) {
                    return self.type_is_copy_in(actual, map, visiting, depth + 1);
                }
                match path.as_str() {
                    // Chan 是共享句柄（Go 语义：channel 为引用类型），复制句柄不转移所有权；
                    // 这样 .lin 无 GC 档也能直接写 `spawn producer(3, ch)` + `for v in ch`。
                    "Chan" => true,
                    "string" | "String" | "str" | "Vec" => false,
                    "bool" | "char" | "()" => true,
                    p if Ty::is_int_name(p) || p == "f32" || p == "f64" => true,
                    "Option" | "Result" | "Range" => args
                        .iter()
                        .all(|a| self.type_is_copy_in(a, map, visiting, depth + 1)),
                    _ => {
                        if let Some((g, ast)) = self.aliases.get(path) {
                            let mut m = HashMap::new();
                            for (name, a) in g.iter().zip(args.iter()) {
                                m.insert(name.clone(), a.clone());
                            }
                            return self.type_is_copy_in(ast, &m, visiting, depth + 1);
                        }
                        if let Some((g, fields)) = self.structs.get(path) {
                            if !visiting.insert(path.clone()) {
                                return false;
                            }
                            let mut m = HashMap::new();
                            for (name, a) in g.iter().zip(args.iter()) {
                                m.insert(name.clone(), a.clone());
                            }
                            let ok = fields
                                .iter()
                                .all(|f| self.type_is_copy_in(&f.1, &m, visiting, depth + 1));
                            visiting.remove(path);
                            return ok;
                        }
                        if let Some((g, variants)) = self.enums.get(path) {
                            if !visiting.insert(path.clone()) {
                                return false;
                            }
                            let mut m = HashMap::new();
                            for (name, a) in g.iter().zip(args.iter()) {
                                m.insert(name.clone(), a.clone());
                            }
                            let ok = variants.iter().all(|fs| {
                                fs.iter()
                                    .all(|f| self.type_is_copy_in(f, &m, visiting, depth + 1))
                            });
                            visiting.remove(path);
                            return ok;
                        }
                        // 未知具名类型（含泛型参数）：保守视为非 Copy
                        false
                    }
                }
            }
        }
    }

    fn infer_copy(&self, e: &Expr) -> bool {
        match e {
            Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::Char(_) | Expr::Unit => true,
            Expr::Str(_) => false,
            Expr::Array(es) | Expr::Tuple(es) => es.iter().all(|x| self.infer_copy(x)),
            Expr::ArrayRepeat { value, .. } => self.infer_copy(value),
            Expr::Path(n) => {
                if let Some(v) = self.lookup_var(n) {
                    v.copy
                } else if let Some(t) = self.consts.get(n) {
                    self.type_is_copy(t)
                } else {
                    true
                }
            }
            Expr::Unary { op, expr } => {
                if op == "&" || op == "&mut" || op == "*" {
                    true
                } else {
                    self.infer_copy(expr)
                }
            }
            Expr::Binary { .. } | Expr::Cast { .. } => true,
            Expr::Call { callee, args } => match callee.as_ref() {
                Expr::Path(p) => match p.as_str() {
                    "Chan::new" => true,
                    "Vec::new" | "Vec::with_capacity" | "String::new" | "String::from"
                    => false,
                    "Some" | "Ok" | "Err" => {
                        args.first().map_or(true, |a| self.infer_copy(a))
                    }
                    "min" | "max" | "abs" | "println" | "print" | "eprintln" | "assert"
                    | "panic" => true,
                    _ => {
                        let base = p.rsplit("::").next().unwrap_or(p.as_str());
                        if let Some((_, ret)) = self.fns.get(base) {
                            self.type_is_copy(ret)
                        } else if let Some((_, ret)) = self.fns.get(p.as_str()) {
                            self.type_is_copy(ret)
                        } else if p.contains("::") {
                            // 关联函数（`Type::new(...)`）的返回类型按方法表估计
                            self.methods
                                .get(base)
                                .map_or(true, |(_, ret)| self.type_is_copy(ret))
                        } else {
                            true
                        }
                    }
                },
                _ => true,
            },
            Expr::MethodCall { recv, name, args } => match name.as_str() {
                "clone" => !self.infer_copy(recv),
                "to_vec" | "to_string" | "trim" | "to_lowercase" | "to_uppercase" | "repeat"
                | "join" | "split" => false,
                "parse_i64" | "as_bytes" | "first" | "last" | "pop" | "len" | "capacity"
                | "is_empty" | "contains" | "starts_with" | "ends_with" | "is_some"
                | "is_none" | "is_ok" | "is_err" | "count_ones" | "abs" => true,
                "unwrap_or" => args.first().map_or(true, |a| self.infer_copy(a)),
                _ => {
                    if let Some((_, ret)) = self.methods.get(name) {
                        self.type_is_copy(ret)
                    } else {
                        true
                    }
                }
            },
            Expr::StructLit { path, .. } => {
                if let Some((en, _)) = path.split_once("::") {
                    if let Some((g, variants)) = self.enums.get(en) {
                        let mut visiting = HashSet::new();
                        let m = HashMap::new();
                        let _ = g;
                        return variants.iter().all(|fs| {
                            fs.iter()
                                .all(|f| self.type_is_copy_in(f, &m, &mut visiting, 0))
                        });
                    }
                }
                self.type_is_copy(&Type::Named {
                    path: path.clone(),
                    args: Vec::new(),
                })
            }
            _ => true,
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

fn fn_sig_types(f: &FnItem) -> (Vec<Type>, Type) {
    let params: Vec<Type> = f
        .params
        .iter()
        .filter_map(|p| match &p.kind {
            ParamKind::Normal { ty, .. } => Some(ty.clone()),
            ParamKind::Receiver(_) => None,
        })
        .collect();
    let ret = f.ret.clone().unwrap_or(Type::Tuple(Vec::new()));
    (params, ret)
}

fn receiver_kind(f: &FnItem) -> RecvKind {
    for p in &f.params {
        if let ParamKind::Receiver(recv) = &p.kind {
            if recv.starts_with('&') {
                return if recv.contains("mut") {
                    RecvKind::Mut
                } else {
                    RecvKind::Shared
                };
            }
            return RecvKind::Value;
        }
    }
    RecvKind::Shared
}

// ----------------------- NLL 近似：函数内最后使用行 -----------------------

fn note_use(map: &mut HashMap<String, u32>, name: &str, line: u32, escape: bool) {
    if name.is_empty() || name.contains("::") || name == "self" {
        return;
    }
    let v = if escape { u32::MAX } else { line.max(1) };
    let e = map.entry(name.to_string()).or_insert(0);
    if *e == u32::MAX {
        return;
    }
    if v == u32::MAX || v > *e {
        *e = v;
    }
}

fn collect_last_uses_block(block: &Block, fallback_line: u32, map: &mut HashMap<String, u32>) {
    for s in &block.stmts {
        collect_last_uses_stmt(&s.stmt, s.line, map);
    }
    if let Some(t) = &block.tail {
        let line = block.tail_line.unwrap_or(fallback_line);
        visit_expr_uses(t, line, false, map);
    }
}

fn collect_last_uses_stmt(stmt: &Stmt, line: u32, map: &mut HashMap<String, u32>) {
    match stmt {
        Stmt::Let { init, .. } => visit_expr_uses(init, line, true, map),
        Stmt::Var { init, .. } => {
            if let Some(init) = init {
                visit_expr_uses(init, line, true, map);
            }
        }
        Stmt::Assign { target, value, .. } => {
            visit_place_uses(target, line, map);
            visit_expr_uses(value, line, true, map);
        }
        Stmt::While { cond, body, .. } => {
            visit_expr_uses(cond, line, false, map);
            collect_last_uses_block(body, line, map);
        }
        Stmt::WhileLet { value, body, .. } => {
            visit_expr_uses(value, line, false, map);
            collect_last_uses_block(body, line, map);
        }
        Stmt::ForIn { iter, body, .. } => {
            visit_expr_uses(iter, line, false, map);
            collect_last_uses_block(body, line, map);
        }
        Stmt::ForC {
            init,
            cond,
            step,
            body,
            ..
        } => {
            visit_expr_uses(init, line, false, map);
            visit_expr_uses(cond, line, false, map);
            visit_expr_uses(step, line, false, map);
            collect_last_uses_block(body, line, map);
        }
        Stmt::Expr(e) => visit_expr_uses(e, line, false, map),
    }
}

fn visit_place_uses(e: &Expr, line: u32, map: &mut HashMap<String, u32>) {
    match e {
        Expr::Path(name) => note_use(map, name, line, false),
        Expr::Field { recv, .. } | Expr::TupleIndex { recv, .. } => {
            visit_place_uses(recv, line, map)
        }
        Expr::Index { recv, index } => {
            visit_place_uses(recv, line, map);
            visit_expr_uses(index, line, false, map);
        }
        Expr::Unary { op, expr } if op == "*" => visit_place_uses(expr, line, map),
        other => visit_expr_uses(other, line, false, map),
    }
}

fn visit_expr_uses(e: &Expr, line: u32, escape: bool, map: &mut HashMap<String, u32>) {
    match e {
        Expr::Path(name) => note_use(map, name, line, escape),
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Str(_)
        | Expr::Char(_)
        | Expr::Bool(_)
        | Expr::Unit
        | Expr::Break
        | Expr::Continue => {}
        Expr::Unary { op, expr } => {
            // 对引用取引用（`&r`）更易逃逸；其余一元运算保持当前逃逸标记。
            let esc = if op == "&" || op == "&mut" { true } else { escape };
            visit_expr_uses(expr, line, esc, map);
        }
        Expr::Binary { lhs, rhs, .. } => {
            visit_expr_uses(lhs, line, escape, map);
            visit_expr_uses(rhs, line, escape, map);
        }
        Expr::Cast { expr, .. } | Expr::Try(expr) => visit_expr_uses(expr, line, escape, map),
        Expr::Call { callee, args } => {
            if !matches!(callee.as_ref(), Expr::Path(_)) {
                visit_expr_uses(callee, line, false, map);
            }
            for a in args {
                visit_expr_uses(a, line, true, map);
            }
        }
        Expr::MethodCall { recv, args, .. } => {
            visit_expr_uses(recv, line, false, map);
            for a in args {
                visit_expr_uses(a, line, true, map);
            }
        }
        Expr::Field { recv, .. } | Expr::TupleIndex { recv, .. } => {
            visit_expr_uses(recv, line, escape, map)
        }
        Expr::Index { recv, index } => {
            visit_expr_uses(recv, line, escape, map);
            visit_expr_uses(index, line, false, map);
        }
        Expr::Block(b) | Expr::Scope(b) | Expr::Loop(b) => collect_last_uses_block(b, line, map),
        Expr::Unsafe { body, .. } => collect_last_uses_block(body, line, map),
        Expr::If {
            cond,
            then,
            else_,
        } => {
            visit_expr_uses(cond, line, false, map);
            collect_last_uses_block(then, line, map);
            if let Some(el) = else_ {
                visit_expr_uses(el, line, escape, map);
            }
        }
        Expr::IfLet {
            value,
            then,
            else_,
            ..
        } => {
            visit_expr_uses(value, line, false, map);
            collect_last_uses_block(then, line, map);
            if let Some(el) = else_ {
                visit_expr_uses(el, line, escape, map);
            }
        }
        Expr::Match { scrutinee, arms } => {
            visit_expr_uses(scrutinee, line, false, map);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    visit_expr_uses(g, line, false, map);
                }
                visit_expr_uses(&arm.body, line, escape, map);
            }
        }
        Expr::Array(elems) | Expr::Tuple(elems) => {
            for el in elems {
                visit_expr_uses(el, line, true, map);
            }
        }
        Expr::ArrayRepeat { value, len } => {
            visit_expr_uses(value, line, true, map);
            visit_expr_uses(len, line, false, map);
        }
        Expr::StructLit { fields, .. } => {
            for (fname, val) in fields {
                match val {
                    Some(v) => visit_expr_uses(v, line, true, map),
                    None => note_use(map, fname, line, true),
                }
            }
        }
        Expr::Spawn(inner) => visit_expr_uses(inner, line, true, map),
        Expr::Closure { body, .. } => visit_expr_uses(body, line, true, map),
        Expr::Return(opt) => {
            if let Some(v) = opt {
                visit_expr_uses(v, line, true, map);
            }
        }
        Expr::Quant { .. } => {}
    }
}

fn type_struct_name(t: &Type) -> Option<String> {
    match t {
        Type::Named { path, .. } => Some(path.clone()),
        _ => None,
    }
}

fn first_ref_type(t: &Type) -> Option<&Type> {
    match t {
        Type::Ref { .. } => Some(t),
        Type::Tuple(ts) => ts.iter().find_map(first_ref_type),
        Type::Array(inner, _) | Type::Slice(inner) => first_ref_type(inner),
        Type::Named { args, .. } => args.iter().find_map(first_ref_type),
        Type::Fn { ret, .. } => ret.as_deref().and_then(first_ref_type),
        _ => None,
    }
}

fn collect_ref_lifetimes(t: &Type, out: &mut Vec<String>) {
    match t {
        Type::Ref { lifetime, inner, .. } => {
            if let Some(lt) = lifetime {
                out.push(lt.clone());
            }
            collect_ref_lifetimes(inner, out);
        }
        Type::Ptr { inner, .. } => collect_ref_lifetimes(inner, out),
        Type::Slice(inner) | Type::Array(inner, _) => collect_ref_lifetimes(inner, out),
        Type::Tuple(ts) => {
            for t in ts {
                collect_ref_lifetimes(t, out);
            }
        }
        Type::Named { args, .. } => {
            for a in args {
                collect_ref_lifetimes(a, out);
            }
        }
        Type::Fn { params, ret, .. } => {
            for p in params {
                collect_ref_lifetimes(p, out);
            }
            if let Some(r) = ret {
                collect_ref_lifetimes(r, out);
            }
        }
        _ => {}
    }
}
