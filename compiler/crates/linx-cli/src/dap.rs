//! `linx dap`：最小 Debug Adapter Protocol 适配器（Content-Length 分帧，stdio）。
//!
//! 与 `linx debug` 共用 `linx-eval` 调试内核；支持 initialize/launch/
//! setBreakpoints/configurationDone/threads/stackTrace/scopes/variables/
//! evaluate/continue/next/stepIn/stepOut/disconnect。断点、单步、调用栈、
//! 变量与表达式求值在暂停回调里按 DAP 请求逐条应答。

use std::cell::RefCell;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;

use linx_eval::{Interp, Pause, PauseKind, Resume};

use crate::json::{self, Json};

pub(crate) fn cmd_dap(args: &[String]) -> ExitCode {
    let mut gc: Option<String> = None;
    let mut target: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if let Some(v) = a.strip_prefix("--gc=") {
            gc = Some(v.to_string());
        } else if a == "--stdio" {
            // 缺省即 stdio
        } else if a.starts_with("--") {
            eprintln!("error: 未知参数 `{a}`\n\n用法: linx dap [--gc=mark-sweep|generational|incremental|off] [<文件.lin|.linx>]");
            return ExitCode::from(2);
        } else if target.is_none() {
            target = Some(a.clone());
        } else {
            eprintln!("error: 多余的参数 `{a}`");
            return ExitCode::from(2);
        }
        i += 1;
    }
    match serve(target, gc) {
        Ok(code) => {
            if code == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(code as u8)
            }
        }
        Err(e) => {
            eprintln!("error[E-DAP] {e}");
            ExitCode::from(1)
        }
    }
}

struct DapIo {
    reader: BufReader<io::Stdin>,
    out: io::Stdout,
    seq: i64,
    /// setBreakpoints 收集的断点：`(文件路径, 行, 条件)`。
    break_specs: Vec<(String, u32, Option<String>)>,
    target: Option<String>,
    stop_on_entry: bool,
    disconnected: bool,
}

impl DapIo {
    fn next_seq(&mut self) -> i64 {
        self.seq += 1;
        self.seq
    }

    fn read_msg(&mut self) -> Result<Option<Json>, String> {
        read_frame(&mut self.reader)
    }

    fn write_msg(&mut self, mut fields: Vec<(&str, Json)>) -> Result<(), String> {
        let seq = self.next_seq();
        let mut all = vec![("seq", Json::Int(seq))];
        all.append(&mut fields);
        let body = Json::obj(all).to_string();
        write!(self.out, "Content-Length: {}\r\n\r\n{}", body.len(), body)
            .map_err(|e| format!("写出 DAP 消息失败：{e}"))?;
        self.out
            .flush()
            .map_err(|e| format!("刷新 stdout 失败：{e}"))
    }

    fn respond(&mut self, req: &Json, body: Option<Json>, success: bool, message: Option<&str>) -> Result<(), String> {
        let req_seq = req.get("seq").and_then(Json::as_i64).unwrap_or(0);
        let cmd = req
            .get("command")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        let mut fields: Vec<(&str, Json)> = vec![
            ("type", Json::Str("response".to_string())),
            ("request_seq", Json::Int(req_seq)),
            ("success", Json::Bool(success)),
            ("command", Json::Str(cmd)),
        ];
        if let Some(m) = message {
            fields.push(("message", Json::Str(m.to_string())));
        }
        if let Some(b) = body {
            fields.push(("body", b));
        }
        self.write_msg(fields)
    }

    fn event(&mut self, name: &str, body: Json) -> Result<(), String> {
        self.write_msg(vec![
            ("type", Json::Str("event".to_string())),
            ("event", Json::Str(name.to_string())),
            ("body", body),
        ])
    }

    fn apply_breakpoints(&mut self, interp: &mut Interp) {
        interp.clear_breakpoints();
        for (file, line, cond) in &self.break_specs {
            interp.add_line_breakpoint(file, *line, cond.clone(), None);
        }
    }
}

