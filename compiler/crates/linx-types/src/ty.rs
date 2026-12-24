//! Linxira 的类型表示（v0 原型）
//!
//! 只服务于 `base` 子集的静态类型检查：整数统一为 [`Ty::Int`]（宽度暂不区分，
//! 显式 `as` 转换仍保留），泛型参数用刚性 [`Ty::Param`]，推断变量用 [`Ty::Var`]，
//! 未知/未支持/外部符号用 [`Ty::Any`] 宽松吸收。

use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Unit,
    Never,
    Bool,
    Char,
    Str,
    /// 整数（所有宽度在原型中归一化）。
    Int,
    Float,
    /// 具名类型：结构体、枚举、`Vec`/`Chan`/`Option`/`Result` 或未知外部类型。
    Named(String, Vec<Ty>),
    /// 刚性泛型参数（函数/impl 的 `<T>`）。
    Param(String),
    Tuple(Vec<Ty>),
    Array(Box<Ty>),
    Slice(Box<Ty>),
    Ref {
        mutable: bool,
        inner: Box<Ty>,
    },
    Ptr {
        mutable: bool,
        inner: Box<Ty>,
    },
    Fn {
        params: Vec<Ty>,
        ret: Box<Ty>,
    },
    /// 推断变量（编号对应统一表）。
    Var(u32),
    /// 未知 / 外部 / 暂不检查。
    Any,
}

impl Ty {
    pub fn named(name: &str, args: Vec<Ty>) -> Ty {
        Ty::Named(name.to_string(), args)
    }

    pub fn is_int_name(name: &str) -> bool {
        matches!(
            name,
            "i8" | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "int"
        )
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Unit => write!(f, "()"),
            Ty::Never => write!(f, "!"),
            Ty::Bool => write!(f, "bool"),
            Ty::Char => write!(f, "char"),
            Ty::Str => write!(f, "string"),
            Ty::Int => write!(f, "整数"),
            Ty::Float => write!(f, "浮点数"),
            Ty::Named(n, args) => {
                if args.is_empty() {
                    write!(f, "{n}")
                } else {
                    let parts: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                    write!(f, "{n}<{}>", parts.join(", "))
                }
            }
            Ty::Param(p) => write!(f, "{p}"),
            Ty::Tuple(ts) => {
                let parts: Vec<String> = ts.iter().map(|t| t.to_string()).collect();
                write!(f, "({})", parts.join(", "))
            }
            Ty::Array(t) => write!(f, "[{t}]"),
            Ty::Slice(t) => write!(f, "[{t}]"),
            Ty::Ref { mutable, inner } => {
                if *mutable {
                    write!(f, "&mut {inner}")
                } else {
                    write!(f, "&{inner}")
                }
            }
            Ty::Ptr { mutable, inner } => {
                if *mutable {
                    write!(f, "*mut {inner}")
                } else {
                    write!(f, "*const {inner}")
                }
            }
            Ty::Fn { params, ret } => {
                let parts: Vec<String> = params.iter().map(|p| p.to_string()).collect();
                write!(f, "fn({}) -> {ret}", parts.join(", "))
            }
            Ty::Var(id) => write!(f, "?{id}"),
            Ty::Any => write!(f, "未知"),
        }
    }
}

/// 用映射替换刚性泛型参数。
pub fn subst(t: &Ty, map: &HashMap<String, Ty>) -> Ty {
    match t {
        Ty::Param(name) => map.get(name).cloned().unwrap_or_else(|| t.clone()),
        Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(|x| subst(x, map)).collect()),
        Ty::Array(inner) => Ty::Array(Box::new(subst(inner, map))),
        Ty::Slice(inner) => Ty::Slice(Box::new(subst(inner, map))),
        Ty::Ref { mutable, inner } => Ty::Ref {
            mutable: *mutable,
            inner: Box::new(subst(inner, map)),
        },
        Ty::Ptr { mutable, inner } => Ty::Ptr {
            mutable: *mutable,
            inner: Box::new(subst(inner, map)),
        },
        Ty::Fn { params, ret } => Ty::Fn {
            params: params.iter().map(|p| subst(p, map)).collect(),
            ret: Box::new(subst(ret, map)),
        },
        Ty::Named(n, args) => Ty::Named(n.clone(), args.iter().map(|a| subst(a, map)).collect()),
        other => other.clone(),
    }
}

/// 统一表：带路径压缩的推断变量绑定。
#[derive(Debug, Default)]
pub struct Infer {
    vars: Vec<Option<Ty>>,
}

impl Infer {
    pub fn new() -> Self {
        Infer { vars: Vec::new() }
    }

    pub fn fresh(&mut self) -> Ty {
        let id = self.vars.len() as u32;
        self.vars.push(None);
        Ty::Var(id)
    }

