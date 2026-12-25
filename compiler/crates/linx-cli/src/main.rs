use std::path::Path;
use std::process::ExitCode;

use linx_syntax::ast::{AttrArg, ItemKind, Module};
use linx_syntax::parse;

mod build;
mod config;
mod dap;
mod debug;
mod json;
mod lsp;
mod repl;
mod tui;
mod verify;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        print_help();
        return ExitCode::SUCCESS;
    }
    match args[0].as_str() {
        "version" | "--version" | "-V" => {
            println!("linx {VERSION} (syntax prototype)");
            ExitCode::SUCCESS
        }
        "parse" => cmd_parse(&args[1..]),
        "check" => cmd_check(&args[1..]),
        "run" => cmd_run(&args[1..]),
        "build" => build::cmd_build(&args[1..]),
        "debug" => debug::cmd_debug(&args[1..]),
        "repl" => repl::cmd_repl(&args[1..]),
        "lsp" => lsp::cmd_lsp(&args[1..]),
        "dap" => dap::cmd_dap(&args[1..]),
        "verify" => verify::cmd_verify(&args[1..]),
        other => {
            eprintln!("error: 未知子命令 `{other}`");
            print_help();
            ExitCode::from(2)
        }
    }
}

fn print_help() {
    println!(
        "linx {VERSION} — Linxira 工具链（语法原型 + base 解释器）

用法:
  linx parse [--dump] <文件.lin|.linx>...   解析并校验语法
  linx check [--format=text|json] <文件.lin|.linx>...
                                          语法 + 规则 + 类型检查（含跨模块签名）+ `.lin` 所有权/借用检查；json 输出无状态诊断数组
  linx build [--emit=c] [-o <out.c>] <文件.lin|.linx>
                                           最小 C 后端（标量/控制流/函数/println；不支持项报 E-BUILD-UNSUPPORTED）
  linx run [--gc=mark-sweep|generational|incremental|off] [--gc-stats] <文件.lin|.linx> [-- 脚本参数...]
                                           `.linx`：base 子集 + 托管堆 GC；`.lin`：checked 基本子集 + 无 GC（固定 off）
  linx repl [--gc=mark-sweep|generational|incremental|off] [--gc-stats] [--script <file>]
                                           交互式求值（持久绑定；`:` 命令见 `:help`）
  linx debug [--script <file>] [--break <file:line>]... [--break-fn <name>]
             [--stop-on-entry] [--trace-events] [--gc=<strategy>]
             [--keep-going] [--allow-call] <文件.lin|.linx>
                                           CLI 调试器（断点/单步/print/locals/bt/list，支持脚本与 NDJSON 事件）
  linx lsp [--stdio]                        独立 LSP 服务器（stdio JSON-RPC：诊断/pull 诊断/符号/引用/跳转/hover/补全/语义高亮；不依赖扩展）
  linx dap [--gc=...] [<文件.lin|.linx>]     最小 Debug Adapter Protocol 适配器（stdio；断点/调用栈/变量/求值/单步）
  linx verify [--format=text|json] <文件.lin|.linx>
                                           proved 数学验证与内核档验收（LIA 义务 + 信任账本）
  linx version                              版本

说明:
  --dump        打印 AST（调试用）
  --gc=...      选择 GC 策略：mark-sweep（`.linx` 缺省，非移动）/ generational（分代对照，非移动）/ incremental（增量三色标记 + 暂停预算）/ off（关闭回收，对照用；`.lin` 固定 off）
  --gc-stats    运行结束后向 stderr 打印 GC 统计
  --stdio       与编辑器经标准输入输出通信（缺省即 stdio）
  退出码：0 成功；1 有诊断/运行错误；2 用法错误"
    );
}