fn read_frame<R: BufRead>(reader: &mut R) -> Result<Option<Json>, String> {
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("读取 DAP stdin 失败：{e}"))?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("Content-Length") {
                content_length = v.trim().parse::<usize>().ok();
            }
        }
    }
    let len = content_length.ok_or_else(|| "DAP 消息缺少 Content-Length 头".to_string())?;
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .map_err(|e| format!("读取 DAP 消息体失败：{e}"))?;
    let text = String::from_utf8(buf).map_err(|_| "DAP 消息体不是合法 UTF-8".to_string())?;
    let v = json::parse(&text).map_err(|e| format!("DAP JSON 解析失败：{e}"))?;
    Ok(Some(v))
}

fn jstr(s: impl Into<String>) -> Json {
    Json::Str(s.into())
}

fn jobj(fields: Vec<(&str, Json)>) -> Json {
    Json::obj(fields)
}

fn serve(initial_target: Option<String>, gc_flag: Option<String>) -> Result<i32, String> {
    let io = Rc::new(RefCell::new(DapIo {
        reader: BufReader::new(io::stdin()),
        out: io::stdout(),
        seq: 0,
        break_specs: Vec::new(),
        target: initial_target,
        stop_on_entry: false,
        disconnected: false,
    }));

    // 1) 启动前握手：initialize → launch → setBreakpoints → configurationDone
    loop {
        let msg = {
            let mut s = io.borrow_mut();
            match s.read_msg()? {
                Some(m) => m,
                None => return Ok(0),
            }
        };
        let cmd = msg
            .get("command")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        match cmd.as_str() {
            "initialize" => {
                let mut s = io.borrow_mut();
                s.respond(
                    &msg,
                    Some(jobj(vec![
                        ("supportsConfigurationDoneRequest", Json::Bool(true)),
                        ("supportsConditionalBreakpoints", Json::Bool(true)),
                        ("supportsEvaluateForHovers", Json::Bool(true)),
                        ("supportsTerminateRequest", Json::Bool(true)),
                        ("supportsStepBack", Json::Bool(false)),
                    ])),
                    true,
                    None,
                )?;
            }
            "launch" | "attach" => {
                let args = msg.get("arguments");
                if let Some(p) = args
                    .and_then(|a| a.get("program"))
                    .and_then(Json::as_str)
                {
                    io.borrow_mut().target = Some(p.to_string());
                }
                if let Some(stop) = args
                    .and_then(|a| a.get("stopOnEntry"))
                    .and_then(Json::as_bool)
                {
                    io.borrow_mut().stop_on_entry = stop;
                }
                let target = io.borrow().target.clone();
                let mut s = io.borrow_mut();
                if target.is_none() {
                    s.respond(&msg, None, false, Some("launch 缺少 program"))?;
                } else {
                    s.respond(&msg, None, true, None)?;
                    s.event("initialized", jobj(vec![]))?;
                }
            }
            "setBreakpoints" | "setFunctionBreakpoints" => {
                let mut s = io.borrow_mut();
                let args = msg.get("arguments");
                let mut resp_bps: Vec<Json> = Vec::new();
                if cmd == "setBreakpoints" {
                    if let Some(path) = args
                        .and_then(|a| a.get_path("source.path"))
                        .and_then(Json::as_str)
                    {
                        let path = path.to_string();
                        s.break_specs.retain(|(f, _, _)| f != &path);
                        if let Some(bps) = args
                            .and_then(|a| a.get("breakpoints"))
                            .and_then(Json::as_array)
                        {
                            for bp in bps {
                                let Some(line) = bp.get("line").and_then(Json::as_i64) else {
                                    continue;
                                };
                                let cond = bp
                                    .get("condition")
                                    .and_then(Json::as_str)
                                    .map(|s| s.to_string());
                                s.break_specs.push((path.clone(), line as u32, cond));
                                resp_bps.push(jobj(vec![
                                    ("verified", Json::Bool(true)),
                                    ("line", Json::Int(line)),
                                ]));
                            }
                        }
                    }
                }
                let body = jobj(vec![("breakpoints", Json::Arr(resp_bps))]);
                s.respond(&msg, Some(body), true, None)?;
            }
            "setExceptionBreakpoints" => {
                let mut s = io.borrow_mut();
                s.respond(
                    &msg,
                    Some(jobj(vec![("breakpoints", Json::Arr(Vec::new()))])),
                    true,
                    None,
                )?;
            }
            "configurationDone" => {
                io.borrow_mut().respond(&msg, None, true, None)?;
                break;
            }
            "threads" => {
                let mut s = io.borrow_mut();
                s.respond(
                    &msg,
                    Some(jobj(vec![(
                        "threads",
                        Json::Arr(vec![jobj(vec![
                            ("id", Json::Int(1)),
                            ("name", jstr("main")),
                        ])]),
                    )])),
                    true,
                    None,
                )?;
            }
            "disconnect" | "terminate" => {
                io.borrow_mut().respond(&msg, None, true, None)?;
                return Ok(0);
            }
            _ => {
                let mut s = io.borrow_mut();
                s.respond(
                    &msg,
                    None,
                    false,
                    Some(&format!("launch 前不支持请求 `{cmd}`")),
                )?;
            }
        }
    }

    // 2) 运行前检查与解释器初始化
    let target = io.borrow().target.clone().unwrap_or_default();
    let is_lin = target.ends_with(".lin");
    let is_linx = target.ends_with(".linx");
    if !is_lin && !is_linx {
        let mut s = io.borrow_mut();
        s.event("output", jobj(vec![
            ("category", jstr("stderr")),
            ("output", jstr(format!("只支持 .lin / .linx 调试目标：{target}\n"))),
        ]))?;
        s.event("terminated", jobj(vec![]))?;
        return Ok(1);
    }
    if let Ok(diags) = crate::run_check(&target) {
        if !diags.is_empty() {
            let mut text = String::new();
            for d in &diags {
                text.push_str(&format!(
                    "error[{}] {}:{}: {}\n",
                    d.code, target, d.line, d.message
                ));
            }
            let mut s = io.borrow_mut();
            s.event("output", jobj(vec![
                ("category", jstr("stderr")),
                ("output", jstr(text)),
            ]))?;
            s.event("exited", jobj(vec![("exitCode", Json::Int(1))]))?;
            s.event("terminated", jobj(vec![]))?;
            return Ok(0);
        }
    }
    let policy = if is_lin {
        "off".to_string()
    } else if let Some(g) = gc_flag {
        g
    } else {
        crate::config::gc_default(&target).unwrap_or_else(|| "mark-sweep".to_string())
    };
    let mut interp = match Interp::with_gc(&policy) {
        Ok(x) => x,
        Err(e) => {
            let mut s = io.borrow_mut();
            s.event("output", jobj(vec![
                ("category", jstr("stderr")),
                ("output", jstr(format!("{e}\n"))),
            ]))?;
            s.event("terminated", jobj(vec![]))?;
            return Ok(1);
        }
    };
    {
        let mut s = io.borrow_mut();
        s.apply_breakpoints(&mut interp);
        let stop = s.stop_on_entry;
        interp.set_stop_on_entry(stop);
    }

    // 3) 安装暂停回调：在 DAP 请求循环里应答栈/变量/求值/继续
    let io_hook = Rc::clone(&io);
    interp.set_debug_hook(Box::new(move |interp, pause| {
        pause_hook(&io_hook, interp, pause)
    }));

    let module = match interp.load_main(Path::new(&target)) {
        Ok(m) => m,
        Err(e) => {
            let mut s = io.borrow_mut();
            s.event("output", jobj(vec![
                ("category", jstr("stderr")),
                ("output", jstr(format!("error: {e}\n"))),
            ]))?;
            s.event("terminated", jobj(vec![]))?;
            return Ok(1);
        }
    };
    let run_res = interp.run_module_main(&module);
    let (out, err) = interp.take_output();
    {
        let mut s = io.borrow_mut();
        if !out.is_empty() {
            s.event("output", jobj(vec![
                ("category", jstr("stdout")),
                ("output", jstr(out)),
            ]))?;
        }
        if !err.is_empty() {
            s.event("output", jobj(vec![
                ("category", jstr("stderr")),
                ("output", jstr(err)),
            ]))?;
        }
        let code = if run_res.is_err() { 1 } else { 0 };
        if let Err(e) = &run_res {
            s.event("output", jobj(vec![
                ("category", jstr("stderr")),
                ("output", jstr(format!("error[E-RUNTIME] {target}: {e}\n"))),
            ]))?;
        }
        s.event("exited", jobj(vec![("exitCode", Json::Int(code))]))?;
        s.event("terminated", jobj(vec![]))?;
    }
    Ok(0)
}

