//! `base` 子集解释器（M1 原型）。
//!
//! 目标：让 `.linx` 的 Go 态样例先跑起来（变量/控制流/函数/结构体/枚举/
//! 匹配/闭包/字符串插值/Result+?/简单并发原语），验证语法与诊断体验。
//!
//! 原型边界（后续迭代替换）：
//! - 不实现 GC / 所有权检查：共享用 `Rc<RefCell<...>>`；
//! - `spawn` 同步执行，`Chan` 为无界队列；
//! - `unsafe` 契约、规格子句、`proved` 层在运行时忽略。

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use linx_syntax::ast::*;
use linx_syntax::parse;

use crate::env::Env;
use crate::value::*;

pub enum Signal {
    Error(String),
    Return(Value),
    Break,
    Continue,
}

type EvalResult<T> = Result<T, Signal>;

fn err<T>(msg: impl Into<String>) -> EvalResult<T> {
    Err(Signal::Error(msg.into()))
}

#[derive(Clone)]
struct MethodEntry {
    module: String,
    f: FnItem,
}

pub struct RunOutcome {
    pub stdout: String,
    pub stderr: String,
}

pub struct Interp {
    fns: HashMap<(String, String), FnItem>,
    methods: HashMap<(String, String), MethodEntry>,
    consts: HashMap<(String, String), ConstItem>,
    structs: HashMap<String, Vec<String>>,
    enums: HashMap<String, HashMap<String, VariantFields>>,
    module_paths: HashMap<PathBuf, String>,
    stdout: String,
    stderr: String,
}

impl Default for Interp {
    fn default() -> Self {
        Self::new()
    }
}

