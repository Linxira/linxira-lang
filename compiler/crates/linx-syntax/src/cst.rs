//! 具体语法树（CST）与表达式级错误恢复。
//!
//! 与 AST 不同，CST 保留全部 token（含空白/注释作为 token 后缀）与错误节点，
//! 使得编辑器/Agent 在语法错误下仍能定位到出错的表达式、语句与顶层条目，
//! 并支持按 CST 节点粒度计算红/绿增量（只重算被编辑覆盖的节点）。

use crate::lexer::lex;
use crate::token::{Diagnostic, Kw, Tok};
use crate::parse_recovering;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CstKind {
    Root,
    Item,
    Block,
    Statement,
    Expression,
    Error,
}

impl CstKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CstKind::Root => "root",
            CstKind::Item => "item",
            CstKind::Block => "block",
            CstKind::Statement => "statement",
            CstKind::Expression => "expression",
            CstKind::Error => "error",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CstNode {
    pub kind: CstKind,
    /// 字节偏移 [start, end)
    pub start: usize,
    pub end: usize,
    pub line: u32,
    pub text: String,
    pub children: Vec<CstNode>,
}

impl CstNode {
    pub fn overlaps(&self, start: usize, end: usize) -> bool {
        self.start < end && start < self.end
    }

    pub fn contains(&self, start: usize, end: usize) -> bool {
        self.start <= start && end <= self.end
    }
}

/// 顶层条目 span（供 LSP 红绿增量与符号索引使用）。
#[derive(Debug, Clone)]
pub struct ItemSpan {
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub line: u32,
    pub hash: u64,
}

#[derive(Debug, Clone)]
pub struct Cst {
    pub root: CstNode,
    pub diags: Vec<Diagnostic>,
    pub items: Vec<ItemSpan>,
}

#[derive(Debug, Clone)]
struct SpanTok {
    kind: Tok,
    line: u32,
    col: u32,
    start: usize,
    end: usize,
    text: String,
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn line_starts(src: &str) -> Vec<usize> {
    let mut out = vec![0usize];
    for (i, b) in src.bytes().enumerate() {
        if b == b'\n' {
            out.push(i + 1);
        }
    }
    out
}

fn span_tokens(src: &str) -> Result<Vec<SpanTok>, Diagnostic> {
    let toks = lex(src)?;
    let starts = line_starts(src);
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if t.kind == Tok::Eof {
            break;
        }
        let line_start = starts
            .get(t.line.saturating_sub(1) as usize)
            .copied()
            .unwrap_or(src.len());
        let start = (line_start + t.col.saturating_sub(1) as usize).min(src.len());
        let next_start = toks
            .get(i + 1)
            .map(|nt| {
                let ls = starts
                    .get(nt.line.saturating_sub(1) as usize)
                    .copied()
                    .unwrap_or(src.len());
                (ls + nt.col.saturating_sub(1) as usize).min(src.len())
            })
            .unwrap_or(src.len());
        let end = next_start.max(start);
        out.push(SpanTok {
            kind: t.kind.clone(),
            line: t.line,
            col: t.col,
            start,
            end,
            text: src[start..end].to_string(),
        });
    }
    Ok(out)
}

fn is_item_start(t: &SpanTok) -> bool {
    if t.col > 1 {
        return false;
    }
    matches!(
        t.kind,
        Tok::Kw(
            Kw::Fn
                | Kw::Unsafe
                | Kw::Spec
                | Kw::Lemma
                | Kw::Struct
                | Kw::Enum
                | Kw::Trait
                | Kw::Impl
                | Kw::Type
                | Kw::Const
                | Kw::Static
                | Kw::Extern
                | Kw::Pub
                | Kw::Import
        ) | Tok::At
    )
}

fn is_expr_atom(t: &Tok) -> bool {
    matches!(
        t,
        Tok::Ident(_)
            | Tok::Int(_)
            | Tok::Float(_)
            | Tok::Str(_)
            | Tok::Char(_)
            | Tok::Kw(Kw::True | Kw::False | Kw::SelfLower | Kw::SelfUpper)
            | Tok::LParen
            | Tok::LBracket
            | Tok::LBrace
            | Tok::Bang
            | Tok::Minus
            | Tok::Plus
    )
}

fn is_delimiter(t: &Tok) -> bool {
    matches!(
        t,
        Tok::Semi | Tok::Comma | Tok::Colon | Tok::ColonEq | Tok::RBrace | Tok::LBrace
    )
}

fn make_node(kind: CstKind, toks: &[SpanTok]) -> CstNode {
    let start = toks.first().map(|t| t.start).unwrap_or(0);
    let end = toks.last().map(|t| t.end).unwrap_or(start);
    let line = toks.first().map(|t| t.line).unwrap_or(1);
    let text: String = toks.iter().map(|t| t.text.as_str()).collect();
    CstNode {
        kind,
        start,
        end,
        line,
        text,
        children: Vec::new(),
    }
}

