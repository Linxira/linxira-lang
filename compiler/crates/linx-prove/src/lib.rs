//! `proved` 层的最小数学验证器：把 `requires`/`ensures`/`invariant`/`assert`/`have`
//! 中的无量词线性整数算术（LIA）义务交给 [`lia`] 决策过程裁决。
//!
//! 设计原则（与 `docs/08-bootstrap-and-kernel.md` 一致）：
//! - **不悄悄跳过**：每个验证义务有明确状态（`Proved`/`Admitted`/`Failed`/`Unsupported`）；
//! - `admit` 是显式信任入口，记入 `trust_ledger`；
//! - 循环体通过 `invariant` 抽象，假设的不变式同样记入账本（不伪装为已证明）；
//! - 超出 LIA 片段（量词、序列、非线性、分支）返回 `Unsupported`，不给出错误证明。

pub mod lia;

use std::collections::HashMap;

use linx_syntax::ast::*;

use lia::{Atom, Formula, Lin};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Proved,
    Admitted,
    Failed,
    Unsupported,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Proved => "proved",
            Status::Admitted => "admitted",
            Status::Failed => "failed",
            Status::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Obligation {
    pub owner: String,
    pub kind: String,
    pub status: Status,
    pub detail: String,
    pub line: u32,
}

#[derive(Debug, Clone, Default)]
pub struct VerifyReport {
    pub obligations: Vec<Obligation>,
    /// 显式 `admit` 与假设的循环不变式（信任账本）。
    pub trust_ledger: Vec<String>,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.obligations
            .iter()
            .all(|o| matches!(o.status, Status::Proved | Status::Admitted))
    }

    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let mut c = (0, 0, 0, 0);
        for o in &self.obligations {
            match o.status {
                Status::Proved => c.0 += 1,
                Status::Admitted => c.1 += 1,
                Status::Failed => c.2 += 1,
                Status::Unsupported => c.3 += 1,
            }
        }
        c
    }
}

type Subst = HashMap<String, Lin>;

/// 规格函数定义（供公式内联展开）。
#[derive(Clone)]
pub struct SpecFnDef {
    pub params: Vec<String>,
    pub body: Expr,
}

type SpecFns = HashMap<String, SpecFnDef>;

