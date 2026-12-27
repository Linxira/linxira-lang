//! 静态槽位字节码 VM（热路径快通道）。
//!
//! 将可编译的函数降级为线性指令序列：局部变量在编译期分配为整数槽位，
//! 执行期是 `Vec<Value>` 数组下标，彻底消除 `Env` 的锁与字符串哈希，
//! 以及 AST 逐节点递归分派。遇到不支持的构造时 `compile_fn` 返回 `None`，
//! 由 `Interp::call_function` 回退到通用 AST 解释器，保证全语言语义不变。
//!
//! 覆盖范围：标量/浮点/字符/字符串字面量、局部 `let`/`var`（含类型标注）、
//! 赋值与复合赋值（局部变量、`v[i] = x`、`s.field = x`）、算术/比较/位运算、
//! 短路 `&&`/`||`、范围 `..`/`..=`、`while`、`if`、`for-in`（范围与序列）、
//! C 风格 `for`、`break`/`continue`、`return`、函数调用、内建/构造路径调用
//! （`Vec::new`/`Map::new`/`println` 等）、任意方法调用、字段读取、下标读写。
//! 尚不支持：字符串插值、闭包、`match`、结构体/枚举/数组字面量、`?` 等。
//!
//! GC 安全：纯标量指令不分配堆对象；`Safepoint`（循环回边）与
//! `Call`/`CallPath`/`CallMethod` 之前把活跃槽位与操作数栈临时登记到
//! `Interp::temps` 作为根，调用结束后撤销。

use super::*;

pub(super) type EvalResult<T> = Result<T, Signal>;

#[derive(Debug, Clone)]
pub(super) enum Op {
    PushInt(i64),
    PushFloat(f64),
    PushBool(bool),
    PushChar(char),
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
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    /// `..`（false）/ `..=`（true）
    MakeRange(bool),
    Neg,
    Not,
    CastTo(String),
    Dup,
    Pop,
    /// 下标读取：栈顶依次为 base、index（index 在栈顶）。
    Index,
    /// 下标写回：栈顶依次为 rhs、base、index（index 在栈顶）。
    IndexAssign { op: String },
    /// 字段读取：弹出 base，压入字段值。
    GetField(String),
    /// 字段写回：栈顶依次为 rhs、base（base 在栈顶）。
    FieldAssign { name: String, op: String },
    /// 取可迭代对象长度：弹出 iterable，压入 i64。
    IterLen,
    /// 取可迭代对象元素：栈顶依次为 iterable、index（index 在栈顶）。
    IterGet,
    Jump(usize),
    JumpIfFalse(usize),
    JumpIfTrue(usize),
    Call { key: (String, String), argc: u32 },
    CallPath { path: String, argc: u32 },
    CallMethod { name: String, argc: u32 },
    Safepoint,
    Return,
}

#[derive(Debug, Clone)]
pub(super) struct Chunk {
    pub module: String,
    pub ops: Vec<Op>,
    pub slots: Vec<String>,
}

/// 复合赋值运算符 → 对应二元指令。
fn compound_bin(op: &str) -> Option<Op> {
    Some(match op {
        "+=" => Op::Add,
        "-=" => Op::Sub,
        "*=" => Op::Mul,
        "/=" => Op::Div,
        "%=" => Op::Rem,
        "&=" => Op::BitAnd,
        "|=" => Op::BitOr,
        "^=" => Op::BitXor,
        "<<=" => Op::Shl,
        ">>=" => Op::Shr,
        _ => return None,
    })
}