/// 把一条语句的 token 拆成表达式级子节点（含括号/调用/字面量片段）。
fn build_expression_nodes(toks: &[SpanTok], error_lines: &[u32]) -> Vec<CstNode> {
    let mut out = Vec::new();
    let mut cur: Vec<SpanTok> = Vec::new();
    let mut depth = 0i32;
    for t in toks {
        match t.kind {
            Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
            Tok::RParen | Tok::RBracket | Tok::RBrace => depth -= 1,
            _ => {}
        }
        let is_error = error_lines.contains(&t.line);
        if is_error && !cur.is_empty() {
            out.push(make_node(CstKind::Expression, &cur));
            cur.clear();
        }
        cur.push(t.clone());
        if depth <= 0 && (is_delimiter(&t.kind) || is_expr_atom(&t.kind)) {
            // 遇分隔符切分；原子 token 连续片段合并为表达式节点由下方统一处理。
            if is_delimiter(&t.kind) {
                out.push(make_node(CstKind::Expression, &cur));
                cur.clear();
            }
        }
    }
    if !cur.is_empty() {
        out.push(make_node(CstKind::Expression, &cur));
    }
    // 合并相邻的纯表达式片段（如 `a + b * 2` 被拆为多个表达式时用一个父表达式包裹）。
    if out.len() > 1 {
        let merged = make_node(CstKind::Expression, toks);
        let mut parent = merged;
        parent.children = out;
        return vec![parent];
    }
    out
}

/// 把一组行 token 构造成语句/错误/块节点。
fn build_statements(lines: &[Vec<SpanTok>], error_lines: &[u32]) -> Vec<CstNode> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        if line.is_empty() {
            i += 1;
            continue;
        }
        let err = error_lines.contains(&line[0].line);
        let first = &line[0];
        // 块开头：`{` 在本行末尾，收集到匹配的 `}`（按行扫描，括号深度归零结束）。
        let opens_block = line.iter().any(|t| t.kind == Tok::LBrace)
            && !matches!(first.kind, Tok::Kw(Kw::Struct | Kw::Enum));
        if opens_block && !err {
            let mut depth = 0i32;
            let mut j = i;
            let mut block_lines: Vec<Vec<SpanTok>> = Vec::new();
            while j < lines.len() {
                for t in &lines[j] {
                    match t.kind {
                        Tok::LBrace => depth += 1,
                        Tok::RBrace => depth -= 1,
                        _ => {}
                    }
                }
                block_lines.push(lines[j].clone());
                let closed = depth <= 0 && j > i;
                j += 1;
                if closed {
                    break;
                }
            }
            // 去掉最外层 `{` 与 `}` 后再递归解析块内语句，避免重复识别同一块。
            let mut inner = block_lines.clone();
            if let Some(first_line) = inner.first_mut() {
                if let Some(pos) = first_line.iter().position(|t| t.kind == Tok::LBrace) {
                    first_line.drain(pos..);
                }
            }
            if let Some(last_line) = inner.last_mut() {
                if let Some(pos) = last_line.iter().rposition(|t| t.kind == Tok::RBrace) {
                    last_line.truncate(pos);
                }
            }
            let flat: Vec<SpanTok> = block_lines.iter().flatten().cloned().collect();
            let mut blk = make_node(CstKind::Block, &flat);
            blk.children = build_statements(&inner, error_lines);
            out.push(blk);
            i = j;
            continue;
        }
        let flat: Vec<SpanTok> = line.to_vec();
        let mut stmt = make_node(if err { CstKind::Error } else { CstKind::Statement }, &flat);
        // 语法错误行：把出错 token 所在表达式标为 Error 节点（表达式级恢复）。
        if err {
            let mut expr = make_node(CstKind::Error, &flat);
            expr.children = build_expression_nodes(&flat, error_lines);
            stmt.children.push(expr);
        } else {
            stmt.children = build_expression_nodes(&flat, error_lines);
        }
        out.push(stmt);
        i += 1;
    }
    out
}

fn group_lines(toks: &[SpanTok]) -> Vec<Vec<SpanTok>> {
    let mut lines: Vec<Vec<SpanTok>> = Vec::new();
    for t in toks {
        let idx = t.line.saturating_sub(1) as usize;
        if lines.len() <= idx {
            lines.resize(idx + 1, Vec::new());
        }
        if let Some(v) = lines.get_mut(idx) {
            v.push(t.clone());
        }
    }
    lines
}

fn item_name(line: &[SpanTok]) -> String {
    for (i, t) in line.iter().enumerate() {
        if matches!(
            t.kind,
            Tok::Kw(
                Kw::Fn | Kw::Struct | Kw::Enum | Kw::Trait | Kw::Impl | Kw::Type | Kw::Const
                    | Kw::Static | Kw::Spec | Kw::Lemma
            )
        ) {
            if let Some(next) = line.get(i + 1) {
                if let Tok::Ident(name) = &next.kind {
                    return name.clone();
                }
            }
        }
    }
    "<anon>".to_string()
}

