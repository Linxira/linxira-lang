//! `linx debug`：CLI 调试器（M1 最小闭环）。
//!
//! 一份调试内核（`linx-eval` 的断点/单步/调用帧）配一个逐行命令前端：
//! 交互式 stdin、`--script` 脚本、`--trace-events` NDJSON 事件流共用同一套命令。
//! TUI 与 DAP 在 M2/M3 复用同一命令语言。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;

use linx_eval::{Interp, Pause, PauseKind, Resume};

use crate::{print_diags, run_check};

const DEBUG_USAGE: &str =
    "用法: linx debug [--script <file>] [--break <file:line>]... [--break-fn <name>]\n\
                  [--stop-on-entry] [--trace-events] [--gc=<strategy>]\n\
                  [--keep-going] [--allow-call] [--ui=cli|tui|auto] <文件.lin|.linx>";

fn usage(msg: &str) -> ExitCode {
    eprintln!("error: {msg}\n\n{DEBUG_USAGE}");
    ExitCode::from(2)
}

pub fn cmd_debug(args: &[String]) -> ExitCode {
    let mut script: Option<String> = None;
    let mut breaks: Vec<String> = Vec::new();
    let mut fn_breaks: Vec<String> = Vec::new();
    let mut stop_on_entry = false;
    let mut trace = false;
    let mut keep_going = false;
    let mut allow_call = false;
    let mut gc = "mark-sweep".to_string();
    let mut gc_explicit = false;
    let mut ui = "cli".to_string();
    let mut target: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            break;
        }
        if let Some(v) = a.strip_prefix("--script=") {
            script = Some(v.to_string());
        } else if a == "--script" {
            i += 1;
            match args.get(i) {
                Some(v) => script = Some(v.clone()),
                None => return usage("--script 缺少文件路径"),
            }
        } else if let Some(v) = a.strip_prefix("--break=") {
            breaks.push(v.to_string());
        } else if a == "--break" {
            i += 1;
            match args.get(i) {
                Some(v) => breaks.push(v.clone()),
                None => return usage("--break 缺少 <file:line>"),
            }
        } else if let Some(v) = a.strip_prefix("--break-fn=") {
            fn_breaks.push(v.to_string());
        } else if a == "--break-fn" {
            i += 1;
            match args.get(i) {
                Some(v) => fn_breaks.push(v.clone()),
                None => return usage("--break-fn 缺少函数名"),
            }
        } else if a == "--stop-on-entry" {
            stop_on_entry = true;
        } else if a == "--trace-events" {
            trace = true;
        } else if a == "--keep-going" {
            keep_going = true;
        } else if a == "--allow-call" {
            allow_call = true;
        } else if let Some(v) = a.strip_prefix("--gc=") {
            gc = v.to_string();
            gc_explicit = true;
        } else if let Some(v) = a.strip_prefix("--ui=") {
            match v {
                "cli" | "auto" | "tui" => ui = v.to_string(),
                other => return usage(&format!("未知 --ui 值 `{other}`（支持 cli / tui / auto）")),
            }
        } else if let Some(v) = a.strip_prefix("--sched=") {
            if v != "deterministic" {
                return usage(&format!(
                    "未知 --sched 值 `{v}`（当前仅支持 deterministic）"
                ));
            }
        } else if a.starts_with("--") {
            return usage(&format!("未知参数 `{a}`"));
        } else if target.is_none() {
            target = Some(a.clone());
        } else {
            return usage(&format!("多余的参数 `{a}`（只接受一个目标文件）"));
        }
        i += 1;
    }

    let target = match target {
        Some(t) => t,
        None => return usage("缺少目标文件"),
    };
    let is_lin = target.ends_with(".lin");
    if !is_lin && !target.ends_with(".linx") {
        eprintln!("error[E-DEBUG-TIER] {target}: 原型只支持调试 .lin / .linx 文件");
        return ExitCode::from(1);
    }
    if is_lin {
        if gc_explicit && gc != "off" {
            eprintln!(
                "error[E-DEBUG-GC-POLICY] {target}: `.lin` 是无 GC 档，不能使用 --gc={gc}（只允许缺省或 --gc=off）"
            );
            return ExitCode::from(1);
        }
        gc = "off".to_string();
    } else if !gc_explicit {
        if let Some(cfg) = crate::config::gc_default(&target) {
            gc = cfg;
        }
    }
    match run_check(&target) {
        Ok(diags) => {
            if !diags.is_empty() {
                print_diags(&target, &diags);
                return ExitCode::from(1);
            }
        }
        Err(()) => return ExitCode::from(1),
    }

    let mut interp = match Interp::with_gc(&gc) {
        Ok(x) => x,
        Err(e) => return usage(&e),
    };
    for b in &breaks {
        match parse_break_args(b) {
            Ok((file, line, cond, hit)) => {
                interp.add_line_breakpoint(&file, line, cond, hit);
            }
            Err(e) => {
                eprintln!("error: --break `{b}`: {e}");
                return ExitCode::from(2);
            }
        }
    }
    for name in &fn_breaks {
        interp.add_fn_breakpoint(name);
    }
    interp.set_stop_on_entry(stop_on_entry);

    let reader: Box<dyn BufRead> = match &script {
        Some(path) => match File::open(path) {
            Ok(f) => Box::new(BufReader::new(f)),
            Err(e) => {
                eprintln!("error: 无法读取脚本 {path}: {e}");
                return ExitCode::from(2);
            }
        },
        None => Box::new(BufReader::new(std::io::stdin())),
    };

    let tui_on = ui == "tui"
        || (ui == "auto" && script.is_none() && std::io::stdout().is_terminal());
    let raw_tui = tui_on
        && script.is_none()
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal();
    let session = Rc::new(RefCell::new(Session {
        reader,
        out: Box::new(std::io::stdout()),
        trace,
        keep_going,
        allow_call,
        script_mode: script.is_some(),
        tui: tui_on,
        raw_tui,
        fatal: false,
        selected: 0,
        watches: Vec::new(),
        next_watch: 0,
        pending: VecDeque::new(),
        tui_input: None,
        tui_status: String::new(),
    }));
    let s2 = Rc::clone(&session);
    interp.set_debug_hook(Box::new(move |interp, pause| {
        let mut s = s2.borrow_mut();
        s.on_pause(interp, pause)
    }));

    if trace {
        session.borrow_mut().write_event(&ev_obj(&[
            ("event", js("session-started")),
            ("program", js(&target)),
            ("gc", js(&gc)),
        ]));
    }

    // 脚本模式：程序启动前先执行脚本里的“设置类”命令（break/list-breaks 等），
    // 直到遇到第一个继续运行类命令（continue/next/step/...）。
    let mut quit_before_run = false;
    if script.is_some() {
        let pre = {
            let mut sess = session.borrow_mut();
            sess.pre_run(&mut interp)
        };
        match pre {
            PreRun::Start => {}
            PreRun::PauseAtEntry => interp.set_stop_on_entry(true),
            PreRun::Quit => quit_before_run = true,
        }
    }
    if quit_before_run {
        let mut sess = session.borrow_mut();
        let code = if sess.fatal { 2 } else { 0 };
        if trace {
            sess.write_event(&ev_obj(&[("event", js("exited")), ("code", jn(code))]));
        }
        return if code == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(code)
        };
    }

    let module = match interp.load_main(Path::new(&target)) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    let run_res = interp.run_module_main(&module);
    let (out, err) = interp.take_output();

    let mut code = 0;
    if let Err(e) = &run_res {
        eprintln!("error[E-RUNTIME] {target}: {e}");
        code = 1;
    }
    {
        let mut sess = session.borrow_mut();
        sess.flush_output(&out, "stdout");
        sess.flush_output(&err, "stderr");
        if sess.fatal {
            code = 2;
        }
        if trace {
            sess.write_event(&ev_obj(&[("event", js("exited")), ("code", jn(code))]));
        }
    }
    if code == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(code)
    }
}

