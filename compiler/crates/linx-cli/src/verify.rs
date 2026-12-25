//! `linx verify`：`proved` 数学验证与 `.lin` 内核档验收报告。
//!
//! 前端复用 `analyze_source`（语法 + 规则 + 类型 + `.lin` 借用检查），
//! 数学义务交由 `linx-prove` 的线性整数算术决策过程裁决；
//! `admit` 与假设的循环不变式进入信任账本，不伪装为已证明。

use std::process::ExitCode;

use crate::json::Json;
use linx_syntax::ast::AttrArg;
use crate::{analyze_source, print_diags};
use linx_prove::{verify_module, Status};

fn json_obligation(file: &str, o: &linx_prove::Obligation) -> Json {
    Json::obj(vec![
        ("file", Json::Str(file.to_string())),
        ("owner", Json::Str(o.owner.clone())),
        ("kind", Json::Str(o.kind.clone())),
        ("status", Json::Str(o.status.as_str().to_string())),
        (
            "code",
            Json::Str(
                match o.status {
                    Status::Failed => "E-PROVE-UNPROVED",
                    Status::Unsupported => "E-PROVE-UNSUPPORTED",
                    Status::Admitted => "E-PROVE-ADMITTED",
                    Status::Proved => "E-PROVE-OK",
                }
                .to_string(),
            ),
        ),
        ("line", Json::Int(o.line as i64)),
        ("detail", Json::Str(o.detail.clone())),
    ])
}

pub fn cmd_verify(args: &[String]) -> ExitCode {
    let mut format = "text";
    let mut files: Vec<String> = Vec::new();
    for a in args {
        if let Some(v) = a.strip_prefix("--format=") {
            match v {
                "text" | "json" => format = v,
                other => {
                    eprintln!("error: 未知输出格式 `{other}`（只允许 text / json）\n\n用法: linx verify [--format=text|json] <文件.lin|.linx>...");
                    return ExitCode::from(2);
                }
            }
        } else if a.starts_with("--") {
            eprintln!("error: 未知参数 `{a}`\n\n用法: linx verify [--format=text|json] <文件.lin|.linx>...");
            return ExitCode::from(2);
        } else {
            files.push(a.clone());
        }
    }
    if files.is_empty() {
        eprintln!("error: 缺少文件路径\n\n用法: linx verify [--format=text|json] <文件.lin|.linx>...");
        return ExitCode::from(2);
    }

    let mut failed = false;
    let mut json_items: Vec<Json> = Vec::new();
    for file in &files {
        let src = match std::fs::read_to_string(file) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: 无法读取 {file}: {e}");
                failed = true;
                continue;
            }
        };
        let diags = analyze_source(file, &src);
        if !diags.is_empty() {
            if format == "json" {
                for d in &diags {
                    json_items.push(Json::obj(vec![
                        ("file", Json::Str(file.clone())),
                        ("line", Json::Int(d.line as i64)),
                        ("col", Json::Int(d.col as i64)),
                        ("severity", Json::Str("error".to_string())),
                        ("code", Json::Str(d.code.to_string())),
                        ("message", Json::Str(d.message.clone())),
                    ]));
                }
            } else {
                print_diags(file, &diags);
            }
            failed = true;
            continue;
        }
        let module = match linx_syntax::parse(&src) {
            Ok(m) => m,
            Err(d) => {
                eprintln!("error[E-PARSE] {file}:{}: {}", d.line, d.message);
                failed = true;
                continue;
            }
        };
        let tier = module
            .attrs
            .iter()
            .find(|a| a.name == "tier")
            .and_then(|a| a.args.first())
            .map(|a| match a {
                AttrArg::Name(n) => n.clone(),
                other => format!("{other:?}"),
            })
            .unwrap_or_else(|| "base".to_string());
        let report = verify_module(&module);
        let (proved, admitted, fail_count, unsupported) = report.counts();
        let ok = report.ok();
        if !ok {
            failed = true;
        }
        if format == "json" {
            json_items.push(Json::obj(vec![
                ("file", Json::Str(file.clone())),
                ("tier", Json::Str(tier)),
                ("ok", Json::Bool(ok)),
                ("proved", Json::Int(proved as i64)),
                ("admitted", Json::Int(admitted as i64)),
                ("failed", Json::Int(fail_count as i64)),
                ("unsupported", Json::Int(unsupported as i64)),
                (
                    "obligations",
                    Json::Arr(report.obligations.iter().map(|o| json_obligation(file, o)).collect()),
                ),
                (
                    "trustLedger",
                    Json::Arr(report.trust_ledger.iter().map(|s| Json::Str(s.clone())).collect()),
                ),
            ]));
        } else {
            println!(
                "{file}: tier={tier} proved={proved} admitted={admitted} failed={fail_count} unsupported={unsupported}"
            );
            for o in &report.obligations {
                if matches!(o.status, Status::Proved) {
                    continue;
                }
                println!(
                    "  [{} E-PROVE-{}] {}::{} (line {}){}",
                    o.status.as_str(),
                    match o.status {
                        Status::Failed => "UNPROVED",
                        Status::Unsupported => "UNSUPPORTED",
                        Status::Admitted => "ADMITTED",
                        Status::Proved => "OK",
                    },
                    o.owner,
                    o.kind,
                    o.line,
                    if o.detail.is_empty() {
                        String::new()
                    } else {
                        format!(" — {}", o.detail)
                    }
                );
            }
            for entry in &report.trust_ledger {
                println!("  trust: {entry}");
            }
            if ok {
                println!("ok {file}");
            } else {
                println!("FAILED {file}");
            }
        }
    }
    if format == "json" {
        println!("{}", Json::Arr(json_items).to_string());
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