impl Interp {
    pub fn new() -> Self {
        Self {
            fns: HashMap::new(),
            methods: HashMap::new(),
            consts: HashMap::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            module_paths: HashMap::new(),
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    pub fn run_file(path: &Path) -> Result<RunOutcome, String> {
        let canon =
            fs::canonicalize(path).map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
        let mut interp = Interp::new();
        let main_module = interp.load_file(&canon)?;
        interp.run_main(&main_module)?;
        Ok(RunOutcome {
            stdout: interp.stdout,
            stderr: interp.stderr,
        })
    }

    fn load_file(&mut self, path: &Path) -> Result<String, String> {
        if let Some(name) = self.module_paths.get(path) {
            return Ok(name.clone());
        }
        let src =
            fs::read_to_string(path).map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
        let module = parse(&src)
            .map_err(|d| format!("{}:{}:{}: {}", path.display(), d.line, d.col, d.message))?;
        let name = module.name.clone();
        self.module_paths.insert(path.to_path_buf(), name.clone());
        self.register_module(&module);

        let imports = module.imports.clone();
        for imp in imports {
            // v0 原型尚未实现标准库文件，标准库导入暂跳过。
            if imp.path.starts_with("std/") {
                continue;
            }
            let target = path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(&imp.path);
            let target = fs::canonicalize(&target).map_err(|e| {
                format!(
                    "无法解析 import \"{}\"（第 {} 行，{}）: {e}",
                    imp.path,
                    imp.line,
                    target.display()
                )
            })?;
            self.load_file(&target)?;
        }
        Ok(name)
    }

    fn register_module(&mut self, module: &Module) {
        let mod_name = module.name.clone();
        for item in &module.items {
            match &item.kind {
                ItemKind::Fn(f) => {
                    self.fns
                        .insert((mod_name.clone(), f.name.clone()), f.clone());
                }
                ItemKind::Impl(im) => {
                    let ty_name = base_type_name(&im.self_ty);
                    for m in &im.methods {
                        self.methods.insert(
                            (ty_name.clone(), m.f.name.clone()),
                            MethodEntry {
                                module: mod_name.clone(),
                                f: m.f.clone(),
                            },
                        );
                    }
                }
                ItemKind::Struct(s) => {
                    self.structs.insert(
                        s.name.clone(),
                        s.fields.iter().map(|f| f.name.clone()).collect(),
                    );
                }
                ItemKind::Enum(e) => {
                    let mut variants = HashMap::new();
                    for v in &e.variants {
                        variants.insert(v.name.clone(), v.fields.clone());
                    }
                    self.enums.insert(e.name.clone(), variants);
                }
                ItemKind::Const(c) | ItemKind::Static(c) => {
                    self.consts
                        .insert((mod_name.clone(), c.name.clone()), c.clone());
                }
                _ => {}
            }
        }
    }

    fn run_main(&mut self, module: &str) -> Result<(), String> {
        let f = self
            .fns
            .get(&(module.to_string(), "main".to_string()))
            .cloned()
            .ok_or_else(|| format!("模块 `{module}` 中没有 `fn main()`"))?;
        match self.call_function(module, &f, &[]) {
            Ok(_) => Ok(()),
            Err(Signal::Error(e)) => Err(e),
            Err(Signal::Return(_)) => Ok(()),
            Err(Signal::Break) | Err(Signal::Continue) => {
                Err("`break`/`continue` 出现在函数外".to_string())
            }
        }
    }

    // ----------------------------- 调用与执行 -----------------------------

    fn call_function(&mut self, module: &str, f: &FnItem, args: &[Value]) -> EvalResult<Value> {
        let env = Env::new(module);
        let mut idx = 0usize;
        for p in &f.params {
            match &p.kind {
                ParamKind::Normal { name, .. } => {
                    if p.ghost {
                        env.define(name, Value::Unit, true);
                    } else {
                        let v = args.get(idx).cloned().ok_or_else(|| {
                            Signal::Error(format!(
                                "函数 `{}` 缺少参数 `{name}`（需要 {} 个实参，给了 {} 个）",
                                f.name,
                                f.params
                                    .iter()
                                    .filter(
                                        |p| !p.ghost && matches!(p.kind, ParamKind::Normal { .. })
                                    )
                                    .count(),
                                args.len()
                            ))
                        })?;
                        idx += 1;
                        env.define(name, v, true);
                    }
                }
                ParamKind::Receiver(_) => {}
            }
        }
        if idx < args.len() {
            return err(format!(
                "函数 `{}` 只接受 {} 个实参，给了 {} 个",
                f.name,
                idx,
                args.len()
            ));
        }
        self.eval_fn_body(f, &env)
    }

    fn call_method_fn(
        &mut self,
        module: &str,
        f: &FnItem,
        receiver: Value,
        args: &[Value],
    ) -> EvalResult<Value> {
        let env = Env::new(module);
        env.define("self", receiver, true);
        let mut idx = 0usize;
        for p in &f.params {
            match &p.kind {
                ParamKind::Normal { name, .. } => {
                    if p.ghost {
                        env.define(name, Value::Unit, true);
                    } else {
                        let v = args.get(idx).cloned().ok_or_else(|| {
                            Signal::Error(format!("方法 `{}` 缺少参数 `{name}`", f.name))
                        })?;
                        idx += 1;
                        env.define(name, v, true);
                    }
                }
                ParamKind::Receiver(_) => {}
            }
        }
        if idx < args.len() {
            return err(format!("方法 `{}` 实参过多", f.name));
        }
        self.eval_fn_body(f, &env)
    }

    fn eval_fn_body(&mut self, f: &FnItem, env: &Env) -> EvalResult<Value> {
        match self.eval_block(&f.body, env) {
            Ok(v) => Ok(v),
            Err(Signal::Return(v)) => Ok(v),
            Err(other) => Err(other),
        }
    }

    fn eval_block(&mut self, block: &Block, parent: &Env) -> EvalResult<Value> {
        let env = parent.child();
        for stmt in &block.stmts {
            self.eval_stmt(stmt, &env)?;
        }
        if let Some(tail) = &block.tail {
            self.eval_expr(tail, &env)
        } else {
            Ok(Value::Unit)
        }
    }

    fn eval_stmt(&mut self, stmt: &Stmt, env: &Env) -> EvalResult<()> {
        match stmt {
            Stmt::Let { pat, init, .. } => {
                let v = self.eval_expr(init, env)?;
                self.bind_pattern_into(env, pat, v, false)
            }
            Stmt::Var { pat, init, .. } => {
                let v = match init {
                    Some(e) => self.eval_expr(e, env)?,
                    None => Value::Unit,
                };
                self.bind_pattern_into(env, pat, v, true)
            }
            Stmt::Assign { target, op, value } => {
                let rhs = self.eval_expr(value, env)?;
                self.assign_place(target, op, rhs, env)
            }
            Stmt::While { cond, body, .. } => {
                loop {
                    let c = self.eval_expr(cond, env)?;
                    if !as_bool(&c).map_err(Signal::Error)? {
                        break;
                    }
                    match self.eval_block(body, env) {
                        Ok(_) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => continue,
                        Err(other) => return Err(other),
                    }
                }
                Ok(())
            }
            Stmt::ForIn { pat, iter, body } => {
                let iterable = self.eval_expr(iter, env)?;
                let items = self.iter_values(iterable)?;
                for item in items {
                    let loop_env = env.child();
                    self.bind_pattern_into(&loop_env, pat, item, true)?;
                    match self.eval_block(body, &loop_env) {
                        Ok(_) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => continue,
                        Err(other) => return Err(other),
                    }
                }
                Ok(())
            }
            Stmt::ForC {
                init_name,
                init,
                cond,
                step_name,
                step_op,
                step,
                body,
            } => {
                let loop_env = env.child();
                let init_val = self.eval_expr(init, env)?;
                loop_env.define(init_name, init_val, true);
                loop {
                    let c = self.eval_expr(cond, &loop_env)?;
                    if !as_bool(&c).map_err(Signal::Error)? {
                        break;
                    }
                    match self.eval_block(body, &loop_env) {
                        Ok(_) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => {}
                        Err(other) => return Err(other),
                    }
                    let cur = loop_env
                        .get(step_name)
                        .ok_or_else(|| Signal::Error(format!("未定义的循环变量 `{step_name}`")))?;
                    let rhs = self.eval_expr(step, &loop_env)?;
                    let new = if step_op == "=" {
                        rhs
                    } else {
                        self.apply_binary_op(&step_op[..step_op.len() - 1], cur, rhs)?
                    };
                    loop_env.assign(step_name, new).map_err(Signal::Error)?;
                }
                Ok(())
            }
            Stmt::Expr(e) => {
                self.eval_expr(e, env)?;
                Ok(())
            }
        }
    }

    fn iter_values(&mut self, v: Value) -> EvalResult<Vec<Value>> {
        match v {
            Value::Array(items) | Value::Vec(items) => Ok(items.borrow().clone()),
            Value::Range {
                start,
                end,
                inclusive,
            } => {
                let stop = if inclusive { end + 1 } else { end };
                if stop < start {
                    return Ok(Vec::new());
                }
                let mut out = Vec::with_capacity((stop - start) as usize);
                let mut i = start;
                while i < stop {
                    out.push(Value::Int(i));
                    i += 1;
                }
                Ok(out)
            }
            Value::Chan(ch) => {
                let mut st = ch.state.borrow_mut();
                let mut out = Vec::new();
                while let Some(item) = st.queue.pop_front() {
                    out.push(item);
                }
                Ok(out)
            }
            other => err(format!("不可迭代的类型 {}", other.type_name())),
        }
    }

    // ------------------------------- 表达式 -------------------------------

    fn eval_expr(&mut self, expr: &Expr, env: &Env) -> EvalResult<Value> {
        match expr {
            Expr::Int(s) => {
                Ok(Value::Int(parse_int_lit(s).map_err(|e| {
                    Signal::Error(format!("整数字面量 `{s}`: {e}"))
                })?))
            }
            Expr::Float(s) => {
                Ok(Value::Float(parse_float_lit(s).map_err(|e| {
                    Signal::Error(format!("浮点字面量 `{s}`: {e}"))
                })?))
            }
            Expr::Str(raw) => self.eval_string(raw, env),
            Expr::Char(c) => Ok(Value::Char(*c)),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Unit => Ok(Value::Unit),
            Expr::Path(name) => self.eval_path(name, env),
            Expr::Unary { op, expr } => {
                if op == "&" || op == "&mut" || op == "*" {
                    return self.eval_expr(expr, env);
                }
                let v = self.eval_expr(expr, env)?;
                match op.as_str() {
                    "!" => match v {
                        Value::Bool(b) => Ok(Value::Bool(!b)),
                        Value::Int(i) => Ok(Value::Int(!i)),
                        other => err(format!("`!` 不支持 {}", other.type_name())),
                    },
                    "-" => match v {
                        Value::Int(i) => Ok(Value::Int(-i)),
                        Value::Float(f) => Ok(Value::Float(-f)),
                        other => err(format!("`-` 不支持 {}", other.type_name())),
                    },
                    other => err(format!("未知一元运算符 `{other}`")),
                }
            }
            Expr::Binary { op, lhs, rhs } => {
                // 短路逻辑
                if op == "&&" {
                    let l = self.eval_expr(lhs, env)?;
                    if !as_bool(&l).map_err(Signal::Error)? {
                        return Ok(Value::Bool(false));
                    }
                    let r = self.eval_expr(rhs, env)?;
                    return Ok(Value::Bool(as_bool(&r).map_err(Signal::Error)?));
                }
                if op == "||" {
                    let l = self.eval_expr(lhs, env)?;
                    if as_bool(&l).map_err(Signal::Error)? {
                        return Ok(Value::Bool(true));
                    }
                    let r = self.eval_expr(rhs, env)?;
                    return Ok(Value::Bool(as_bool(&r).map_err(Signal::Error)?));
                }
                let l = self.eval_expr(lhs, env)?;
                let r = self.eval_expr(rhs, env)?;
                if op == ".." || op == "..=" {
                    let start = as_int(&l).map_err(Signal::Error)?;
                    let end = as_int(&r).map_err(Signal::Error)?;
                    return Ok(Value::Range {
                        start,
                        end,
                        inclusive: op == "..=",
                    });
                }
                self.apply_binary_op(op, l, r)
            }
            Expr::Cast { expr, ty } => {
                let v = self.eval_expr(expr, env)?;
                // 原型：数值转换按目标宽度截断，其余保持原值。
                if let (Value::Int(i), Type::Named { path, .. }) = (&v, ty) {
                    let mask = match path.as_str() {
                        "u8" => Some(0xff),
                        "u16" => Some(0xffff),
                        "u32" => Some(0xffff_ffff),
                        _ => None,
                    };
                    if let Some(m) = mask {
                        return Ok(Value::Int(*i & m));
                    }
                }
                Ok(v)
            }
            Expr::Call { callee, args } => {
                let arg_vals = self.eval_args(args, env)?;
                match &**callee {
                    Expr::Path(path) => self.call_path(path, arg_vals, env),
                    other => {
                        let f = self.eval_expr(other, env)?;
                        match f {
                            Value::Closure(c) => self.call_closure(&c, &arg_vals),
                            v => err(format!("不可调用的值 {}", v.type_name())),
                        }
                    }
                }
            }
            Expr::MethodCall { recv, name, args } => {
                let recv_val = self.eval_expr(recv, env)?;
                let arg_vals = self.eval_args(args, env)?;
                self.call_method(recv_val, name, &arg_vals)
            }
            Expr::Field { recv, name } => {
                let base = self.eval_expr(recv, env)?;
                self.get_field(&base, name)
            }
            Expr::TupleIndex { recv, index } => {
                let base = self.eval_expr(recv, env)?;
                let idx: usize = index
                    .parse()
                    .map_err(|_| Signal::Error(format!("非法元组索引 `{index}`")))?;
                match base {
                    Value::Tuple(items) => items
                        .get(idx)
                        .cloned()
                        .ok_or_else(|| Signal::Error(format!("元组索引 {idx} 越界"))),
                    other => err(format!("{} 不能用 .{} 索引", other.type_name(), idx)),
                }
            }
            Expr::Index { recv, index } => {
                let base = self.eval_expr(recv, env)?;
                let idx = self.eval_expr(index, env)?;
                self.index_value(&base, &idx)
            }
            Expr::Try(inner) => {
                let v = self.eval_expr(inner, env)?;
                match &v {
                    Value::Enum {
                        name,
                        variant,
                        payload,
                    } if name == "Result" || name == "Option" => {
                        if variant == "Ok" || variant == "Some" {
                            if let Payload::Tuple(items) = &**payload {
                                if let Some(first) = items.first() {
                                    return Ok(first.clone());
                                }
                            }
                            err(format!("内部错误：{variant} 没有载荷"))
                        } else {
                            Err(Signal::Return(v))
                        }
                    }
                    other => err(format!(
                        "`?` 需要 Result 或 Option，得到 {}",
                        other.type_name()
                    )),
                }
            }
            Expr::Block(b) => self.eval_block(b, env),
            Expr::If { cond, then, else_ } => {
                let c = self.eval_expr(cond, env)?;
                if as_bool(&c).map_err(Signal::Error)? {
                    self.eval_block(then, env)
                } else if let Some(e) = else_ {
                    self.eval_expr(e, env)
                } else {
                    Ok(Value::Unit)
                }
            }
            Expr::IfLet {
                pat,
                value,
                then,
                else_,
            } => {
                let v = self.eval_expr(value, env)?;
                let mut binds = HashMap::new();
                if match_pattern(pat, &v, &mut binds) {
                    let bound = env.child();
                    for (k, val) in binds {
                        bound.define(&k, val, false);
                    }
                    self.eval_block(then, &bound)
                } else if let Some(e) = else_ {
                    self.eval_expr(e, env)
                } else {
                    Ok(Value::Unit)
                }
            }
            Expr::Match { scrutinee, arms } => {
                let v = self.eval_expr(scrutinee, env)?;
                for arm in arms {
                    let mut binds = HashMap::new();
                    if !match_pattern(&arm.pat, &v, &mut binds) {
                        continue;
                    }
                    let arm_env = env.child();
                    for (k, val) in binds {
                        arm_env.define(&k, val, false);
                    }
                    if let Some(g) = &arm.guard {
                        let gv = self.eval_expr(g, &arm_env)?;
                        if !as_bool(&gv).map_err(Signal::Error)? {
                            continue;
                        }
                    }
                    return self.eval_expr(&arm.body, &arm_env);
                }
                err(format!("match 没有匹配的分支（值：{}）", debug_value(&v)))
            }
            Expr::Array(elems) => {
                let mut vals = Vec::with_capacity(elems.len());
                for e in elems {
                    vals.push(self.eval_expr(e, env)?);
                }
                Ok(Value::array(vals))
            }
            Expr::ArrayRepeat { value, len } => {
                let v = self.eval_expr(value, env)?;
                let n = as_int(&self.eval_expr(len, env)?).map_err(Signal::Error)?;
                if n < 0 {
                    return err("数组重复长度不能为负");
                }
                Ok(Value::array(vec![v; n as usize]))
            }
            Expr::Tuple(elems) => {
                let mut vals = Vec::with_capacity(elems.len());
                for e in elems {
                    vals.push(self.eval_expr(e, env)?);
                }
                Ok(Value::Tuple(vals))
            }
            Expr::StructLit { path, fields } => self.eval_struct_lit(path, fields, env),
            Expr::Unsafe { body, .. } => self.eval_block(body, env),
            Expr::Scope(block) => self.eval_block(block, env),
            Expr::Spawn(inner) => {
                // 原型：同步执行被 spawn 的表达式（尚未实现调度器）。
                self.eval_expr(inner, env)?;
                Ok(Value::Unit)
            }
            Expr::Quant { kind, .. } => err(format!("`{kind}` 是规格表达式，不能直接求值")),
            Expr::Closure { params, body } => Ok(Value::Closure(Rc::new(ClosureObj {
                params: params.clone(),
                body: (**body).clone(),
                env: env.clone(),
            }))),
            Expr::Return(v) => {
                let val = match v {
                    Some(e) => self.eval_expr(e, env)?,
                    None => Value::Unit,
                };
                Err(Signal::Return(val))
            }
            Expr::Break => Err(Signal::Break),
            Expr::Continue => Err(Signal::Continue),
        }
    }

    fn eval_args(&mut self, args: &[Expr], env: &Env) -> EvalResult<Vec<Value>> {
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(self.eval_expr(a, env)?);
        }
        Ok(vals)
    }

    fn eval_path(&mut self, path: &str, env: &Env) -> EvalResult<Value> {
        if let Some(v) = env.get(path) {
            return Ok(v);
        }
        if path == "None" {
            return Ok(Value::option_none());
        }
        // 枚举单元变体，如 `Shape::Dot`
        if let Some((ename, vname)) = path.split_once("::") {
            if let Some(vars) = self.enums.get(ename) {
                if vars.contains_key(vname) {
                    return Ok(Value::Enum {
                        name: ename.to_string(),
                        variant: vname.to_string(),
                        payload: Rc::new(Payload::Unit),
                    });
                }
            }
            if let Some(c) = self
                .consts
                .get(&(ename.to_string(), vname.to_string()))
                .cloned()
            {
                return self.eval_const(ename, &c);
            }
        }
        if let Some(c) = self
            .consts
            .get(&(env.module.clone(), path.to_string()))
            .cloned()
        {
            return self.eval_const(&env.module, &c);
        }
        err(format!("未定义的名称 `{path}`"))
    }

    fn eval_const(&mut self, module: &str, c: &ConstItem) -> EvalResult<Value> {
        let env = Env::new(module);
        self.eval_expr(&c.value, &env)
    }

    fn eval_struct_lit(
        &mut self,
        path: &str,
        fields: &[(String, Option<Expr>)],
        env: &Env,
    ) -> EvalResult<Value> {
        let mut vals = Vec::with_capacity(fields.len());
        for (name, opt) in fields {
            let v = match opt {
                Some(e) => self.eval_expr(e, env)?,
                None => env
                    .get(name)
                    .ok_or_else(|| Signal::Error(format!("字段简写 `{name}` 未找到同名变量")))?,
            };
            vals.push((name.clone(), v));
        }
        if let Some((ename, vname)) = path.split_once("::") {
            if let Some(vars) = self.enums.get(ename) {
                if let Some(vf) = vars.get(vname) {
                    let payload = match vf {
                        VariantFields::Struct(_) => Payload::Struct(vals),
                        VariantFields::Tuple(_) => {
                            Payload::Tuple(vals.into_iter().map(|(_, v)| v).collect())
                        }
                        VariantFields::Unit => Payload::Unit,
                    };
                    return Ok(Value::Enum {
                        name: ename.to_string(),
                        variant: vname.to_string(),
                        payload: Rc::new(payload),
                    });
                }
            }
        }
        if let Some(order) = self.structs.get(path).cloned() {
            let mut ordered = Vec::new();
            for fname in order {
                if let Some((_, v)) = vals.iter().find(|(n, _)| n == &fname) {
                    ordered.push((fname, v.clone()));
                }
            }
            for (n, v) in vals {
                if !ordered.iter().any(|(on, _)| on == &n) {
                    ordered.push((n, v));
                }
            }
            return Ok(Value::Struct {
                name: path.to_string(),
                fields: Rc::new(RefCell::new(ordered)),
            });
        }
        Ok(Value::Struct {
            name: path.to_string(),
            fields: Rc::new(RefCell::new(vals)),
        })
    }

    fn call_path(&mut self, path: &str, args: Vec<Value>, env: &Env) -> EvalResult<Value> {
        if let Some(Value::Closure(c)) = env.get(path) {
            return self.call_closure(&c, &args);
        }
        match path {
            "println" | "print" | "eprintln" => {
                let mut s = String::new();
                for (i, v) in args.iter().enumerate() {
                    if i > 0 {
                        s.push(' ');
                    }
                    s.push_str(&display_value(v));
                }
                if path == "eprintln" {
                    self.stderr.push_str(&s);
                    self.stderr.push('\n');
                } else {
                    self.stdout.push_str(&s);
                    if path == "println" {
                        self.stdout.push('\n');
                    }
                }
                return Ok(Value::Unit);
            }
            "panic" => {
                let msg = args
                    .first()
                    .map(display_value)
                    .unwrap_or_else(|| "panic".to_string());
                return Err(Signal::Error(format!("panic: {msg}")));
            }
            "assert" => {
                let ok = args
                    .first()
                    .map(as_bool)
                    .transpose()
                    .map_err(Signal::Error)?
                    .unwrap_or(false);
                if !ok {
                    return Err(Signal::Error("assert 失败".to_string()));
                }
                return Ok(Value::Unit);
            }
            "Some" => {
                return Ok(Value::option_some(
                    args.into_iter().next().unwrap_or(Value::Unit),
                ));
            }
            "Ok" | "Err" => {
                let v = args.into_iter().next().unwrap_or(Value::Unit);
                return Ok(if path == "Ok" {
                    Value::result_ok(v)
                } else {
                    Value::result_err(v)
                });
            }
            "Chan::new" => {
                let cap = args
                    .first()
                    .map(as_int)
                    .transpose()
                    .map_err(Signal::Error)?
                    .unwrap_or(0) as usize;
                return Ok(Value::Chan(Rc::new(ChanObj {
                    cap,
                    state: RefCell::new(ChanState {
                        queue: std::collections::VecDeque::new(),
                        closed: false,
                    }),
                })));
            }
            "Vec::new" => return Ok(Value::vec(Vec::new())),
            "min" | "max" => {
                let a = args
                    .first()
                    .ok_or_else(|| Signal::Error("min/max 缺少参数".into()))?;
                let b = args
                    .get(1)
                    .ok_or_else(|| Signal::Error("min/max 缺少参数".into()))?;
                return match (a, b) {
                    (Value::Int(x), Value::Int(y)) => Ok(Value::Int(if path == "min" {
                        (*x).min(*y)
                    } else {
                        (*x).max(*y)
                    })),
                    _ => err("min/max 只支持整数"),
                };
            }
            _ => {}
        }

        if let Some((prefix, name)) = path.split_once("::") {
            // 枚举元组变体构造，如 `Shape::Circle(1)`
            if let Some(vars) = self.enums.get(prefix) {
                if let Some(vf) = vars.get(name) {
                    let payload = match vf {
                        VariantFields::Tuple(_) => Payload::Tuple(args),
                        VariantFields::Unit => Payload::Unit,
                        VariantFields::Struct(_) => Payload::Tuple(args),
                    };
                    return Ok(Value::Enum {
                        name: prefix.to_string(),
                        variant: name.to_string(),
                        payload: Rc::new(payload),
                    });
                }
            }
            if let Some(f) = self
                .fns
                .get(&(prefix.to_string(), name.to_string()))
                .cloned()
            {
                return self.call_function(prefix, &f, &args);
            }
            return err(format!("未定义的函数 `{path}`"));
        }

        if let Some(f) = self
            .fns
            .get(&(env.module.clone(), path.to_string()))
            .cloned()
        {
            return self.call_function(&env.module, &f, &args);
        }
        err(format!("未定义的函数 `{path}`"))
    }

    fn call_closure(&mut self, closure: &ClosureObj, args: &[Value]) -> EvalResult<Value> {
        if args.len() != closure.params.len() {
            return err(format!(
                "闭包需要 {} 个参数，给了 {} 个",
                closure.params.len(),
                args.len()
            ));
        }
        let env = closure.env.child();
        for ((name, _), v) in closure.params.iter().zip(args.iter()) {
            env.define(name, v.clone(), true);
        }
        match self.eval_expr(&closure.body, &env) {
            Ok(v) => Ok(v),
            Err(Signal::Return(v)) => Ok(v),
            Err(other) => Err(other),
        }
    }

    fn call_method(&mut self, recv: Value, name: &str, args: &[Value]) -> EvalResult<Value> {
        match &recv {
            Value::Str(s) => match name {
                "len" => return Ok(Value::Int(s.chars().count() as i64)),
                "split" => {
                    let sep = args
                        .first()
                        .ok_or_else(|| Signal::Error("split 缺少分隔符".to_string()))?;
                    let sep = match sep {
                        Value::Str(x) => x.clone(),
                        other => {
                            return err(format!(
                                "split 分隔符必须是字符串，得到 {}",
                                other.type_name()
                            ))
                        }
                    };
                    let parts: Vec<Value> = if sep.is_empty() {
                        s.chars().map(|c| Value::Str(c.to_string())).collect()
                    } else {
                        s.split(&sep).map(|p| Value::Str(p.to_string())).collect()
                    };
                    return Ok(Value::array(parts));
                }
                "parse_i64" => {
                    return Ok(match s.trim().parse::<i64>() {
                        Ok(v) => Value::result_ok(Value::Int(v)),
                        Err(e) => Value::result_err(Value::Str(format!("{e}"))),
                    });
                }
                "as_bytes" => {
                    return Ok(Value::array(
                        s.as_bytes().iter().map(|b| Value::Int(*b as i64)).collect(),
                    ));
                }
                "to_string" => return Ok(Value::Str(s.clone())),
                _ => {}
            },
            Value::Array(cell) | Value::Vec(cell) => match name {
                "len" => return Ok(Value::Int(cell.borrow().len() as i64)),
                "capacity" => return Ok(Value::Int(cell.borrow().len() as i64)),
                "push" => {
                    let v = args
                        .first()
                        .cloned()
                        .ok_or_else(|| Signal::Error("push 缺少参数".to_string()))?;
                    cell.borrow_mut().push(v);
                    return Ok(Value::Unit);
                }
                "copy_from_slice" => {
                    let src = args
                        .first()
                        .ok_or_else(|| Signal::Error("copy_from_slice 缺少参数".to_string()))?;
                    let src_items = match src {
                        Value::Array(c) | Value::Vec(c) => c.borrow().clone(),
                        other => {
                            return err(format!(
                                "copy_from_slice 需要切片，得到 {}",
                                other.type_name()
                            ))
                        }
                    };
                    let mut dst = cell.borrow_mut();
                    let n = dst.len().min(src_items.len());
                    for i in 0..n {
                        dst[i] = src_items[i].clone();
                    }
                    return Ok(Value::Unit);
                }
                "is_empty" => return Ok(Value::Bool(cell.borrow().is_empty())),
                _ => {}
            },
            Value::Chan(ch) => match name {
                "send" => {
                    let v = args
                        .first()
                        .cloned()
                        .ok_or_else(|| Signal::Error("send 缺少参数".to_string()))?;
                    let mut st = ch.state.borrow_mut();
                    if st.closed {
                        return err("向已关闭的 chan 发送");
                    }
                    st.queue.push_back(v);
                    return Ok(Value::Unit);
                }
                "close" => {
                    ch.state.borrow_mut().closed = true;
                    return Ok(Value::Unit);
                }
                "recv" => {
                    let mut st = ch.state.borrow_mut();
                    return Ok(match st.queue.pop_front() {
                        Some(v) => Value::option_some(v),
                        None => Value::option_none(),
                    });
                }
                _ => {}
            },
            _ => {}
        }

        let type_name = recv.type_name().to_string();
        let entry = self
            .methods
            .get(&(type_name.clone(), name.to_string()))
            .cloned();
        if let Some(MethodEntry { module, f }) = entry {
            return self.call_method_fn(&module, &f, recv, args);
        }
        err(format!("类型 `{type_name}` 没有方法 `{name}`"))
    }

    fn get_field(&self, base: &Value, name: &str) -> EvalResult<Value> {
        match base {
            Value::Struct { fields, .. } => fields
                .borrow()
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
                .ok_or_else(|| {
                    Signal::Error(format!("结构体 `{}` 没有字段 `{name}`", base.type_name()))
                }),
            Value::Enum { payload, .. } => match &**payload {
                Payload::Struct(fields) => fields
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v.clone())
                    .ok_or_else(|| Signal::Error(format!("枚举变体没有字段 `{name}`"))),
                _ => err(format!("{} 没有字段 `{name}`", base.type_name())),
            },
            other => err(format!("{} 没有字段 `{name}`", other.type_name())),
        }
    }