// ----------------------------- 会话与命令循环 -----------------------------

enum PreRun {
    /// 开始运行（不额外停在入口）。
    Start,
    /// 脚本要求先停在入口（首个继续命令是 next/step/finish/until）。
    PauseAtEntry,
    /// 脚本要求直接退出或脚本出错中止。
    Quit,
}

struct Session {
    reader: Box<dyn BufRead>,
    out: Box<dyn Write>,
    trace: bool,
    keep_going: bool,
    allow_call: bool,
    script_mode: bool,
    /// `--ui=tui`：暂停时渲染五窗格（行命令驱动；交互终端清屏重绘）。
    tui: bool,
    /// TUI 交互终端 + 非脚本：raw mode 按键驱动全屏界面。
    raw_tui: bool,
    /// TUI 命令行输入缓冲（`:` 进入）。
    tui_input: Option<String>,
    /// TUI 状态/提示行。
    tui_status: String,
    fatal: bool,
    selected: usize,
    watches: Vec<(u32, String)>,
    next_watch: u32,
    /// 启动前读到、需要等有调用帧后才能执行的命令（如 print/locals）。
    pending: VecDeque<String>,
}

impl Session {
    /// 人类可读输出；`--trace-events` 模式下抑制（stdout 只留 NDJSON 事件）。
    fn write_line(&mut self, s: &str) {
        if self.trace {
            return;
        }
        let _ = writeln!(self.out, "{s}");
        let _ = self.out.flush();
    }

