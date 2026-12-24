//! `linx lsp`：最小 LSP 服务器（stdio JSON-RPC 2.0，零第三方依赖）。
//!
//! 与 CLI 共用同一套前端（`analyze_source`）：语法 + 扩展名/层级/单向导入规则 + 类型检查。
//! 已实现：initialize / didOpen / didChange / didClose / publishDiagnostics /
//! hover（生效层级及其来源、函数签名）/ definition（同模块与直接 import 的 pub 函数）/
//! shutdown / exit。

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use linx_syntax::ast::*;
use linx_syntax::parse;

use crate::json::{self, Json};
use crate::{analyze_source, module_info, Diag, ModuleInfo};

const SERVER_NAME: &str = "linx-lsp";
const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) fn cmd_lsp(args: &[String]) -> ExitCode {
    for a in args {
        if a == "--stdio" {
            continue;
        }
        eprintln!("error: 未知参数 `{a}`\n\n用法: linx lsp [--stdio]");
        return ExitCode::from(2);
    }
    match serve() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error[E-LSP] {e}");
            ExitCode::from(1)
        }
    }
}

fn serve() -> Result<(), String> {
    let stdin = io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut writer = stdout.lock();
    let mut server = Server::default();

    loop {
        let raw = match read_message(&mut reader)? {
            Some(m) => m,
            None => break,
        };
        let msg = match json::parse(&raw) {
            Ok(v) => v,
            Err(e) => {
                let reply = error_reply(Json::Null, -32700, &format!("JSON 解析失败：{e}"));
                write_message(&mut writer, &reply)?;
                continue;
            }
        };
        match server.handle(msg) {
            Outcome::Send(v) => write_message(&mut writer, &v)?,
            Outcome::None => {}
            Outcome::Exit => break,
        }
    }
    Ok(())
}

fn read_message<R: BufRead>(reader: &mut R) -> Result<Option<String>, String> {
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("读取 stdin 失败：{e}"))?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((key, value)) = trimmed.split_once(':') {
            if key.trim().eq_ignore_ascii_case("Content-Length") {
                content_length = value.trim().parse::<usize>().ok();
            }
        }
    }
    let len = content_length.ok_or_else(|| "LSP 消息缺少 Content-Length 头".to_string())?;
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .map_err(|e| format!("读取 LSP 消息体失败：{e}"))?;
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| "LSP 消息体不是合法 UTF-8".to_string())
}

fn write_message<W: Write>(writer: &mut W, msg: &Json) -> Result<(), String> {
    let body = msg.to_string();
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)
        .map_err(|e| format!("写入 stdout 失败：{e}"))?;
    writer
        .flush()
        .map_err(|e| format!("刷新 stdout 失败：{e}"))
}

enum Outcome {
    Send(Json),
    None,
    Exit,
}

#[derive(Default)]
struct Server {
    /// uri → 当前缓冲区文本（未保存的编辑覆盖磁盘内容）。
    docs: HashMap<String, String>,
    shutdown: bool,
}

