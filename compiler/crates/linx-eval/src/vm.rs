//! 静态槽位字节码 VM（热路径快通道）。
//!
//! 将可编译的函数降级为线性指令序列：局部变量在编译期分配为整数槽位，
//! 执行期是 `Vec<Value>` 数组下标，彻底消除 `Env` 的锁与字符串哈希，
//! 以及 AST 逐节点递归分派。遇到不支持的构造时 `compile_fn` 返回 `None`，
//! 由 `Interp::call_function` 回退到通用 AST 解释器，保证全语言语义不变。
//!
//! GC 安全：纯标量指令不分配堆对象；`Safepoint`（循环回边）与
//! `Call`/`CallMethod` 之前把活跃槽位与操作数栈临时登记到 `Interp::temps`
//! 作为根，调用结束后撤销。

use super::*;

pub(super) type EvalResult<T> = Result<T, Signal>;

#[derive(Debug, Clone)]
pub(super) enum Op {
    PushInt(i64),
    PushFloat(f64),
    PushBool(bool),
    PushStr(String),
    PushUnit,
    Load(u32),
    Store(u32),
    StoreAssign(u32),
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Neg,
    Not,
    CastTo(String),
    Pop,
    Jump(usize),
    JumpIfFalse(usize),
    Call { key: (String, String), argc: u32 },
    CallMethod { name: String, argc: u32 },
    Safepoint,
    Return,
}

#[derive(Debug, Clone)]
pub(super) struct Chunk {
    pub ops: Vec<Op>,
    pub slots: Vec<String>,
}

struct Compiler<'a> {
    module: &'a str,
    fns: &'a HashMap<(String, String), FnItem>,
    slots: Vec<String>,
    ops: Vec<Op>,
    breaks: Vec<Vec<usize>>,
    continues: Vec<Vec<usize>>,
}

impl<'a> Compiler<'a> {
    fn slot(&mut self, name: &str) -> u32 {
        if let Some(i) = self.slots.iter().position(|n| n == name) {
            return i as u32;
        }
        self.slots.push(name.to_string());
        (self.slots.len() - 1) as u32
    }

    fn slot_of(&self, name: &str) -> Option<u32> {
        self.slots.iter().position(|n| n == name).map(|i| i as u32)
    }

    fn emit(&mut self, op: Op) -> usize {
        let i = self.ops.len();
        self.ops.push(op);
        i
    }

    fn compile_block(&mut self, b: &Block) -> bool {
        for s in &b.stmts {
            if !self.compile_stmt(&s.stmt) {
                return false;
            }
        }
        match &b.tail {
            Some(e) => self.compile_expr(e),
            None => {
                self.emit(Op::PushUnit);
                true
            }
        }
    }

    fn compile_stmt(&mut self, s: &Stmt) -> bool {
        match s {
            Stmt::Let { ghost: false, pat: Pattern::Ident(name), ty: None, init } => {
                let idx = self.slot(name);
                if !self.compile_expr(init) {
                    return false;
                }
                self.emit(Op::Store(idx));
                true
            }
            Stmt::Var { ghost: false, pat: Pattern::Ident(name), ty: None, init: Some(init) } => {
                let idx = self.slot(name);
                if !self.compile_expr(init) {
                    return false;
                }
                self.emit(Op::Store(idx));
                true
            }
            Stmt::Assign { target: Expr::Path(name), op, value } => {
                let Some(idx) = self.slot_of(name) else { return false };
                if op == "=" {
                    if !self.compile_expr(value) {
                        return false;
                    }
                    self.emit(Op::StoreAssign(idx));
                    return true;
                }
                let arith = match op.as_str() {
                    "+=" => Op::Add,
                    "-=" => Op::Sub,
                    "*=" => Op::Mul,
                    "/=" => Op::Div,
                    "%=" => Op::Rem,
                    _ => return false,
                };
                self.emit(Op::Load(idx));
                if !self.compile_expr(value) {
                    return false;
                }
                self.emit(arith);
                self.emit(Op::StoreAssign(idx));
                true
            }
            Stmt::While { cond, body, .. } => {
                let head = self.ops.len();
                if !self.compile_expr(cond) {
                    return false;
                }
                let j_end = self.emit(Op::JumpIfFalse(0));
                self.breaks.push(Vec::new());
                self.continues.push(Vec::new());
                for s in &body.stmts {
                    if !self.compile_stmt(&s.stmt) {
                        return false;
                    }
                }
                if let Some(tail) = &body.tail {
                    if !self.compile_expr(tail) {
                        return false;
                    }
                    self.emit(Op::Pop);
                }
                self.emit(Op::Safepoint);
                self.emit(Op::Jump(head));
                let end = self.ops.len();
                self.ops[j_end] = Op::JumpIfFalse(end);
                for b in self.breaks.pop().unwrap() {
                    self.ops[b] = Op::Jump(end);
                }
                for c in self.continues.pop().unwrap() {
                    self.ops[c] = Op::Jump(head);
                }
                self.emit(Op::PushUnit);
                true
            }
            Stmt::Expr(e) => {
                if !self.compile_expr(e) {
                    return false;
                }
                self.emit(Op::Pop);
                true
            }
            _ => false,
        }
    }