    /// 向 stdout 写一行 NDJSON 事件。
    fn write_event(&mut self, json: &str) {
        let _ = writeln!(self.out, "{json}");
        let _ = self.out.flush();
    }

    fn flush_output(&mut self, text: &str, stream: &str) {
        if text.is_empty() {
            return;
        }
        if self.trace {
            let ev = ev_obj(&[
                ("event", js("output")),
                ("stream", js(stream)),
                ("text", js(text)),
            ]);
            self.write_event(&ev);
        } else {
            let _ = write!(self.out, "{text}");
            let _ = self.out.flush();
        }
    }

    /// 读取下一条命令：先取启动前遗留的，再读输入流。
    fn read_command(&mut self) -> Option<String> {
        loop {
            if let Some(c) = self.pending.pop_front() {
                return Some(c);
            }
            let mut line = String::new();
            let n = match self.reader.read_line(&mut line) {
                Ok(n) => n,
                Err(err) => {
                    self.fatal = true;
                    eprintln!("error: 读取命令失败: {err}");
                    return None;
                }
            };
            if n == 0 {
                return None;
            }
            let cmd = line.trim();
            if cmd.is_empty() || cmd.starts_with('#') {
                continue;
            }
            return Some(cmd.to_string());
        }
    }

    /// 脚本模式启动前执行命令，直到遇到第一个继续运行类命令。
    ///
    /// 只执行不需要调用帧的“设置类”命令（break/break-fn/delete/list-breaks/help）；
    /// 遇到 print/locals 等需要帧的命令时，把它们留在 pending 里，改为停在入口再执行。
    fn pre_run(&mut self, interp: &mut Interp) -> PreRun {
        loop {
            let cmd = match self.read_command() {
                Some(c) => c,
                None => return PreRun::Start,
            };
            let head = cmd.split_whitespace().next().unwrap_or("");
            match head {
                "break" | "b" | "break-fn" | "bf" | "delete" | "d" | "list-breaks" | "bl"
                | "help" | "h" => {}
                "quit" | "q" => return PreRun::Quit,
                "continue" | "c" => return PreRun::Start,
                "next" | "n" | "step" | "s" | "finish" | "o" | "until" | "u" => {
                    return PreRun::PauseAtEntry;
                }
                _ => {
                    self.pending.push_back(cmd);
                    return PreRun::PauseAtEntry;
                }
            }
            match process_command(interp, self, &cmd) {
                Ok(None) => continue,
                Ok(Some(Resume::Continue)) => return PreRun::Start,
                Ok(Some(Resume::Quit)) => return PreRun::Quit,
                Ok(Some(_)) => return PreRun::PauseAtEntry,
                Err(err) => {
                    if self.trace {
                        eprintln!("error: {err}");
                    } else {
                        self.write_line(&format!("error: {err}"));
                    }
                    if !self.keep_going {
                        self.fatal = true;
                        return PreRun::Quit;
                    }
                }
            }
        }
    }

    fn on_pause(&mut self, interp: &mut Interp, pause: &Pause) -> Resume {
        let (o, e) = interp.take_output();
        self.flush_output(&o, "stdout");
        self.flush_output(&e, "stderr");
        self.selected = 0;
        if self.tui && self.raw_tui {
            return self.run_raw_tui(interp, pause);
        }
        if self.tui {
            self.render_tui(interp, pause);
        } else {
            self.print_stop(pause);
        }
        if !self.trace && !self.watches.is_empty() {
            let watches = self.watches.clone();
            for (id, expr) in watches {
                let line = match interp.eval_in_frame(0, &expr, self.allow_call) {
                    Ok(v) => format!("watch {id}: {expr} = {v}"),
                    Err(err) => format!("watch {id}: {expr} = <error: {err}>"),
                };
                self.write_line(&line);
            }
        }
        loop {
            let cmd = match self.read_command() {
                Some(c) => c,
                None => {
                    // 交互式 EOF = 退出；脚本 EOF = 继续跑完（常见脚本不必写 quit）
                    return if self.script_mode {
                        Resume::Continue
                    } else {
                        Resume::Quit
                    };
                }
            };
            match process_command(interp, self, &cmd) {
                Ok(Some(r)) => return r,
                Ok(None) => continue,
                Err(err) => {
                    if self.trace {
                        eprintln!("error: {err}");
                    } else {
                        self.write_line(&format!("error: {err}"));
                    }
                    if self.script_mode && !self.keep_going {
                        self.fatal = true;
                        return Resume::Quit;
                    }
                }
            }
        }
    }