struct Compiler<'a> {
    module: &'a str,
    fns: &'a HashMap<(String, String), FnItem>,
    slots: Vec<String>,
    ops: Vec<Op>,
    breaks: Vec<Vec<usize>>,
    continues: Vec<Vec<usize>>,
    tmp_seq: usize,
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

    /// 编译器内部临时槽位（循环边界 / 迭代游标），不暴露给源码名字。
    fn hidden_slot(&mut self, tag: &str) -> u32 {
        self.tmp_seq += 1;
        let name = format!("\u{0}{tag}#{}", self.tmp_seq);
        self.slot(&name)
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

    /// 编译循环体语句（尾表达式求值后丢弃）。
    fn compile_loop_body(&mut self, body: &Block) -> bool {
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
        true
    }

    fn compile_stmt(&mut self, s: &Stmt) -> bool {
        match s {
            Stmt::Let {
                ghost: false,
                pat: Pattern::Ident(name),
                init,
                ..
            } => {
                let idx = self.slot(name);
                if !self.compile_expr(init) {
                    return false;
                }
                self.emit(Op::Store(idx));
                true
            }
            Stmt::Let {
                ghost: false,
                pat: Pattern::Wild,
                init,
                ..
            } => {
                if !self.compile_expr(init) {
                    return false;
                }
                self.emit(Op::Pop);
                true
            }
            Stmt::Var {
                ghost: false,
                pat: Pattern::Ident(name),
                init,
                ..
            } => {
                let idx = self.slot(name);
                match init {
                    Some(init) => {
                        if !self.compile_expr(init) {
                            return false;
                        }
                    }
                    None => {
                        self.emit(Op::PushUnit);
                    }
                }
                self.emit(Op::Store(idx));
                true
            }
            Stmt::Var {
                ghost: false,
                pat: Pattern::Wild,
                init,
                ..
            } => {
                if let Some(init) = init {
                    if !self.compile_expr(init) {
                        return false;
                    }
                    self.emit(Op::Pop);
                }
                true
            }
            Stmt::Assign { target, op, value } => self.compile_assign(target, op, value),
            Stmt::While { cond, body, .. } => {
                let head = self.ops.len();
                if !self.compile_expr(cond) {
                    return false;
                }
                let j_end = self.emit(Op::JumpIfFalse(0));
                self.breaks.push(Vec::new());
                self.continues.push(Vec::new());
                if !self.compile_loop_body(body) {
                    return false;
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
                true
            }
            Stmt::ForIn { pat, iter, body } => self.compile_for_in(pat, iter, body),
            Stmt::ForC {
                init_name,
                init,
                cond,
                step_name,
                step_op,
                step,
                body,
            } => self.compile_for_c(init_name, init, cond, step_name, step_op, step, body),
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

    fn compile_assign(&mut self, target: &Expr, op: &str, value: &Expr) -> bool {
        match target {
            Expr::Path(name) => {
                let Some(idx) = self.slot_of(name) else {
                    return false;
                };
                if op == "=" {
                    if !self.compile_expr(value) {
                        return false;
                    }
                    self.emit(Op::StoreAssign(idx));
                    return true;
                }
                let Some(arith) = compound_bin(op) else {
                    return false;
                };
                self.emit(Op::Load(idx));
                if !self.compile_expr(value) {
                    return false;
                }
                self.emit(arith);
                self.emit(Op::StoreAssign(idx));
                true
            }
            Expr::Index { recv, index } => {
                if op != "=" && compound_bin(op).is_none() {
                    return false;
                }
                // 与 AST 解释器一致：先求右侧，再求目标（base、index），最后写回。
                if !self.compile_expr(value) {
                    return false;
                }
                if !self.compile_expr(recv) {
                    return false;
                }
                if !self.compile_expr(index) {
                    return false;
                }
                self.emit(Op::IndexAssign { op: op.to_string() });
                true
            }
            Expr::Field { recv, name } => {
                if op != "=" && compound_bin(op).is_none() {
                    return false;
                }
                if !self.compile_expr(value) {
                    return false;
                }
                if !self.compile_expr(recv) {
                    return false;
                }
                self.emit(Op::FieldAssign {
                    name: name.clone(),
                    op: op.to_string(),
                });
                true
            }
            Expr::Unary { op: uop, expr } if uop == "*" => self.compile_assign(expr, op, value),
            _ => false,
        }
    }

    fn compile_for_in(&mut self, pat: &Pattern, iter: &Expr, body: &Block) -> bool {
        // 范围字面量（`0..n` / `0..=n`）：直接整数计数，不分配 Range 值。
        if let Expr::Binary { op, lhs, rhs } = iter {
            if op == ".." || op == "..=" {
                let inclusive = op == "..=";
                let var = match pat {
                    Pattern::Ident(n) => self.slot(n),
                    Pattern::Wild => self.hidden_slot("rvar"),
                    _ => return false,
                };
                let end_slot = self.hidden_slot("rend");
                if !self.compile_expr(lhs) {
                    return false;
                }
                self.emit(Op::Store(var));
                if !self.compile_expr(rhs) {
                    return false;
                }
                self.emit(Op::Store(end_slot));
                let head = self.ops.len();
                self.emit(Op::Load(var));
                self.emit(Op::Load(end_slot));
                self.emit(if inclusive { Op::Le } else { Op::Lt });
                let j_end = self.emit(Op::JumpIfFalse(0));
                self.breaks.push(Vec::new());
                self.continues.push(Vec::new());
                if !self.compile_loop_body(body) {
                    return false;
                }
                let step_at = self.ops.len();
                for c in self.continues.pop().unwrap() {
                    self.ops[c] = Op::Jump(step_at);
                }
                self.emit(Op::Load(var));
                self.emit(Op::PushInt(1));
                self.emit(Op::Add);
                self.emit(Op::StoreAssign(var));
                self.emit(Op::Safepoint);
                self.emit(Op::Jump(head));
                let end = self.ops.len();
                self.ops[j_end] = Op::JumpIfFalse(end);
                for b in self.breaks.pop().unwrap() {
                    self.ops[b] = Op::Jump(end);
                }
                return true;
            }
        }
        // 其它可迭代值（Vec/数组/字符串/范围值/Option）：隐藏槽位保存序列与游标。
        let item_slot = match pat {
            Pattern::Ident(n) => Some(self.slot(n)),
            Pattern::Wild => None,
            _ => return false,
        };
        let seq_slot = self.hidden_slot("iter");
        let idx_slot = self.hidden_slot("iidx");
        let len_slot = self.hidden_slot("ilen");
        if !self.compile_expr(iter) {
            return false;
        }
        self.emit(Op::Store(seq_slot));
        self.emit(Op::Load(seq_slot));
        self.emit(Op::IterLen);
        self.emit(Op::Store(len_slot));
        self.emit(Op::PushInt(0));
        self.emit(Op::Store(idx_slot));
        let head = self.ops.len();
        self.emit(Op::Load(idx_slot));
        self.emit(Op::Load(len_slot));
        self.emit(Op::Lt);
        let j_end = self.emit(Op::JumpIfFalse(0));
        self.breaks.push(Vec::new());
        self.continues.push(Vec::new());
        self.emit(Op::Load(seq_slot));
        self.emit(Op::Load(idx_slot));
        self.emit(Op::IterGet);
        match item_slot {
            Some(slot) => {
                self.emit(Op::Store(slot));
            }
            None => {
                self.emit(Op::Pop);
            }
        }
        if !self.compile_loop_body(body) {
            return false;
        }
        let step_at = self.ops.len();
        for c in self.continues.pop().unwrap() {
            self.ops[c] = Op::Jump(step_at);
        }
        self.emit(Op::Load(idx_slot));
        self.emit(Op::PushInt(1));
        self.emit(Op::Add);
        self.emit(Op::StoreAssign(idx_slot));
        self.emit(Op::Safepoint);
        self.emit(Op::Jump(head));
        let end = self.ops.len();
        self.ops[j_end] = Op::JumpIfFalse(end);
        for b in self.breaks.pop().unwrap() {
            self.ops[b] = Op::Jump(end);
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_for_c(
        &mut self,
        init_name: &str,
        init: &Expr,
        cond: &Expr,
        step_name: &str,
        step_op: &str,
        step: &Expr,
        body: &Block,
    ) -> bool {
        let var = self.slot(init_name);
        // 步进变量必须就是初始化的循环变量（`for i := 1; ...; i += 1`）。
        if self.slot_of(step_name) != Some(var) {
            return false;
        }
        if !self.compile_expr(init) {
            return false;
        }
        self.emit(Op::Store(var));
        let head = self.ops.len();
        if !self.compile_expr(cond) {
            return false;
        }
        let j_end = self.emit(Op::JumpIfFalse(0));
        self.breaks.push(Vec::new());
        self.continues.push(Vec::new());
        if !self.compile_loop_body(body) {
            return false;
        }
        let step_at = self.ops.len();
        for c in self.continues.pop().unwrap() {
            self.ops[c] = Op::Jump(step_at);
        }
        if step_op == "=" {
            if !self.compile_expr(step) {
                return false;
            }
            self.emit(Op::StoreAssign(var));
        } else {
            let Some(arith) = compound_bin(step_op) else {
                return false;
            };
            self.emit(Op::Load(var));
            if !self.compile_expr(step) {
                return false;
            }
            self.emit(arith);
            self.emit(Op::StoreAssign(var));
        }
        self.emit(Op::Safepoint);
        self.emit(Op::Jump(head));
        let end = self.ops.len();
        self.ops[j_end] = Op::JumpIfFalse(end);
        for b in self.breaks.pop().unwrap() {
            self.ops[b] = Op::Jump(end);
        }
        true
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
            Expr::Char(c) => {
                self.emit(Op::PushChar(*c));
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
                if op == "&&" || op == "||" {
                    if !self.compile_expr(lhs) {
                        return false;
                    }
                    self.emit(Op::Dup);
                    let j = if op == "&&" {
                        self.emit(Op::JumpIfFalse(0))
                    } else {
                        self.emit(Op::JumpIfTrue(0))
                    };
                    self.emit(Op::Pop);
                    if !self.compile_expr(rhs) {
                        return false;
                    }
                    let end = self.ops.len();
                    self.ops[j] = if op == "&&" {
                        Op::JumpIfFalse(end)
                    } else {
                        Op::JumpIfTrue(end)
                    };
                    return true;
                }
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
                    "&" => Op::BitAnd,
                    "|" => Op::BitOr,
                    "^" => Op::BitXor,
                    "<<" => Op::Shl,
                    ">>" => Op::Shr,
                    ".." => Op::MakeRange(false),
                    "..=" => Op::MakeRange(true),
                    _ => return false,
                };
                if !self.compile_expr(lhs) || !self.compile_expr(rhs) {
                    return false;
                }
                self.emit(o);
                true
            }
            Expr::Call { callee, args } => {
                let Expr::Path(name) = &**callee else {
                    return false;
                };
                // 局部变量可能遮蔽函数/内建名（例如闭包），交给 AST 解释器处理。
                if self.slot_of(name).is_some() {
                    return false;
                }
                let key = (self.module.to_string(), name.clone());
                for a in args {
                    if !self.compile_expr(a) {
                        return false;
                    }
                }
                if self.fns.contains_key(&key) {
                    self.emit(Op::Call { key, argc: args.len() as u32 });
                } else {
                    self.emit(Op::CallPath {
                        path: name.clone(),
                        argc: args.len() as u32,
                    });
                }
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
            Expr::Index { recv, index } => {
                if !self.compile_expr(recv) || !self.compile_expr(index) {
                    return false;
                }
                self.emit(Op::Index);
                true
            }
            Expr::Field { recv, name } => {
                if !self.compile_expr(recv) {
                    return false;
                }
                self.emit(Op::GetField(name.clone()));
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
            Expr::Block(b) => self.compile_block(b),
            Expr::Loop(body) => {
                let head = self.ops.len();
                self.breaks.push(Vec::new());
                self.continues.push(Vec::new());
                if !self.compile_loop_body(body) {
                    return false;
                }
                self.emit(Op::Safepoint);
                self.emit(Op::Jump(head));
                let end = self.ops.len();
                for b in self.breaks.pop().unwrap() {
                    self.ops[b] = Op::Jump(end);
                }
                for c in self.continues.pop().unwrap() {
                    self.ops[c] = Op::Jump(head);
                }
                self.emit(Op::PushUnit);
                true
            }
            Expr::Return(Some(e)) => {
                if !self.compile_expr(e) {
                    return false;
                }
                self.emit(Op::Return);
                true
            }
            Expr::Return(None) => {
                self.emit(Op::PushUnit);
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

/// 校验字节码操作数栈平衡（仅调试构建）：
/// 语句形式的 `while`/`for` 不产生值，任何路径到 `Return` 时栈上应恰有返回值 1 个。
/// 若循环语句遗留单元值，每轮迭代会在栈上累积，进而放大下标/调用点的 GC 根扫描。
#[cfg(debug_assertions)]
fn verify_stack_balance(ops: &[Op]) -> Result<(), String> {
    fn effect(op: &Op) -> (i64, i64) {
        match op {
            Op::PushInt(_)
            | Op::PushFloat(_)
            | Op::PushBool(_)
            | Op::PushChar(_)
            | Op::PushStr(_)
            | Op::PushUnit
            | Op::Load(_)
            | Op::Dup => (0, 1),
            Op::Store(_) | Op::StoreAssign(_) | Op::Pop => (1, 0),
            Op::Neg | Op::Not | Op::CastTo(_) | Op::GetField(_) | Op::IterLen => (1, 1),
            Op::Add
            | Op::Sub
            | Op::Mul
            | Op::Div
            | Op::Rem
            | Op::Eq
            | Op::Ne
            | Op::Lt
            | Op::Le
            | Op::Gt
            | Op::Ge
            | Op::BitAnd
            | Op::BitOr
            | Op::BitXor
            | Op::Shl
            | Op::Shr
            | Op::MakeRange(_)
            | Op::Index
            | Op::IterGet => (2, 1),
            Op::IndexAssign { .. } => (3, 0),
            Op::FieldAssign { .. } => (2, 0),
            Op::Call { argc, .. } | Op::CallPath { argc, .. } => (*argc as i64, 1),
            Op::CallMethod { argc, .. } => (*argc as i64 + 1, 1),
            Op::Jump(_) | Op::Safepoint => (0, 0),
            Op::JumpIfFalse(_) | Op::JumpIfTrue(_) => (1, 0),
            Op::Return => (1, 0),
        }
    }
    let mut depth: Vec<Option<i64>> = vec![None; ops.len() + 1];
    let mut work: Vec<(usize, i64)> = vec![(0, 0)];
    while let Some((pc, d)) = work.pop() {
        if pc >= ops.len() {
            return Err(format!("路径越过末尾 pc={pc}"));
        }
        if let Some(prev) = depth[pc] {
            if prev != d {
                return Err(format!("pc={pc} 栈深度不一致：{prev} vs {d}"));
            }
            continue;
        }
        depth[pc] = Some(d);
        let op = &ops[pc];
        let (pop, push) = effect(op);
        if d < pop {
            return Err(format!("pc={pc} 栈下溢（深度 {d}，需弹出 {pop}）：{op:?}"));
        }
        let nd = d - pop + push;
        if matches!(op, Op::Return) {
            if d != 1 {
                return Err(format!("pc={pc} 返回时栈上应恰有 1 个值，实际 {d}"));
            }
            continue;
        }
        match op {
            Op::Jump(t) => work.push((*t, nd)),
            Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => {
                work.push((*t, nd));
                work.push((pc + 1, nd));
            }
            _ => work.push((pc + 1, nd)),
        }
    }
    Ok(())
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
        tmp_seq: 0,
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
    #[cfg(debug_assertions)]
    verify_stack_balance(&c.ops).unwrap_or_else(|e| {
        panic!("VM 编译器生成不配平字节码（{}::{}）：{e}\nops={:?}", module, f.name, c.ops)
    });
    Some(Chunk {
        module: module.to_string(),
        ops: c.ops,
        slots: c.slots,
    })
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
            "/" => return Err("整数除以零".to_string()),
            "%" if b != 0 => Value::Int(a % b),
            "%" => return Err("整数取模零".to_string()),
            "==" => Value::Bool(a == b),
            "!=" => Value::Bool(a != b),
            "<" => Value::Bool(a < b),
            "<=" => Value::Bool(a <= b),
            ">" => Value::Bool(a > b),
            ">=" => Value::Bool(a >= b),
            "&" => Value::Int(a & b),
            "|" => Value::Int(a | b),
            "^" => Value::Int(a ^ b),
            "<<" => Value::Int(a.wrapping_shl(b as u32)),
            ">>" => Value::Int(a.wrapping_shr(b as u32)),
            ".." => Value::Range {
                start: a,
                end: b,
                inclusive: false,
            },
            "..=" => Value::Range {
                start: a,
                end: b,
                inclusive: true,
            },
            _ => return Err(format!("整数不支持运算符 `{op}`")),
        }),
        (Value::Float(a), Value::Float(b)) => float_bin(op, a, b),
        (Value::Int(a), Value::Float(b)) => float_bin(op, a as f64, b),
        (Value::Float(a), Value::Int(b)) => float_bin(op, a, b as f64),
        (Value::Str(a), Value::Str(b)) if op == "+" => Ok(Value::Str(format!("{a}{b}"))),
        (l, r) if op == "==" => Ok(Value::Bool(values_equal(heap, &l, &r))),
        (l, r) if op == "!=" => Ok(Value::Bool(!values_equal(heap, &l, &r))),
        (Value::Str(a), Value::Str(b)) => match op {
            "<" => Ok(Value::Bool(a < b)),
            "<=" => Ok(Value::Bool(a <= b)),
            ">" => Ok(Value::Bool(a > b)),
            ">=" => Ok(Value::Bool(a >= b)),
            _ => Err(format!("字符串不支持运算符 `{op}`")),
        },
        (Value::Char(a), Value::Char(b)) => match op {
            "<" => Ok(Value::Bool(a < b)),
            "<=" => Ok(Value::Bool(a <= b)),
            ">" => Ok(Value::Bool(a > b)),
            ">=" => Ok(Value::Bool(a >= b)),
            _ => Err(format!("字符不支持运算符 `{op}`")),
        },
        (Value::Bool(a), Value::Bool(b)) => match op {
            "&" => Ok(Value::Bool(a & b)),
            "|" => Ok(Value::Bool(a | b)),
            _ => Err(format!("布尔值不支持运算符 `{op}`")),
        },
        (l, r) => Err(format!(
            "不能对 {} 和 {} 应用 `{op}`",
            l.type_name(),
            r.type_name()
        )),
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
        _ => return Err(format!("浮点数不支持运算符 `{op}`")),
    })
}

/// 可迭代对象长度（与 AST 解释器 `iter_values` 的序列语义一致）。
fn iter_len(heap: &Heap, v: &Value) -> Result<i64, String> {
    match v {
        Value::Array(id) | Value::Vec(id) => Ok(heap.seq_items(*id).len() as i64),
        Value::Str(s) => Ok(s.chars().count() as i64),
        Value::Range {
            start,
            end,
            inclusive,
        } => {
            let stop = if *inclusive {
                end.saturating_add(1)
            } else {
                *end
            };
            if stop < *start {
                Ok(0)
            } else {
                Ok(stop - start)
            }
        }
        Value::Enum { name, variant, .. } if name == "Option" => {
            Ok(if variant == "Some" { 1 } else { 0 })
        }
        other => Err(format!("不可迭代的类型 {}", other.type_name())),
    }
}

/// 取可迭代对象的第 `i` 个元素。
fn iter_get(heap: &Heap, v: &Value, i: i64) -> Result<Value, String> {
    if i < 0 {
        return Err(format!("迭代下标越界：{i}"));
    }
    let idx = i as usize;
    match v {
        Value::Array(id) | Value::Vec(id) => heap
            .seq_items(*id)
            .get(idx)
            .cloned()
            .ok_or_else(|| format!("迭代下标越界：{i}")),
        Value::Str(s) => s
            .chars()
            .nth(idx)
            .map(Value::Char)
            .ok_or_else(|| format!("迭代下标越界：{i}")),
        Value::Range { start, .. } => Ok(Value::Int(start.wrapping_add(i))),
        Value::Enum {
            name,
            variant,
            payload,
        } if name == "Option" && variant == "Some" => match heap.payload(*payload) {
            Payload::Tuple(items) if idx == 0 => items
                .first()
                .cloned()
                .ok_or_else(|| format!("迭代下标越界：{i}")),
            _ => Err(format!("迭代下标越界：{i}")),
        },
        other => Err(format!("不可迭代的类型 {}", other.type_name())),
    }
}

/// 二元运算指令名（含位运算/范围）。
fn bin_op_name(op: &Op) -> Option<&'static str> {
    Some(match op {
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
        Op::BitAnd => "&",
        Op::BitOr => "|",
        Op::BitXor => "^",
        Op::Shl => "<<",
        Op::Shr => ">>",
        Op::MakeRange(false) => "..",
        Op::MakeRange(true) => "..=",
        _ => return None,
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
            let op = &chunk.ops[pc];
            if let Some(name) = bin_op_name(op) {
                let (l, r) = pop2(&mut stack);
                match bin_op(&self.heap, name, l, r) {
                    Ok(v) => stack.push(v),
                    Err(e) => return Err(Signal::Error(e)),
                }
                pc += 1;
                continue;
            }
            match op {
                Op::PushInt(i) => stack.push(Value::Int(*i)),
                Op::PushFloat(f) => stack.push(Value::Float(*f)),
                Op::PushBool(b) => stack.push(Value::Bool(*b)),
                Op::PushChar(c) => stack.push(Value::Char(*c)),
                Op::PushStr(s) => stack.push(Value::Str(s.clone())),
                Op::PushUnit => stack.push(Value::Unit),
                Op::Load(i) => stack.push(locals[*i as usize].clone()),
                Op::Store(i) | Op::StoreAssign(i) => {
                    locals[*i as usize] = stack.pop().expect("VM 栈下溢")
                }
                Op::Add
                | Op::Sub
                | Op::Mul
                | Op::Div
                | Op::Rem
                | Op::Eq
                | Op::Ne
                | Op::Lt
                | Op::Le
                | Op::Gt
                | Op::Ge
                | Op::BitAnd
                | Op::BitOr
                | Op::BitXor
                | Op::Shl
                | Op::Shr
                | Op::MakeRange(_) => unreachable!("二元指令应由 bin_op_name 分支处理"),
                Op::Neg => {
                    let v = stack.pop().expect("VM 栈下溢");
                    match v {
                        Value::Int(i) => stack.push(Value::Int(i.wrapping_neg())),
                        Value::Float(f) => stack.push(Value::Float(-f)),
                        other => {
                            return Err(Signal::Error(format!("`-` 不支持 {}", other.type_name())))
                        }
                    }
                }
                Op::Not => {
                    let v = stack.pop().expect("VM 栈下溢");
                    match v {
                        Value::Bool(b) => stack.push(Value::Bool(!b)),
                        Value::Int(i) => stack.push(Value::Int(!i)),
                        other => {
                            return Err(Signal::Error(format!("`!` 不支持 {}", other.type_name())))
                        }
                    }
                }
                Op::CastTo(target) => {
                    let v = stack.pop().expect("VM 栈下溢");
                    stack.push(cast_numeric(&v, target));
                }
                Op::Dup => {
                    let v = stack.last().cloned().expect("VM 栈下溢");
                    stack.push(v);
                }
                Op::Pop => {
                    stack.pop();
                }
                Op::Index => {
                    let idx = stack.pop().expect("VM 栈下溢");
                    let base = stack.pop().expect("VM 栈下溢");
                    // 切片下标会在 `index_value` 里分配新序列并可能触发 GC：
                    // 槽位与剩余栈值必须临时入根，否则存活对象会被误回收。
                    let root_base = self.temps.len();
                    self.temps.extend(locals.iter().filter(|v| needs_gc_root(v)).cloned());
                    self.temps.extend(stack.iter().filter(|v| needs_gc_root(v)).cloned());
                    self.temps.push(base.clone());
                    self.temps.push(idx.clone());
                    let r = self.index_value(&base, &idx);
                    self.temps.truncate(root_base);
                    stack.push(r?);
                }
                Op::IndexAssign { op } => {
                    // 栈序：[rhs, base, index]
                    let idx = stack.pop().expect("VM 栈下溢");
                    let base = stack.pop().expect("VM 栈下溢");
                    let rhs = stack.pop().expect("VM 栈下溢");
                    let i = as_int(&idx).map_err(Signal::Error)?;
                    match &base {
                        Value::Array(id) | Value::Vec(id) => {
                            let id = *id;
                            let len = self.heap.seq_items(id).len();
                            if i < 0 || i as usize >= len {
                                return Err(Signal::Error(format!(
                                    "索引 {i} 越界（长度 {len}）"
                                )));
                            }
                            let newv = if op == "=" {
                                rhs
                            } else {
                                let cur = self.heap.seq_items(id)[i as usize].clone();
                                self.apply_binary_op(&op[..op.len() - 1], cur, rhs)?
                            };
                            self.heap.seq_items_mut(id)[i as usize] = newv;
                        }
                        other => {
                            return Err(Signal::Error(format!(
                                "{} 不可按索引赋值",
                                other.type_name()
                            )))
                        }
                    }
                }
                Op::GetField(name) => {
                    let base = stack.pop().expect("VM 栈下溢");
                    let v = self.get_field(&base, name)?;
                    stack.push(v);
                }
                Op::FieldAssign { name, op } => {
                    // 栈序：[rhs, base]
                    let base = stack.pop().expect("VM 栈下溢");
                    let rhs = stack.pop().expect("VM 栈下溢");
                    match &base {
                        Value::Struct { fields, .. } => {
                            let fields = *fields;
                            let pos = self
                                .heap
                                .fields(fields)
                                .iter()
                                .position(|(n, _)| n == name)
                                .ok_or_else(|| Signal::Error(format!("结构体没有字段 `{name}`")))?;
                            let newv = if op == "=" {
                                rhs
                            } else {
                                let cur = self.heap.fields(fields)[pos].1.clone();
                                self.apply_binary_op(&op[..op.len() - 1], cur, rhs)?
                            };
                            self.heap.fields_mut(fields)[pos].1 = newv;
                        }
                        Value::Enum { .. } => {
                            return Err(Signal::Error("枚举变体字段暂不支持赋值".to_string()))
                        }
                        other => {
                            return Err(Signal::Error(format!(
                                "{} 没有字段 `{name}`",
                                other.type_name()
                            )))
                        }
                    }
                }
                Op::IterLen => {
                    let v = stack.pop().expect("VM 栈下溢");
                    match iter_len(&self.heap, &v) {
                        Ok(n) => stack.push(Value::Int(n)),
                        Err(e) => return Err(Signal::Error(e)),
                    }
                }
                Op::IterGet => {
                    let idx = stack.pop().expect("VM 栈下溢");
                    let seq = stack.pop().expect("VM 栈下溢");
                    let i = as_int(&idx).map_err(Signal::Error)?;
                    match iter_get(&self.heap, &seq, i) {
                        Ok(v) => stack.push(v),
                        Err(e) => return Err(Signal::Error(e)),
                    }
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
                Op::JumpIfTrue(t) => {
                    let c = stack.pop().expect("VM 栈下溢");
                    if as_bool(&c).map_err(Signal::Error)? {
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
                Op::CallPath { path, argc } => {
                    let start = stack.len() - *argc as usize;
                    let base = self.temps.len();
                    self.temps.extend(locals.iter().filter(|v| needs_gc_root(v)).cloned());
                    self.temps.extend(stack.iter().filter(|v| needs_gc_root(v)).cloned());
                    let args: Vec<Value> = stack[start..].to_vec();
                    let r = self.call_builtin_path(path, args, &chunk.module);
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

    fn chunks(src: &str) -> HashMap<String, Option<Chunk>> {
        let module = parse(src).expect("解析测试模块失败");
        let mut fns: HashMap<(String, String), FnItem> = HashMap::new();
        for item in &module.items {
            if let ItemKind::Fn(f) = &item.kind {
                fns.insert((module.name.clone(), f.name.clone()), f.clone());
            }
        }
        let mut out = HashMap::new();
        for item in &module.items {
            if let ItemKind::Fn(f) = &item.kind {
                out.insert(
                    f.name.clone(),
                    compile_fn(&module.name, f, &fns),
                );
            }
        }
        out
    }

    #[test]
    fn vm_compiles_hot_loops_with_collections_and_control_flow() {
        let cs = chunks(
            "module vm_cov\n\
             fn hot(n: i64) -> f64 {\n\
                 var x = 1.0\n\
                 var i = 0\n\
                 while i < n {\n\
                     x += (i as f64) * 0.5 + x.sin()\n\
                     i += 1\n\
                 }\n\
                 return x\n\
             }\n\
             fn vec_ops(n: i64) -> i64 {\n\
                 var v: Vec<i64> = Vec::new()\n\
                 var i = 0\n\
                 while i < n {\n\
                     v.push(i * 2)\n\
                     i += 1\n\
                 }\n\
                 var s = 0\n\
                 for i in 0..n {\n\
                     s += v[i]\n\
                     v[i] = v[i] + 1\n\
                 }\n\
                 for x in v {\n\
                     if x > 10 && x < 100 {\n\
                         s += x\n\
                     }\n\
                 }\n\
                 let part = v[0..1]\n\
                 s += part.len()\n\
                 var j = 0\n\
                 for j := 0; j < 3; j += 1 {\n\
                     s += j\n\
                 }\n\
                 var k = 0\n\
                 while k < n {\n\
                     k += 1\n\
                     if k == 2 {\n\
                         continue\n\
                     }\n\
                     if k > 5 {\n\
                         break\n\
                     }\n\
                 }\n\
                 return s + (1 << 2) + (8 >> 1) + (7 & 3) + (4 | 1) + (6 ^ 3)\n\
             }\n",
        );
        assert!(
            cs["hot"].is_some(),
            "浮点 + `as` + 方法的标量循环应编译进 VM"
        );
        assert!(
            cs["vec_ops"].is_some(),
            "Vec/下标/for-in/C for/短路/位运算应编译进 VM"
        );
    }

    #[test]
    fn vm_statement_loops_keep_operand_stack_balanced() {
        // 回归：语句形式的 while/for 曾把 unit 值留在操作数栈上，嵌套循环时
        // 栈随迭代累积，使每次 Index 的根登记与栈扫描退化为 O(n^2)。
        let cs = chunks(
            "module vm_nest\n\
             fn nest(n: i64) -> i64 {\n\
                 var s = 0\n\
                 var r = 0\n\
                 while r < n {\n\
                     var c = 0\n\
                     while c < n {\n\
                         var k = 0\n\
                         while k < n {\n\
                             s += k\n\
                             k += 1\n\
                         }\n\
                         c += 1\n\
                     }\n\
                     r += 1\n\
                 }\n\
                 return s\n\
             }\n",
        );
        // compile_fn 在 debug 构建下会调用 verify_stack_balance 校验栈平衡。
        assert!(cs["nest"].is_some(), "嵌套 while 应编译进 VM");
    }

    #[test]
    fn vm_falls_back_on_unsupported_constructs() {
        let cs = chunks(
            "module vm_fallback\n\
             fn interp_only(x: i64) -> string {\n\
                 return \"{x}!\"\n\
             }\n\
             fn matcher(x: i64) -> i64 {\n\
                 match x {\n\
                     0 => 1,\n\
                     _ => 2,\n\
                 }\n\
             }\n\
             fn closure_user(x: i64) -> i64 {\n\
                 let f = |y: i64| y + x\n\
                 return f(1)\n\
             }\n",
        );
        assert!(cs["interp_only"].is_none(), "字符串插值应回退 AST 解释器");
        assert!(cs["matcher"].is_none(), "match 表达式应回退 AST 解释器");
        assert!(cs["closure_user"].is_none(), "闭包应回退 AST 解释器");
    }

    #[test]
    fn vm_compiles_bench_algo_hot_functions() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../bench/algo/cases");
        let cases: [(&str, &[&str]); 6] = [
            ("sieve.linx", &["count_primes"]),
            ("quicksort.linx", &["quicksort"]),
            ("matmul.linx", &["matmul"]),
            ("pi_spigot.linx", &["pi_checksum"]),
            ("pi_machin.linx", &["atan_inv"]),
            ("mandelbrot.linx", &["mandelbrot"]),
        ];
        for (file, names) in cases {
            let src = std::fs::read_to_string(root.join(file))
                .unwrap_or_else(|e| panic!("读取 {file} 失败：{e}"));
            let cs = chunks(&src);
            for name in names {
                assert!(
                    cs.get(*name).map_or(false, |c| c.is_some()),
                    "{file}::{name} 应能编译进 VM（否则真实算法热路径仍走 AST 解释器）"
                );
            }
        }
    }
}