    fn compile_expr(&mut self, e: &Expr) -> bool {
        match e {
            Expr::Int(s) => match parse_int_lit(s) {
                Ok(i) => {
                    self.emit(Op::PushInt(i));
                    true
                }
                Err(_) => false,
            },
            Expr::Float(s) => match parse_float_lit(s) {
                Ok(f) => {
                    self.emit(Op::PushFloat(f));
                    true
                }
                Err(_) => false,
            },
            Expr::Bool(b) => {
                self.emit(Op::PushBool(*b));
                true
            }
            Expr::Cast { expr, ty } => {
                let Type::Named { path, .. } = ty else {
                    return false;
                };
                if !self.compile_expr(expr) {
                    return false;
                }
                self.emit(Op::CastTo(path.clone()));
                true
            }
            Expr::Str(s) if !s.contains('{') && !s.contains('}') && !s.contains('\\') => {
                self.emit(Op::PushStr(s.clone()));
                true
            }
            Expr::Unit => {
                self.emit(Op::PushUnit);
                true
            }
            Expr::Path(name) => match self.slot_of(name) {
                Some(i) => {
                    self.emit(Op::Load(i));
                    true
                }
                None => false,
            },
            Expr::Unary { op, expr } => {
                let o = match op.as_str() {
                    "-" => Op::Neg,
                    "!" => Op::Not,
                    _ => return false,
                };
                if !self.compile_expr(expr) {
                    return false;
                }
                self.emit(o);
                true
            }
            Expr::Binary { op, lhs, rhs } => {
                let o = match op.as_str() {
                    "+" => Op::Add,
                    "-" => Op::Sub,
                    "*" => Op::Mul,
                    "/" => Op::Div,
                    "%" => Op::Rem,
                    "==" => Op::Eq,
                    "!=" => Op::Ne,
                    "<" => Op::Lt,
                    "<=" => Op::Le,
                    ">" => Op::Gt,
                    ">=" => Op::Ge,
                    _ => return false,
                };
                if !self.compile_expr(lhs) || !self.compile_expr(rhs) {
                    return false;
                }
                self.emit(o);
                true
            }
            Expr::Call { callee, args } => {
                let Expr::Path(name) = &**callee else { return false };
                let key = (self.module.to_string(), name.clone());
                if !self.fns.contains_key(&key) {
                    return false;
                }
                for a in args {
                    if !self.compile_expr(a) {
                        return false;
                    }
                }
                self.emit(Op::Call { key, argc: args.len() as u32 });
                true
            }
            Expr::MethodCall { recv, name, args } => {
                if !self.compile_expr(recv) {
                    return false;
                }
                for a in args {
                    if !self.compile_expr(a) {
                        return false;
                    }
                }
                self.emit(Op::CallMethod { name: name.clone(), argc: args.len() as u32 });
                true
            }
            Expr::If { cond, then, else_ } => {
                if !self.compile_expr(cond) {
                    return false;
                }
                let j_else = self.emit(Op::JumpIfFalse(0));
                if !self.compile_block(then) {
                    return false;
                }
                let j_end = self.emit(Op::Jump(0));
                let else_at = self.ops.len();
                self.ops[j_else] = Op::JumpIfFalse(else_at);
                match else_ {
                    Some(e) => {
                        if !self.compile_expr(e) {
                            return false;
                        }
                    }
                    None => {
                        self.emit(Op::PushUnit);
                    }
                }
                let end = self.ops.len();
                self.ops[j_end] = Op::Jump(end);
                true
            }
            Expr::Return(Some(e)) => {
                if !self.compile_expr(e) {
                    return false;
                }
                self.emit(Op::Return);
                true
            }
            Expr::Break => {
                if self.breaks.is_empty() {
                    return false;
                }
                let i = self.emit(Op::Jump(0));
                self.breaks.last_mut().unwrap().push(i);
                true
            }
            Expr::Continue => {
                if self.continues.is_empty() {
                    return false;
                }
                let i = self.emit(Op::Jump(0));
                self.continues.last_mut().unwrap().push(i);
                true
            }
            _ => false,
        }
    }
}