    fn print_stop(&mut self, pause: &Pause) {
        if self.trace {
            let ev = match &pause.kind {
                PauseKind::Entry => ev_obj(&[
                    ("event", js("stopped")),
                    ("reason", js("entry")),
                    ("fn", js(&pause.fn_name)),
                    ("file", js(&pause.file)),
                    ("line", jn(pause.line)),
                ]),
                PauseKind::Breakpoint { id, hits } => ev_obj(&[
                    ("event", js("breakpoint-hit")),
                    ("id", jn(id)),
                    ("hits", jn(hits)),
                    ("fn", js(&pause.fn_name)),
                    ("file", js(&pause.file)),
                    ("line", jn(pause.line)),
                ]),
                PauseKind::Step => ev_obj(&[
                    ("event", js("step-finished")),
                    ("fn", js(&pause.fn_name)),
                    ("file", js(&pause.file)),
                    ("line", jn(pause.line)),
                ]),
            };
            self.write_event(&ev);
        } else {
            let head = match &pause.kind {
                PauseKind::Entry => {
                    format!("Entered {} at {}:{}", pause.fn_name, pause.file, pause.line)
                }
                PauseKind::Breakpoint { id, hits } => format!(
                    "Breakpoint {id}, {} at {}:{} (hit {hits})",
                    pause.fn_name, pause.file, pause.line
                ),
                PauseKind::Step => format!("{} at {}:{}", pause.fn_name, pause.file, pause.line),
            };
            self.write_line(&head);
            if let Some(src) = &pause.source {
                self.write_line(&format!("{:>4} | {}", pause.line, src));
            }
        }
    }

    /// 键盘驱动的全屏 TUI：raw mode 下直接读取按键，`:` 进入命令行（复用 `process_command`）。
    fn run_raw_tui(&mut self, interp: &mut Interp, pause: &Pause) -> Resume {
        use crate::tui::{enter_raw, read_key, Key};
        let _guard = enter_raw();
        let _ = &_guard;
        let mut stdin = std::io::stdin();
        self.tui_input = None;
        loop {
            self.render_tui(interp, pause);
            let Some(key) = read_key(&mut stdin) else {
                return Resume::Quit;
            };
            if let Some(buf) = self.tui_input.as_mut() {
                match key {
                    Key::Esc => {
                        self.tui_input = None;
                        self.tui_status.clear();
                    }
                    Key::Backspace => {
                        buf.pop();
                    }
                    Key::Enter => {
                        let cmd = self.tui_input.take().unwrap_or_default();
                        let cmd = cmd.trim().to_string();
                        if cmd.is_empty() {
                            continue;
                        }
                        self.tui_status = format!("> {cmd}");
                        match process_command(interp, self, &cmd) {
                            Ok(Some(r)) => return r,
                            Ok(None) => {}
                            Err(e) => self.tui_status = format!("error: {e}"),
                        }
                    }
                    Key::Char(c) => buf.push(c),
                    _ => {}
                }
                continue;
            }
            match key {
                Key::Char('n') | Key::Tab => return Resume::Next,
                Key::Char('s') => return Resume::StepIn,
                Key::Char('c') => return Resume::Continue,
                Key::Char('o') => return Resume::Finish,
                Key::Char('q') | Key::CtrlC => return Resume::Quit,
                Key::Char('b') => {
                    let id = interp.add_line_breakpoint(&pause.file, pause.line, None, None);
                    self.tui_status = format!("Breakpoint {id}: {}:{}", pause.file, pause.line);
                }
                Key::Up | Key::Char('k') => {
                    if self.selected + 1 < interp.frame_count() {
                        self.selected += 1;
                    }
                }
                Key::Down | Key::Char('j') => {
                    if self.selected > 0 {
                        self.selected -= 1;
                    }
                }
                Key::Char(':') | Key::Enter => {
                    self.tui_input = Some(String::new());
                    self.tui_status.clear();
                }
                Key::Char('?') => {
                    self.tui_status =
                        "n/Tab 单步 · s 步入 · c 继续 · o 完成 · b 断点 · ↑↓/kj 帧 · : 命令 · q 退出"
                            .to_string();
                }
                _ => {}
            }
        }
    }

