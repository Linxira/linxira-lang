//! 解释器运行时值。
//!
//! 这是 M1 原型：不实现 GC，容器与结构体用 `Rc<RefCell<...>>` 共享；
//! 后续接入可插拔分配器 / mark-sweep 时替换这一层即可。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use linx_syntax::ast::{Expr, Type};

use crate::env::Env;

#[derive(Clone)]
pub enum Value {
    Unit,
    Int(i64),
    Float(f64),
    Bool(bool),
    Char(char),
    Str(String),
    Array(Rc<RefCell<Vec<Value>>>),
    Vec(Rc<RefCell<Vec<Value>>>),
    Tuple(Vec<Value>),
    Range {
        start: i64,
        end: i64,
        inclusive: bool,
    },
    Struct {
        name: String,
        fields: Rc<RefCell<Vec<(String, Value)>>>,
    },
    Enum {
        name: String,
        variant: String,
        payload: Rc<Payload>,
    },
    Chan(Rc<ChanObj>),
    Closure(Rc<ClosureObj>),
}

#[derive(Clone)]
pub enum Payload {
    Unit,
    Tuple(Vec<Value>),
    Struct(Vec<(String, Value)>),
}

pub struct ChanObj {
    #[allow(dead_code)]
    pub cap: usize,
    pub state: RefCell<ChanState>,
}

pub struct ChanState {
    pub queue: VecDeque<Value>,
    pub closed: bool,
}

#[derive(Clone)]
pub struct ClosureObj {
    pub params: Vec<(String, Option<Type>)>,
    pub body: Expr,
    pub env: Env,
}

impl Value {
    pub fn array(items: Vec<Value>) -> Value {
        Value::Array(Rc::new(RefCell::new(items)))
    }

    pub fn vec(items: Vec<Value>) -> Value {
        Value::Vec(Rc::new(RefCell::new(items)))
    }

    pub fn option_some(v: Value) -> Value {
        Value::Enum {
            name: "Option".to_string(),
            variant: "Some".to_string(),
            payload: Rc::new(Payload::Tuple(vec![v])),
        }
    }

    pub fn option_none() -> Value {
        Value::Enum {
            name: "Option".to_string(),
            variant: "None".to_string(),
            payload: Rc::new(Payload::Unit),
        }
    }

    pub fn result_ok(v: Value) -> Value {
        Value::Enum {
            name: "Result".to_string(),
            variant: "Ok".to_string(),
            payload: Rc::new(Payload::Tuple(vec![v])),
        }
    }

    pub fn result_err(v: Value) -> Value {
        Value::Enum {
            name: "Result".to_string(),
            variant: "Err".to_string(),
            payload: Rc::new(Payload::Tuple(vec![v])),
        }
    }

    pub fn type_name(&self) -> &str {
        match self {
            Value::Unit => "()",
            Value::Int(_) => "i64",
            Value::Float(_) => "f64",
            Value::Bool(_) => "bool",
            Value::Char(_) => "char",
            Value::Str(_) => "string",
            Value::Array(_) => "array",
            Value::Vec(_) => "Vec",
            Value::Tuple(_) => "tuple",
            Value::Range { .. } => "range",
            Value::Struct { name, .. } => name,
            Value::Enum { name, .. } => name,
            Value::Chan(_) => "Chan",
            Value::Closure(_) => "closure",
        }
    }
}

fn debug_payload(p: &Payload) -> String {
    match p {
        Payload::Unit => String::new(),
        Payload::Tuple(vs) => {
            let parts: Vec<String> = vs.iter().map(debug_value).collect();
            format!("({})", parts.join(", "))
        }
        Payload::Struct(fs) => {
            let parts: Vec<String> = fs
                .iter()
                .map(|(n, v)| format!("{n}: {}", debug_value(v)))
                .collect();
            format!(" {{ {} }}", parts.join(", "))
        }
    }
}