fn pause_hook(io: &Rc<RefCell<DapIo>>, interp: &mut Interp, pause: &Pause) -> Resume {
    let (out, err) = interp.take_output();
    {
        let mut s = io.borrow_mut();
        if !out.is_empty() {
            let _ = s.event("output", jobj(vec![
                ("category", jstr("stdout")),
                ("output", jstr(out)),
            ]));
        }
        if !err.is_empty() {
            let _ = s.event("output", jobj(vec![
                ("category", jstr("stderr")),
                ("output", jstr(err)),
            ]));
        }
        let reason = match &pause.kind {
            PauseKind::Entry => "entry",
            PauseKind::Breakpoint { .. } => "breakpoint",
            PauseKind::Step => "step",
        };
        let _ = s.event("stopped", jobj(vec![
            ("reason", jstr(reason)),
            ("description", jstr(format!("{} at {}:{}", pause.fn_name, pause.file, pause.line))),
            ("threadId", Json::Int(1)),
            ("allThreadsStopped", Json::Bool(true)),
        ]));
    }

    loop {
        let msg = {
            let mut s = io.borrow_mut();
            match s.read_msg() {
                Ok(Some(m)) => m,
                _ => return Resume::Quit,
            }
        };
        let cmd = msg
            .get("command")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        let args = msg.get("arguments").cloned().unwrap_or(Json::Null);
        match cmd.as_str() {
            "disconnect" | "terminate" => {
                let mut s = io.borrow_mut();
                let _ = s.respond(&msg, None, true, None);
                s.disconnected = true;
                return Resume::Quit;
            }
            "threads" => {
                let mut s = io.borrow_mut();
                let _ = s.respond(
                    &msg,
                    Some(jobj(vec![(
                        "threads",
                        Json::Arr(vec![jobj(vec![
                            ("id", Json::Int(1)),
                            ("name", jstr("main")),
                        ])]),
                    )])),
                    true,
                    None,
                );
            }
            "stackTrace" => {
                let frames = interp.frames();
                let total = frames.len();
                let start = args
                    .get("startFrame")
                    .and_then(Json::as_i64)
                    .unwrap_or(0)
                    .max(0) as usize;
                let levels = args
                    .get("levels")
                    .and_then(Json::as_i64)
                    .unwrap_or(0)
                    .max(0) as usize;
                let mut list: Vec<Json> = Vec::new();
                for (k, f) in frames.iter().skip(start).enumerate() {
                    if levels > 0 && k >= levels {
                        break;
                    }
                    list.push(jobj(vec![
                        ("id", Json::Int(f.index as i64 + 1)),
                        ("name", jstr(f.fn_name.clone())),
                        (
                            "source",
                            jobj(vec![
                                ("name", jstr(Path::new(&f.file).file_name().and_then(|s| s.to_str()).unwrap_or(&f.file).to_string())),
                                ("path", jstr(f.file.clone())),
                            ]),
                        ),
                        ("line", Json::Int(f.line as i64)),
                        ("column", Json::Int(1)),
                    ]));
                }
                let mut s = io.borrow_mut();
                let _ = s.respond(
                    &msg,
                    Some(jobj(vec![
                        ("stackFrames", Json::Arr(list)),
                        ("totalFrames", Json::Int(total as i64)),
                    ])),
                    true,
                    None,
                );
            }
            "scopes" => {
                let frame_id = args.get("frameId").and_then(Json::as_i64).unwrap_or(1);
                let idx = (frame_id - 1).max(0) as usize;
                let n = interp.frame_count();
                let idx = if idx < n { idx } else { 0 };
                let mut s = io.borrow_mut();
                let _ = s.respond(
                    &msg,
                    Some(jobj(vec![(
                        "scopes",
                        Json::Arr(vec![jobj(vec![
                            ("name", jstr("Locals")),
                            ("variablesReference", Json::Int(1000 + idx as i64)),
                            ("expensive", Json::Bool(false)),
                        ])]),
                    )])),
                    true,
                    None,
                );
            }
            "variables" => {
                let vref = args
                    .get("variablesReference")
                    .and_then(Json::as_i64)
                    .unwrap_or(0);
                let mut vars: Vec<Json> = Vec::new();
                if vref >= 1000 {
                    let idx = (vref - 1000) as usize;
                    if idx < interp.frame_count() {
                        for b in interp.frame_bindings(idx) {
                            vars.push(jobj(vec![
                                ("name", jstr(b.name)),
                                ("type", jstr(b.type_name)),
                                ("value", jstr(b.value)),
                                ("variablesReference", Json::Int(0)),
                            ]));
                        }
                    }
                }
                let mut s = io.borrow_mut();
                let _ = s.respond(
                    &msg,
                    Some(jobj(vec![("variables", Json::Arr(vars))])),
                    true,
                    None,
                );
            }
            "evaluate" => {
                let expr = args
                    .get("expression")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_string();
                let frame_id = args.get("frameId").and_then(Json::as_i64).unwrap_or(1);
                let idx = (frame_id - 1).max(0) as usize;
                let idx = if idx < interp.frame_count() { idx } else { 0 };
                let result = match interp.eval_in_frame(idx, &expr, true) {
                    Ok(v) => v,
                    Err(e) => format!("<error: {e}>"),
                };
                let mut s = io.borrow_mut();
                let _ = s.respond(
                    &msg,
                    Some(jobj(vec![
                        ("result", jstr(result)),
                        ("variablesReference", Json::Int(0)),
                    ])),
                    true,
                    None,
                );
            }
            "setBreakpoints" => {
                {
                    let mut s = io.borrow_mut();
                    if let Some(path) = args
                        .get_path("source.path")
                        .and_then(Json::as_str)
                    {
                        let path = path.to_string();
                        s.break_specs.retain(|(f, _, _)| f != &path);
                        if let Some(bps) = args.get("breakpoints").and_then(Json::as_array) {
                            for bp in bps {
                                if let Some(line) = bp.get("line").and_then(Json::as_i64) {
                                    let cond = bp
                                        .get("condition")
                                        .and_then(Json::as_str)
                                        .map(|s| s.to_string());
                                    s.break_specs.push((path.clone(), line as u32, cond));
                                }
                            }
                        }
                        s.apply_breakpoints(interp);
                    }
                }
                let lines: Vec<Json> = args
                    .get("breakpoints")
                    .and_then(Json::as_array)
                    .map(|bps| {
                        bps.iter()
                            .filter_map(|b| b.get("line").and_then(Json::as_i64))
                            .map(|l| {
                                jobj(vec![
                                    ("verified", Json::Bool(true)),
                                    ("line", Json::Int(l)),
                                ])
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let mut s = io.borrow_mut();
                let _ = s.respond(
                    &msg,
                    Some(jobj(vec![("breakpoints", Json::Arr(lines))])),
                    true,
                    None,
                );
            }
            "source" => {
                let path = args
                    .get("source.path")
                    .and_then(Json::as_str)
                    .unwrap_or("");
                let content = std::fs::read_to_string(path).unwrap_or_default();
                let mut s = io.borrow_mut();
                let _ = s.respond(
                    &msg,
                    Some(jobj(vec![("content", jstr(content))])),
                    true,
                    None,
                );
            }
            "continue" => {
                let mut s = io.borrow_mut();
                let _ = s.respond(
                    &msg,
                    Some(jobj(vec![("allThreadsContinued", Json::Bool(true))])),
                    true,
                    None,
                );
                return Resume::Continue;
            }
            "next" => {
                let mut s = io.borrow_mut();
                let _ = s.respond(&msg, None, true, None);
                return Resume::Next;
            }
            "stepIn" => {
                let mut s = io.borrow_mut();
                let _ = s.respond(&msg, None, true, None);
                return Resume::StepIn;
            }
            "stepOut" => {
                let mut s = io.borrow_mut();
                let _ = s.respond(&msg, None, true, None);
                return Resume::Finish;
            }
            "pause" => {
                let mut s = io.borrow_mut();
                let _ = s.respond(&msg, None, true, None);
            }
            _ => {
                let mut s = io.borrow_mut();
                let _ = s.respond(
                    &msg,
                    None,
                    false,
                    Some(&format!("未实现的 DAP 请求 `{cmd}`")),
                );
            }
        }
    }
}
