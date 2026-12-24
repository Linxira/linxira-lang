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
    let err = lsp.request(3, "textDocument/completion", "{}");
    assert!(err.contains(r#""code":-32601"#), "{err}");

    let _ = lsp.request(4, "shutdown", "null");
    lsp.notify("exit", "null");
    let _ = lsp.child.wait();
}