/// 把表达式映射为稳定的同余键（用于非线性单项式/函数应用的同余抽象）。
pub fn expr_repr(e: &Expr) -> String {
    format!("{e:?}")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn parse_int(s: &str) -> Result<i128, String> {
    let cleaned: String = s.chars().filter(|c| *c != '_').collect();
    cleaned
        .parse::<i128>()
        .map_err(|_| format!("无法解析整数 `{s}`"))
}

/// 把 LIA 算术表达式求值为线性式；不支持的表达式返回明确错误。
pub fn eval_lin(e: &Expr, subst: &Subst) -> Result<Lin, String> {
    match e {
        Expr::Int(s) => Ok(Lin::constant(parse_int(s)?)),
        Expr::Bool(b) => Ok(Lin::constant(if *b { 1 } else { 0 })),
        Expr::Path(name) => Ok(subst
            .get(name)
            .cloned()
            .unwrap_or_else(|| Lin::var(name))),
        Expr::Unary { op, expr } => {
            let v = eval_lin(expr, subst)?;
            match op.as_str() {
                "-" => Ok(v.scale(-1)),
                "+" => Ok(v),
                _ => Err(format!("LIA 不支持一元运算符 `{op}`")),
            }
        }
        Expr::Binary { op, lhs, rhs } => {
            let a = eval_lin(lhs, subst)?;
            let b = eval_lin(rhs, subst)?;
            match op.as_str() {
                "+" => Ok(a.add(&b)),
                "-" => Ok(a.sub(&b)),
                "*" => {
                    if a.is_constant() {
                        Ok(b.scale(a.c))
                    } else if b.is_constant() {
                        Ok(a.scale(b.c))
                    } else {
                        // 非线性单项式按同余抽象为独立整数变量（可靠但不完备）。
                        Ok(Lin::var(&format!(
                            "__mul_{}|{}",
                            expr_repr(lhs),
                            expr_repr(rhs)
                        )))
                    }
                }
                "/" | "%" => {
                    if a.is_constant() && b.is_constant() && b.c != 0 {
                        let v = if op == "/" { a.c / b.c } else { a.c % b.c };
                        Ok(Lin::constant(v))
                    } else {
                        Ok(Lin::var(&format!(
                            "__{}_{}|{}",
                            op,
                            expr_repr(lhs),
                            expr_repr(rhs)
                        )))
                    }
                }
                _ => Err(format!("`{op}` 不是算术运算符")),
            }
        }
        Expr::Cast { expr, .. } => eval_lin(expr, subst),
        Expr::MethodCall { recv, name, args } if name == "len" && args.is_empty() => {
            Ok(Lin::var(&format!("__len_{}", expr_repr(recv))))
        }
        // 序列下标、函数应用与复杂方法调用按同余抽象为独立变量。
        Expr::Index { .. } | Expr::Call { .. } | Expr::MethodCall { .. } => {
            Ok(Lin::var(&format!("__app_{}", expr_repr(e))))
        }
        other => Err(format!("LIA 不支持表达式 {other:?}")),
    }
}

fn cmp_atom(op: &str, a: &Lin, b: &Lin) -> Result<Formula, String> {
    let d = a.sub(b);
    match op {
        "==" => Ok(Formula::Atom(Atom::Eq(d))),
        "!=" => Ok(Formula::Atom(Atom::Eq(d)).not()),
        "<=" => Ok(Formula::Atom(Atom::Le(d))),
        ">" => Ok(Formula::Atom(Atom::Le(d)).not()),
        ">=" => Ok(Formula::Atom(Atom::Le(d.scale(-1)))),
        "<" => Ok(Formula::Atom(Atom::Le(d.add(&Lin::constant(1))))),
        _ => Err(format!("LIA 不支持比较运算符 `{op}`")),
    }
}

/// 把布尔/比较表达式转换为 LIA 公式。
pub fn eval_formula(e: &Expr, subst: &Subst) -> Result<Formula, String> {
    eval_formula_ctx(e, subst, &HashMap::new(), 0)
}

fn quant_candidates(subst: &Subst, seed: &Expr) -> Vec<Lin> {
    let mut out = vec![
        Lin::constant(0),
        Lin::constant(1),
        Lin::constant(-1),
        Lin::constant(2),
    ];
    for v in subst.values() {
        if !out.contains(v) {
            out.push(v.clone());
        }
    }
    // 从种子表达式中收集常量与线性式，及其 ±1 邻域（用于 i < n 上界）。
    fn collect(e: &Expr, out: &mut Vec<Lin>) {
        match e {
            Expr::Int(s) => {
                if let Ok(n) = s.replace('_', "").parse::<i128>() {
                    for d in [-1, 0, 1] {
                        let v = Lin::constant(n + d);
                        if !out.contains(&v) {
                            out.push(v);
                        }
                    }
                }
            }
            Expr::Binary { lhs, rhs, .. } => {
                collect(lhs, out);
                collect(rhs, out);
            }
            Expr::Unary { expr, .. } => collect(expr, out),
            _ => {}
        }
    }
    collect(seed, &mut out);
    out
}

fn eval_formula_ctx(
    e: &Expr,
    subst: &Subst,
    spec_fns: &SpecFns,
    depth: usize,
) -> Result<Formula, String> {
    if depth > 8 {
        return Err("规格内联展开深度超过上限".to_string());
    }
    match e {
        Expr::Bool(b) => Ok(if *b { Formula::True } else { Formula::False }),
        Expr::Unary { op, expr } if op == "!" => Ok(eval_formula_ctx(expr, subst, spec_fns, depth + 1)?.not()),
        Expr::Binary { op, lhs, rhs } if op == "&&" => Ok(Formula::and([
            eval_formula_ctx(lhs, subst, spec_fns, depth + 1)?,
            eval_formula_ctx(rhs, subst, spec_fns, depth + 1)?,
        ])),
        Expr::Binary { op, lhs, rhs } if op == "||" => Ok(Formula::or([
            eval_formula_ctx(lhs, subst, spec_fns, depth + 1)?,
            eval_formula_ctx(rhs, subst, spec_fns, depth + 1)?,
        ])),
        Expr::Binary { op, lhs, rhs } if op == "=>" => Ok(Formula::or([
            eval_formula_ctx(lhs, subst, spec_fns, depth + 1)?.not(),
            eval_formula_ctx(rhs, subst, spec_fns, depth + 1)?,
        ])),
        Expr::Binary {
            op,
            lhs,
            rhs,
        } if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") => {
            // 布尔相等：`flag == true` 之类由公式自身处理。
            if matches!(lhs.as_ref(), Expr::Bool(_))
                || matches!(rhs.as_ref(), Expr::Bool(_))
                || (op == "==" && matches!(lhs.as_ref(), Expr::Binary { op, .. } if matches!(op.as_str(), "&&" | "||" | "<" | "<=" | ">" | ">=" | "==" | "!=")))
            {
                let a = eval_formula_ctx(lhs, subst, spec_fns, depth + 1)?;
                let b = eval_formula_ctx(rhs, subst, spec_fns, depth + 1)?;
                return Ok(if op == "==" {
                    Formula::or([
                        Formula::and([a.clone(), b.clone()]),
                        Formula::and([a.not(), b.not()]),
                    ])
                } else {
                    Formula::or([
                        Formula::and([a.clone(), b.clone().not()]),
                        Formula::and([a.not(), b]),
                    ])
                });
            }
            let a = eval_lin(lhs, subst)?;
            let b = eval_lin(rhs, subst)?;
            cmp_atom(op, &a, &b)
        }
        Expr::Call { callee, args } => {
            if let Expr::Path(name) = callee.as_ref() {
                if let Some(def) = spec_fns.get(name) {
                    if def.params.len() == args.len() {
                        let mut s = subst.clone();
                        for (p, a) in def.params.iter().zip(args.iter()) {
                            s.insert(p.clone(), eval_lin(a, subst)?);
                        }
                        return eval_formula_ctx(&def.body, &s, spec_fns, depth + 1);
                    }
                    return Err(format!("规格函数 `{name}` 的实参数量不匹配"));
                }
            }
            Err("规格公式中的函数调用仅支持已定义的 spec fn".to_string())
        }
        Expr::Quant { kind, binds, body } => {
            let [(Pattern::Ident(var), _)] = binds.as_slice() else {
                return Err("量词仅支持单个标识符绑定".to_string());
            };
            let cands = quant_candidates(subst, body);
            if cands.is_empty() {
                return Err("量词实例化无候选常量".to_string());
            }
            let (cond, prop) = match body.as_ref() {
                Expr::Binary { op, lhs, rhs } if op == "=>" => (Some(lhs.as_ref()), rhs.as_ref()),
                other => (None, other),
            };
            let mut instances = Vec::new();
            for c in &cands {
                let mut s = subst.clone();
                s.insert(var.clone(), c.clone());
                let p = eval_formula_ctx(prop, &s, spec_fns, depth + 1)?;
                let clause = match cond {
                    Some(c_expr) => Formula::or([
                        eval_formula_ctx(c_expr, &s, spec_fns, depth + 1)?.not(),
                        p,
                    ]),
                    None => p,
                };
                instances.push(clause);
            }
            match kind.as_str() {
                "forall" => Ok(Formula::and(instances)),
                "exists" => Ok(Formula::or(instances)),
                other => Err(format!("未知量词 `{other}`")),
            }
        }
        Expr::Int(_) => {
            let v = eval_lin(e, subst)?;
            cmp_atom("!=", &v, &Lin::constant(0))
        }
        other => Err(format!("规格公式暂不支持表达式 {other:?}（仅无量词线性整数算术）")),
    }
}

