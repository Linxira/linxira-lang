//! `linx repl`：交互式顶层求值（持久绑定 + 顶层条目定义 + 多行输入 + `:load`/`:history`/`:complete`）。
//!
//! 与 `linx run` 共用 `linx-eval::Interp`；stdin 非终端（管道/测试）时不打印提示符。

use std::io::{self, BufRead, IsTerminal, Write};
use std::process::ExitCode;

use linx_eval::{Interp, ReplReply};

const REPL_KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "else", "enum", "false", "fn", "for", "if", "impl",
    "import", "in", "let", "loop", "match", "module", "mut", "pub", "return", "self", "spec",
    "static", "struct", "trait", "true", "type", "unsafe", "var", "while",
];

pub(crate) fn cmd_repl(args: &[String]) -> ExitCode {
    let mut gc = "mark-sweep".to_string();
    let mut gc_explicit = false;
    let mut gc_stats = false;
    let mut script: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if let Some(v) = a.strip_prefix("--gc=") {
            gc = v.to_string();
            gc_explicit = true;
        } else if a == "--gc-stats" {
            gc_stats = true;
        } else if a == "--script" {
            let Some(p) = args.get(i + 1) else {
                eprintln!("error: `--script` 缺少文件路径\n\n用法: linx repl [--gc=...] [--gc-stats] [--script <file>]");
                return ExitCode::from(2);
            };
            script = Some(p.clone());
            i += 1;
        } else if a.starts_with("--") {
            eprintln!("error: 未知参数 `{a}`\n\n用法: linx repl [--gc=mark-sweep|generational|incremental|off] [--gc-stats] [--script <file>]");
            return ExitCode::from(2);
        } else {
            eprintln!("error: 未知参数 `{a}`（REPL 不接受直接执行文件；请用 linx run）");
            return ExitCode::from(2);
        }
        i += 1;
    }

    if !gc_explicit {
        if let Some(cfg) = crate::config::gc_from_dir(std::path::Path::new(".")) {
            gc = cfg;
        }
    }
    let mut interp = match Interp::with_gc(&gc) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let mut history: Vec<String> = Vec::new();

    if let Some(path) = &script {
        let src = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: 无法读取 {path}: {e}");
                return ExitCode::from(2);
            }
        };
        feed_source(&mut interp, &src, &mut history);
    } else {
        let stdin = io::stdin();
        let interactive = stdin.is_terminal();
        let mut reader = stdin.lock();
        let mut buf = String::new();
        loop {
            if interactive {
                print!("{}", if buf.is_empty() { "linx> " } else { "  ...> " });
                let _ = io::stdout().flush();
            }
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if buf.is_empty() {
                        let t = line.trim();
                        if t.is_empty() {
                            continue;
                        }
                        if t.starts_with(':') {
                            if handle_line(&mut interp, t, &mut history) {
                                break;
                            }
                            continue;
                        }
                    }
                    buf.push_str(&line);
                    if needs_more(&buf) {
                        continue;
                    }
                    let quit = handle_line(&mut interp, &buf, &mut history);
                    buf.clear();
                    if quit {
                        break;
                    }
                }
                Err(e) => {
                    eprintln!("error: 读取输入失败：{e}");
                    return ExitCode::from(1);
                }
            }
        }
        if !buf.trim().is_empty() {
            handle_line(&mut interp, &buf, &mut history);
        }
    }

    if gc_stats {
        let g = interp.gc_counters();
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
    ExitCode::SUCCESS
}

/// 按行喂入一段源码（供 `--script` 与 `:load`），支持多行续行与 `:` 命令。
fn feed_source(interp: &mut Interp, src: &str, history: &mut Vec<String>) {
    let mut buf = String::new();
    for line in src.lines() {
        if buf.is_empty() {
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            if t.starts_with(':') {
                if handle_line(interp, t, history) {
                    return;
                }
                continue;
            }
        }
        buf.push_str(line);
        buf.push('\n');
        if needs_more(&buf) {
            continue;
        }
        let quit = handle_line(interp, &buf, history);
        buf.clear();
        if quit {
            return;
        }
    }
    if !buf.trim().is_empty() {
        handle_line(interp, &buf, history);
    }
}