    /// 五窗格 TUI 渲染（源码 / 变量与监视 / 调用栈 / 断点 / 状态与命令）。
    /// 当前为**行命令驱动**原型：暂停时打印整屏，随后仍从输入流读取命令；
    /// 仅在终端上发 ANSI 清屏序列（管道/测试保持纯文本可断言）。
    fn render_tui(&mut self, interp: &mut Interp, pause: &Pause) {
        if self.trace {
            return;
        }
        let head = match &pause.kind {
            PauseKind::Entry => format!(
                "Entered {} at {}:{}",
                pause.fn_name, pause.file, pause.line
            ),
            PauseKind::Breakpoint { id, hits } => format!(
                "Breakpoint {id}, {} at {}:{} (hit {hits})",
                pause.fn_name, pause.file, pause.line
            ),
            PauseKind::Step => format!("{} at {}:{}", pause.fn_name, pause.file, pause.line),
        };
        let frames = interp.frames();
        let cur_frame = frames.iter().find(|f| f.index == self.selected);
        let cur_line = cur_frame.map(|f| f.line).unwrap_or(pause.line);
        let cur_file = cur_frame
            .map(|f| f.file.clone())
            .unwrap_or_else(|| pause.file.clone());
        let window = interp.frame_source_window(self.selected, cur_line, 4);
        let bindings = interp.frame_bindings(self.selected);
        let bp_meta: Vec<(u32, String, u64, Option<String>)> = interp
            .breakpoints()
            .iter()
            .map(|b| (b.id, b.location(), b.hits, b.condition.clone()))
            .collect();
        let bp_lines: Vec<u32> = interp
            .breakpoints()
            .iter()
            .filter_map(|b| match &b.kind {
                linx_eval::BreakKind::Line { line, .. } => Some(*line),
                _ => None,
            })
            .collect();

        // 变量 / 监视（求值走同一调试内核）
        let mut right: Vec<String> = Vec::new();
        if bindings.is_empty() {
            right.push("  (no locals)".to_string());
        } else {
            for b in &bindings {
                right.push(format!(
                    "  {}: {} = {}{}",
                    b.name,
                    b.type_name,
                    b.value,
                    if b.mutable { "  (var)" } else { "" }
                ));
            }
        }
        if !self.watches.is_empty() {
            right.push("  -- watch --".to_string());
            let watches = self.watches.clone();
            let selected = self.selected;
            for (id, expr) in watches {
                let line = match interp.eval_in_frame(selected, &expr, self.allow_call) {
                    Ok(v) => format!("  watch {id}: {expr} = {v}"),
                    Err(e) => format!("  watch {id}: {expr} = <error: {e}>"),
                };
                right.push(line);
            }
        }

        // 源码（当前行 ▶、断点 ●）
        let mut left: Vec<String> = Vec::new();
        for (ln, text) in &window {
            let mark = if *ln == cur_line {
                "▶"
            } else if bp_lines.contains(ln) {
                "●"
            } else {
                " "
            };
            left.push(format!("{mark} {ln:>4} | {text}"));
        }
        if left.is_empty() {
            left.push("  (no source)".to_string());
        }

        let stack: Vec<String> = frames
            .iter()
            .map(|f| {
                let mark = if f.index == self.selected { "▶" } else { " " };
                format!(
                    "{mark} #{} {} [{}] {}:{}",
                    f.index, f.fn_name, f.tier, f.file, f.line
                )
            })
            .collect();
        let breaks: Vec<String> = if bp_meta.is_empty() {
            vec!["  (none)".to_string()]
        } else {
            bp_meta
                .iter()
                .map(|(id, loc, hits, cond)| {
                    let mut s = format!("  ● {id} {loc} hits={hits}");
                    if let Some(c) = cond {
                        s.push_str(&format!(" if {c}"));
                    }
                    s
                })
                .collect()
        };

        let (lw, rw) = (54usize, 36usize);
        let bar = |l: char, m: char, r: char| {
            format!(
                "{l}{}{m}{}{r}",
                "─".repeat(lw + 2),
                "─".repeat(rw + 2)
            )
        };
        let row = |l: &str, r: &str| {
            format!(
                "│ {} │ {} │",
                pad_display(l, lw),
                pad_display(r, rw)
            )
        };
        let mut out: Vec<String> = Vec::new();
        out.push(bar('┌', '┬', '┐'));
        out.push(row(
            &format!("源码 · {cur_file}:{cur_line}"),
            "变量 / 监视",
        ));
        out.push(bar('├', '┼', '┤'));
        let top_rows = left.len().max(right.len());
        for i in 0..top_rows {
            out.push(row(
                left.get(i).map(|s| s.as_str()).unwrap_or(""),
                right.get(i).map(|s| s.as_str()).unwrap_or(""),
            ));
        }
        out.push(bar('├', '┼', '┤'));
        out.push(row("调用栈", "断点"));
        let bot_rows = stack.len().max(breaks.len());
        for i in 0..bot_rows {
            out.push(row(
                stack.get(i).map(|s| s.as_str()).unwrap_or(""),
                breaks.get(i).map(|s| s.as_str()).unwrap_or(""),
            ));
        }
        out.push(bar('└', '┴', '┘'));

        let clear = if std::io::stdout().is_terminal() {
            "\x1b[2J\x1b[H"
        } else {
            ""
        };
        let mut buf = String::new();
        buf.push_str(clear);
        for l in &out {
            buf.push_str(l);
            buf.push('\n');
        }
        buf.push_str(&format!("{head}\n"));
        let footer = if let Some(inp) = &self.tui_input {
            format!(":{inp}█")
        } else if !self.tui_status.is_empty() {
            format!("{}  |  n/Tab 单步 · s 步入 · c 继续 · b 断点 · ↑↓ 帧 · : 命令 · q 退出", self.tui_status)
        } else if self.raw_tui {
            "n/Tab 单步 · s 步入 · c 继续 · o 完成 · b 断点 · ↑↓/kj 帧 · : 命令 · ? 帮助 · q 退出".to_string()
        } else {
            "命令 (help 查看；continue/next/step/print/locals/bt/list/quit): ".to_string()
        };
        buf.push_str(&footer);
        buf.push('\n');
        let _ = write!(self.out, "{buf}");
        let _ = self.out.flush();
    }
}