    fn index_value(&self, base: &Value, idx: &Value) -> EvalResult<Value> {
        match base {
            Value::Array(cell) | Value::Vec(cell) => match idx {
                Value::Int(i) => {
                    let items = cell.borrow();
                    if *i < 0 || *i as usize >= items.len() {
                        return err(format!("索引 {i} 越界（长度 {}）", items.len()));
                    }
                    Ok(items[*i as usize].clone())
                }
                Value::Range {
                    start,
                    end,
                    inclusive,
                } => {
                    let items = cell.borrow();
                    let len = items.len() as i64;
                    let mut s = *start;
                    let mut e = if *inclusive { *end + 1 } else { *end };
                    if s < 0 {
                        s = 0;
                    }
                    if e > len {
                        e = len;
                    }
                    if s > e || s > len {
                        return Ok(Value::array(Vec::new()));
                    }
                    Ok(Value::array(items[s as usize..e as usize].to_vec()))
                }
                other => err(format!(
                    "数组索引必须是整数或范围，得到 {}",
                    other.type_name()
                )),
            },
            Value::Str(s) => match idx {
                Value::Int(i) => {
                    let chars: Vec<char> = s.chars().collect();
                    if *i < 0 || *i as usize >= chars.len() {
                        return err(format!("字符串索引 {i} 越界"));
                    }
                    Ok(Value::Char(chars[*i as usize]))
                }
                Value::Range {
                    start,
                    end,
                    inclusive,
                } => {
                    let chars: Vec<char> = s.chars().collect();
                    let len = chars.len() as i64;
                    let s0 = (*start).max(0).min(len) as usize;
                    let e0 = if *inclusive { *end + 1 } else { *end };
                    let e0 = e0.max(0).min(len) as usize;
                    if s0 > e0 {
                        return Ok(Value::Str(String::new()));
                    }
                    Ok(Value::Str(chars[s0..e0].iter().collect()))
                }
                other => err(format!(
                    "字符串索引必须是整数或范围，得到 {}",
                    other.type_name()
                )),
            },
            other => err(format!("{} 不可索引", other.type_name())),
        }
    }

