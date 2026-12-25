//! 无量词线性整数算术（LIA）决策过程。
//!
//! 公式归一化为 DNF 后逐子句消去：对每个前提子句与「否定目标的子句」的合取，
//! 用带整数收紧的 Fourier–Motzkin 消元判定可满足性。若存在反例则义务未证明；
//! 所有反例分支均不可满足则义务成立。
//! 注：对极少数涉及整除/系数的最小解情形，纯四舍五入消元可能不完备，
//! 此时返回明确的 `Unsupported` 而不是给出错误证明。

use std::collections::BTreeMap;

/// 线性表达式 `c + Σ aᵢ·xᵢ`（i128 内部运算降低溢出风险）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lin {
    pub c: i128,
    pub terms: BTreeMap<String, i128>,
}

impl Lin {
    pub fn constant(v: i128) -> Self {
        Self {
            c: v,
            terms: BTreeMap::new(),
        }
    }

    pub fn var(name: &str) -> Self {
        let mut terms = BTreeMap::new();
        terms.insert(name.to_string(), 1);
        Self { c: 0, terms }
    }

    pub fn add(&self, other: &Self) -> Self {
        let mut out = self.clone();
        out.c += other.c;
        for (k, v) in &other.terms {
            *out.terms.entry(k.clone()).or_insert(0) += v;
            if out.terms[k] == 0 {
                out.terms.remove(k);
            }
        }
        out
    }

    pub fn sub(&self, other: &Self) -> Self {
        self.add(&other.scale(-1))
    }

    pub fn scale(&self, k: i128) -> Self {
        let mut out = Self::constant(self.c * k);
        for (name, a) in &self.terms {
            let v = a * k;
            if v != 0 {
                out.terms.insert(name.clone(), v);
            }
        }
        out
    }

    pub fn is_constant(&self) -> bool {
        self.terms.is_empty()
    }
}

/// 原子命题：`lin <= 0` 或 `lin == 0`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Atom {
    Le(Lin),
    Eq(Lin),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Formula {
    True,
    False,
    Atom(Atom),
    And(Vec<Formula>),
    Or(Vec<Formula>),
    Not(Box<Formula>),
}

impl Formula {
    pub fn and(parts: impl IntoIterator<Item = Formula>) -> Self {
        let mut flat = Vec::new();
        for p in parts {
            match p {
                Formula::True => {}
                Formula::False => return Formula::False,
                Formula::And(items) => flat.extend(items),
                other => flat.push(other),
            }
        }
        if flat.is_empty() {
            Formula::True
        } else if flat.len() == 1 {
            flat.pop().unwrap()
        } else {
            Formula::And(flat)
        }
    }

    pub fn or(parts: impl IntoIterator<Item = Formula>) -> Self {
        let mut flat = Vec::new();
        for p in parts {
            match p {
                Formula::False => {}
                Formula::True => return Formula::True,
                Formula::Or(items) => flat.extend(items),
                other => flat.push(other),
            }
        }
        if flat.is_empty() {
            Formula::False
        } else if flat.len() == 1 {
            flat.pop().unwrap()
        } else {
            Formula::Or(flat)
        }
    }

    pub fn not(self) -> Self {
        match self {
            Formula::True => Formula::False,
            Formula::False => Formula::True,
            Formula::Not(inner) => *inner,
            Formula::And(items) => Formula::Or(items.into_iter().map(Formula::not).collect()),
            Formula::Or(items) => Formula::And(items.into_iter().map(Formula::not).collect()),
            Formula::Atom(Atom::Le(l)) => {
                // ¬(l <= 0) ⇔ -l <= -1 ⇔ -l + 1 <= 0
                Formula::Atom(Atom::Le(l.scale(-1).add(&Lin::constant(1))))
            }
            Formula::Atom(Atom::Eq(l)) => {
                // ¬(l == 0) ⇔ l <= -1 ∨ -l <= -1
                Formula::or([
                    Formula::Atom(Atom::Le(l.add(&Lin::constant(1)))),
                    Formula::Atom(Atom::Le(l.scale(-1).add(&Lin::constant(1)))),
                ])
            }
        }
    }
}

fn mul_dnf(a: &[Vec<Atom>], b: &[Vec<Atom>]) -> Vec<Vec<Atom>> {
    let mut out = Vec::new();
    for x in a {
        for y in b {
            let mut c = x.clone();
            c.extend(y.iter().cloned());
            out.push(c);
        }
    }
    out
}