/// 按近似显示宽度（CJK 记 2 列）截断/补齐到 `width`。
fn pad_display(s: &str, width: usize) -> String {
    let mut out = String::new();
    let mut w = 0usize;
    for c in s.chars() {
        let cw = if (c as u32) >= 0x2E80 { 2 } else { 1 };
        if w + cw > width {
            break;
        }
        out.push(c);
        w += cw;
    }
    while w < width {
        out.push(' ');
        w += 1;
    }
    out
}

// ------------------------------- 命令实现 -------------------------------

fn process_command(
    interp: &mut Interp,
    sess: &mut Session,
    line: &str,
) -> Result<Option<Resume>, String> {
    let (cmd, rest) = match line.split_once(char::is_whitespace) {
        Some((c, r)) => (c, r.trim()),
        None => (line, ""),
    };
    match cmd {
        "break" | "b" => {
            let (file, ln, cond, hit) = parse_break_args(rest)?;
            let id = interp.add_line_breakpoint(&file, ln, cond.clone(), hit);
            let mut msg = format!("Breakpoint {id}: {file}:{ln}");
            if let Some(c) = &cond {
                msg.push_str(&format!(" if {c}"));
            }
            if let Some(h) = hit {
                msg.push_str(&format!(" (hit {h})"));
            }
            sess.write_line(&msg);
            Ok(None)
        }
        "break-fn" | "bf" => {
            if rest.is_empty() {
                return Err("用法: break-fn <name>".to_string());
            }
            let name = rest.split_whitespace().next().unwrap_or(rest);
            let id = interp.add_fn_breakpoint(name);
            sess.write_line(&format!("Breakpoint {id}: fn {name}"));
            Ok(None)
        }
        "delete" | "d" => {
            if rest == "all" {
                interp.clear_breakpoints();
                sess.write_line("Deleted all breakpoints");
                Ok(None)
            } else {
                let id: u32 = rest
                    .parse()
                    .map_err(|_| format!("用法: delete <id>|all（得到 `{rest}`）"))?;
                if interp.delete_breakpoint(id) {
                    sess.write_line(&format!("Deleted breakpoint {id}"));
                    Ok(None)
                } else {
                    Err(format!("没有编号为 {id} 的断点"))
                }
            }
        }
        "list-breaks" | "bl" => {
            let lines: Vec<String> = interp
                .breakpoints()
                .iter()
                .map(|b| {
                    let mut s = format!("{}  {}  hits={}", b.id, b.location(), b.hits);
                    if let Some(c) = &b.condition {
                        s.push_str(&format!("  if {c}"));
                    }
                    if let Some(h) = b.hit_target {
                        s.push_str(&format!("  hit {h}"));
                    }
                    s
                })
                .collect();
            if lines.is_empty() {
                sess.write_line("No breakpoints.");
            } else {
                for l in lines {
                    sess.write_line(&l);
                }
            }
            Ok(None)
        }
        "continue" | "c" => {
            if !rest.is_empty() {
                let _: u32 = rest
                    .parse()
                    .map_err(|_| format!("用法: continue [n]（得到 `{rest}`）"))?;
            }
            Ok(Some(Resume::Continue))
        }
        "next" | "n" => Ok(Some(Resume::Next)),
        "step" | "s" => Ok(Some(Resume::StepIn)),
        "finish" | "o" => Ok(Some(Resume::Finish)),
        "until" | "u" => {
            let (file, ln) = parse_loc(rest)?;
            Ok(Some(Resume::Until { file, line: ln }))
        }
        "print" | "p" => {
            if rest.is_empty() {
                return Err("用法: print <expr>".to_string());
            }
            let (expr, debug_fmt) = parse_print_expr(rest);
            let out = if debug_fmt {
                interp.eval_in_frame_debug(sess.selected, &expr, sess.allow_call)
            } else {
                interp.eval_in_frame(sess.selected, &expr, sess.allow_call)
            };
            match out {
                Ok(v) => {
                    if sess.trace {
                        let ev = ev_obj(&[
                            ("event", js("eval")),
                            ("expr", js(&expr)),
                            ("value", js(&v)),
                        ]);
                        sess.write_event(&ev);
                    } else {
                        sess.write_line(&v);
                    }
                    Ok(None)
                }
                Err(e) => Err(format!("求值失败: {e}")),
            }
        }
        "locals" | "args" => {
            let want_params = cmd == "args";
            let bindings = interp.frame_bindings(sess.selected);
            let filtered: Vec<_> = bindings
                .into_iter()
                .filter(|b| b.is_param == want_params)
                .collect();
            if filtered.is_empty() {
                sess.write_line(if want_params {
                    "(no args)"
                } else {
                    "(no locals)"
                });
            } else {
                for b in filtered {
                    let mut line = format!("{}: {} = {}", b.name, b.type_name, b.value);
                    if b.mutable {
                        line.push_str("  (var)");
                    }
                    sess.write_line(&line);
                }
            }
            Ok(None)
        }
        "backtrace" | "bt" => {
            for f in interp.frames() {
                let mark = if f.index == sess.selected { ">" } else { " " };
                sess.write_line(&format!(
                    "{mark} #{}  {}  [{}]  at {}:{}",
                    f.index, f.fn_name, f.tier, f.file, f.line
                ));
            }
            Ok(None)
        }
        "frame" => {
            let n: usize = rest
                .parse()
                .map_err(|_| format!("用法: frame <n>（得到 `{rest}`）"))?;
            if n >= interp.frame_count() {
                return Err(format!("没有帧 #{n}（共 {} 帧）", interp.frame_count()));
            }
            sess.selected = n;
            sess.write_line(&format!("Switched to frame #{n}"));
            Ok(None)
        }
        "up" => {
            if sess.selected + 1 >= interp.frame_count() {
                return Err("已经在最外层帧".to_string());
            }
            sess.selected += 1;
            sess.write_line(&format!("Switched to frame #{}", sess.selected));
            Ok(None)
        }
        "down" => {
            if sess.selected == 0 {
                return Err("已经在最内层帧".to_string());
            }
            sess.selected -= 1;
            sess.write_line(&format!("Switched to frame #{}", sess.selected));
            Ok(None)
        }
        "watch" | "w" => {
            if rest.is_empty() {
                return Err("用法: watch <expr>".to_string());
            }
            if linx_syntax::parse_expr(rest).is_err() {
                return Err(format!("监视表达式无法解析: `{rest}`"));
            }
            sess.next_watch += 1;
            let id = sess.next_watch;
            sess.watches.push((id, rest.to_string()));
            sess.write_line(&format!("Watch {id}: {rest}"));
            Ok(None)
        }
        "unwatch" => {
            let id: u32 = rest.parse().map_err(|_| "用法: unwatch <id>".to_string())?;
            let before = sess.watches.len();
            sess.watches.retain(|(i, _)| *i != id);
            if sess.watches.len() == before {
                Err(format!("没有编号为 {id} 的监视"))
            } else {
                sess.write_line(&format!("Unwatched {id}"));
                Ok(None)
            }
        }
        "list" | "l" => {
            let radius: u32 = if rest.is_empty() {
                5
            } else {
                rest.parse()
                    .map_err(|_| format!("用法: list [n]（得到 `{rest}`）"))?
            };
            let frames = interp.frames();
            let cur = frames.iter().find(|f| f.index == sess.selected);
            let center = match cur {
                Some(f) => f.line,
                None => {
                    sess.write_line("(no source)");
                    return Ok(None);
                }
            };
            let win = interp.frame_source_window(sess.selected, center, radius);
            if win.is_empty() {
                sess.write_line("(no source)");
                return Ok(None);
            }
            for (ln, text) in win {
                let mark = if ln == center { ">" } else { " " };
                sess.write_line(&format!("{mark} {:>4} | {}", ln, text));
            }
            Ok(None)
        }
        "gc-stats" => {
            let g = interp.gc_counters();
            sess.write_line(&format!(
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
            ));
            Ok(None)
        }
        "help" | "h" => {
            for l in HELP_LINES {
                sess.write_line(l);
            }
            Ok(None)
        }
        "quit" | "q" => Ok(Some(Resume::Quit)),
        other => Err(format!("未知命令 `{other}`（输入 help 查看命令）")),
    }
}

