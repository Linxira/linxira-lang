//! 项目配置 `linx.toml` 的最小读取（零第三方依赖）。
//!
//! 当前支持 `[runtime] gc = "mark-sweep" | "generational" | "incremental" | "off"`（也接受顶层
//! `gc = ...`）。`linx run` / `linx repl` / `linx debug` 在未显式传 `--gc=` 时使用它；
//! `.lin` 仍固定无 GC（配置不改变档位语义）。

use std::path::{Path, PathBuf};

/// 从目录向上查找最近的 `linx.toml` 并读取 `gc` 策略。
pub fn gc_from_dir(dir: &Path) -> Option<String> {
    let path = find_up(dir)?;
    let src = std::fs::read_to_string(path).ok()?;
    parse_gc(&src)
}

/// 从目标文件所在目录向上查找 `linx.toml` 的 `gc` 策略。
pub fn gc_default(file: &str) -> Option<String> {
    let p = Path::new(file);
    let start = if p.is_dir() {
        p
    } else {
        match p.parent() {
            Some(d) if !d.as_os_str().is_empty() => d,
            _ => Path::new("."),
        }
    };
    gc_from_dir(start)
}

fn find_up(start: &Path) -> Option<PathBuf> {
    let mut cur = if start.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        start.to_path_buf()
    };
    loop {
        let cfg = cur.join("linx.toml");
        if cfg.is_file() {
            return Some(cfg);
        }
        if !cur.pop() {
            break;
        }
    }
    None
}

fn parse_gc(src: &str) -> Option<String> {
    let mut section = String::new();
    let mut gc: Option<String> = None;
    for raw in src.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_lowercase();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().to_lowercase();
        let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
        if matches!(key.as_str(), "gc" | "strategy")
            && (section.is_empty() || section == "runtime" || section == "gc")
        {
            gc = Some(val);
        }
    }
    gc
}
