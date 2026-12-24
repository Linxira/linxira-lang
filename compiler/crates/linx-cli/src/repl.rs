//! `linx repl`：交互式顶层求值（持久绑定 + 顶层条目定义 + 最小内省命令）。
//!
//! 与 `linx run` 共用 `linx-eval::Interp`；stdin 非终端（管道/测试）时不打印提示符。

use std::io::{self, BufRead, IsTerminal, Write};
use std::process::ExitCode;

use linx_eval::{Interp, ReplReply};

pub(crate) fn cmd_repl(args: &[String]) -> ExitCode {
    let mut gc = "mark-sweep".to_string();
    let mut gc_stats = false;
    let mut script: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if let Some(v) = a.strip_prefix("--gc=") {
            gc = v.to_string();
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
            eprintln!("error: 未知参数 `{a}`\n\n用法: linx repl [--gc=mark-sweep|generational|off] [--gc-stats] [--script <file>]");
            return ExitCode::from(2);
        } else {
            eprintln!("error: 未知参数 `{a}`（REPL 不接受直接执行文件；请用 linx run）");
            return ExitCode::from(2);
        }
        i += 1;
    }

    let mut interp = match Interp::with_gc(&gc) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };

    if let Some(path) = &script {
        let src = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: 无法读取 {path}: {e}");
                return ExitCode::from(2);
            }
        };
        for line in src.lines() {
            if handle_line(&mut interp, line) {
                break;
            }
        }
    } else {
        let stdin = io::stdin();
        let interactive = stdin.is_terminal();
        let mut reader = stdin.lock();
        let mut prompt = interactive;
        loop {
            if prompt {
                print!("linx> ");
                let _ = io::stdout().flush();
            }
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if handle_line(&mut interp, &line) {
                        break;
                    }
                }
                Err(e) => {
                    eprintln!("error: 读取输入失败：{e}");
                    return ExitCode::from(1);
                }
            }
            prompt = interactive;
        }
    }

    if gc_stats {
        let g = interp.gc_counters();
        eprintln!(
            "[gc] policy={} collections={} minor={} major={} promoted={} collected={} live={} bytes={} allocs={}",
            g.policy,
            g.collections,
            g.minor_collections,
            g.major_collections,
            g.promoted,
            g.collected,
            g.live_objects,
            g.bytes_live,
            g.total_allocs
        );
    }
    ExitCode::SUCCESS
}

/// 处理一行输入；返回 `true` 表示退出 REPL。
fn handle_line(interp: &mut Interp, line: &str) -> bool {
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
                "[gc] policy={} collections={} minor={} major={} promoted={} collected={} live={} bytes={} allocs={}",
                g.policy,
                g.collections,
                g.minor_collections,
                g.major_collections,
                g.promoted,
                g.collected,
                g.live_objects,
                g.bytes_live,
                g.total_allocs
            );
            return false;
        }
        _ => {}
    }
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
        "REPL 命令：\n  :vars / :env   列出当前绑定\n  :clear         清空绑定（已定义函数/类型保留）\n  :gc            主动回收一次并显示 GC 统计\n  :help / :h     本帮助\n  :q / :quit / :exit  退出\n\n输入：语句（let/var/赋值）、表达式（自动打印值）、或顶层条目（fn/struct/enum/trait/impl/const/static/type/spec/lemma）"
    );
}
