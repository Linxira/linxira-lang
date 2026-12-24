pub mod ast;
pub mod lexer;
pub mod parser;
pub mod token;

pub use parser::{parse, parse_expr};

/// 容错解析（错误恢复近似）：严格解析失败时，用 `// [recovered] ...` 注释掉报错行并重试，
/// 保留其余合法顶层项供 LSP 的 hover/definition 等只读查询继续工作。
/// 返回 `(部分模块, 收集到的诊断)`；无法恢复时模块为 `None`。真实错误恢复 CST 仍待后续。
pub fn parse_recovering(src: &str) -> (Option<ast::Module>, Vec<Diagnostic>) {
    let mut lines: Vec<String> = src.lines().map(|l| l.to_string()).collect();
    let mut diags: Vec<Diagnostic> = Vec::new();
    for _ in 0..64 {
        let text = lines.join("\n");
        match parse(&text) {
            Ok(m) => return (Some(m), diags),
            Err(d) => {
                let idx = d.line.saturating_sub(1) as usize;
                diags.push(d.clone());
                if idx >= lines.len() || lines[idx].trim().is_empty() {
                    return (None, diags);
                }
                lines[idx] = format!("// [recovered] {}", lines[idx]);
            }
        }
    }
    (None, diags)
}
pub use token::{Diagnostic, Tok, Token};

/// 解析结果摘要（给 CLI 用）。
pub fn summarize(module: &ast::Module) -> String {
    let fns = module
        .items
        .iter()
        .filter(|i| matches!(i.kind, ast::ItemKind::Fn(_)))
        .count();
    let others = module.items.len() - fns;
    format!(
        "module {} · {} 个 import · {} 项（{} fn，{} 其他）",
        module.name,
        module.imports.len(),
        module.items.len(),
        fns,
        others
    )
}