impl Server {
    fn handle(&mut self, msg: Json) -> Outcome {
        let method = msg.get("method").and_then(Json::as_str).unwrap_or("");
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(Json::Null);

        match method {
            "initialize" => Outcome::Send(reply(
                id.unwrap_or(Json::Null),
                Json::obj(vec![
                    (
                        "capabilities",
                        Json::obj(vec![
                            ("textDocumentSync", Json::Int(1)),
                            ("hoverProvider", Json::Bool(true)),
                            ("definitionProvider", Json::Bool(true)),
                        ]),
                    ),
                    (
                        "serverInfo",
                        Json::obj(vec![
                            ("name", Json::Str(SERVER_NAME.to_string())),
                            ("version", Json::Str(VERSION.to_string())),
                        ]),
                    ),
                ]),
            )),
            "initialized" | "$/cancelRequest" | "workspace/didChangeWatchedFiles" => Outcome::None,
            "shutdown" => {
                self.shutdown = true;
                Outcome::Send(reply(id.unwrap_or(Json::Null), Json::Null))
            }
            "exit" => Outcome::Exit,
            "textDocument/didOpen" => {
                if let (Some(uri), Some(text)) = (
                    params.get_path("textDocument.uri").and_then(Json::as_str),
                    params.get_path("textDocument.text").and_then(Json::as_str),
                ) {
                    self.docs.insert(uri.to_string(), text.to_string());
                    Outcome::Send(self.publish(uri))
                } else {
                    Outcome::None
                }
            }
            "textDocument/didChange" => {
                let Some(uri) = params.get_path("textDocument.uri").and_then(Json::as_str) else {
                    return Outcome::None;
                };
                if let Some(changes) = params.get("contentChanges").and_then(Json::as_array) {
                    if let Some(text) = changes
                        .last()
                        .and_then(|c| c.get("text"))
                        .and_then(Json::as_str)
                    {
                        self.docs.insert(uri.to_string(), text.to_string());
                    }
                }
                Outcome::Send(self.publish(uri))
            }
            "textDocument/didClose" => {
                let Some(uri) = params.get_path("textDocument.uri").and_then(Json::as_str) else {
                    return Outcome::None;
                };
                self.docs.remove(uri);
                Outcome::Send(publish_diagnostics(uri, &[]))
            }
            "textDocument/hover" => {
                let result = self
                    .hover(&params)
                    .map_or(Json::Null, |v| v);
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            "textDocument/definition" => {
                let result = self
                    .definition(&params)
                    .map_or(Json::Null, |v| v);
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            _ => match id {
                Some(id) => Outcome::Send(error_reply(
                    id,
                    -32601,
                    &format!("未实现的方法 `{method}`"),
                )),
                None => Outcome::None,
            },
        }
    }

    fn text_for(&self, uri: &str) -> Option<String> {
        if let Some(t) = self.docs.get(uri) {
            return Some(t.clone());
        }
        std::fs::read_to_string(uri_to_path(uri)).ok()
    }

    fn publish(&self, uri: &str) -> Json {
        let Some(text) = self.text_for(uri) else {
            return publish_diagnostics(uri, &[]);
        };
        let path = uri_to_path(uri);
        let diags = analyze_source(&path, &text);
        publish_diagnostics(uri, &diags.iter().map(|d| to_lsp_diag(&text, d)).collect::<Vec<_>>())
    }

    fn hover(&self, params: &Json) -> Option<Json> {
        let uri = params.get_path("textDocument.uri")?.as_str()?;
        let line0 = params.get_path("position.line")?.as_i64()? as u32;
        let char0 = params.get_path("position.character")?.as_i64()? as u32;
        let text = self.text_for(uri)?;
        let line = line_str(&text, line0)?;
        let byte_col = utf16_to_byte(line, char0);
        let path = uri_to_path(uri);

        let module = parse(&text).ok()?;

        // 1) 标识符（可带 `mod::` 限定）→ 函数签名 + 定义模块的层级来源
        if let Some((qualifier, name, start, end)) = ident_chain_at(line, byte_col) {
            if let Some(f) = resolve_fn(&module, &path, qualifier.as_deref(), &name) {
                let md = fn_hover_markdown(&f);
                let range = range_json(
                    line0,
                    byte_to_utf16(line, start),
                    line0,
                    byte_to_utf16(line, end),
                );
                return Some(hover_json(md, range));
            }
        }

        // 2) 模块头（`module` 行、属性、import）→ 生效层级及其来源
        if in_header(&module, line0) {
            let info = module_info(&path, &module);
            let md = module_hover_markdown(&module.name, &info);
            let range = range_json(line0, 0, line0, line.encode_utf16().count() as u32);
            return Some(hover_json(md, range));
        }
        None
    }

    fn definition(&self, params: &Json) -> Option<Json> {
        let uri = params.get_path("textDocument.uri")?.as_str()?;
        let line0 = params.get_path("position.line")?.as_i64()? as u32;
        let char0 = params.get_path("position.character")?.as_i64()? as u32;
        let text = self.text_for(uri)?;
        let line = line_str(&text, line0)?;
        let byte_col = utf16_to_byte(line, char0);
        let path = uri_to_path(uri);

        let module = parse(&text).ok()?;
        let (qualifier, name, _, _) = ident_chain_at(line, byte_col)?;
        let f = resolve_fn(&module, &path, qualifier.as_deref(), &name)?;

        let target_uri = path_to_uri(&f.path);
        let target_text = self.text_for(&target_uri).unwrap_or_default();
        let target_line = line_str(&target_text, f.line.saturating_sub(1)).unwrap_or("");
        let loc = location_json(
            &target_uri,
            range_json(
                f.line.saturating_sub(1),
                0,
                f.line.saturating_sub(1),
                target_line.encode_utf16().count() as u32,
            ),
        );
        Some(Json::Arr(vec![loc]))
    }
}

// ------------------------------ JSON-RPC 外壳 --------------------------------

fn reply(id: Json, result: Json) -> Json {
    Json::obj(vec![
        ("jsonrpc", Json::Str("2.0".to_string())),
        ("id", id),
        ("result", result),
    ])
}

fn error_reply(id: Json, code: i64, message: &str) -> Json {
    Json::obj(vec![
        ("jsonrpc", Json::Str("2.0".to_string())),
        ("id", id),
        (
            "error",
            Json::obj(vec![
                ("code", Json::Int(code)),
                ("message", Json::Str(message.to_string())),
            ]),
        ),
    ])
}

fn publish_diagnostics(uri: &str, diagnostics: &[Json]) -> Json {
    Json::obj(vec![
        ("jsonrpc", Json::Str("2.0".to_string())),
        ("method", Json::Str("textDocument/publishDiagnostics".to_string())),
        (
            "params",
            Json::obj(vec![
                ("uri", Json::Str(uri.to_string())),
                ("diagnostics", Json::Arr(diagnostics.to_vec())),
            ]),
        ),
    ])
}

fn to_lsp_diag(text: &str, d: &Diag) -> Json {
    let line0 = d.line.saturating_sub(1);
    let line = line_str(text, line0).unwrap_or("");
    let (start_char, end_char) = if d.col > 0 {
        let s = (d.col - 1).min(line.encode_utf16().count() as u32);
        (s, s + 1)
    } else {
        (0, line.encode_utf16().count() as u32)
    };
    Json::obj(vec![
        (
            "range",
            range_json(line0, start_char, line0, end_char),
        ),
        ("severity", Json::Int(1)),
        ("code", Json::Str(d.code.to_string())),
        ("source", Json::Str("linx".to_string())),
        ("message", Json::Str(d.message.clone())),
    ])
}

fn range_json(start_line: u32, start_char: u32, end_line: u32, end_char: u32) -> Json {
    Json::obj(vec![
        (
            "start",
            Json::obj(vec![
                ("line", Json::Int(start_line as i64)),
                ("character", Json::Int(start_char as i64)),
            ]),
        ),
        (
            "end",
            Json::obj(vec![
                ("line", Json::Int(end_line as i64)),
                ("character", Json::Int(end_char as i64)),
            ]),
        ),
    ])
}

fn location_json(uri: &str, range: Json) -> Json {
    Json::obj(vec![
        ("uri", Json::Str(uri.to_string())),
        ("range", range),
    ])
}

fn hover_json(markdown: String, range: Json) -> Json {
    Json::obj(vec![
        (
            "contents",
            Json::obj(vec![
                ("kind", Json::Str("markdown".to_string())),
                ("value", Json::Str(markdown)),
            ]),
        ),
        ("range", range),
    ])
}

// ------------------------------ 文本 / 位置工具 ------------------------------

fn line_str(text: &str, line0: u32) -> Option<&str> {
    text.split('\n')
        .nth(line0 as usize)
        .map(|l| l.trim_end_matches('\r'))
}

fn utf16_to_byte(line: &str, utf16_col: u32) -> usize {
    let mut units = 0u32;
    for (byte_idx, c) in line.char_indices() {
        if units >= utf16_col {
            return byte_idx;
        }
        units += c.len_utf16() as u32;
    }
    line.len()
}

fn byte_to_utf16(line: &str, byte_idx: usize) -> u32 {
    line[..byte_idx.min(line.len())]
        .chars()
        .map(|c| c.len_utf16() as u32)
        .sum()
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

/// 取光标处的标识符；若它前面是 `限定符::`，一并返回限定符。
///
/// 返回 `(qualifier, name, name_start_byte, name_end_byte)`。
fn ident_chain_at(line: &str, byte_col: usize) -> Option<(Option<String>, String, usize, usize)> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    if chars.is_empty() {
        return None;
    }
    let mut hit: Option<usize> = None;
    for (i, (b, _)) in chars.iter().enumerate() {
        let next_b = chars.get(i + 1).map(|(nb, _)| *nb).unwrap_or(line.len());
        if byte_col >= *b && byte_col < next_b {
            hit = Some(i);
            break;
        }
    }
    let i = match hit {
        Some(i) => i,
        None => {
            // 光标在行尾：看最后一个字符
            let last = chars.len() - 1;
            if byte_col >= line.len() && is_ident_char(chars[last].1) {
                last
            } else {
                return None;
            }
        }
    };
    let anchor = if is_ident_char(chars[i].1) {
        i
    } else if i > 0 && is_ident_char(chars[i - 1].1) {
        i - 1
    } else {
        return None;
    };
    let mut start_i = anchor;
    while start_i > 0 && is_ident_char(chars[start_i - 1].1) {
        start_i -= 1;
    }
    let mut end_i = anchor;
    while end_i + 1 < chars.len() && is_ident_char(chars[end_i + 1].1) {
        end_i += 1;
    }
    let start = chars[start_i].0;
    let end = chars.get(end_i + 1).map(|(b, _)| *b).unwrap_or(line.len());
    let word: String = chars[start_i..=end_i].iter().map(|(_, c)| *c).collect();

    // 左侧 `q::`：当前词是被限定名
    let before = line[..start].trim_end();
    if let Some(rest) = before.strip_suffix("::") {
        let rest = rest.trim_end();
        let bytes = rest.as_bytes();
        let mut qstart = bytes.len();
        while qstart > 0 && is_ident_char(bytes[qstart - 1] as char) {
            qstart -= 1;
        }
        if qstart < bytes.len() && is_ident_start(bytes[qstart] as char) {
            let qualifier = rest[qstart..].to_string();
            return Some((Some(qualifier), word, start, end));
        }
    }
    Some((None, word, start, end))
}

fn in_header(module: &Module, line0: u32) -> bool {
    let first_item_line0 = module
        .items
        .iter()
        .filter_map(|it| match &it.kind {
            ItemKind::Fn(f) => Some(f.line.saturating_sub(1)),
            _ => None,
        })
        .min();
    let last_import_line0 = module
        .imports
        .iter()
        .map(|i| i.line.saturating_sub(1))
        .max();
    match (first_item_line0, last_import_line0) {
        (Some(first), _) => line0 < first,
        (None, Some(last)) => line0 <= last,
        (None, None) => true,
    }
}

// ------------------------------ 符号索引 ------------------------------------

#[derive(Clone)]
struct FnInfo {
    name: String,
    sig: String,
    path: String,
    /// 1 起算。
    line: u32,
    module: String,
    info: ModuleInfo,
    is_pub: bool,
}

fn collect_fns(module: &Module, path: &str) -> Vec<FnInfo> {
    let info = module_info(path, module);
    let mut out = Vec::new();
    for it in &module.items {
        if let ItemKind::Fn(f) = &it.kind {
            out.push(FnInfo {
                name: f.name.clone(),
                sig: format_fn(f),
                path: path.to_string(),
                line: f.line,
                module: module.name.clone(),
                info: info.clone(),
                is_pub: it.is_pub,
            });
        }
    }
    out
}

struct ImportedModule {
    names: Vec<String>,
    fns: Vec<FnInfo>,
}

fn imported_modules(module: &Module, path: &str) -> Vec<ImportedModule> {
    let base = Path::new(path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut out = Vec::new();
    for imp in &module.imports {
        let target = base.join(&imp.path);
        let Ok(src) = std::fs::read_to_string(&target) else {
            continue;
        };
        let Ok(m) = parse(&src) else {
            continue;
        };
        let target_display = normalize_path(&target);
        let fns = collect_fns(&m, &target_display);
        let mut names = vec![m.name.clone()];
        if let Some(alias) = &imp.alias {
            names.push(alias.clone());
        }
        out.push(ImportedModule { names, fns });
    }
    out
}

fn resolve_fn(module: &Module, path: &str, qualifier: Option<&str>, name: &str) -> Option<FnInfo> {
    let local = collect_fns(module, path);
    if qualifier.is_none() || qualifier == Some(module.name.as_str()) {
        if let Some(f) = local.into_iter().find(|f| f.name == name) {
            return Some(f);
        }
    }
    let Some(q) = qualifier else {
        return None;
    };
    for im in imported_modules(module, path) {
        if !im.names.iter().any(|n| n == q) {
            continue;
        }
        if let Some(f) = im
            .fns
            .into_iter()
            .find(|f| f.name == name && f.is_pub)
        {
            return Some(f);
        }
    }
    None
}

fn normalize_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

// ------------------------------ hover 文本 ----------------------------------

fn module_hover_markdown(name: &str, info: &ModuleInfo) -> String {
    let ext = if info.is_linx { ".linx" } else { ".lin" };
    let imports = if info.is_linx {
        "可导入 `.lin` 与 `.linx`"
    } else {
        "只能导入 `.lin`（禁止 `.linx`）"
    };
    format!(
        "**模块 `{name}`** · 生效层级 **{tier}**（{tier_source}）\n\n\
         - 扩展名：`{ext}`\n\
         - 纪律：**{disc}**（{disc_source}）\n\
         - `@safe`：{safe}\n\
         - 导入方向：{imports}",
        tier = info.tier,
        tier_source = info.tier_source,
        disc = info.discipline,
        disc_source = info.discipline_source,
        safe = if info.safe { "是" } else { "否" },
    )
}

fn fn_hover_markdown(f: &FnInfo) -> String {
    let ext = if f.info.is_linx { ".linx" } else { ".lin" };
    format!(
        "```lin\n{sig}\n```\n\n\
         定义于 `{path}:{line}` · 模块 `{module}`（`{ext}`）\n\n\
         生效层级 **{tier}**（{tier_source}） · 纪律 {disc} · `@safe`：{safe}",
        sig = f.sig,
        path = f.path,
        line = f.line,
        module = f.module,
        tier = f.info.tier,
        tier_source = f.info.tier_source,
        disc = f.info.discipline,
        safe = if f.info.safe { "是" } else { "否" },
    )
}

fn format_fn(f: &FnItem) -> String {
    let mut s = String::from("fn ");
    s.push_str(&f.name);
    s.push_str(&format_generics(&f.generics));
    s.push('(');
    let params: Vec<String> = f.params.iter().map(format_param).collect();
    s.push_str(&params.join(", "));
    s.push(')');
    if let Some(ret) = &f.ret {
        s.push_str(" -> ");
        s.push_str(&format_type(ret));
    }
    for eff in &f.effects {
        s.push(' ');
        s.push_str(&eff.name);
        if !eff.args.is_empty() {
            s.push('(');
            let args: Vec<String> = eff.args.iter().map(format_type).collect();
            s.push_str(&args.join(", "));
            s.push(')');
        }
    }
    s
}

fn format_generics(g: &Generics) -> String {
    if g.params.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = g
        .params
        .iter()
        .map(|p| match p {
            GenericParam::Lifetime(l) => l.clone(),
            GenericParam::Type { name, bounds } => {
                if bounds.is_empty() {
                    name.clone()
                } else {
                    format!("{name}: {}", bounds.join(" + "))
                }
            }
        })
        .collect();
    format!("<{}>", parts.join(", "))
}

fn format_param(p: &Param) -> String {
    let body = match &p.kind {
        ParamKind::Receiver(r) => r.clone(),
        ParamKind::Normal { name, ty } => format!("{name}: {}", format_type(ty)),
    };
    if p.ghost {
        format!("ghost {body}")
    } else {
        body
    }
}

fn format_type(t: &Type) -> String {
    match t {
        Type::Ref {
            lifetime,
            mutable,
            inner,
        } => {
            let mut s = String::from("&");
            if let Some(lt) = lifetime {
                s.push_str(lt);
                s.push(' ');
            }
            if *mutable {
                s.push_str("mut ");
            }
            s.push_str(&format_type(inner));
            s
        }
        Type::Ptr { mutable, inner } => format!(
            "*{} {}",
            if *mutable { "mut" } else { "const" },
            format_type(inner)
        ),
        Type::Slice(inner) => format!("[{}]", format_type(inner)),
        Type::Array(inner, len) => format!("[{}; {}]", format_type(inner), format_len_expr(len)),
        Type::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(format_type).collect();
            if parts.len() == 1 {
                format!("({},)", parts[0])
            } else {
                format!("({})", parts.join(", "))
            }
        }
        Type::Never => "!".to_string(),
        Type::Fn {
            params,
            ret,
            effects,
        } => {
            let parts: Vec<String> = params.iter().map(format_type).collect();
            let mut s = format!("fn({})", parts.join(", "));
            if let Some(r) = ret {
                s.push_str(" -> ");
                s.push_str(&format_type(r));
            }
            for eff in effects {
                s.push(' ');
                s.push_str(&eff.name);
            }
            s
        }
        Type::Named { path, args } => {
            if args.is_empty() {
                path.clone()
            } else {
                let parts: Vec<String> = args.iter().map(format_type).collect();
                format!("{path}<{}>", parts.join(", "))
            }
        }
    }
}

fn format_len_expr(e: &Expr) -> String {
    match e {
        Expr::Int(s) => s.clone(),
        Expr::Path(p) => p.clone(),
        _ => "_".to_string(),
    }
}

// ------------------------------ URI 工具 ------------------------------------

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_val(bytes[i + 1]);
            let lo = hex_val(bytes[i + 2]);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn uri_to_path(uri: &str) -> String {
    let raw = uri.strip_prefix("file://").unwrap_or(uri);
    let decoded = percent_decode(raw);
    let bytes = decoded.as_bytes();
    // Windows: file:///F:/x → /F:/x → F:/x
    if decoded.starts_with('/')
        && bytes.len() >= 3
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        decoded[1..].to_string()
    } else {
        decoded
    }
}

fn path_to_uri(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let abs = if norm.starts_with('/') {
        norm
    } else {
        format!("/{norm}")
    };
    let mut encoded = String::new();
    for b in abs.bytes() {
        let keep = b.is_ascii_alphanumeric() || matches!(b, b'/' | b':' | b'-' | b'_' | b'.' | b'~');
        if keep {
            encoded.push(b as char);
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{b:02X}"));
        }
    }
    format!("file://{encoded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_roundtrip_windows_and_unix() {
        assert_eq!(uri_to_path("file:///F:/CODE/lan/a.linx"), "F:/CODE/lan/a.linx");
        assert_eq!(uri_to_path("file:///home/u/a%20b.lin"), "/home/u/a b.lin");
        assert_eq!(path_to_uri("F:/CODE/lan/a.linx"), "file:///F:/CODE/lan/a.linx");
        assert_eq!(path_to_uri("/home/u/a b.lin"), "file:///home/u/a%20b.lin");
    }

    #[test]
    fn ident_chain_qualified() {
        let line = "    let g = codec::encode_ratio(num, den)";
        let col = line.find("encode_ratio").unwrap();
        let (q, name, s, e) = ident_chain_at(line, col + 2).unwrap();
        assert_eq!(q.as_deref(), Some("codec"));
        assert_eq!(name, "encode_ratio");
        assert_eq!(&line[s..e], "encode_ratio");

        let (q2, name2, _, _) = ident_chain_at(line, col).unwrap();
        assert_eq!(q2.as_deref(), Some("codec"));
        assert_eq!(name2, "encode_ratio");
    }

    #[test]
    fn ident_chain_plain() {
        let line = "fn main() {";
        let (q, name, s, e) = ident_chain_at(line, 4).unwrap();
        assert_eq!(q, None);
        assert_eq!(name, "main");
        assert_eq!(&line[s..e], "main");
    }
}