    fn assign_place(&mut self, target: &Expr, op: &str, rhs: Value, env: &Env) -> EvalResult<()> {
        let new_value = |cur: Option<Value>, rhs: Value, this: &mut Interp| -> EvalResult<Value> {
            if op == "=" {
                Ok(rhs)
            } else {
                let cur =
                    cur.ok_or_else(|| Signal::Error(format!("无法读取赋值目标以执行 `{op}`")))?;
                this.apply_binary_op(&op[..op.len() - 1], cur, rhs)
            }
        };
        match target {
            Expr::Path(name) => {
                let cur = if op == "=" {
                    None
                } else {
                    Some(self.eval_path(name, env)?)
                };
                let v = new_value(cur, rhs, self)?;
                env.assign(name, v).map_err(Signal::Error)
            }
            Expr::Field { recv, name } => {
                let base = self.eval_expr(recv, env)?;
                match base {
                    Value::Struct { fields, .. } => {
                        let mut fs = fields.borrow_mut();
                        let pos = fs
                            .iter()
                            .position(|(n, _)| n == name)
                            .ok_or_else(|| Signal::Error(format!("结构体没有字段 `{name}`")))?;
                        let cur = if op == "=" {
                            None
                        } else {
                            Some(fs[pos].1.clone())
                        };
                        let v = new_value(cur, rhs, self)?;
                        fs[pos].1 = v;
                        Ok(())
                    }
                    Value::Enum { payload, .. } => {
                        // 仅支持可变结构体变体的字段赋值（通过共享 Rc 无法直接改 Rc<Payload>）。
                        let _ = payload;
                        err("枚举变体字段暂不支持赋值")
                    }
                    other => err(format!("{} 没有字段 `{name}`", other.type_name())),
                }
            }
            Expr::Index { recv, index } => {
                let base = self.eval_expr(recv, env)?;
                let idx_val = self.eval_expr(index, env)?;
                let i = as_int(&idx_val).map_err(Signal::Error)?;
                match base {
                    Value::Array(cell) | Value::Vec(cell) => {
                        let mut items = cell.borrow_mut();
                        if i < 0 || i as usize >= items.len() {
                            return err(format!("索引 {i} 越界（长度 {}）", items.len()));
                        }
                        let cur = if op == "=" {
                            None
                        } else {
                            Some(items[i as usize].clone())
                        };
                        let v = new_value(cur, rhs, self)?;
                        items[i as usize] = v;
                        Ok(())
                    }
                    other => err(format!("{} 不可按索引赋值", other.type_name())),
                }
            }
            Expr::Unary { op: uop, expr } if uop == "*" => self.assign_place(expr, op, rhs, env),
            _ => err("非法赋值目标"),
        }
    }