    pub fn resolve(&self, t: &Ty) -> Ty {
        match t {
            Ty::Var(id) => match self.vars.get(*id as usize).and_then(|v| v.as_ref()) {
                Some(bound) => self.resolve(&bound.clone()),
                None => t.clone(),
            },
            Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(|x| self.resolve(x)).collect()),
            Ty::Array(inner) => Ty::Array(Box::new(self.resolve(inner))),
            Ty::Slice(inner) => Ty::Slice(Box::new(self.resolve(inner))),
            Ty::Ref { mutable, inner } => Ty::Ref {
                mutable: *mutable,
                inner: Box::new(self.resolve(inner)),
            },
            Ty::Ptr { mutable, inner } => Ty::Ptr {
                mutable: *mutable,
                inner: Box::new(self.resolve(inner)),
            },
            Ty::Fn { params, ret } => Ty::Fn {
                params: params.iter().map(|p| self.resolve(p)).collect(),
                ret: Box::new(self.resolve(ret)),
            },
            Ty::Named(n, args) => {
                Ty::Named(n.clone(), args.iter().map(|a| self.resolve(a)).collect())
            }
            other => other.clone(),
        }
    }

    fn occurs(&self, id: u32, t: &Ty) -> bool {
        match self.resolve(t) {
            Ty::Var(x) => x == id,
            Ty::Tuple(ts) => ts.iter().any(|x| self.occurs(id, x)),
            Ty::Array(inner) | Ty::Slice(inner) => self.occurs(id, &inner),
            Ty::Ref { inner, .. } | Ty::Ptr { inner, .. } => self.occurs(id, &inner),
            Ty::Fn { params, ret } => {
                params.iter().any(|p| self.occurs(id, p)) || self.occurs(id, &ret)
            }
            Ty::Named(_, args) => args.iter().any(|a| self.occurs(id, a)),
            _ => false,
        }
    }

    /// 统一 `a` 与 `b`；失败时返回已经解析过的一对类型（左侧为期望）。
    pub fn unify(&mut self, a: &Ty, b: &Ty) -> Result<(), (Ty, Ty)> {
        let a = self.resolve(a);
        let b = self.resolve(b);
        if matches!(a, Ty::Any) || matches!(b, Ty::Any) {
            return Ok(());
        }
        if matches!(a, Ty::Never) || matches!(b, Ty::Never) {
            return Ok(());
        }
        match (&a, &b) {
            (Ty::Var(x), Ty::Var(y)) if x == y => Ok(()),
            (Ty::Var(x), _) => {
                if self.occurs(*x, &b) {
                    Err((a.clone(), b.clone()))
                } else {
                    self.vars[*x as usize] = Some(b.clone());
                    Ok(())
                }
            }
            (_, Ty::Var(y)) => {
                if self.occurs(*y, &a) {
                    Err((a.clone(), b.clone()))
                } else {
                    self.vars[*y as usize] = Some(a.clone());
                    Ok(())
                }
            }
            (Ty::Unit, Ty::Unit)
            | (Ty::Bool, Ty::Bool)
            | (Ty::Char, Ty::Char)
            | (Ty::Str, Ty::Str)
            | (Ty::Int, Ty::Int)
            | (Ty::Float, Ty::Float) => Ok(()),
            (Ty::Named(n1, a1), Ty::Named(n2, a2)) if n1 == n2 && a1.len() == a2.len() => {
                for (x, y) in a1.iter().zip(a2.iter()) {
                    self.unify(x, y)?;
                }
                Ok(())
            }
            (Ty::Param(p1), Ty::Param(p2)) if p1 == p2 => Ok(()),
            (Ty::Tuple(xs), Ty::Tuple(ys)) if xs.len() == ys.len() => {
                for (x, y) in xs.iter().zip(ys.iter()) {
                    self.unify(x, y)?;
                }
                Ok(())
            }
            (Ty::Array(x), Ty::Array(y)) => self.unify(x, y),
            (Ty::Slice(x), Ty::Slice(y)) => self.unify(x, y),
            // 数组字面量/定长数组可以退化为切片（`&arr` 传给 `&[T]`）。
            (Ty::Array(x), Ty::Slice(y)) | (Ty::Slice(x), Ty::Array(y)) => self.unify(x, y),
            (
                Ty::Ref {
                    mutable: m1,
                    inner: i1,
                },
                Ty::Ref {
                    mutable: m2,
                    inner: i2,
                },
            ) if m1 == m2 => self.unify(i1, i2),
            (
                Ty::Ptr {
                    mutable: m1,
                    inner: i1,
                },
                Ty::Ptr {
                    mutable: m2,
                    inner: i2,
                },
            ) if m1 == m2 => self.unify(i1, i2),
            (
                Ty::Fn {
                    params: p1,
                    ret: r1,
                },
                Ty::Fn {
                    params: p2,
                    ret: r2,
                },
            ) if p1.len() == p2.len() => {
                for (x, y) in p1.iter().zip(p2.iter()) {
                    self.unify(x, y)?;
                }
                self.unify(r1, r2)
            }
            _ => Err((a.clone(), b.clone())),
        }
    }
}