/// 粗略判断输入是否未完成（未闭合的 `{`/`(`/`[` 或字符串，忽略注释与字符串内部）。
fn needs_more(src: &str) -> bool {
    let chars: Vec<char> = src.chars().collect();
    let mut stack: Vec<char> = Vec::new();
    let mut in_str = false;
    let mut escaped = false;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' | '(' | '[' => stack.push(c),
            '}' | ')' | ']' => {
                if !stack.is_empty() {
                    stack.pop();
                }
            }
            _ => {}
        }
        i += 1;
    }
    in_str || !stack.is_empty()
}

/// 处理一段输入；返回 `true` 表示退出 REPL。
fn handle_line(interp: &mut Interp, line: &str, history: &mut Vec<String>) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return false;
    }
    match t {
        ":q" | ":quit" | ":exit" => return true,
        ":help" | ":h" => {
            print_help();
            return false;
        }
        ":vars" | ":env" => {
            let binds = interp.repl_bindings();
            if binds.is_empty() {
                println!("(no bindings)");
            } else {
                for b in binds {
                    println!("{b}");
                }
            }
            return false;
        }
        ":clear" => {
            interp.repl_clear();
            println!("bindings cleared");
            return false;
        }
        ":gc" => {
            interp.repl_gc();
            let g = interp.gc_counters();
            println!(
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
            return false;
        }
        ":history" => {
            if history.is_empty() {
                println!("(no history)");
            } else {
                for (i, h) in history.iter().enumerate() {
                    println!("{:>3}  {}", i + 1, h.replace('\n', " ").trim());
                }
            }
            return false;
        }
        _ => {}
    }
    if let Some(rest) = t.strip_prefix(":load") {
        let path = rest.trim();
        if path.is_empty() {
            eprintln!("error: 用法: :load <file>");
            return false;
        }
        match std::fs::read_to_string(path) {
            Ok(src) => {
                history.push(t.to_string());
                println!("loaded {path}");
                feed_source(interp, &src, history);
            }
            Err(e) => eprintln!("error: 无法读取 {path}: {e}"),
        }
        return false;
    }
    if let Some(rest) = t.strip_prefix(":complete") {
        let prefix = rest.trim();
        let mut names: Vec<String> = Vec::new();
        for b in interp.repl_bindings() {
            if let Some(name) = b.split(" = ").next() {
                names.push(name.to_string());
            }
        }
        for k in REPL_KEYWORDS {
            names.push(k.to_string());
        }
        names.sort();
        names.dedup();
        let matches: Vec<&String> = names
            .iter()
            .filter(|n| n.starts_with(prefix))
            .collect();
        if matches.is_empty() {
            println!("(no matches)");
        } else {
            let joined: Vec<&str> = matches.iter().map(|s| s.as_str()).collect();
            println!("{}", joined.join(" "));
        }
        return false;
    }
    history.push(t.to_string());
    match interp.repl_eval(t) {
        Ok(ReplReply {
            output,
            value,
            defined,
        }) => {
            if !output.is_empty() {
                print!("{output}");
                if !output.ends_with('\n') {
                    println!();
                }
            }
            if let Some(v) = value {
                println!("{v}");
            }
            if !defined.is_empty() {
                println!("defined: {}", defined.join(", "));
            }
        }
        Err(e) => eprintln!("error: {e}"),
    }
    false
}

fn print_help() {
    println!(
        "REPL 命令：\n  :vars / :env      列出当前绑定\n  :clear            清空绑定（已定义函数/类型保留）\n  :gc               主动回收一次并显示 GC 统计\n  :load <file>      读取并执行脚本文件（支持多行续行与命令）\n  :history          显示本次会话的输入历史\n  :complete <前缀>  列出匹配的绑定名与关键字\n  :help / :h        本帮助\n  :q / :quit / :exit  退出\n\n输入：语句（let/var/赋值）、表达式（自动打印值）、或顶层条目（fn/struct/enum/trait/impl/const/static/type/spec/lemma）；未闭合的括号/字符串会自动续行（...>）"
    );
}
