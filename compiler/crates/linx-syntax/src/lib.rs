pub mod ast;
pub mod lexer;
pub mod parser;
pub mod token;

pub use parser::{parse, parse_expr};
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