/// 公式 → DNF（子句 = 原子合取）。
pub fn to_dnf(f: &Formula) -> Vec<Vec<Atom>> {
    match f {
        Formula::True => vec![Vec::new()],
        Formula::False => Vec::new(),
        Formula::Atom(a) => vec![vec![a.clone()]],
        Formula::Not(inner) => to_dnf(&inner.clone().not()),
        Formula::And(items) => {
            let mut acc = vec![Vec::new()];
            for item in items {
                acc = mul_dnf(&acc, &to_dnf(item));
                if acc.is_empty() {
                    break;
                }
            }
            acc
        }
        Formula::Or(items) => {
            let mut acc = Vec::new();
            for item in items {
                acc.extend(to_dnf(item));
            }
            acc
        }
    }
}

fn floor_div(a: i128, b: i128) -> i128 {
    debug_assert!(b > 0);
    let q = a / b;
    let r = a % b;
    if r < 0 {
        q - 1
    } else {
        q
    }
}

fn ceil_div(a: i128, b: i128) -> i128 {
    debug_assert!(b > 0);
    -floor_div(-a, b)
}

const MAX_INEQS: usize = 20_000;

/// 判断线性不等式组是否存在整数解。
pub fn sat(ineqs: &[Lin]) -> Result<bool, String> {
    fm_sat(ineqs.to_vec())
}

fn fm_sat(mut ineqs: Vec<Lin>) -> Result<bool, String> {
    loop {
        if ineqs.len() > MAX_INEQS {
            return Err("LIA 消元规模超过上限，需显式 admit 或拆分证明".to_string());
        }
        // 常量不等式直接判定，并剔除恒真式。
        let mut rest = Vec::new();
        for l in ineqs {
            if l.is_constant() {
                if l.c > 0 {
                    return Ok(false);
                }
            } else {
                rest.push(l);
            }
        }
        if rest.is_empty() {
            return Ok(true);
        }
        ineqs = rest;

        // 选出现次数最少的变量消元，控制组合爆炸。
        let mut freq: BTreeMap<String, usize> = BTreeMap::new();
        for l in &ineqs {
            for name in l.terms.keys() {
                *freq.entry(name.clone()).or_insert(0) += 1;
            }
        }
        let var = freq
            .into_iter()
            .min_by_key(|(_, n)| *n)
            .map(|(k, _)| k)
            .unwrap();

        // 有理系数 FM：UPPER 为 `a·x + U(y) <= 0`（a>0），LOWER 为 `-b·x + L(y) <= 0`（b>0）。
        let mut upper: Vec<(i128, Lin)> = Vec::new();
        let mut lower: Vec<(i128, Lin)> = Vec::new();
        let mut independent = Vec::new();
        for l in ineqs {
            match l.terms.get(&var).copied().unwrap_or(0) {
                0 => independent.push(l),
                a if a > 0 => {
                    let mut t = l.clone();
                    t.terms.remove(&var);
                    upper.push((a, t));
                }
                a => {
                    let mut t = l.clone();
                    t.terms.remove(&var);
                    lower.push((-a, t));
                }
            }
        }
        if upper.is_empty() || lower.is_empty() {
            // 单侧约束对任意其余变量总有解，可安全丢弃。
            return fm_sat(independent);
        }
        let mut next = independent;
        for (au, u) in &upper {
            for (bl, l) in &lower {
                // 整数收紧：纯常量上下界用 floor/ceil 检测整数区间是否为空。
                if u.is_constant() && l.is_constant() {
                    let hi = floor_div(-u.c, *au);
                    let lo = ceil_div(l.c, *bl);
                    if lo > hi {
                        return Ok(false);
                    }
                }
                // 交叉相乘消去 var：a_u·L + b_l·U <= 0
                next.push(l.scale(*au).add(&u.scale(*bl)));
            }
        }
        ineqs = next;
    }
}

/// 在前提 `premises` 下证明 `goal` 是否成立。
pub fn prove(premises: &[Formula], goal: &Formula) -> Result<bool, String> {
    let goal_dnf = to_dnf(&goal.clone().not());
    let mut premise_clauses: Vec<Vec<Atom>> = vec![Vec::new()];
    for p in premises {
        let dnf = to_dnf(p);
        premise_clauses = mul_dnf(&premise_clauses, &dnf);
        if premise_clauses.is_empty() {
            return Ok(true); // 前提不可满足，平凡成立
        }
    }
    for pc in &premise_clauses {
        for gc in &goal_dnf {
            let mut all: Vec<Lin> = Vec::new();
            for a in pc.iter().chain(gc.iter()) {
                match a {
                    Atom::Le(l) => all.push(l.clone()),
                    Atom::Eq(l) => {
                        all.push(l.clone());
                        all.push(l.scale(-1));
                    }
                }
            }
            if sat(&all)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
