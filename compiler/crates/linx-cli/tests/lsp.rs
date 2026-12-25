//! `linx lsp` 协议级集成测试：真实启动子进程，经 stdio 发 JSON-RPC。

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Lsp {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Lsp {
    fn start() -> Lsp {
        let mut child = Command::new(env!("CARGO_BIN_EXE_linx"))
            .arg("lsp")
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("启动 linx lsp 失败");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Lsp {
            child,
            stdin,
            stdout,
        }
    }

    fn send(&mut self, body: &str) {
        write!(
            self.stdin,
            "Content-Length: {}\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        self.stdin.flush().unwrap();
    }

    fn recv(&mut self) -> String {
        let mut len: Option<usize> = None;
        loop {
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line).unwrap();
            assert!(n > 0, "LSP 服务器提前关闭了 stdout");
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.eq_ignore_ascii_case("Content-Length") {
                    len = Some(v.trim().parse().unwrap());
                }
            }
        }
        let len = len.expect("响应缺少 Content-Length");
        let mut buf = vec![0u8; len];
        self.stdout.read_exact(&mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }

    fn request(&mut self, id: i64, method: &str, params: &str) -> String {
        self.send(&format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#
        ));
        self.recv()
    }

    fn notify(&mut self, method: &str, params: &str) {
        self.send(&format!(
            r#"{{"jsonrpc":"2.0","method":"{method}","params":{params}}}"#
        ));
    }
}

fn examples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("examples")
}

fn path_to_uri(path: &PathBuf) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