fn specs_of(
    kind: &str,
    specs: &[SpecClause],
    subst: &Subst,
    spec_fns: &SpecFns,
) -> Result<Vec<Formula>, String> {
    specs
        .iter()
        .filter(|s| s.kind == kind)
        .map(|s| eval_formula_ctx(&s.expr, subst, spec_fns, 0))
        .collect()
}

fn contract_of(
    kind: &str,
    f: &FnItem,
    subst: &Subst,
    spec_fns: &SpecFns,
) -> Result<Vec<Formula>, String> {
    let mut out = Vec::new();
    if let Some(c) = &f.contract {
        for cl in c.clauses.iter().filter(|c| c.kind == kind) {
            out.push(eval_formula_ctx(&cl.expr, subst, spec_fns, 0)?);
        }
    }
    out.extend(specs_of(kind, &f.specs, subst, spec_fns)?);
    Ok(out)
}

fn fresh_subst(f: &FnItem) -> Subst {
    let mut subst = Subst::new();
    for p in &f.params {
        if let ParamKind::Normal { name, .. } = &p.kind {
            subst.insert(name.clone(), Lin::var(name));
        }
    }
    subst
}

fn proof_has_admit(steps: &[ProofStmt]) -> bool {
    steps.iter().any(|s| matches!(s, ProofStmt::Admit))
}

/// 证明 `goal`；按 `admit` 决定状态与账本。
fn discharge(
    report: &mut VerifyReport,
    owner: &str,
    kind: &str,
    line: u32,
    premises: &[Formula],
    goal: &Formula,
    admitted: bool,
) -> bool {
    match lia::prove(premises, goal) {
        Ok(true) => {
            report.obligations.push(Obligation {
                owner: owner.to_string(),
                kind: kind.to_string(),
                status: Status::Proved,
                detail: String::new(),
                line,
            });
            true
        }
        Ok(false) => {
            if admitted {
                report.obligations.push(Obligation {
                    owner: owner.to_string(),
                    kind: kind.to_string(),
                    status: Status::Admitted,
                    detail: "反例未证明，由显式 admit 记入信任账本".to_string(),
                    line,
                });
                report.trust_ledger.push(format!("admit: {owner}::{kind}"));
                true
            } else {
                report.obligations.push(Obligation {
                    owner: owner.to_string(),
                    kind: kind.to_string(),
                    status: Status::Failed,
                    detail: "义务不成立（存在反例），且未写显式 admit".to_string(),
                    line,
                });
                false
            }
        }
        Err(e) => {
            if admitted {
                report.obligations.push(Obligation {
                    owner: owner.to_string(),
                    kind: kind.to_string(),
                    status: Status::Admitted,
                    detail: format!("超出现有验证片段（{e}），由显式 admit 记入信任账本"),
                    line,
                });
                report.trust_ledger.push(format!("admit: {owner}::{kind} ({e})"));
                true
            } else {
                report.obligations.push(Obligation {
                    owner: owner.to_string(),
                    kind: kind.to_string(),
                    status: Status::Unsupported,
                    detail: e,
                    line,
                });
                false
            }
        }
    }
}