const HELP_LINES: &[&str] = &[
    "命令（简写）：",
    "  break <file>:<line> [if <cond>] [--hit N]   (b)   设置行断点",
    "  break-fn <name>                            (bf)  函数入口断点",
    "  delete <id>|all                            (d)   删除断点",
    "  list-breaks                                (bl)  列出断点",
    "  continue [n]                               (c)   继续运行",
    "  next                                       (n)   步过",
    "  step                                       (s)   步入",
    "  finish                                     (o)   运行到当前帧返回",
    "  until <file>:<line>                        (u)   运行到指定行",
    "  print <expr>                               (p)   在当前帧求值并打印（支持 {expr:?}）",
    "  locals / args                                    列出局部变量 / 参数",
    "  backtrace                                  (bt)  调用栈",
    "  frame <n> / up / down                            切换当前帧",
    "  watch <expr> / unwatch <id>                (w)   监视表达式",
    "  list [n]                                   (l)   显示当前行附近源码",
    "  gc-stats                                         显示 GC 统计",
    "  help / quit                                (h/q) 帮助 / 退出",
];

// ------------------------------- 解析辅助 -------------------------------

/// 解析 `<file>:<line>`（从右侧找最后一个冒号，兼容 Windows 盘符路径）。
fn parse_loc(s: &str) -> Result<(String, u32), String> {
    let (file, line_s) = s
        .rsplit_once(':')
        .ok_or_else(|| format!("位置 `{s}` 应为 <file>:<line>"))?;
    if file.is_empty() {
        return Err(format!("位置 `{s}` 缺少文件名"));
    }
    let line: u32 = line_s
        .parse()
        .map_err(|_| format!("位置 `{s}` 的行号不是数字"))?;
    if line == 0 {
        return Err("行号必须从 1 开始".to_string());
    }
    Ok((file.to_string(), line))
}