/// 从源码构建无损 CST（含表达式级错误节点与顶层条目 span）。
pub fn build_cst(src: &str) -> Cst {
    let (module, mut diags) = parse_recovering(src);
    let toks = match span_tokens(src) {
        Ok(t) => t,
        Err(d) => {
            diags.push(d.clone());
            return Cst {
                root: CstNode {
                    kind: CstKind::Root,
                    start: 0,
                    end: src.len(),
                    line: 1,
                    text: src.to_string(),
                    children: Vec::new(),
                },
                diags,
                items: Vec::new(),
            };
        }
    };
    let error_lines: Vec<u32> = diags.iter().map(|d| d.line).collect();
    let lines = group_lines(&toks);
    let mut root = CstNode {
        kind: CstKind::Root,
        start: 0,
        end: src.len(),
        line: 1,
        text: src.to_string(),
        children: Vec::new(),
    };
    let mut items = Vec::new();
    let mut cur_lines: Vec<Vec<SpanTok>> = Vec::new();
    let mut cur_name = String::new();
    let mut cur_line = 1u32;

    let flush = |cur_lines: &mut Vec<Vec<SpanTok>>,
                 cur_name: &mut String,
                 cur_line: u32,
                 root: &mut CstNode,
                 items: &mut Vec<ItemSpan>| {
        if cur_lines.is_empty() {
            return;
        }
        if cur_name.is_empty() {
            root.children.extend(build_statements(cur_lines, &error_lines));
            cur_lines.clear();
            return;
        }
        let flat: Vec<SpanTok> = cur_lines.iter().flatten().cloned().collect();
        let mut item = make_node(CstKind::Item, &flat);
        item.children = build_statements(cur_lines, &error_lines);
        let hash = fnv1a(item.text.as_bytes());
        items.push(ItemSpan {
            name: std::mem::take(cur_name),
            start: item.start,
            end: item.end,
            line: cur_line,
            hash,
        });
        root.children.push(item);
        cur_lines.clear();
    };

    for (idx, line) in lines.into_iter().enumerate() {
        let first = line.first();
        if first.map(is_item_start).unwrap_or(false) {
            flush(&mut cur_lines, &mut cur_name, cur_line, &mut root, &mut items);
            cur_name = item_name(&line);
            cur_line = (idx + 1) as u32;
        }
        cur_lines.push(line);
    }
    flush(&mut cur_lines, &mut cur_name, cur_line, &mut root, &mut items);
    let _ = module;
    Cst {
        root,
        diags,
        items,
    }
}

impl Cst {
    /// 返回与字节区间 `[start, end)` 重叠的节点（item/statement/expression/error）。
    pub fn dirty_nodes(&self, start: usize, end: usize) -> Vec<&CstNode> {
        fn walk<'a>(n: &'a CstNode, start: usize, end: usize, out: &mut Vec<&'a CstNode>) {
            if n.kind != CstKind::Root && n.overlaps(start, end) {
                out.push(n);
            }
            for c in &n.children {
                walk(c, start, end, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.root, start, end, &mut out);
        out
    }

    /// 返回不与字节区间重叠的顶层条目（绿节点）。
    pub fn green_items(&self, start: usize, end: usize) -> Vec<&ItemSpan> {
        self.items
            .iter()
            .filter(|i| !(i.start < end && start < i.end))
            .collect()
    }

    pub fn error_nodes(&self) -> Vec<&CstNode> {
        fn walk<'a>(n: &'a CstNode, out: &mut Vec<&'a CstNode>) {
            if n.kind == CstKind::Error {
                out.push(n);
            }
            for c in &n.children {
                walk(c, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cst_is_lossless_and_marks_expression_errors() {
        let src = "module c1\n\nfn main() {\n    let a = 1\n    let bad = @\n    let b = a + 2\n}\n";
        let cst = build_cst(src);
        assert_eq!(cst.root.text, src);
        assert!(cst.diags.len() >= 1);
        assert_eq!(cst.items.len(), 1);
        assert_eq!(cst.items[0].name, "main");
        assert!(!cst.error_nodes().is_empty(), "应产生表达式级 Error 节点");
        let errors = cst.error_nodes();
        assert!(errors.iter().any(|e| e.text.contains('@')), "{:?}", errors);
    }

    #[test]
    fn cst_red_green_incremental_splits_by_item_and_expression() {
        let src = "module c2\n\nfn a() -> i64 {\n    return 1\n}\n\nfn b() -> i64 {\n    return 2\n}\n";
        let cst = build_cst(src);
        let b_start = src.find("fn b").unwrap();
        let red = cst.dirty_nodes(b_start, b_start + 2);
        assert!(red.iter().any(|n| n.kind == CstKind::Item && n.text.contains("fn b")));
        let green = cst.green_items(b_start, b_start + 2);
        assert_eq!(green.len(), 1);
        assert_eq!(green[0].name, "a");
        let expr_red = cst.dirty_nodes(src.find("return 2").unwrap(), src.find("return 2").unwrap() + 9);
        assert!(expr_red.iter().any(|n| n.kind == CstKind::Expression && n.text.contains("2")));
    }
}