    fn apply_binary_op(&mut self, op: &str, l: Value, r: Value) -> EvalResult<Value> {
        match op {
            "==" => return Ok(Value::Bool(values_equal(&l, &r))),
            "!=" => return Ok(Value::Bool(!values_equal(&l, &r))),
            "+" => {
                if let (Value::Str(a), Value::Str(b)) = (&l, &r) {
                    return Ok(Value::Str(format!("{a}{b}")));
                }
            }
            "&&" | "||" => {
                let a = as_bool(&l).map_err(Signal::Error)?;
                let b = as_bool(&r).map_err(Signal::Error)?;
                return Ok(Value::Bool(if op == "&&" { a && b } else { a || b }));
            }
            "=>" => {
                let a = as_bool(&l).map_err(Signal::Error)?;
                let b = as_bool(&r).map_err(Signal::Error)?;
                return Ok(Value::Bool(!a || b));
            }
            "<=>" => {
                let a = as_bool(&l).map_err(Signal::Error)?;
                let b = as_bool(&r).map_err(Signal::Error)?;
                return Ok(Value::Bool(a == b));
            }
            _ => {}
        }

        match (&l, &r) {
            (Value::Int(a), Value::Int(b)) => {
                let out = match op {
                    "<" => Value::Bool(a < b),
                    "<=" => Value::Bool(a <= b),
                    ">" => Value::Bool(a > b),
                    ">=" => Value::Bool(a >= b),
                    "+" => Value::Int(a.wrapping_add(*b)),
                    "-" => Value::Int(a.wrapping_sub(*b)),
                    "*" => Value::Int(a.wrapping_mul(*b)),
                    "/" => {
                        if *b == 0 {
                            return err("整数除以零");
                        }
                        Value::Int(a / b)
                    }
                    "%" => {
                        if *b == 0 {
                            return err("整数取模零");
                        }
                        Value::Int(a % b)
                    }
                    "&" => Value::Int(a & b),
                    "|" => Value::Int(a | b),
                    "^" => Value::Int(a ^ b),
                    "<<" => Value::Int(a.wrapping_shl(*b as u32)),
                    ">>" => Value::Int(a.wrapping_shr(*b as u32)),
                    other => return err(format!("整数不支持运算符 `{other}`")),
                };
                Ok(out)
            }
            (Value::Float(a), Value::Float(b)) => {
                let out = match op {
                    "<" => Value::Bool(a < b),
                    "<=" => Value::Bool(a <= b),
                    ">" => Value::Bool(a > b),
                    ">=" => Value::Bool(a >= b),
                    "+" => Value::Float(a + b),
                    "-" => Value::Float(a - b),
                    "*" => Value::Float(a * b),
                    "/" => Value::Float(a / b),
                    "%" => Value::Float(a % b),
                    other => return err(format!("浮点数不支持运算符 `{other}`")),
                };
                Ok(out)
            }
            (Value::Int(a), Value::Float(b)) => self.apply_float_op(op, *a as f64, *b),
            (Value::Float(a), Value::Int(b)) => self.apply_float_op(op, *a, *b as f64),
            (Value::Str(a), Value::Str(b)) => match op {
                "<" => Ok(Value::Bool(a < b)),
                "<=" => Ok(Value::Bool(a <= b)),
                ">" => Ok(Value::Bool(a > b)),
                ">=" => Ok(Value::Bool(a >= b)),
                _ => err(format!("字符串不支持运算符 `{op}`")),
            },
            (Value::Char(a), Value::Char(b)) => match op {
                "<" => Ok(Value::Bool(a < b)),
                "<=" => Ok(Value::Bool(a <= b)),
                ">" => Ok(Value::Bool(a > b)),
                ">=" => Ok(Value::Bool(a >= b)),
                _ => err(format!("字符不支持运算符 `{op}`")),
            },
            (Value::Bool(a), Value::Bool(b)) => match op {
                "&" => Ok(Value::Bool(*a & *b)),
                "|" => Ok(Value::Bool(*a | *b)),
                _ => err(format!("布尔值不支持运算符 `{op}`")),
            },
            _ => err(format!(
                "不能对 {} 和 {} 应用 `{op}`",
                l.type_name(),
                r.type_name()
            )),
        }
    }

