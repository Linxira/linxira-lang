//! 解释器运行时值。
//!
//! M1 原型：值中的聚合对象（数组/Vec/结构体字段/枚举载荷/Chan/闭包）存放在
//! [`crate::heap::Heap`] 中，由 `ObjId` 引用；GC 为可插拔策略（缺省非移动 mark-sweep）。
//! 标量（整数/浮点/布尔/字符/字符串/元组/范围）为内联值，不占堆。

use linx_syntax::ast::{Expr, Type};

use crate::env::Env;
use crate::heap::{Heap, ObjId};

#[derive(Clone)]
pub enum Value {
    Unit,
    Int(i64),
    Float(f64),
    Bool(bool),
    Char(char),
    Str(String),
    /// 与 `Vec` 共用同一堆对象种类（`Obj::Array`）。
    Array(ObjId),
    Vec(ObjId),
    /// 键值表（`Obj::Map`，插入有序）。
    Map(ObjId),
    /// 去重集合（`Obj::Set`，插入有序）。
    Set(ObjId),
    Tuple(Vec<Value>),
    Range {
        start: i64,
        end: i64,
        inclusive: bool,
    },
    Struct {
        name: String,
        fields: ObjId,
    },
    Enum {
        name: String,
        variant: String,
        payload: ObjId,
    },
    /// 全局共享通道句柄（`chan_registry` 中的 id）。
    Chan(u64),
    Closure(ObjId),
}

#[derive(Clone)]
pub enum Payload {
    Unit,
    Tuple(Vec<Value>),
    Struct(Vec<(String, Value)>),
}

#[derive(Clone)]
pub struct ClosureObj {
    pub params: Vec<(String, Option<Type>)>,
    pub body: Expr,
    pub env: Env,
}

impl Value {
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
            Value::Map(_) => "Map",
            Value::Set(_) => "Set",
            Value::Tuple(_) => "tuple",
            Value::Range { .. } => "range",
            Value::Struct { name, .. } => name,
            Value::Enum { name, .. } => name,
            Value::Chan(_) => "Chan",
            Value::Closure(_) => "closure",
        }
    }
}

fn debug_payload(heap: &Heap, p: &Payload) -> String {
    match p {
        Payload::Unit => String::new(),
        Payload::Tuple(vs) => {
            let parts: Vec<String> = vs.iter().map(|v| debug_value(heap, v)).collect();
            format!("({})", parts.join(", "))
        }
        Payload::Struct(fs) => {
            let parts: Vec<String> = fs
                .iter()
                .map(|(n, v)| format!("{n}: {}", debug_value(heap, v)))
                .collect();
            format!(" {{ {} }}", parts.join(", "))
        }
    }
}

pub fn debug_value(heap: &Heap, v: &Value) -> String {
    match v {
        Value::Unit => "()".to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => format!("{f}"),
        Value::Bool(b) => b.to_string(),
        Value::Char(c) => format!("{c:?}"),
        Value::Str(s) => format!("{s:?}"),
        Value::Array(id) | Value::Vec(id) => {
            let items = heap.seq_items(*id);
            let parts: Vec<String> = items.iter().map(|v| debug_value(heap, v)).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Map(id) => {
            let parts: Vec<String> = heap
                .map_entries(*id)
                .iter()
                .map(|(k, v)| format!("{}: {}", debug_value(heap, k), debug_value(heap, v)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
        Value::Set(id) => {
            let parts: Vec<String> = heap
                .set_items(*id)
                .iter()
                .map(|v| debug_value(heap, v))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
        Value::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(|v| debug_value(heap, v)).collect();
            format!("({})", parts.join(", "))
        }
        Value::Range {
            start,
            end,
            inclusive,
        } => format!("{start}..{}{end}", if *inclusive { "=" } else { "" }),
        Value::Struct { name, fields } => {
            let parts: Vec<String> = heap
                .fields(*fields)
                .iter()
                .map(|(n, v)| format!("{n}: {}", debug_value(heap, v)))
                .collect();
            format!("{name} {{ {} }}", parts.join(", "))
        }
        Value::Enum {
            name,
            variant,
            payload,
        } => {
            let p = debug_payload(heap, heap.payload(*payload));
            if p.is_empty() {
                if name == "Result" || name == "Option" {
                    variant.clone()
                } else {
                    format!("{name}::{variant}")
                }
            } else if matches!(heap.payload(*payload), Payload::Tuple(_))
                && (name == "Result" || name == "Option")
            {
                format!("{variant}{p}")
            } else {
                format!("{name}::{variant}{p}")
            }
        }
        Value::Chan(_) => "<chan>".to_string(),
        Value::Closure(_) => "<closure>".to_string(),
    }
}

pub fn display_value(heap: &Heap, v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Char(c) => c.to_string(),
        _ => debug_value(heap, v),
    }
}

pub fn format_value(heap: &Heap, v: &Value, spec: Option<&str>) -> String {
    match spec {
        Some("?") => debug_value(heap, v),
        Some("x") => match v {
            Value::Int(i) => format!("{i:x}"),
            _ => display_value(heap, v),
        },
        Some(other) if !other.is_empty() => display_value(heap, v),
        _ => display_value(heap, v),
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

pub fn values_equal(heap: &Heap, a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Unit, Value::Unit) => true,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Char(x), Value::Char(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Array(x), Value::Array(y)) | (Value::Vec(x), Value::Vec(y)) => {
            let x = heap.seq_items(*x);
            let y = heap.seq_items(*y);
            x.len() == y.len()
                && x.iter()
                    .zip(y.iter())
                    .all(|(a, b)| values_equal(heap, a, b))
        }
        (Value::Map(x), Value::Map(y)) => {
            let x = heap.map_entries(*x);
            let y = heap.map_entries(*y);
            x.len() == y.len()
                && x.iter().all(|(k, v)| {
                    y.iter()
                        .find(|(bk, _)| values_equal(heap, k, bk))
                        .map_or(false, |(_, bv)| values_equal(heap, v, bv))
                })
        }
        (Value::Set(x), Value::Set(y)) => {
            let x = heap.set_items(*x);
            let y = heap.set_items(*y);
            x.len() == y.len()
                && x.iter()
                    .all(|v| y.iter().any(|w| values_equal(heap, v, w)))
        }
        (Value::Tuple(x), Value::Tuple(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y.iter())
                    .all(|(a, b)| values_equal(heap, a, b))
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
            match (heap.payload(*p1), heap.payload(*p2)) {
                (Payload::Unit, Payload::Unit) => true,
                (Payload::Tuple(a), Payload::Tuple(b)) => {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b.iter())
                            .all(|(x, y)| values_equal(heap, x, y))
                }
                (Payload::Struct(a), Payload::Struct(b)) => {
                    a.len() == b.len()
                        && a.iter().all(|(n, v)| {
                            b.iter()
                                .find(|(bn, _)| bn == n)
                                .map_or(false, |(_, bv)| values_equal(heap, v, bv))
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
            let f1 = heap.fields(*f1);
            let f2 = heap.fields(*f2);
            f1.len() == f2.len()
                && f1.iter().all(|(n, v)| {
                    f2.iter()
                        .find(|(bn, _)| bn == n)
                        .map_or(false, |(_, bv)| values_equal(heap, v, bv))
                })
        }
        _ => false,
    }
}