/// 将函数体编译为静态槽位字节码；任一构造不支持则返回 `None`。
pub(super) fn compile_fn(
    module: &str,
    f: &FnItem,
    fns: &HashMap<(String, String), FnItem>,
) -> Option<Chunk> {
    let mut c = Compiler {
        module,
        fns,
        slots: Vec::new(),
        ops: Vec::new(),
        breaks: Vec::new(),
        continues: Vec::new(),
    };
    for p in &f.params {
        if let ParamKind::Normal { name, .. } = &p.kind {
            c.slot(name);
        }
    }
    if !c.compile_block(&f.body) {
        return None;
    }
    c.emit(Op::Return);
    Some(Chunk { ops: c.ops, slots: c.slots })
}

fn pop2(stack: &mut Vec<Value>) -> (Value, Value) {
    let r = stack.pop().expect("VM 栈下溢");
    let l = stack.pop().expect("VM 栈下溢");
    (l, r)
}

fn needs_gc_root(v: &Value) -> bool {
    matches!(
        v,
        Value::Array(_)
            | Value::Vec(_)
            | Value::Map(_)
            | Value::Set(_)
            | Value::Tuple(_)
            | Value::Struct { .. }
            | Value::Enum { .. }
            | Value::Closure(_)
    )
}

fn bin_op(heap: &Heap, op: &str, l: Value, r: Value) -> Result<Value, String> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => Ok(match op {
            "+" => Value::Int(a.wrapping_add(b)),
            "-" => Value::Int(a.wrapping_sub(b)),
            "*" => Value::Int(a.wrapping_mul(b)),
            "/" if b != 0 => Value::Int(a / b),
            "%" if b != 0 => Value::Int(a % b),
            "==" => Value::Bool(a == b),
            "!=" => Value::Bool(a != b),
            "<" => Value::Bool(a < b),
            "<=" => Value::Bool(a <= b),
            ">" => Value::Bool(a > b),
            ">=" => Value::Bool(a >= b),
            _ => return Err(format!("整数不支持运算符 `{op}`")),
        }),
        (Value::Float(a), Value::Float(b)) => float_bin(op, a, b),
        (Value::Int(a), Value::Float(b)) => float_bin(op, a as f64, b),
        (Value::Float(a), Value::Int(b)) => float_bin(op, a, b as f64),
        (Value::Str(a), Value::Str(b)) if op == "+" => Ok(Value::Str(format!("{a}{b}"))),
        (l, r) if op == "==" => Ok(Value::Bool(values_equal(heap, &l, &r))),
        (l, r) if op == "!=" => Ok(Value::Bool(!values_equal(heap, &l, &r))),
        _ => Err(format!("VM 不支持的二元运算 `{op}`")),
    }
}

fn float_bin(op: &str, a: f64, b: f64) -> Result<Value, String> {
    Ok(match op {
        "+" => Value::Float(a + b),
        "-" => Value::Float(a - b),
        "*" => Value::Float(a * b),
        "/" => Value::Float(a / b),
        "%" => Value::Float(a % b),
        "==" => Value::Bool(a == b),
        "!=" => Value::Bool(a != b),
        "<" => Value::Bool(a < b),
        "<=" => Value::Bool(a <= b),
        ">" => Value::Bool(a > b),
        ">=" => Value::Bool(a >= b),
        _ => return Err(format!("VM 浮点数不支持运算符 `{op}`")),
    })
}