    fn apply_float_op(&self, op: &str, a: f64, b: f64) -> EvalResult<Value> {
        let out = match op {
            "<" => Value::Bool(a < b),
            "<=" => Value::Bool(a <= b),
            ">" => Value::Bool(a > b),
            ">=" => Value::Bool(a >= b),
            "+" => Value::Float(a + b),
            "-" => Value::Float(a - b),
            "*" => Value::Float(a * b),
            "/" => Value::Float(a / b),
            "%" => Value::Float(a % b),
            other => return err(format!("浮点数不支持运算符 `{other}`")),
        };
        Ok(out)
    }

    fn bind_pattern_into(
        &mut self,
        env: &Env,
        pat: &Pattern,
        value: Value,
        mutable: bool,
    ) -> EvalResult<()> {
        let mut binds = HashMap::new();
        if !match_pattern(pat, &value, &mut binds) {
            return err(format!("模式匹配失败（值：{}）", debug_value(&value)));
        }
        for (k, v) in binds {
            env.define(&k, v, mutable);
        }
        Ok(())
    }

    // --------------------------- 字符串插值 ---------------------------

    fn eval_string(&mut self, raw: &str, env: &Env) -> EvalResult<Value> {
        let chars: Vec<char> = raw.chars().collect();
        let mut i = 0usize;
        let mut out = String::new();
        while i < chars.len() {
            let c = chars[i];
            if c == '{' {
                if i + 1 < chars.len() && chars[i + 1] == '{' {
                    out.push('{');
                    i += 2;
                    continue;
                }
                let start = i + 1;
                let mut depth = 0usize;
                let mut j = start;
                let mut in_str = false;
                let mut escaped = false;
                let mut close = None;
                while j < chars.len() {
                    let ch = chars[j];
                    if in_str {
                        if escaped {
                            escaped = false;
                        } else if ch == '\\' {
                            escaped = true;
                        } else if ch == '"' {
                            in_str = false;
                        }
                        j += 1;
                        continue;
                    }
                    match ch {
                        '"' => in_str = true,
                        '{' => depth += 1,
                        '}' => {
                            if depth == 0 {
                                close = Some(j);
                                break;
                            }
                            depth -= 1;
                        }
                        _ => {}
                    }
                    j += 1;
                }
                let close = close.ok_or_else(|| {
                    Signal::Error(format!("字符串插值中的 `{{` 没有闭合：\"{raw}\""))
                })?;
                let content: String = chars[start..close].iter().collect();
                let (expr_src, spec) = split_format_spec(&content);
                let expr = linx_syntax::parse_expr(expr_src.trim()).map_err(|d| {
                    Signal::Error(format!(
                        "插值表达式 `{}` 解析失败（第 {} 行第 {} 列）：{}",
                        expr_src, d.line, d.col, d.message
                    ))
                })?;
                let val = self.eval_expr(&expr, env)?;
                out.push_str(&format_value(&val, spec.as_deref()));
                i = close + 1;
                continue;
            }
            if c == '}' && i + 1 < chars.len() && chars[i + 1] == '}' {
                out.push('}');
                i += 2;
                continue;
            }
            out.push(c);
            i += 1;
        }
        Ok(Value::Str(out))
    }
}