#[test]
fn lsp_initialize_diagnostics_hover_definition() {
    let mut lsp = Lsp::start();

    // 1) initialize
    let init = lsp.request(
        1,
        "initialize",
        r#"{"processId":null,"rootUri":null,"capabilities":{}}"#,
    );
    assert!(init.contains(r#""id":1"#), "initialize 响应：{init}");
    assert!(init.contains(r#""hoverProvider":true"#), "{init}");
    assert!(init.contains(r#""definitionProvider":true"#), "{init}");
    assert!(init.contains(r#""name":"linx-lsp""#), "{init}");
    lsp.notify("initialized", "{}");

    // 2) 打开真实示例 app.linx（.linx → 可 import .lin/.linx）
    let app_path = examples_dir().join("mixed").join("app.linx");
    let app_text = std::fs::read_to_string(&app_path).unwrap();
    let app_uri = path_to_uri(&app_path);
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{app_uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(&app_text)
        ),
    );
    let diag_msg = lsp.recv();
    assert!(
        diag_msg.contains("textDocument/publishDiagnostics"),
        "期望诊断通知：{diag_msg}"
    );
    assert!(
        diag_msg.contains(r#""diagnostics":[]"#),
        "app.linx 不应有诊断：{diag_msg}"
    );

    // 3) hover 模块头：显示生效层级及来源
    let hover_header = lsp.request(
        2,
        "textDocument/hover",
        &format!(r#"{{"textDocument":{{"uri":"{app_uri}"}},"position":{{"line":2,"character":1}}}}"#),
    );
    assert!(hover_header.contains("base"), "模块 hover 应显示 base：{hover_header}");
    assert!(
        hover_header.contains("默认，来自 `.linx` 扩展名"),
        "模块 hover 应显示层级来源：{hover_header}"
    );
    assert!(hover_header.contains("trace"), "模块 hover 应显示纪律：{hover_header}");

    // 4) hover 跨模块函数调用 `report::describe`
    let call_line = app_text
        .lines()
        .position(|l| l.contains("report::describe(n, d)"))
        .expect("app.linx 应包含 report::describe 调用");
    let describe_col = app_text
        .lines()
        .nth(call_line)
        .unwrap()
        .find("describe")
        .unwrap();
    let hover_fn = lsp.request(
        3,
        "textDocument/hover",
        &format!(
            r#"{{"textDocument":{{"uri":"{app_uri}"}},"position":{{"line":{call_line},"character":{describe_col}}}}}"#
        ),
    );
    assert!(
        hover_fn.contains("fn describe(num: i64, den: i64) -> string"),
        "函数 hover 应显示签名：{hover_fn}"
    );
    assert!(
        hover_fn.contains("base") && hover_fn.contains(".linx"),
        "函数 hover 应显示定义模块的生效层级：{hover_fn}"
    );

    // 5) definition：跳转到 report.linx 中的 pub fn describe
    let def = lsp.request(
        4,
        "textDocument/definition",
        &format!(
            r#"{{"textDocument":{{"uri":"{app_uri}"}},"position":{{"line":{call_line},"character":{describe_col}}}}}"#
        ),
    );
    assert!(def.contains("report.linx"), "definition 应指向 report.linx：{def}");
    assert!(def.contains(r#""line":6"#), "describe 声明应在第 7 行（0 基为 6）：{def}");

    // 6) 打开一份有规则错误 + 类型错误的未保存缓冲区（.linx 写 @safe）
    let probe_uri = "file:///F:/CODE/lan/examples/_lsp_probe.linx";
    let bad = "module _lsp_probe @safe\n\nfn main() {\n    let x: i64 = \"oops\"\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{probe_uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(bad)
        ),
    );
    let bad_diag = lsp.recv();
    assert!(bad_diag.contains("E-SAFE-ONLY-LIN"), "应报告 E-SAFE-ONLY-LIN：{bad_diag}");
    assert!(
        bad_diag.contains("E-TYPE-MISMATCH"),
        "应报告 E-TYPE-MISMATCH：{bad_diag}"
    );

    // 7) didChange 修复后诊断清空
    let good = "module _lsp_probe\n\nfn main() {\n    let x: i64 = 1\n}\n";
    lsp.notify(
        "textDocument/didChange",
        &format!(
            r#"{{"textDocument":{{"uri":"{probe_uri}","version":2}},"contentChanges":[{{"text":"{}"}}]}}"#,
            json_escape(good)
        ),
    );
    let cleared = lsp.recv();
    assert!(
        cleared.contains(r#""diagnostics":[]"#),
        "修复后诊断应清空：{cleared}"
    );

    // 8) 语法错误带行/列定位
    let broken = "module _lsp_probe\n\nfn main( {\n}\n";
    lsp.notify(
        "textDocument/didChange",
        &format!(
            r#"{{"textDocument":{{"uri":"{probe_uri}","version":3}},"contentChanges":[{{"text":"{}"}}]}}"#,
            json_escape(broken)
        ),
    );
    let syntax_diag = lsp.recv();
    assert!(syntax_diag.contains("E-SYNTAX"), "应报告 E-SYNTAX：{syntax_diag}");
    assert!(
        syntax_diag.contains(r#""line":2"#),
        "语法错误应定位到第 3 行（0 基为 2）：{syntax_diag}"
    );

    // 9) didClose 清空诊断
    lsp.notify(
        "textDocument/didClose",
        &format!(r#"{{"textDocument":{{"uri":"{probe_uri}"}}}}"#),
    );
    let closed = lsp.recv();
    assert!(closed.contains(r#""diagnostics":[]"#), "{closed}");

    // 10) shutdown + exit
    let shutdown = lsp.request(5, "shutdown", "null");
    assert!(shutdown.contains(r#""result":null"#), "{shutdown}");
    lsp.notify("exit", "null");
    let status = lsp.child.wait().unwrap();
    assert!(status.success(), "exit 后应正常退出：{status:?}");
}

#[test]
fn lsp_hover_reports_explicit_tier_and_unknown_method_error() {
    let mut lsp = Lsp::start();
    let _ = lsp.request(1, "initialize", r#"{"capabilities":{}}"#);
    lsp.notify("initialized", "{}");

    // 显式 @tier(proved) 的 .lin 模块
    let uri = "file:///F:/CODE/lan/examples/_lsp_tier.lin";
    let text = "module _lsp_tier @tier(proved)\n\npub fn id(x: i64) -> i64 {\n    return x\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{uri}","languageId":"lin","version":1,"text":"{}"}}}}"#,
            json_escape(text)
        ),
    );
    let diag = lsp.recv();
    assert!(diag.contains(r#""diagnostics":[]"#), "{diag}");

    let hover = lsp.request(
        2,
        "textDocument/hover",
        &format!(r#"{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":0,"character":8}}}}"#),
    );
    assert!(hover.contains("proved"), "{hover}");
    assert!(hover.contains("显式 `@tier(proved)`"), "{hover}");
    assert!(hover.contains("owned"), "{hover}");

    // 未实现的方法返回 JSON-RPC 错误
    let err = lsp.request(3, "textDocument/rename", "{}");
    assert!(err.contains(r#""code":-32601"#), "{err}");

    let _ = lsp.request(4, "shutdown", "null");
    lsp.notify("exit", "null");
    let _ = lsp.child.wait();
}

fn count_occ(hay: &str, needle: &str) -> usize {
    hay.match_indices(needle).count()
}

#[test]
fn lsp_pull_diagnostics_symbols_references_and_workspace_symbols() {
    let mut lsp = Lsp::start();
    let examples_uri = path_to_uri(&examples_dir());
    let init = lsp.request(
        1,
        "initialize",
        &format!(
            r#"{{"processId":null,"rootUri":"{examples_uri}","workspaceFolders":[{{"uri":"{examples_uri}","name":"examples"}}],"capabilities":{{}}}}"#
        ),
    );
    for cap in [
        r#""diagnosticProvider":{"interFileDependencies":false,"workspaceDiagnostics":false}"#,
        r#""referencesProvider":true"#,
        r#""documentSymbolProvider":true"#,
        r#""workspaceSymbolProvider":true"#,
        r#""positionEncoding":"utf-16""#,
    ] {
        assert!(init.contains(cap), "initialize 能力缺少 {cap}：{init}");
    }
    lsp.notify("initialized", "{}");

    // pull 诊断：打开缓冲区后 textDocument/diagnostic 返回 full 结果
    let probe_uri = "file:///F:/CODE/lan/examples/_lsp_pull.linx";
    let bad = "module _lsp_pull\n\nfn main() {\n    let x: i64 = \"oops\"\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{probe_uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(bad)
        ),
    );
    let _push = lsp.recv();
    let pull = lsp.request(
        2,
        "textDocument/diagnostic",
        &format!(r#"{{"textDocument":{{"uri":"{probe_uri}"}}}}"#),
    );
    assert!(pull.contains(r#""kind":"full""#), "pull 诊断应返回 full：{pull}");
    assert!(pull.contains("E-TYPE-MISMATCH"), "pull 诊断应含错误码：{pull}");
    assert!(pull.contains(r#""resultId":"#), "pull 诊断应带 resultId：{pull}");

    // documentSymbol：类型/字段/变体/trait 成员/impl 方法/顶层函数
    let sym_uri = "file:///F:/CODE/lan/examples/_lsp_sym.linx";
    let sym_src = "module _lsp_sym\n\n\
struct Point { x: i64, y: i64 }\n\
enum Color { Red, Rgb(u8, u8, u8) }\n\
trait Show { fn show(&self) -> string }\n\
impl Show for Point { fn show(&self) -> string { return \"p\" } }\n\
fn main() {}\n";
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{sym_uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(sym_src)
        ),
    );
    let _ = lsp.recv();
    let syms = lsp.request(
        3,
        "textDocument/documentSymbol",
        &format!(r#"{{"textDocument":{{"uri":"{sym_uri}"}}}}"#),
    );
    for needle in [
        r#""name":"Point""#,
        r#""kind":23"#,
        r#""name":"x""#,
        r#""name":"Color""#,
        r#""kind":10"#,
        r#""name":"Rgb""#,
        r#""kind":22"#,
        r#""name":"Show""#,
        r#""kind":11"#,
        r#""name":"show""#,
        r#""kind":6"#,
        r#""name":"impl Show for Point""#,
        r#""name":"main""#,
        r#""kind":12"#,
        r#""selectionRange""#,
    ] {
        assert!(syms.contains(needle), "documentSymbol 缺少 {needle}：{syms}");
    }

    // references：同名调用点（含/不含声明）
    let ref_uri = "file:///F:/CODE/lan/examples/_lsp_ref.linx";
    let ref_src = "module _lsp_ref\n\nfn helper(x: i64) -> i64 { return x }\n\nfn main() {\n    let a = helper(1)\n    let b = helper(2)\n    println(a + b)\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{ref_uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(ref_src)
        ),
    );
    let _ = lsp.recv();
    let helper_line = ref_src.lines().position(|l| l.contains("fn helper")).unwrap();
    let helper_col = ref_src.lines().nth(helper_line).unwrap().find("helper").unwrap();
    let refs_all = lsp.request(
        4,
        "textDocument/references",
        &format!(
            r#"{{"textDocument":{{"uri":"{ref_uri}"}},"position":{{"line":{helper_line},"character":{helper_col}}},"context":{{"includeDeclaration":true}}}}"#
        ),
    );
    assert_eq!(
        count_occ(&refs_all, r#""uri":"file:///F:/CODE/lan/examples/_lsp_ref.linx""#),
        3,
        "helper 应有 1 声明 + 2 调用：{refs_all}"
    );
    let refs_uses = lsp.request(
        5,
        "textDocument/references",
        &format!(
            r#"{{"textDocument":{{"uri":"{ref_uri}"}},"position":{{"line":{helper_line},"character":{helper_col}}},"context":{{"includeDeclaration":false}}}}"#
        ),
    );
    assert_eq!(
        count_occ(&refs_uses, "_lsp_ref.linx"),
        2,
        "includeDeclaration=false 应只返回 2 处调用：{refs_uses}"
    );

    // 跨模块 references：app.linx 中的 report::describe 应同时包含 report.linx 的声明
    let app_path = examples_dir().join("mixed").join("app.linx");
    let app_text = std::fs::read_to_string(&app_path).unwrap();
    let app_uri = path_to_uri(&app_path);
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{app_uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(&app_text)
        ),
    );
    let _ = lsp.recv();
    let call_line = app_text
        .lines()
        .position(|l| l.contains("report::describe(n, d)"))
        .unwrap();
    let call_col = app_text.lines().nth(call_line).unwrap().find("describe").unwrap();
    let cross_refs = lsp.request(
        6,
        "textDocument/references",
        &format!(
            r#"{{"textDocument":{{"uri":"{app_uri}"}},"position":{{"line":{call_line},"character":{call_col}}},"context":{{"includeDeclaration":true}}}}"#
        ),
    );
    assert!(
        cross_refs.contains("report.linx"),
        "跨模块 references 应包含 report.linx 的声明：{cross_refs}"
    );
    assert_eq!(
        count_occ(&cross_refs, "file://"),
        2,
        "应包含 app.linx 的调用 + report.linx 声明：{cross_refs}"
    );

    // workspace/symbol：按名称搜索工作区
    let ws = lsp.request(7, "workspace/symbol", r#"{"query":"describe"}"#);
    assert!(ws.contains(r#""name":"describe""#), "workspace/symbol 应找到 describe：{ws}");
    assert!(
        ws.contains("report.linx"),
        "workspace/symbol 位置应指向 report.linx：{ws}"
    );

    // 协议规范化：缺参数返回 -32602；shutdown 后的请求返回 -32600
    let bad_params = lsp.request(8, "textDocument/hover", "{}");
    assert!(
        bad_params.contains(r#""code":-32602"#),
        "缺少参数应返回 -32602：{bad_params}"
    );
    let bad_sym = lsp.request(9, "textDocument/documentSymbol", r#"{"textDocument":{}}"#);
    assert!(bad_sym.contains(r#""code":-32602"#), "{bad_sym}");
    // $/cancelRequest 通知静默忽略，不产生响应；后续请求正常
    lsp.notify("$/cancelRequest", r#"{"id":999}"#);
    let still_alive = lsp.request(
        10,
        "workspace/symbol",
        r#"{"query":"__no_such_symbol__"}"#,
    );
    assert!(still_alive.contains(r#""result":[]"#), "{still_alive}");

    let shutdown = lsp.request(11, "shutdown", "null");
    assert!(shutdown.contains(r#""result":null"#), "{shutdown}");
    let after = lsp.request(12, "workspace/symbol", r#"{"query":"x"}"#);
    assert!(
        after.contains(r#""code":-32600"#),
        "shutdown 后请求应返回 -32600：{after}"
    );
    lsp.notify("exit", "null");
    let status = lsp.child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "shutdown 后 exit 应返回 0：{status:?}");
}

#[test]
fn lsp_exit_without_shutdown_returns_error_code() {
    let mut lsp = Lsp::start();
    let _ = lsp.request(1, "initialize", r#"{"capabilities":{}}"#);
    lsp.notify("initialized", "{}");
    lsp.notify("exit", "null");
    let status = lsp.child.wait().unwrap();
    assert_eq!(status.code(), Some(1), "未 shutdown 直接 exit 应返回 1：{status:?}");
}

#[test]
fn lsp_incremental_completion_inlay_semantic_and_quickfix() {
    let mut lsp = Lsp::start();
    let init = lsp.request(1, "initialize", r#"{"capabilities":{}}"#);
    for cap in [
        r#""textDocumentSync":2"#,
        r#""completionProvider""#,
        r#""inlayHintProvider":true"#,
        r#""semanticTokensProvider""#,
        r#""codeActionProvider":true"#,
    ] {
        assert!(init.contains(cap), "initialize 缺少 {cap}：{init}");
    }
    lsp.notify("initialized", "{}");

    // 1) 增量 didChange：把 `let` 改成 `var` 后 E-ASSIGN-IMMUTABLE 消失
    let uri = "file:///F:/CODE/lan/examples/_lsp_inc.linx";
    let src = "module _lsp_inc\n\nfn main() {\n    let x = 1\n    x = 2\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(src)
        ),
    );
    let push1 = lsp.recv();
    assert!(
        push1.contains("E-ASSIGN-IMMUTABLE"),
        "打开时应发布不可变赋值诊断：{push1}"
    );
    lsp.notify(
        "textDocument/didChange",
        &format!(
            r#"{{"textDocument":{{"uri":"{uri}","version":2}},"contentChanges":[{{"range":{{"start":{{"line":3,"character":4}},"end":{{"line":3,"character":7}}}},"text":"var"}}]}}"#
        ),
    );
    let push2 = lsp.recv();
    assert!(
        !push2.contains("E-ASSIGN-IMMUTABLE"),
        "增量编辑把 let 改为 var 后不应再报不可变赋值：{push2}"
    );
    let pull = lsp.request(
        2,
        "textDocument/diagnostic",
        &format!(r#"{{"textDocument":{{"uri":"{uri}"}}}}"#),
    );
    assert!(
        !pull.contains("E-ASSIGN-IMMUTABLE"),
        "pull 诊断应看到增量编辑后的文本：{pull}"
    );

    // 2) codeAction：为 E-ASSIGN-IMMUTABLE 提供 let → var quick fix
    let fix_uri = "file:///F:/CODE/lan/examples/_lsp_fix.linx";
    let fix_src = "module _lsp_fix\n\nfn main() {\n    let x = 1\n    x = 2\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{fix_uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(fix_src)
        ),
    );
    let _ = lsp.recv();
    let actions = lsp.request(
        3,
        "textDocument/codeAction",
        &format!(
            r#"{{"textDocument":{{"uri":"{fix_uri}"}},"range":{{"start":{{"line":0,"character":0}},"end":{{"line":0,"character":0}}}},"context":{{"diagnostics":[]}}}}"#
        ),
    );
    assert!(
        actions.contains("\"newText\":\"var\"") && actions.contains("quickfix"),
        "应给出 let→var quick fix：{actions}"
    );

    // 3) completion：关键字/函数/模块符号 + 成员方法
    let comp_uri = "file:///F:/CODE/lan/examples/_lsp_comp.linx";
    let comp_src = "module _lsp_comp\n\nfn helper(x: i64) -> i64 { return x }\n\nfn main() {\n    let s = \"hi\"\n    let n = helper(1)\n    println(n)\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{comp_uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(comp_src)
        ),
    );
    let _ = lsp.recv();
    let comp = lsp.request(
        4,
        "textDocument/completion",
        &format!(
            r#"{{"textDocument":{{"uri":"{comp_uri}"}},"position":{{"line":6,"character":8}}}}"#
        ),
    );
    assert!(comp.contains(r#""label":"println""#), "补全应含 println：{comp}");
    assert!(comp.contains(r#""label":"helper""#), "补全应含模块函数 helper：{comp}");
    // 成员补全：`s.le` 应提示方法 `len`
    let mem_uri = "file:///F:/CODE/lan/examples/_lsp_mem.linx";
    let mem_src = "module _lsp_mem\nfn main() {\n    let s = \"hi\"\n    s.le\n}\n";
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{mem_uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(mem_src)
        ),
    );
    let _ = lsp.recv();
    let member = lsp.request(
        5,
        "textDocument/completion",
        &format!(
            r#"{{"textDocument":{{"uri":"{mem_uri}"}},"position":{{"line":3,"character":8}}}}"#
        ),
    );
    assert!(
        member.contains(r#""label":"len""#) && member.contains("method"),
        "成员补全应含 len 方法：{member}"
    );

    // 4) inlayHint：未标注绑定显示推断类型
    let hint = lsp.request(
        6,
        "textDocument/inlayHint",
        &format!(r#"{{"textDocument":{{"uri":"{comp_uri}"}}}}"#),
    );
    assert!(hint.contains(": string"), "inlayHint 应显示 string：{hint}");
    assert!(hint.contains(": i64"), "inlayHint 应显示 i64：{hint}");

    // 5) semanticTokens/full：返回非空 delta 数组
    let sem = lsp.request(
        7,
        "textDocument/semanticTokens/full",
        &format!(r#"{{"textDocument":{{"uri":"{comp_uri}"}}}}"#),
    );
    assert!(sem.contains(r#""data":["#), "语义高亮响应缺少 data：{sem}");
    assert!(
        sem.len() > 80 && sem.matches(',').count() >= 10,
        "语义高亮数据应非空：{sem}"
    );

    let _ = lsp.request(8, "shutdown", "null");
    lsp.notify("exit", "null");
    let _ = lsp.child.wait();
}

#[test]
fn lsp_query_cache_hits_and_invalidates_on_dependency_change() {
    let dir = std::env::temp_dir().join(format!("linx_lsp_cache_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dep_path = dir.join("dep.linx");
    let main_path = dir.join("main.linx");
    std::fs::write(
        &dep_path,
        "module dep\n\npub fn f(x: i64) -> i64 {\n    return x + 1\n}\n",
    )
    .unwrap();
    let main_src = "module main\n\nimport \"dep.linx\"\n\nfn main() {\n    let n: i64 = dep::f(1)\n    println(\"{n}\")\n}\n";
    std::fs::write(&main_path, main_src).unwrap();
    let dep_uri = format!("file:///{}", dep_path.to_string_lossy().replace('\\', "/"));
    let main_uri = format!("file:///{}", main_path.to_string_lossy().replace('\\', "/"));

    let mut lsp = Lsp::start();
    let _ = lsp.request(1, "initialize", r#"{"capabilities":{},"rootUri":null}"#);
    lsp.notify("initialized", "{}");
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{dep_uri}","languageId":"lin","version":1,"text":"{}"}}}}"#,
            json_escape("module dep\n\npub fn f(x: i64) -> i64 {\n    return x + 1\n}\n")
        ),
    );
    let _ = lsp.recv();
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{main_uri}","languageId":"lin","version":1,"text":"{}"}}}}"#,
            json_escape(main_src)
        ),
    );
    let _ = lsp.recv();

    let pull1 = lsp.request(
        2,
        "textDocument/diagnostic",
        &format!(r#"{{"textDocument":{{"uri":"{main_uri}"}}}}"#),
    );
    assert!(
        !pull1.contains("E-TYPE-MISMATCH") && !pull1.contains("E-MODULE-NAME"),
        "{pull1}"
    );
    let pull2 = lsp.request(
        3,
        "textDocument/diagnostic",
        &format!(r#"{{"textDocument":{{"uri":"{main_uri}"}}}}"#),
    );
    assert!(!pull2.contains("E-TYPE-MISMATCH"), "{pull2}");
    let stats = lsp.request(4, "linx/stats", "{}");
    assert!(
        stats.contains(r#""cacheHits":1"#) || stats.contains(r#""cacheHits":2"#),
        "第二次 pull 应命中查询缓存：{stats}"
    );

    // 编辑依赖模块：返回类型改为 string，main 的 `let n: i64 = dep::f(1)` 应产生不匹配。
    let dep_bad = "module dep\n\npub fn f(x: i64) -> string {\n    return \"x\"\n}\n";
    // 依赖被编辑并保存：resolve_imports 从磁盘读取依赖模块，因此同步写盘。
    std::fs::write(&dep_path, dep_bad).unwrap();
    lsp.notify(
        "textDocument/didChange",
        &format!(
            r#"{{"textDocument":{{"uri":"{dep_uri}","version":2}},"contentChanges":[{{"text":"{}"}}]}}"#,
            json_escape(dep_bad)
        ),
    );
    let _ = lsp.recv();
    let pull3 = lsp.request(
        5,
        "textDocument/diagnostic",
        &format!(r#"{{"textDocument":{{"uri":"{main_uri}"}}}}"#),
    );
    assert!(
        pull3.contains("E-TYPE-MISMATCH"),
        "依赖变更应使导入方的缓存失效并重新诊断：{pull3}"
    );
    let stats2 = lsp.request(6, "linx/stats", "{}");
    let misses = cache_metric(&stats2, "cacheMisses");
    assert!(
        misses >= 3,
        "依赖变更后应出现新的缓存未命中（didOpen/publish/依赖失效）：{stats2}"
    );
    let _ = lsp.request(7, "shutdown", "null");
    lsp.notify("exit", "null");
    let _ = lsp.child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

fn cache_metric(json: &str, key: &str) -> i64 {
    let pat = format!("\"{key}\":");
    let start = json.find(&pat).map(|i| i + pat.len()).unwrap_or(0);
    json[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(0)
}

#[test]
fn lsp_hover_recovers_from_syntax_error_line() {
    let dir = std::env::temp_dir().join(format!("linx_lsp_recov_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("recov.linx");
    let src = "module recov\n\nfn helper(x: i64) -> i64 {\n    return x + 1\n}\n\nfn main() {\n    let bad = @\n    let y = helper(1)\n    println(\"{y}\")\n}\n";
    std::fs::write(&path, src).unwrap();
    let uri = format!("file:///{}", path.to_string_lossy().replace('\\', "/"));
    let mut lsp = Lsp::start();
    let _ = lsp.request(1, "initialize", r#"{"capabilities":{}}"#);
    lsp.notify("initialized", "{}");
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{uri}","languageId":"lin","version":1,"text":"{}"}}}}"#,
            json_escape(src)
        ),
    );
    let push = lsp.recv();
    assert!(push.contains("E-"), "语法错误仍应发布诊断：{push}");
    let hover = lsp.request(
        2,
        "textDocument/hover",
        &format!(r#"{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":8,"character":14}}}}"#),
    );
    assert!(
        hover.contains("helper") && hover.contains("i64"),
        "错误恢复后合法函数仍应有 hover：{hover}"
    );
    let _ = lsp.request(3, "shutdown", "null");
    lsp.notify("exit", "null");
    let _ = lsp.child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lsp_interface_hash_keeps_importer_cache_on_body_only_edit() {
    let dir = std::env::temp_dir().join(format!("linx_lsp_rg_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dep_path = dir.join("dep.linx");
    let main_path = dir.join("main.linx");
    let dep_src = "module dep\n\npub fn f(x: i64) -> i64 {\n    return x + 1\n}\n";
    let main_src = "module main\n\nimport \"dep.linx\"\n\nfn main() {\n    let n: i64 = dep::f(1)\n    println(\"{n}\")\n}\n";
    std::fs::write(&dep_path, dep_src).unwrap();
    std::fs::write(&main_path, main_src).unwrap();
    let dep_uri = format!("file:///{}", dep_path.to_string_lossy().replace('\\', "/"));
    let main_uri = format!("file:///{}", main_path.to_string_lossy().replace('\\', "/"));
    let mut lsp = Lsp::start();
    let _ = lsp.request(1, "initialize", r#"{"capabilities":{}}"#);
    lsp.notify("initialized", "{}");
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{dep_uri}","languageId":"lin","version":1,"text":"{}"}}}}"#,
            json_escape(dep_src)
        ),
    );
    let _ = lsp.recv();
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{main_uri}","languageId":"lin","version":1,"text":"{}"}}}}"#,
            json_escape(main_src)
        ),
    );
    let _ = lsp.recv();
    let p1 = lsp.request(
        2,
        "textDocument/diagnostic",
        &format!(r#"{{"textDocument":{{"uri":"{main_uri}"}}}}"#),
    );
    assert!(!p1.contains("E-TYPE-MISMATCH"), "{p1}");

    // 只改依赖实现体（导出签名不变）：写盘并 didChange
    let dep_body = "module dep\n\npub fn f(x: i64) -> i64 {\n    return x + 2\n}\n";
    std::fs::write(&dep_path, dep_body).unwrap();
    lsp.notify(
        "textDocument/didChange",
        &format!(
            r#"{{"textDocument":{{"uri":"{dep_uri}","version":2}},"contentChanges":[{{"text":"{}"}}]}}"#,
            json_escape(dep_body)
        ),
    );
    let _ = lsp.recv();
    let s_before = lsp.request(3, "linx/stats", "{}");
    let hits_before = cache_metric(&s_before, "cacheHits");
    let misses_before = cache_metric(&s_before, "cacheMisses");

    let p2 = lsp.request(
        4,
        "textDocument/diagnostic",
        &format!(r#"{{"textDocument":{{"uri":"{main_uri}"}}}}"#),
    );
    assert!(!p2.contains("E-TYPE-MISMATCH"), "{p2}");
    let s_after = lsp.request(5, "linx/stats", "{}");
    let hits_after = cache_metric(&s_after, "cacheHits");
    let misses_after = cache_metric(&s_after, "cacheMisses");
    assert!(
        hits_after == hits_before + 1 && misses_after == misses_before,
        "仅实现体变化时导入方应命中缓存（红绿增量）：before={s_before} after={s_after}"
    );
    let _ = lsp.request(6, "shutdown", "null");
    lsp.notify("exit", "null");
    let _ = lsp.child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lsp_cst_red_green_incremental_and_expression_error_nodes() {
    let dir = std::env::temp_dir().join(format!("linx_lsp_cst_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cst_probe.linx");
    let uri = format!("file:///{}", path.to_string_lossy().replace('\\', "/"));
    let src = "module cst_probe\n\nfn a() -> i64 {\n    return 1\n}\n\nfn b() -> i64 {\n    return 2\n}\n";
    std::fs::write(&path, src).unwrap();
    let mut lsp = Lsp::start();
    lsp.request(
        1,
        "initialize",
        r#"{"processId":null,"rootUri":null,"capabilities":{}}"#,
    );
    lsp.notify(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
            json_escape(src)
        ),
    );
    let _ = lsp.recv();
    let cst1 = lsp.request(
        2,
        "linx/cst",
        &format!(r#"{{"textDocument":{{"uri":"{uri}"}}}}"#),
    );
    assert!(cst1.contains(r#""name":"a""#) && cst1.contains(r#""name":"b""#), "{cst1}");

    // 增量替换 fn b 的 return 2 为语法错误：只应标红 b 的表达式/语句，a 保持绿节点。
    let edit = r#"{"textDocument":{"uri":"URI","version":2},"contentChanges":[{"range":{"start":{"line":9,"character":4},"end":{"line":9,"character":13}},"text":"let x = @"}]}"#;
    let edit = edit.replace("URI", &uri);
    lsp.notify("textDocument/didChange", &edit);
    let _ = lsp.recv();
    let cst2 = lsp.request(
        3,
        "linx/cst",
        &format!(r#"{{"textDocument":{{"uri":"{uri}"}}}}"#),
    );
    assert!(cst2.contains(r#""errorNodes":[{"kind":"error""#), "应产生表达式级错误节点：{cst2}");
    assert!(cst2.contains(r#""red":["#), "{cst2}");
    assert!(cst2.contains(r#""green":["#), "{cst2}");
    let stats = lsp.request(4, "linx/stats", "{}");
    assert!(stats.contains("\"cstRedNodes\":"), "{stats}");
    assert!(stats.contains("\"cstGreenNodes\":"), "{stats}");
    assert!(cache_metric(&stats, "cstErrorNodes") >= 1, "{stats}");
    let _ = lsp.request(5, "shutdown", "null");
    lsp.notify("exit", "null");
    let _ = lsp.child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lsp_cross_dep_cst_red_green_invalidation() {
    let dir = std::env::temp_dir().join(format!("linx_lsp_xdep_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dep_path = dir.join("dep.linx");
    let main_path = dir.join("main.linx");
    let dep_src = "module dep\n\npub fn f(x: i64) -> i64 {\n    return x + 1\n}\n\npub fn g(x: i64) -> i64 {\n    return x + 2\n}\n";
    let main_src = "module main\n\nimport \"dep.linx\"\n\nfn main() {\n    let n: i64 = dep::f(1)\n    println(\"{n}\")\n}\n";
    std::fs::write(&dep_path, dep_src).unwrap();
    std::fs::write(&main_path, main_src).unwrap();
    let dep_uri = format!("file:///{}", dep_path.to_string_lossy().replace('\\', "/"));
    let main_uri = format!("file:///{}", main_path.to_string_lossy().replace('\\', "/"));
    let mut lsp = Lsp::start();
    let _ = lsp.request(1, "initialize", r#"{"capabilities":{}}"#);
    for (uri, text) in [(&dep_uri, dep_src), (&main_uri, main_src)] {
        lsp.notify(
            "textDocument/didOpen",
            &format!(
                r#"{{"textDocument":{{"uri":"{uri}","languageId":"linx","version":1,"text":"{}"}}}}"#,
                json_escape(text)
            ),
        );
        let _ = lsp.recv();
    }
    let _ = lsp.request(2, "textDocument/diagnostic", &format!(r#"{{"textDocument":{{"uri":"{main_uri}"}}}}"#));

    // 只改依赖中未被引用的 pub fn g 的签名：接口指纹变了，但 CST 红条目 `g` 未被导入方引用 → 应保持绿缓存。
    let dep_g = "module dep\n\npub fn f(x: i64) -> i64 {\n    return x + 1\n}\n\npub fn g(x: i64) -> string {\n    return \"x\"\n}\n";
    std::fs::write(&dep_path, dep_g).unwrap();
    lsp.notify(
        "textDocument/didChange",
        &format!(
            r#"{{"textDocument":{{"uri":"{dep_uri}","version":2}},"contentChanges":[{{"text":"{}"}}]}}"#,
            json_escape(dep_g)
        ),
    );
    let _ = lsp.recv();
    let before = lsp.request(3, "linx/stats", "{}");
    let p = lsp.request(4, "textDocument/diagnostic", &format!(r#"{{"textDocument":{{"uri":"{main_uri}"}}}}"#));
    assert!(p.contains(r#""items":[]"#), "{p}");
    let after = lsp.request(5, "linx/stats", "{}");
    assert!(
        cache_metric(&after, "cacheHits") == cache_metric(&before, "cacheHits") + 1
            && cache_metric(&after, "cacheMisses") == cache_metric(&before, "cacheMisses"),
        "仅未引用的 pub 条目变化应命中绿缓存：before={before} after={after}"
    );

    // 改被引用条目 `f` 的签名：CST 红条目包含 main 引用的 `f`，应失效并重新诊断。
    let dep_f = "module dep\n\npub fn f(x: i64) -> string {\n    return \"x\"\n}\n\npub fn g(x: i64) -> string {\n    return \"x\"\n}\n";
    std::fs::write(&dep_path, dep_f).unwrap();
    lsp.notify(
        "textDocument/didChange",
        &format!(
            r#"{{"textDocument":{{"uri":"{dep_uri}","version":3}},"contentChanges":[{{"text":"{}"}}]}}"#,
            json_escape(dep_f)
        ),
    );
    let _ = lsp.recv();
    let p2 = lsp.request(6, "textDocument/diagnostic", &format!(r#"{{"textDocument":{{"uri":"{main_uri}"}}}}"#));
    assert!(p2.contains("E-TYPE-MISMATCH"), "引用条目变化应触发重新诊断：{p2}");
    let _ = lsp.request(7, "shutdown", "null");
    lsp.notify("exit", "null");
    let _ = lsp.child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}
