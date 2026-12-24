//! `linx dap` 最小 DAP 适配器集成测试（Content-Length 分帧，stdio）。

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Dap {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Dap {
    fn start(args: &[&str]) -> Dap {
        let mut child = Command::new(env!("CARGO_BIN_EXE_linx"))
            .arg("dap")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("启动 linx dap 失败");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Dap { child, stdin, stdout }
    }

    fn send(&mut self, body: &str) {
        write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        self.stdin.flush().unwrap();
    }

    fn request(&mut self, seq: i64, command: &str, arguments: &str) {
        let args = if arguments.is_empty() { "" } else { &format!(",\"arguments\":{arguments}") };
        self.send(&format!(
            r#"{{"seq":{seq},"type":"request","command":"{command}"{args}}}"#
        ));
    }

    fn recv(&mut self) -> String {
        let mut len: Option<usize> = None;
        loop {
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line).unwrap();
            assert!(n > 0, "DAP 服务器提前关闭 stdout");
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
        let len = len.expect("DAP 消息缺少 Content-Length");
        let mut buf = vec![0u8; len];
        self.stdout.read_exact(&mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[test]
fn dap_breakpoint_stack_variables_evaluate_and_continue() {
    let dir = std::env::temp_dir().join(format!("linx_dap_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prog = dir.join("dap_prog.linx");
    let src = "module dap_prog\n\n\
fn add(a: i64, b: i64) -> i64 {\n\
    return a + b\n\
}\n\n\
fn main() {\n\
    var sum = 0\n\
    var i = 1\n\
    while i <= 3 {\n\
        sum = add(sum, i)\n\
        i += 1\n\
    }\n\
    println(\"sum={sum}\")\n\
}\n";
    std::fs::write(&prog, src).unwrap();
    let prog_s = prog.to_string_lossy().to_string();

    let mut dap = Dap::start(&[]);
    dap.request(1, "initialize", "{}");
    let init = dap.recv();
    assert!(init.contains(r#""type":"response""#), "{init}");
    assert!(init.contains("supportsConfigurationDoneRequest"), "{init}");

    dap.request(
        2,
        "launch",
        &format!(
            r#"{{"program":"{}","stopOnEntry":false}}"#,
            json_escape(&prog_s)
        ),
    );
    let launch = dap.recv();
    assert!(launch.contains(r#""success":true"#), "{launch}");
    let ev = dap.recv();
    assert!(ev.contains(r#""event":"initialized""#), "{ev}");

    dap.request(
        3,
        "setBreakpoints",
        &format!(
            r#"{{"source":{{"path":"{}"}},"breakpoints":[{{"line":14}}]}}"#,
            json_escape(&prog_s)
        ),
    );
    let sb = dap.recv();
    assert!(sb.contains(r#""verified":true"#), "{sb}");

    dap.request(4, "configurationDone", "{}");
    let cfg = dap.recv();
    assert!(cfg.contains(r#""command":"configurationDone""#), "{cfg}");
    let stopped = dap.recv();
    assert!(stopped.contains(r#""event":"stopped""#), "{stopped}");
    assert!(stopped.contains(r#""reason":"breakpoint""#), "{stopped}");

    dap.request(5, "threads", "{}");
    let threads = dap.recv();
    assert!(threads.contains(r#""name":"main""#), "{threads}");

    dap.request(6, "stackTrace", r#"{"threadId":1}"#);
    let stack = dap.recv();
    assert!(stack.contains(r#""name":"main""#), "{stack}");
    assert!(stack.contains(r#""line":14"#), "{stack}");

    dap.request(7, "scopes", r#"{"frameId":1}"#);
    let scopes = dap.recv();
    assert!(scopes.contains(r#""variablesReference":1000"#), "{scopes}");

    dap.request(8, "variables", r#"{"variablesReference":1000}"#);
    let vars = dap.recv();
    assert!(vars.contains(r#""name":"sum""#), "{vars}");
    assert!(vars.contains(r#""name":"i""#), "{vars}");
    assert!(vars.contains(r#""value":"6""#), "{vars}");

    dap.request(9, "evaluate", r#"{"expression":"i + 1","frameId":1}"#);
    let eval = dap.recv();
    assert!(eval.contains(r#""result":"5""#), "{eval}");

    dap.request(10, "continue", r#"{"threadId":1}"#);
    let cont = dap.recv();
    assert!(cont.contains("allThreadsContinued"), "{cont}");

    let mut tail = String::new();
    for _ in 0..10 {
        let m = dap.recv();
        tail.push_str(&m);
        tail.push('\n');
        if m.contains(r#""event":"terminated""#) {
            break;
        }
    }
    assert!(tail.contains("sum=6"), "程序输出应通过 output 事件回传：{tail}");
    assert!(tail.contains(r#""event":"terminated""#), "{tail}");

    let status = dap.child.wait().unwrap();
    assert!(status.success(), "DAP 适配器应正常退出：{status}");
    let _ = std::fs::remove_dir_all(&dir);
}