/// 解析 `break` 的参数：`<file>:<line> [--hit N] [if <cond>]`。
fn parse_break_args(rest: &str) -> Result<(String, u32, Option<String>, Option<u64>), String> {
    let mut parts = rest.split_whitespace();
    let loc = parts
        .next()
        .ok_or_else(|| "用法: break <file>:<line> [if <cond>] [--hit N]".to_string())?;
    let (file, line) = parse_loc(loc)?;
    let toks: Vec<&str> = parts.collect();
    let mut cond = None;
    let mut hit = None;
    let mut i = 0;
    while i < toks.len() {
        if toks[i] == "--hit" {
            let n = toks
                .get(i + 1)
                .ok_or_else(|| "--hit 需要一个正整数".to_string())?;
            let n: u64 = n
                .parse()
                .map_err(|_| format!("--hit 的值 `{n}` 不是正整数"))?;
            if n == 0 {
                return Err("--hit 必须 >= 1".to_string());
            }
            hit = Some(n);
            i += 2;
        } else if toks[i] == "if" {
            let c = toks[i + 1..].join(" ");
            if c.trim().is_empty() {
                return Err("if 后面缺少条件表达式".to_string());
            }
            if linx_syntax::parse_expr(&c).is_err() {
                return Err(format!("条件表达式无法解析: `{c}`"));
            }
            cond = Some(c);
            break;
        } else {
            return Err(format!(
                "无法识别的参数 `{}`（用法: break <file>:<line> [if <cond>] [--hit N]）",
                toks[i]
            ));
        }
    }
    Ok((file, line, cond, hit))
}

/// `print` 的 `{expr}` / `{expr:?}` 写法：返回 (表达式, 是否 debug 格式)。
fn parse_print_expr(rest: &str) -> (String, bool) {
    let t = rest.trim();
    if t.starts_with('{') && t.ends_with('}') && t.len() >= 2 {
        let inner = &t[1..t.len() - 1];
        if let Some(e) = inner.strip_suffix(":?") {
            return (e.trim().to_string(), true);
        }
        return (inner.trim().to_string(), false);
    }
    (t.to_string(), false)
}

// ------------------------------- JSON 辅助 -------------------------------

fn json_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

fn js(s: &str) -> String {
    format!("\"{}\"", json_escape(s))
}

fn jn(n: impl ToString) -> String {
    n.to_string()
}

fn ev_obj(pairs: &[(&str, String)]) -> String {
    let mut s = String::from("{");
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push('"');
        s.push_str(k);
        s.push_str("\":");
        s.push_str(v);
    }
    s.push('}');
    s
}