impl Interp {
    pub(super) fn run_chunk(&mut self, chunk: &Chunk, args: &[Value]) -> EvalResult<Value> {
        let mut locals = vec![Value::Unit; chunk.slots.len()];
        for (i, v) in args.iter().take(locals.len()).enumerate() {
            locals[i] = v.clone();
        }
        let mut stack: Vec<Value> = Vec::with_capacity(16);
        let mut pc = 0usize;
        loop {
            match &chunk.ops[pc] {
                Op::PushInt(i) => stack.push(Value::Int(*i)),
                Op::PushFloat(f) => stack.push(Value::Float(*f)),
                Op::PushBool(b) => stack.push(Value::Bool(*b)),
                Op::PushStr(s) => stack.push(Value::Str(s.clone())),
                Op::PushUnit => stack.push(Value::Unit),
                Op::Load(i) => stack.push(locals[*i as usize].clone()),
                Op::Store(i) => locals[*i as usize] = stack.pop().expect("VM 栈下溢"),
                Op::StoreAssign(i) => locals[*i as usize] = stack.pop().expect("VM 栈下溢"),
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem | Op::Eq | Op::Ne | Op::Lt
                | Op::Le | Op::Gt | Op::Ge => {
                    let name = match chunk.ops[pc] {
                        Op::Add => "+",
                        Op::Sub => "-",
                        Op::Mul => "*",
                        Op::Div => "/",
                        Op::Rem => "%",
                        Op::Eq => "==",
                        Op::Ne => "!=",
                        Op::Lt => "<",
                        Op::Le => "<=",
                        Op::Gt => ">",
                        Op::Ge => ">=",
                        _ => unreachable!(),
                    };
                    let (l, r) = pop2(&mut stack);
                    match bin_op(&self.heap, name, l, r) {
                        Ok(v) => stack.push(v),
                        Err(e) => return Err(Signal::Error(e)),
                    }
                }
                Op::Neg => {
                    let v = stack.pop().expect("VM 栈下溢");
                    match v {
                        Value::Int(i) => stack.push(Value::Int(i.wrapping_neg())),
                        Value::Float(f) => stack.push(Value::Float(-f)),
                        other => return Err(Signal::Error(format!("`-` 不支持 {}", other.type_name()))),
                    }
                }
                Op::Not => {
                    let v = stack.pop().expect("VM 栈下溢");
                    match v {
                        Value::Bool(b) => stack.push(Value::Bool(!b)),
                        Value::Int(i) => stack.push(Value::Int(!i)),
                        other => return Err(Signal::Error(format!("`!` 不支持 {}", other.type_name()))),
                    }
                }
                Op::CastTo(target) => {
                    let v = stack.pop().expect("VM 栈下溢");
                    stack.push(cast_numeric(&v, target));
                }
                Op::Pop => {
                    stack.pop();
                }
                Op::Jump(t) => {
                    pc = *t;
                    continue;
                }
                Op::JumpIfFalse(t) => {
                    let c = stack.pop().expect("VM 栈下溢");
                    if !as_bool(&c).map_err(Signal::Error)? {
                        pc = *t;
                        continue;
                    }
                }
                Op::Safepoint => {
                    if self.gc.due(&self.heap) {
                        let base = self.temps.len();
                        self.temps.extend(locals.iter().filter(|v| needs_gc_root(v)).cloned());
                        self.temps.extend(stack.iter().filter(|v| needs_gc_root(v)).cloned());
                        self.collect_now();
                        self.temps.truncate(base);
                    }
                }
                Op::Call { key, argc } => {
                    let start = stack.len() - *argc as usize;
                    let base = self.temps.len();
                    self.temps.extend(locals.iter().filter(|v| needs_gc_root(v)).cloned());
                    self.temps.extend(stack.iter().filter(|v| needs_gc_root(v)).cloned());
                    let r = self.call_by_key(key, &stack[start..]);
                    self.temps.truncate(base);
                    stack.truncate(start);
                    stack.push(r?);
                }
                Op::CallMethod { name, argc } => {
                    let start = stack.len() - (1 + *argc as usize);
                    let base = self.temps.len();
                    self.temps.extend(locals.iter().filter(|v| needs_gc_root(v)).cloned());
                    self.temps.extend(stack.iter().filter(|v| needs_gc_root(v)).cloned());
                    let recv = stack[start].clone();
                    let r = self.call_method(recv, name, &stack[start + 1..]);
                    self.temps.truncate(base);
                    stack.truncate(start);
                    stack.push(r?);
                }
                Op::Return => return Ok(stack.pop().unwrap_or(Value::Unit)),
            }
            pc += 1;
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use linx_syntax::parse;

    #[test]
    fn vm_compiles_float_and_cast_hot_loops_but_falls_back_on_vec() {
        let module = parse(
            "module vm_float\n\
             fn hot(n: i64) -> f64 {\n\
                 var x = 1.0\n\
                 var i = 0\n\
                 while i < n {\n\
                     x += (i as f64) * 0.5 + x.sin()\n\
                     i += 1\n\
                 }\n\
                 return x\n\
             }\n\
             fn vec_sum() -> i64 {\n\
                 var v: Vec<i64> = Vec::new()\n\
                 v.push(1)\n\
                 return v[0]\n\
             }\n",
        )
        .expect("解析测试模块失败");
        let mut fns: HashMap<(String, String), FnItem> = HashMap::new();
        for item in &module.items {
            if let ItemKind::Fn(f) = &item.kind {
                fns.insert((module.name.clone(), f.name.clone()), f.clone());
            }
        }
        let get = |name: &str| -> &FnItem {
            module
                .items
                .iter()
                .find_map(|it| match &it.kind {
                    ItemKind::Fn(f) if f.name == name => Some(f),
                    _ => None,
                })
                .expect("缺少测试函数")
        };
        assert!(
            compile_fn(&module.name, get("hot"), &fns).is_some(),
            "浮点 + `as` 转换 + 浮点方法的标量循环应编译进 VM"
        );
        assert!(
            compile_fn(&module.name, get("vec_sum"), &fns).is_none(),
            "Vec 访问仍回退 AST 解释器（保持语义，不静默失败）"
        );
    }
}