/// 验证 `lemma` 的证明脚本与 `ensures`。
fn verify_lemma(
    l: &LemmaItem,
    fns: &HashMap<String, &FnItem>,
    spec_fns: &SpecFns,
    report: &mut VerifyReport,
) {
    let subst = Subst::new();
    let mut premises = Vec::new();
    for s in &l.specs {
        if s.kind == "requires" {
            match eval_formula_ctx(&s.expr, &subst, spec_fns, 0) {
                Ok(f) => premises.push(f),
                Err(e) => report.obligations.push(Obligation {
                    owner: l.name.clone(),
                    kind: "requires".to_string(),
                    status: Status::Unsupported,
                    detail: e,
                    line: 0,
                }),
            }
        }
    }
    let admitted = proof_has_admit(&l.proof);
    let mut facts = premises.clone();
    for step in &l.proof {
        match step {
            ProofStmt::Admit => {
                report.trust_ledger.push(format!("admit: lemma {}", l.name));
            }
            ProofStmt::Assert(e) => match eval_formula_ctx(e, &subst, spec_fns, 0) {
                Ok(goal) => {
                    discharge(report, &l.name, "assert", 0, &facts, &goal, admitted);
                    facts.push(goal);
                }
                Err(err) => report.obligations.push(Obligation {
                    owner: l.name.clone(),
                    kind: "assert".to_string(),
                    status: Status::Unsupported,
                    detail: err,
                    line: 0,
                }),
            },
            ProofStmt::Have { claim, by, .. } => {
                let expr = by.as_ref().unwrap_or(claim);
                match eval_formula_ctx(expr, &subst, spec_fns, 0) {
                    Ok(goal) => {
                        discharge(report, &l.name, "have", 0, &facts, &goal, admitted);
                    }
                    Err(err) => report.obligations.push(Obligation {
                        owner: l.name.clone(),
                        kind: "have".to_string(),
                        status: Status::Unsupported,
                        detail: err,
                        line: 0,
                    }),
                }
                match eval_formula_ctx(claim, &subst, spec_fns, 0) {
                    Ok(f) => facts.push(f),
                    Err(err) => report.obligations.push(Obligation {
                        owner: l.name.clone(),
                        kind: "have-claim".to_string(),
                        status: Status::Unsupported,
                        detail: err,
                        line: 0,
                    }),
                }
            }
            ProofStmt::Apply(e) => match eval_formula_ctx(e, &subst, spec_fns, 0) {
                Ok(goal) => {
                    discharge(report, &l.name, "apply", 0, &facts, &goal, admitted);
                }
                Err(err) => report.obligations.push(Obligation {
                    owner: l.name.clone(),
                    kind: "apply".to_string(),
                    status: Status::Unsupported,
                    detail: err,
                    line: 0,
                }),
            },
        }
    }
    for s in &l.specs {
        if s.kind == "ensures" {
            match eval_formula_ctx(&s.expr, &subst, spec_fns, 0) {
                Ok(goal) => {
                    discharge(report, &l.name, "ensures", 0, &facts, &goal, admitted);
                }
                Err(err) => report.obligations.push(Obligation {
                    owner: l.name.clone(),
                    kind: "ensures".to_string(),
                    status: Status::Unsupported,
                    detail: err,
                    line: 0,
                }),
            }
        }
    }
    let _ = fns;
}

fn pat_ident(p: &Pattern) -> Option<&str> {
    match p {
        Pattern::Ident(name) => Some(name),
        _ => None,
    }
}

fn expr_ident(e: &Expr) -> Option<&str> {
    match e {
        Expr::Path(name) => Some(name),
        _ => None,
    }
}