fn cmd_run(args: &[String]) -> ExitCode {
    let mut gc = "mark-sweep".to_string();
    let mut gc_explicit = false;
    let mut gc_stats = false;
    let mut files: Vec<String> = Vec::new();
    let mut script_args: Vec<String> = Vec::new();
    let mut after_dd = false;
    for a in args {
        if after_dd {
            script_args.push(a.clone());
            continue;
        }
        if a == "--" {
            after_dd = true;
            continue;
        }
        if let Some(val) = a.strip_prefix("--gc=") {
            gc = val.to_string();
            gc_explicit = true;
        } else if a == "--gc-stats" {
            gc_stats = true;
        } else if a.starts_with("--") {
            eprintln!("error: 未知参数 `{a}`\n\n用法: linx run [--gc=mark-sweep|generational|incremental|off] [--gc-stats] <文件.lin|.linx>");
            return ExitCode::from(2);
        } else {
            files.push(a.clone());
        }
    }
    if files.is_empty() {
        eprintln!(
            "error: 缺少文件路径\n\n用法: linx run [--gc=mark-sweep|generational|incremental|off] [--gc-stats] <文件.lin|.linx>"
        );
        return ExitCode::from(2);
    }
    let mut failed = false;
    for file in &files {
        let is_lin = file.ends_with(".lin");
        let is_linx = file.ends_with(".linx");
        if !is_lin && !is_linx {
            eprintln!("error[E-RUN-TIER] {file}: 原型只支持运行 .lin / .linx 文件");
            failed = true;
            continue;
        }
        let policy = if is_lin {
            if gc_explicit && gc != "off" {
                eprintln!(
                    "error[E-RUN-GC-POLICY] {file}: `.lin` 是无 GC 档，不能使用 --gc={gc}（只允许缺省或 --gc=off）"
                );
                failed = true;
                continue;
            }
            "off".to_string()
        } else if gc_explicit {
            gc.clone()
        } else {
            config::gc_default(file).unwrap_or_else(|| gc.clone())
        };
        let ok = match run_check(file) {
            Ok(diags) => {
                print_diags(file, &diags);
                diags.is_empty()
            }
            Err(()) => false,
        };
        if !ok {
            failed = true;
            continue;
        }
        match linx_eval::Interp::run_file_with_args(Path::new(file), &policy, &script_args) {
            Ok(outcome) => {
                print!("{}", outcome.stdout);
                eprint!("{}", outcome.stderr);
                if gc_stats {
                    let g = &outcome.gc;
                    eprintln!(
                        "[gc] policy={} collections={} minor={} major={} promoted={} collected={} live={} bytes={} allocs={} slices={} max_pause_us={}",
                        g.policy,
                        g.collections,
                        g.minor_collections,
                        g.major_collections,
                        g.promoted,
                        g.collected,
                        g.live_objects,
                        g.bytes_live,
                        g.total_allocs,
                        g.gc_slices,
                        g.max_pause_us
                    );
                }
            }
            Err(e) => {
                eprintln!("error[E-RUNTIME] {file}: {e}");
                failed = true;
            }
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn want_dump(args: &[String]) -> (bool, Vec<String>) {
    let mut dump = false;
    let mut files = Vec::new();
    for a in args {
        if a == "--dump" {
            dump = true;
        } else {
            files.push(a.clone());
        }
    }
    (dump, files)
}

fn cmd_parse(args: &[String]) -> ExitCode {
    let (dump, files) = want_dump(args);
    if files.is_empty() {
        eprintln!("error: 缺少文件路径\n\n用法: linx parse [--dump] <文件.lin|.linx>...");
        return ExitCode::from(2);
    }
    let mut failed = false;
    for file in &files {
        match run_parse(file, dump) {
            Ok(()) => {}
            Err(()) => failed = true,
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn run_parse(file: &str, dump: bool) -> Result<(), ()> {
    let src = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: 无法读取 {file}: {e}");
            return Err(());
        }
    };
    match parse(&src) {
        Ok(m) => {
            println!("ok {} — {}", file, linx_syntax::summarize(&m));
            if dump {
                println!("{m:#?}");
            }
            Ok(())
        }
        Err(d) => {
            eprintln!("error[E-SYNTAX] {file}:{d}");
            Err(())
        }
    }
}

fn cmd_check(args: &[String]) -> ExitCode {
    let mut format = "text";
    let mut files: Vec<String> = Vec::new();
    for a in args {
        if let Some(v) = a.strip_prefix("--format=") {
            match v {
                "json" | "text" => format = v,
                other => {
                    eprintln!("error: 未知输出格式 `{other}`（只允许 text / json）\n\n用法: linx check [--format=json] <文件.lin|.linx>...");
                    return ExitCode::from(2);
                }
            }
        } else if a.starts_with("--") {
            eprintln!("error: 未知参数 `{a}`\n\n用法: linx check [--format=json] <文件.lin|.linx>...");
            return ExitCode::from(2);
        } else {
            files.push(a.clone());
        }
    }
    if files.is_empty() {
        eprintln!("error: 缺少文件路径\n\n用法: linx check [--format=json] <文件.lin|.linx>...");
        return ExitCode::from(2);
    }
    if format == "json" {
        return cmd_check_json(&files);
    }
    let mut failed = false;
    for file in &files {
        let ok = match run_check(file) {
            Ok(diags) => {
                print_diags(file, &diags);
                if diags.is_empty() {
                    println!("ok {file}");
                    true
                } else {
                    false
                }
            }
            Err(()) => false,
        };
        if !ok {
            failed = true;
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn cmd_check_json(files: &[String]) -> ExitCode {
    let mut items: Vec<json::Json> = Vec::new();
    let mut failed = false;
    for file in files {
        let src = match std::fs::read_to_string(file) {
            Ok(s) => s,
            Err(e) => {
                failed = true;
                items.push(json_diag(
                    file,
                    0,
                    0,
                    "E-READ",
                    &format!("无法读取 {file}: {e}"),
                ));
                continue;
            }
        };
        let diags = analyze_source(file, &src);
        if !diags.is_empty() {
            failed = true;
        }
        for d in &diags {
            items.push(json_diag(file, d.line, d.col, d.code, &d.message));
        }
    }
    println!("{}", json::Json::Arr(items).to_string());
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn json_diag(file: &str, line: u32, col: u32, code: &str, message: &str) -> json::Json {
    json::Json::obj(vec![
        ("file", json::Json::Str(file.to_string())),
        ("line", json::Json::Int(line as i64)),
        ("col", json::Json::Int(col as i64)),
        ("severity", json::Json::Str("error".to_string())),
        ("code", json::Json::Str(code.to_string())),
        ("message", json::Json::Str(message.to_string())),
    ])
}

fn run_check(file: &str) -> Result<Vec<Diag>, ()> {
    let src = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: 无法读取 {file}: {e}");
            return Err(());
        }
    };
    Ok(analyze_source(file, &src))
}

/// 对一份源码跑完整前端：语法 → 文件头/导入规则 → 类型检查。
///
/// CLI（`linx check` / `linx run`）与 LSP（`linx lsp`）共用这一入口，保证诊断不漂移。
pub(crate) fn analyze_source(file: &str, src: &str) -> Vec<Diag> {
    let module = match parse(src) {
        Ok(m) => m,
        Err(d) => {
            return vec![Diag {
                code: "E-SYNTAX",
                line: d.line,
                col: d.col,
                message: d.message,
            }];
        }
    };
    let mut diags = check_rules(file, &module);
    let (deps, dep_diags) = linx_types::resolve_imports(Path::new(file), &module);
    for td in dep_diags {
        let message = if td.context.is_empty() {
            td.message
        } else {
            format!("{}: {}", td.context, td.message)
        };
        diags.push(Diag {
            code: td.code,
            line: td.line,
            col: 0,
            message,
        });
    }
    for td in linx_types::check_module_with_deps(&module, &deps) {
        let message = if td.context.is_empty() {
            td.message
        } else {
            format!("{}: {}", td.context, td.message)
        };
        diags.push(Diag {
            code: td.code,
            line: td.line,
            col: 0,
            message,
        });
    }
    // `.lin`（默认 checked）与显式非 base 层级启用最小所有权/借用检查。
    if module_info(file, &module).tier != "base" {
        for td in linx_types::check_borrow(&module) {
            let message = if td.context.is_empty() {
                td.message
            } else {
                format!("{}: {}", td.context, td.message)
            };
            diags.push(Diag {
                code: td.code,
                line: td.line,
                col: 0,
                message,
            });
        }
    }
    diags
}

fn print_diags(file: &str, diags: &[Diag]) {
    for d in diags {
        if d.line > 0 {
            eprintln!(
                "error[{code}] {file}:{line}: {msg}",
                code = d.code,
                line = d.line,
                msg = d.message
            );
        } else {
            eprintln!(
                "error[{code}] {file}: {msg}",
                code = d.code,
                msg = d.message
            );
        }
    }
}

#[derive(Clone)]
pub(crate) struct Diag {
    pub(crate) code: &'static str,
    /// 1 起算；0 表示没有具体行（模块级诊断）。
    pub(crate) line: u32,
    /// 1 起算；0 表示未知列。
    pub(crate) col: u32,
    pub(crate) message: String,
}

fn diag(code: &'static str, message: impl Into<String>) -> Diag {
    Diag {
        code,
        line: 0,
        col: 0,
        message: message.into(),
    }
}

fn diag_at(code: &'static str, line: u32, message: impl Into<String>) -> Diag {
    Diag {
        code,
        line,
        col: 0,
        message: message.into(),
    }
}

/// 模块的生效层级 / 纪律 / `@safe` 及其来源（供 LSP hover 与后续 inlay hints 复用）。
#[derive(Clone)]
pub(crate) struct ModuleInfo {
    pub(crate) is_linx: bool,
    pub(crate) tier: String,
    pub(crate) tier_source: String,
    pub(crate) discipline: String,
    pub(crate) discipline_source: String,
    pub(crate) safe: bool,
}

pub(crate) fn module_info(file: &str, module: &Module) -> ModuleInfo {
    let path = Path::new(file);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let is_linx = ext == "linx";

    let mut explicit_tier: Option<String> = None;
    let mut explicit_discipline: Option<String> = None;
    let mut safe = false;
    for attr in &module.attrs {
        match attr.name.as_str() {
            "tier" => {
                for arg in &attr.args {
                    match arg {
                        AttrArg::Name(n) if matches!(n.as_str(), "base" | "checked" | "proved") => {
                            explicit_tier = Some(n.clone());
                        }
                        AttrArg::KeyVal(k, v) if k == "discipline" => {
                            explicit_discipline = Some(v.clone());
                        }
                        _ => {}
                    }
                }
            }
            "safe" => safe = true,
            _ => {}
        }
    }

    let (tier, tier_source) = match explicit_tier {
        Some(t) => (t.clone(), format!("显式 `@tier({t})`")),
        None if is_linx => ("base".to_string(), "默认，来自 `.linx` 扩展名".to_string()),
        None => ("checked".to_string(), "默认，来自 `.lin` 扩展名".to_string()),
    };
    let (discipline, discipline_source) = if is_linx {
        (
            "trace".to_string(),
            "由 `.linx` 扩展名决定（GC）".to_string(),
        )
    } else if let Some(d) = explicit_discipline {
        (d.clone(), format!("显式 `discipline = {d}`"))
    } else {
        ("owned".to_string(), "默认（无 GC 手动管理）".to_string())
    };

    ModuleInfo {
        is_linx,
        tier,
        tier_source,
        discipline,
        discipline_source,
        safe,
    }
}

/// RFC 0002 / 0003 中所有"只看文件头与 import 行就能判定"的规则。
fn check_rules(file: &str, module: &Module) -> Vec<Diag> {
    let path = Path::new(file);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let mut out = Vec::new();

    let is_linx = match ext {
        "lin" => false,
        "linx" => true,
        _ => {
            out.push(diag(
                "E-EXT-UNKNOWN",
                format!("扩展名必须是 .lin 或 .linx，实际为 `.{ext}`"),
            ));
            return out;
        }
    };

    if module.name != stem {
        out.push(diag(
            "E-MODULE-NAME",
            format!("模块名 `{}` 必须等于文件名主干 `{stem}`", module.name),
        ));
    }

    let mut tier: Option<String> = None;
    for attr in &module.attrs {
        match attr.name.as_str() {
            "tier" => {
                let mut tier_name = None;
                for arg in &attr.args {
                    match arg {
                        AttrArg::Name(n) if matches!(n.as_str(), "base" | "checked" | "proved") => {
                            tier_name = Some(n.clone());
                        }
                        AttrArg::KeyVal(k, v) if k == "discipline" => {
                            if is_linx {
                                out.push(diag(
                                    "E-DISC-SET-BY-EXT",
                                    "`.linx` 的纪律固定为 trace（GC），不得写 `discipline`",
                                ));
                            } else if !matches!(v.as_str(), "owned" | "region") {
                                out.push(diag(
                                    "E-DISCIPLINE-UNKNOWN",
                                    format!("未知 discipline `{v}`（只允许 owned / region）"),
                                ));
                            }
                        }
                        AttrArg::KeyVal(k, _) if k == "tier" => {}
                        other => {
                            if tier_name.is_none() {
                                if let AttrArg::Name(n) = other {
                                    out.push(diag(
                                        "E-TIER-UNKNOWN",
                                        format!(
                                            "未知 tier `{n}`（只允许 base / checked / proved）"
                                        ),
                                    ));
                                }
                            }
                        }
                    }
                }
                tier = Some(tier_name.unwrap_or_else(|| "checked".to_string()));
            }
            "safe" => {
                if is_linx {
                    out.push(diag(
                        "E-SAFE-ONLY-LIN",
                        "`@safe` 只允许出现在 .lin 模块（.linx 档带 GC，不能做可传递 safe 认证）",
                    ));
                }
            }
            "inline" | "repr" | "export_c" | "admit" => {
                out.push(diag(
                    "E-ATTR-PLACE",
                    format!("`@{}` 是条目属性，不能写在模块头", attr.name),
                ));
            }
            other => {
                out.push(diag(
                    "E-ATTR-UNKNOWN",
                    format!("模块头不支持属性 `@{other}`（只允许 @tier / @safe）"),
                ));
            }
        }
    }

    let effective_tier = match (&tier, is_linx) {
        (Some(t), _) => t.clone(),
        (None, true) => "base".to_string(),
        (None, false) => "checked".to_string(),
    };

    if !is_linx && effective_tier == "base" {
        out.push(diag(
            "E-TIER-BASE-NOGC",
            ".lin（无 GC 档）不能使用 @tier(base)：默认 checked，可写 proved；需要 base 请改用 .linx",
        ));
    }

    for imp in &module.imports {
        let lower = imp.path.to_ascii_lowercase();
        if !(lower.ends_with(".lin") || lower.ends_with(".linx")) {
            out.push(diag_at(
                "E-IMPORT-NO-EXT",
                imp.line,
                format!("import \"{}\" 必须带 .lin 或 .linx 扩展名", imp.path),
            ));
            continue;
        }
        if !is_linx && lower.ends_with(".linx") {
            out.push(diag_at(
                "E-UPWARD-IMPORT",
                imp.line,
                format!(
                    ".lin 模块不得导入 .linx（\"{}\"）；处理：把逻辑上移到 .linx 档，或把被调模块下沉为 .lin",
                    imp.path
                ),
            ));
        }
        if imp.path.contains('\\') {
            out.push(diag_at(
                "E-IMPORT-PATH",
                imp.line,
                format!("import \"{}\" 必须使用 `/` 分隔路径", imp.path),
            ));
        }
    }

    // 结构提醒：let mut 不是语法的一部分（编译器会报语法错），这里不需要额外规则。
    let _ = module
        .items
        .iter()
        .any(|i| matches!(i.kind, ItemKind::Fn(_)));
    out
}