pub fn debug_value(v: &Value) -> String {
    match v {
        Value::Unit => "()".to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => format!("{f}"),
        Value::Bool(b) => b.to_string(),
        Value::Char(c) => format!("{c:?}"),
        Value::Str(s) => format!("{s:?}"),
        Value::Array(items) | Value::Vec(items) => {
            let parts: Vec<String> = items.borrow().iter().map(debug_value).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(debug_value).collect();
            format!("({})", parts.join(", "))
        }
        Value::Range {
            start,
            end,
            inclusive,
        } => format!("{start}..{}{end}", if *inclusive { "=" } else { "" }),
        Value::Struct { name, fields } => {
            let parts: Vec<String> = fields
                .borrow()
                .iter()
                .map(|(n, v)| format!("{n}: {}", debug_value(v)))
                .collect();
            format!("{name} {{ {} }}", parts.join(", "))
        }
        Value::Enum {
            name,
            variant,
            payload,
        } => {
            let p = debug_payload(payload);
            if p.is_empty() {
                if name == "Result" || name == "Option" {
                    variant.clone()
                } else {
                    format!("{name}::{variant}")
                }
            } else if matches!(**payload, Payload::Tuple(_))
                && (name == "Result" || name == "Option")
            {
                format!("{variant}{p}")
            } else if matches!(**payload, Payload::Tuple(_)) {
                format!("{name}::{variant}{p}")
            } else {
                format!("{name}::{variant}{p}")
            }
        }
        Value::Chan(_) => "<chan>".to_string(),
        Value::Closure(_) => "<closure>".to_string(),
    }
}

pub fn display_value(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Char(c) => c.to_string(),
        _ => debug_value(v),
    }
}

pub fn format_value(v: &Value, spec: Option<&str>) -> String {
    match spec {
        Some("?") => debug_value(v),
        Some("x") => match v {
            Value::Int(i) => format!("{i:x}"),
            _ => display_value(v),
        },
        Some(other) if !other.is_empty() => display_value(v),
        _ => display_value(v),
    }
}

pub fn as_int(v: &Value) -> Result<i64, String> {
    match v {
        Value::Int(i) => Ok(*i),
        other => Err(format!("预期整数，得到 {}", other.type_name())),
    }
}

pub fn as_bool(v: &Value) -> Result<bool, String> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => Err(format!("预期布尔值，得到 {}", other.type_name())),
    }
}

pub fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Unit, Value::Unit) => true,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Char(x), Value::Char(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Array(x), Value::Array(y)) | (Value::Vec(x), Value::Vec(y)) => {
            let x = x.borrow();
            let y = y.borrow();
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| values_equal(a, b))
        }
        (Value::Tuple(x), Value::Tuple(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| values_equal(a, b))
        }
        (
            Value::Enum {
                name: n1,
                variant: v1,
                payload: p1,
            },
            Value::Enum {
                name: n2,
                variant: v2,
                payload: p2,
            },
        ) => {
            if n1 != n2 || v1 != v2 {
                return false;
            }
            match (&**p1, &**p2) {
                (Payload::Unit, Payload::Unit) => true,
                (Payload::Tuple(a), Payload::Tuple(b)) => {
                    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| values_equal(x, y))
                }
                (Payload::Struct(a), Payload::Struct(b)) => {
                    a.len() == b.len()
                        && a.iter().all(|(n, v)| {
                            b.iter()
                                .find(|(bn, _)| bn == n)
                                .map_or(false, |(_, bv)| values_equal(v, bv))
                        })
                }
                _ => false,
            }
        }
        (
            Value::Struct {
                name: n1,
                fields: f1,
            },
            Value::Struct {
                name: n2,
                fields: f2,
            },
        ) => {
            if n1 != n2 {
                return false;
            }
            let f1 = f1.borrow();
            let f2 = f2.borrow();
            f1.len() == f2.len()
                && f1.iter().all(|(n, v)| {
                    f2.iter()
                        .find(|(bn, _)| bn == n)
                        .map_or(false, |(_, bv)| values_equal(v, bv))
                })
        }
        _ => false,
    }
}