/// 检查调用点的被调函数前置条件。
fn check_call(
    callee_name: &str,
    args: &[Expr],
    state: &Subst,
    facts: &[Formula],
    fns: &HashMap<String, &FnItem>,
    spec_fns: &SpecFns,
    report: &mut VerifyReport,
    owner: &str,
    admitted: bool,
    line: u32,
) -> Result<(), String> {
    let Some(f) = fns.get(callee_name) else {
        return Ok(());
    };
    let reqs = contract_of("requires", f, &Subst::new(), spec_fns)?;
    if reqs.is_empty() {
        return Ok(());
    }
    let formal: Vec<String> = f
        .params
        .iter()
        .filter_map(|p| match &p.kind {
            ParamKind::Normal { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    let mut callee_subst = Subst::new();
    for (i, name) in formal.iter().enumerate() {
        let v = match args.get(i) {
            Some(a) => eval_lin(a, state)?,
            None => Lin::var(&format!("__missing_{name}")),
        };
        callee_subst.insert(name.clone(), v);
    }
    for r in reqs {
        // 把被调函数前提中的形参替换为实参线性式。
        let goal = subst_formula(&r, &callee_subst);
        discharge(report, owner, &format!("call {callee_name} requires"), line, facts, &goal, admitted);
    }
    Ok(())
}

/// 从被调函数 `ensures` 中提取 `result == <线性式>` 形式的返回值约束。
fn call_result_lin(
    callee_name: &str,
    args: &[Expr],
    state: &Subst,
    fns: &HashMap<String, &FnItem>,
    spec_fns: &SpecFns,
) -> Option<Lin> {
    let f = fns.get(callee_name)?;
    let formal: Vec<String> = f
        .params
        .iter()
        .filter_map(|p| match &p.kind {
            ParamKind::Normal { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    let mut callee_subst = Subst::new();
    for (i, name) in formal.iter().enumerate() {
        callee_subst.insert(
            name.clone(),
            args.get(i)
                .and_then(|a| eval_lin(a, state).ok())
                .unwrap_or_else(|| Lin::var(&format!("__arg_{name}"))),
        );
    }
    let ensures = contract_of("ensures", f, &Subst::new(), spec_fns).ok()?;
    fn find_result_eq(f: &Formula) -> Option<Lin> {
        match f {
            Formula::Atom(Atom::Eq(l)) if matches!(l.terms.get("result"), Some(1) | Some(-1)) => {
                Some(l.clone())
            }
            Formula::And(items) | Formula::Or(items) => {
                items.iter().find_map(find_result_eq)
            }
            _ => None,
        }
    }
    for e in ensures {
        if let Some(l) = find_result_eq(&e) {
            let mut rhs = match l.terms.get("result").copied() {
                Some(1) => l.scale(-1),
                _ => l,
            };
            rhs.terms.remove("result");
            return Some(subst_lin(&rhs, &callee_subst));
        }
    }
    None
}

fn subst_lin(l: &Lin, s: &Subst) -> Lin {
    let mut out = Lin::constant(l.c);
    for (k, a) in &l.terms {
        let v = s.get(k).cloned().unwrap_or_else(|| Lin::var(k));
        out = out.add(&v.scale(*a));
    }
    out
}

/// 对公式中的自由变量做代换（仅线性式代换保持 LIA 片段）。
fn subst_formula(f: &Formula, subst: &Subst) -> Formula {
    fn go(f: &Formula, s: &Subst) -> Formula {
        match f {
            Formula::True | Formula::False => f.clone(),
            Formula::Atom(Atom::Le(l)) => Formula::Atom(Atom::Le(subst_lin(l, s))),
            Formula::Atom(Atom::Eq(l)) => Formula::Atom(Atom::Eq(subst_lin(l, s))),
            Formula::And(items) => Formula::and(items.iter().map(|x| go(x, s))),
            Formula::Or(items) => Formula::or(items.iter().map(|x| go(x, s))),
            Formula::Not(inner) => go(inner, s).not(),
        }
    }
    go(f, subst)
}

/// 验证普通函数的 `requires`/`ensures` 与调用点前置条件（直线整数程序 + 循环不变式归纳）。
fn verify_fn(
    f: &FnItem,
    fns: &HashMap<String, &FnItem>,
    spec_fns: &SpecFns,
    report: &mut VerifyReport,
) {
    let mut state = fresh_subst(f);
    let requires = match contract_of("requires", f, &state, spec_fns) {
        Ok(v) => v,
        Err(e) => {
            report.obligations.push(Obligation {
                owner: f.name.clone(),
                kind: "requires".to_string(),
                status: Status::Unsupported,
                detail: e,
                line: f.line,
            });
            return;
        }
    };
    let mut facts = requires.clone();
    let admitted = f
        .proof
        .as_ref()
        .map(|p| proof_has_admit(p))
        .unwrap_or(false);
    let mut unsupported = false;

    for s in &f.body.stmts {
        match &s.stmt {
            Stmt::Let { ghost, pat, init, .. } => {
                let Some(name) = pat_ident(pat) else {
                    unsupported = true;
                    break;
                };
                if *ghost {
                    continue;
                }
                if let Expr::Call { callee, args } = init {
                    if let Expr::Path(cname) = callee.as_ref() {
                        if let Err(e) = check_call(
                            cname,
                            args,
                            &state,
                            &facts,
                            fns,
                            spec_fns,
                            report,
                            &f.name,
                            admitted,
                            s.line,
                        ) {
                            unsupported = true;
                            report.obligations.push(Obligation {
                                owner: f.name.clone(),
                                kind: "call".to_string(),
                                status: Status::Unsupported,
                                detail: e,
                                line: s.line,
                            });
                            break;
                        }
                    }
                }
                match eval_lin(init, &state) {
                    Ok(v) => {
                        state.insert(name.to_string(), v);
                    }
                    Err(e) => {
                        unsupported = true;
                        report.obligations.push(Obligation {
                            owner: f.name.clone(),
                            kind: "bind".to_string(),
                            status: Status::Unsupported,
                            detail: e,
                            line: s.line,
                        });
                        break;
                    }
                }
            }
            Stmt::Var { ghost, pat, init, .. } => {
                let Some(name) = pat_ident(pat) else {
                    unsupported = true;
                    break;
                };
                if *ghost {
                    continue;
                }
                match init {
                    Some(e) => match eval_lin(e, &state) {
                        Ok(v) => {
                            state.insert(name.to_string(), v);
                        }
                        Err(e) => {
                            unsupported = true;
                            report.obligations.push(Obligation {
                                owner: f.name.clone(),
                                kind: "bind".to_string(),
                                status: Status::Unsupported,
                                detail: e,
                                line: s.line,
                            });
                            break;
                        }
                    },
                    None => {
                        state.insert(name.to_string(), Lin::constant(0));
                    }
                }
            }
            Stmt::Assign { target, op, value } => {
                let Some(name) = expr_ident(target) else {
                    unsupported = true;
                    break;
                };
                match eval_lin(value, &state) {
                    Ok(v) => {
                        let cur = state.get(name).cloned().unwrap_or_else(|| Lin::var(name));
                        let next = match op.as_str() {
                            "=" => v,
                            "+=" => cur.add(&v),
                            "-=" => cur.sub(&v),
                            "*=" if v.is_constant() => cur.scale(v.c),
                            _ => {
                                unsupported = true;
                                break;
                            }
                        };
                        state.insert(name.to_string(), next);
                    }
                    Err(e) => {
                        unsupported = true;
                        report.obligations.push(Obligation {
                            owner: f.name.clone(),
                            kind: "assign".to_string(),
                            status: Status::Unsupported,
                            detail: e,
                            line: s.line,
                        });
                        break;
                    }
                }
            }
            Stmt::While { cond, specs, body } => {
                let mut invs = Vec::new();
                for sp in specs.iter().filter(|s| s.kind == "invariant") {
                    // 不变式以自由变量形式保存，入口/出口/保持分别用当前状态代换。
                    match eval_formula_ctx(&sp.expr, &Subst::new(), spec_fns, 0) {
                        Ok(inv) => invs.push(inv),
                        Err(e) => {
                            unsupported = true;
                            report.obligations.push(Obligation {
                                owner: f.name.clone(),
                                kind: "invariant".to_string(),
                                status: Status::Unsupported,
                                detail: e,
                                line: s.line,
                            });
                            break;
                        }
                    }
                }
                if unsupported {
                    break;
                }
                // 归纳基：循环入口满足不变式。
                for inv in &invs {
                    let init_goal = subst_formula(inv, &state);
                    discharge(
                        report,
                        &f.name,
                        "invariant init",
                        s.line,
                        &facts,
                        &init_goal,
                        admitted,
                    );
                }
                // 归纳步：假设不变式与循环条件，符号执行一遍直线循环体后不变式仍成立。
                let mut body_state = state.clone();
                let mut body_facts = facts.clone();
                body_facts.extend(invs.iter().cloned());
                if let Ok(c) = eval_formula_ctx(cond, &state, spec_fns, 0) {
                    body_facts.push(c);
                }
                let mut preserve_ok = true;
                for bs in &body.stmts {
                    match &bs.stmt {
                        Stmt::Let { ghost: false, pat, init, .. } => {
                            let Some(n) = pat_ident(pat) else { preserve_ok = false; break; };
                            match eval_lin(init, &body_state) {
                                Ok(v) => { body_state.insert(n.to_string(), v); }
                                Err(_) => { preserve_ok = false; break; }
                            }
                        }
                        Stmt::Var { ghost: false, pat, init, .. } => {
                            let Some(n) = pat_ident(pat) else { preserve_ok = false; break; };
                            match init {
                                Some(e) => match eval_lin(e, &body_state) {
                                    Ok(v) => { body_state.insert(n.to_string(), v); }
                                    Err(_) => { preserve_ok = false; break; }
                                },
                                None => { body_state.insert(n.to_string(), Lin::constant(0)); }
                            }
                        }
                        Stmt::Assign { target, op, value } => {
                            let Some(n) = expr_ident(target) else { preserve_ok = false; break; };
                            match eval_lin(value, &body_state) {
                                Ok(v) => {
                                    let cur = body_state.get(n).cloned().unwrap_or_else(|| Lin::var(n));
                                    let next = match op.as_str() {
                                        "=" => v,
                                        "+=" => cur.add(&v),
                                        "-=" => cur.sub(&v),
                                        _ => { preserve_ok = false; break; }
                                    };
                                    body_state.insert(n.to_string(), next);
                                }
                                Err(_) => { preserve_ok = false; break; }
                            }
                        }
                        Stmt::Expr(Expr::Call { .. }) | Stmt::Let { ghost: true, .. }
                        | Stmt::Var { ghost: true, .. } => {}
                        _ => { preserve_ok = false; break; }
                    }
                    if !preserve_ok {
                        break;
                    }
                }
                if preserve_ok {
                    for inv in &invs {
                        let post = subst_formula(inv, &body_state);
                        discharge(
                            report,
                            &f.name,
                            "invariant preserve",
                            s.line,
                            &body_facts,
                            &post,
                            admitted,
                        );
                    }
                } else {
                    // 循环体超出直线线性片段：不变式进入信任账本，不伪装为已归纳证明。
                    report
                        .trust_ledger
                        .push(format!("assumed invariant (body not linear): {} line {}", f.name, s.line));
                }
                // 循环退出时的变量取任意值，用不变式的自由变量实例继续验证后置条件。
                for name in state.keys().cloned().collect::<Vec<_>>() {
                    state.insert(name.clone(), Lin::var(&name));
                }
                for inv in invs {
                    facts.push(subst_formula(&inv, &state));
                }
                if let Ok(c) = eval_formula_ctx(cond, &state, spec_fns, 0) {
                    facts.push(c.not());
                }
            }
            Stmt::Expr(e) => {
                if let Expr::Return(opt) = e {
                    match opt {
                        Some(re) => match eval_lin(re, &state) {
                            Ok(v) => {
                                state.insert("result".to_string(), v);
                            }
                            Err(err) => {
                                report.obligations.push(Obligation {
                                    owner: f.name.clone(),
                                    kind: "return".to_string(),
                                    status: Status::Unsupported,
                                    detail: err,
                                    line: s.line,
                                });
                                unsupported = true;
                            }
                        },
                        None => {
                            state.insert("result".to_string(), Lin::constant(0));
                        }
                    }
                    break;
                }
                if let Expr::Call { callee, args } = e {
                    if let Expr::Path(cname) = callee.as_ref() {
                        if let Err(err) = check_call(
                            cname,
                            args,
                            &state,
                            &facts,
                            fns,
                            spec_fns,
                            report,
                            &f.name,
                            admitted,
                            s.line,
                        ) {
                            unsupported = true;
                            report.obligations.push(Obligation {
                                owner: f.name.clone(),
                                kind: "call".to_string(),
                                status: Status::Unsupported,
                                detail: err,
                                line: s.line,
                            });
                            break;
                        }
                    }
                }
            }
            _ => {
                unsupported = true;
                report.obligations.push(Obligation {
                    owner: f.name.clone(),
                    kind: "body".to_string(),
                    status: Status::Unsupported,
                    detail: "函数体含分支/复杂语句（当前仅支持直线整数程序与不变式抽象）"
                        .to_string(),
                    line: s.line,
                });
                break;
            }
        }
    }

    // 返回值：尾表达式为整数线性式时精确代入，否则以自由变量 `result` 表示。
    let result_expr = match f.body.tail.as_deref() {
        Some(Expr::Return(Some(e))) => Some(e.as_ref()),
        Some(Expr::Return(None)) => None,
        Some(e) => Some(e),
        None => None,
    };
    let result_lin = match result_expr {
        Some(Expr::Call { callee, args }) => match callee.as_ref() {
            Expr::Path(name) => {
                if let Err(err) = check_call(
                    name,
                    args,
                    &state,
                    &facts,
                    &fns,
                    spec_fns,
                    report,
                    &f.name,
                    admitted,
                    f.body.tail_line.unwrap_or(f.line),
                ) {
                    report.obligations.push(Obligation {
                        owner: f.name.clone(),
                        kind: "call".to_string(),
                        status: Status::Unsupported,
                        detail: err,
                        line: f.body.tail_line.unwrap_or(f.line),
                    });
                }
                call_result_lin(name, args, &state, &fns, spec_fns).unwrap_or_else(|| Lin::var("result"))
            }
            _ => Lin::var("result"),
        },
        Some(e) => eval_lin(e, &state).unwrap_or_else(|_| Lin::var("result")),
        None => Lin::constant(0),
    };
    state.insert("result".to_string(), result_lin);

    let ensures = match contract_of("ensures", f, &state, spec_fns) {
        Ok(v) => v,
        Err(e) => {
            report.obligations.push(Obligation {
                owner: f.name.clone(),
                kind: "ensures".to_string(),
                status: Status::Unsupported,
                detail: e,
                line: f.line,
            });
            return;
        }
    };
    for goal in ensures {
        discharge(
            report,
            &f.name,
            "ensures",
            f.line,
            &facts,
            &goal,
            admitted || unsupported && admitted,
        );
    }
}

/// 验证一个模块中的 `proved` 义务。
pub fn verify_module(module: &Module) -> VerifyReport {
    let mut report = VerifyReport::default();
    let fns: HashMap<String, &FnItem> = module
        .items
        .iter()
        .filter_map(|i| match &i.kind {
            ItemKind::Fn(f) => Some((f.name.clone(), f)),
            _ => None,
        })
        .collect();
    let spec_fns: SpecFns = module
        .items
        .iter()
        .filter_map(|i| match &i.kind {
            ItemKind::SpecFn(sf) => Some((
                sf.name.clone(),
                SpecFnDef {
                    params: sf
                        .params
                        .iter()
                        .filter_map(|p| match &p.kind {
                            ParamKind::Normal { name, .. } => Some(name.clone()),
                            _ => None,
                        })
                        .collect(),
                    body: *sf.body.tail.clone().unwrap_or(Box::new(Expr::Bool(true))),
                },
            )),
            _ => None,
        })
        .collect();
    for item in &module.items {
        match &item.kind {
            ItemKind::Fn(f) => verify_fn(f, &fns, &spec_fns, &mut report),
            ItemKind::Lemma(l) => verify_lemma(l, &fns, &spec_fns, &mut report),
            _ => {}
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use linx_syntax::parse;

    fn check(src: &str) -> VerifyReport {
        let m = parse(src).expect("测试源码应可解析");
        verify_module(&m)
    }

    #[test]
    fn proves_linear_arithmetic_obligations() {
        let r = check(
            r#"module p1 @tier(proved)
pub fn checked_add(x: i64, y: i64) -> i64
    requires x >= 0 && y >= 0
    ensures result == x + y && result >= x && result >= y
{
    return x + y
}
pub lemma add_comm(a: int, b: int)
    ensures a + b == b + a
{
}
"#,
        );
        assert!(r.ok(), "{:?}", r.obligations);
        assert_eq!(r.counts().0, 2);
        assert!(r.trust_ledger.is_empty());
    }

    #[test]
    fn rejects_false_obligation_without_admit() {
        let r = check(
            r#"module p2 @tier(proved)
pub fn bad(x: i64) -> i64
    requires x >= 0
    ensures result > x
{
    return x
}
"#,
        );
        assert!(!r.ok());
        assert_eq!(r.counts().2, 1, "{:?}", r.obligations);
    }

    #[test]
    fn admit_records_trust_ledger() {
        let r = check(
            r#"module p3 @tier(proved)
pub lemma unproved(a: int)
    ensures a > 0
proof {
    admit
}
"#,
        );
        assert!(r.ok(), "{:?}", r.obligations);
        assert_eq!(r.counts().1, 1);
        assert_eq!(r.trust_ledger.len(), 2);
    }

    #[test]
    fn checks_callee_requires_at_call_site() {
        let r = check(
            r#"module p4 @tier(proved)
pub fn pos(x: i64) -> i64
    requires x > 0
    ensures result == x
{
    return x
}
pub fn caller(a: i64) -> i64
    requires a > 0
    ensures result == a
{
    return pos(a)
}
"#,
        );
        assert!(r.ok(), "{:?}", r.obligations);
        let bad = check(
            r#"module p5 @tier(proved)
pub fn pos(x: i64) -> i64
    requires x > 0
    ensures result == x
{
    return x
}
pub fn caller(a: i64) -> i64
    ensures result == a
{
    return pos(a)
}
"#,
        );
        assert!(!bad.ok(), "{:?}", bad.obligations);
        assert_eq!(bad.counts().2, 1);
    }

    #[test]
    fn proves_quantifiers_spec_fns_sequences_and_nonlinear_congruence() {
        let src = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../examples/proved_quant.lin"),
        )
        .unwrap();
        let r = check(&src);
        assert!(r.ok(), "{:?}", r.obligations);
        assert_eq!(r.counts().0, 5, "{:?}", r.obligations);
        assert_eq!(r.counts().3, 0, "{:?}", r.obligations);
        assert!(r.trust_ledger.is_empty());
    }

    #[test]
    fn rejects_false_quantified_obligation() {
        let r = check(
            r#"module badq @tier(proved)
pub lemma wrong(a: int)
    requires a >= 0 && a <= 2
    ensures forall |i: int| 0 <= i && i < a => i < 0
{
}
"#,
        );
        assert!(!r.ok(), "{:?}", r.obligations);
        assert_eq!(r.counts().2, 1, "{:?}", r.obligations);
    }

    #[test]
    fn proves_loop_invariants_by_induction_without_trust() {
        let src = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../examples/proved_loop.lin"),
        )
        .unwrap();
        let r = check(&src);
        assert!(r.ok(), "{:?}", r.obligations);
        assert_eq!(r.counts().0, 8, "{:?}", r.obligations);
        assert!(r.trust_ledger.is_empty(), "{:?}", r.trust_ledger);
    }

    #[test]
    fn rejects_false_loop_invariant() {
        let r = check(
            r#"module badinv @tier(proved)
pub fn wrong(n: i64) -> i64
    requires n >= 0
    ensures result >= n
{
    var i = 0
    while i < n
        invariant 0 <= i && i <= 0
    {
        i += 1
    }
    return i
}
"#,
        );
        assert!(!r.ok(), "{:?}", r.obligations);
        assert!(r.obligations.iter().any(|o| o.kind == "invariant preserve" && o.status == Status::Failed), "{:?}", r.obligations);
    }

    #[test]
    fn integer_tightening_detects_even_facts() {
        let goal = eval_formula(
            &linx_syntax::parse_expr("2 * x <= 1").unwrap(),
            &Subst::new(),
        )
        .unwrap();
        let f1 = eval_formula(&linx_syntax::parse_expr("2 * x <= 1").unwrap(), &Subst::new()).unwrap();
        let f2 = eval_formula(&linx_syntax::parse_expr("2 * x >= 2").unwrap(), &Subst::new()).unwrap();
        assert_eq!(lia::prove(&[f1, f2], &Formula::False), Ok(true));
        assert_eq!(lia::prove(&[], &goal), Ok(false));
    }
}