// ------------------------------- 模式匹配 -------------------------------

fn match_pattern(pat: &Pattern, value: &Value, binds: &mut HashMap<String, Value>) -> bool {
    match pat {
        Pattern::Wild => true,
        Pattern::Ident(name) => {
            binds.insert(name.clone(), value.clone());
            true
        }
        Pattern::Lit(expr) => match pattern_lit_value(expr) {
            Some(v) => values_equal(&v, value),
            None => false,
        },
        Pattern::Tuple(pats) => match value {
            Value::Tuple(items) => {
                if pats.len() != items.len() {
                    return false;
                }
                let mut local = HashMap::new();
                for (p, v) in pats.iter().zip(items.iter()) {
                    if !match_pattern(p, v, &mut local) {
                        return false;
                    }
                }
                binds.extend(local);
                true
            }
            _ => false,
        },
        Pattern::Variant { path, fields } => match value {
            Value::Enum {
                variant, payload, ..
            } => {
                let want = path.rsplit("::").next().unwrap_or(path);
                if want != variant {
                    return false;
                }
                match (&**payload, fields.is_empty()) {
                    (Payload::Unit, true) => true,
                    (Payload::Tuple(items), false) => {
                        if items.len() != fields.len() {
                            return false;
                        }
                        let mut local = HashMap::new();
                        for (p, v) in fields.iter().zip(items.iter()) {
                            if !match_pattern(p, v, &mut local) {
                                return false;
                            }
                        }
                        binds.extend(local);
                        true
                    }
                    (Payload::Struct(fs), false) => {
                        // 元组形式模式匹配结构体变体（少见）：按顺序取字段值
                        if fs.len() != fields.len() {
                            return false;
                        }
                        let mut local = HashMap::new();
                        for (p, (_, v)) in fields.iter().zip(fs.iter()) {
                            if !match_pattern(p, v, &mut local) {
                                return false;
                            }
                        }
                        binds.extend(local);
                        true
                    }
                    (Payload::Tuple(_), true) | (Payload::Struct(_), true) => false,
                    (Payload::Unit, false) => false,
                }
            }
            _ => false,
        },
        Pattern::Struct { path, fields } => {
            let fs: Vec<(String, Value)> = match value {
                Value::Struct { fields, .. } => fields.borrow().clone(),
                Value::Enum {
                    variant, payload, ..
                } => {
                    let want = path.rsplit("::").next().unwrap_or(path);
                    if want != variant {
                        return false;
                    }
                    match &**payload {
                        Payload::Struct(fs) => fs.clone(),
                        _ => return false,
                    }
                }
                _ => return false,
            };
            let mut local = HashMap::new();
            for (fname, opt) in fields {
                let Some((_, fv)) = fs.iter().find(|(n, _)| n == fname) else {
                    return false;
                };
                match opt {
                    Some(p) => {
                        if !match_pattern(p, fv, &mut local) {
                            return false;
                        }
                    }
                    None => {
                        local.insert(fname.clone(), fv.clone());
                    }
                }
            }
            binds.extend(local);
            true
        }
    }
}

