//! 按 `import` 解析直接依赖模块（供跨模块类型检查使用）。
//!
//! 规则层（扩展名、单向依赖）由 CLI 的 `check_rules` 负责；这里只做文件读取与解析，
//! 读不到或解析失败时给出带 import 行号的诊断。

use std::fs;
use std::path::Path;

use linx_syntax::ast::Module;
use linx_syntax::parse;

use crate::check::TypeDiag;

/// 一个已解析的直接依赖模块；`name` 是调用方使用的模块限定名
/// （`import "x.lin" as m` 时为 `m`，否则为被导入文件的文件名主干）。
#[derive(Clone)]
pub struct DepModule {
    pub name: String,
    pub module: Module,
}

/// 解析模块头部的全部 `import`（相对当前文件所在目录）。
pub fn resolve_imports(file: &Path, module: &Module) -> (Vec<DepModule>, Vec<TypeDiag>) {
    let dir = file.parent().unwrap_or_else(|| Path::new("."));
    let mut deps = Vec::new();
    let mut diags = Vec::new();
    for imp in &module.imports {
        let lower = imp.path.to_ascii_lowercase();
        if !(lower.ends_with(".lin") || lower.ends_with(".linx")) || imp.path.contains('\\') {
            // 规则层会报 E-IMPORT-NO-EXT / E-IMPORT-PATH；这里不重复。
            continue;
        }
        let target = dir.join(&imp.path);
        let src = match fs::read_to_string(&target) {
            Ok(s) => s,
            Err(e) => {
                diags.push(TypeDiag {
                    code: "E-IMPORT-READ",
                    context: format!("import \"{}\"", imp.path),
                    line: imp.line,
                    message: format!(
                        "无法读取导入模块 `{}`（解析路径 {}）：{e}",
                        imp.path,
                        target.display()
                    ),
                });
                continue;
            }
        };
        let dep_module = match parse(&src) {
            Ok(m) => m,
            Err(d) => {
                diags.push(TypeDiag {
                    code: "E-IMPORT-PARSE",
                    context: format!("import \"{}\"", imp.path),
                    line: imp.line,
                    message: format!(
                        "导入模块 `{}` 解析失败（模块内第 {} 行）：{}",
                        imp.path, d.line, d.message
                    ),
                });
                continue;
            }
        };
        let name = imp
            .alias
            .clone()
            .or_else(|| {
                target
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| dep_module.name.clone());
        deps.push(DepModule {
            name,
            module: dep_module,
        });
    }
    (deps, diags)
}