fn pattern_lit_value(expr: &Expr) -> Option<Value> {
    match expr {
        Expr::Int(s) => parse_int_lit(s).ok().map(Value::Int),
        Expr::Float(s) => parse_float_lit(s).ok().map(Value::Float),
        Expr::Str(s) => Some(Value::Str(s.clone())),
        Expr::Char(c) => Some(Value::Char(*c)),
        Expr::Bool(b) => Some(Value::Bool(*b)),
        Expr::Unary { op, expr } if op == "-" => match &**expr {
            Expr::Int(s) => parse_int_lit(s).ok().map(|i| Value::Int(-i)),
            Expr::Float(s) => parse_float_lit(s).ok().map(|f| Value::Float(-f)),
            _ => None,
        },
        _ => None,
    }
}

// ------------------------------- 字面量解析 -------------------------------

fn parse_int_lit(s: &str) -> Result<i64, String> {
    let t: String = s.chars().filter(|c| *c != '_').collect();
    let (radix, rest) = if let Some(r) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        (16, r)
    } else if let Some(r) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        (2, r)
    } else if let Some(r) = t.strip_prefix("0o").or_else(|| t.strip_prefix("0O")) {
        (8, r)
    } else {
        (10, t.as_str())
    };
    let suffixes = [
        "i128", "u128", "isize", "usize", "i64", "u64", "i32", "u32", "i16", "u16", "i8", "u8",
    ];
    let mut body = rest;
    for suf in suffixes {
        if let Some(cand) = rest.strip_suffix(suf) {
            if !cand.is_empty() && cand.chars().all(|c| c.is_digit(radix)) {
                body = cand;
                break;
            }
        }
    }
    i64::from_str_radix(body, radix).map_err(|e| format!("{e}"))
}

fn parse_float_lit(s: &str) -> Result<f64, String> {
    let t: String = s.chars().filter(|c| *c != '_').collect();
    let body = t
        .strip_suffix("f32")
        .or_else(|| t.strip_suffix("f64"))
        .unwrap_or(&t);
    body.parse::<f64>().map_err(|e| format!("{e}"))
}

// ------------------------------- 片段辅助 -------------------------------

fn base_type_name(ty: &Type) -> String {
    match ty {
        Type::Named { path, .. } => path.clone(),
        Type::Ref { inner, .. } => base_type_name(inner),
        other => linx_syntax::parser::render_type(other),
    }
}

/// 拆分插值表达式与格式说明：`expr:?` -> ("expr", Some("?"))；
/// 注意避免把路径分隔符 `::` 当作格式说明。
fn split_format_spec(content: &str) -> (String, Option<String>) {
    let chars: Vec<char> = content.chars().collect();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => in_str = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ':' if depth == 0 => {
                let prev = if i > 0 { Some(chars[i - 1]) } else { None };
                let next = chars.get(i + 1).copied();
                if next == Some(':') {
                    i += 2;
                    continue;
                }
                if prev == Some(':') {
                    i += 1;
                    continue;
                }
                let expr: String = chars[..i].iter().collect();
                let spec: String = chars[i + 1..].iter().collect();
                let spec = spec.trim();
                let spec = if spec.is_empty() {
                    None
                } else {
                    Some(spec.to_string())
                };
                return (expr, spec);
            }
            _ => {}
        }
        i += 1;
    }
    (content.to_string(), None)
}
