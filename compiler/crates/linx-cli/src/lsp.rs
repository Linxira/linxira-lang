//! `linx lsp`：最小 LSP 服务器（stdio JSON-RPC 2.0，零第三方依赖）。
//!
//! 与 CLI 共用同一套前端（`analyze_source`）：语法 + 扩展名/层级/单向导入规则 + 类型检查。
//! 已实现：initialize / didOpen / didChange / didClose / publishDiagnostics /
//! hover（生效层级及其来源、函数签名）/ definition（同模块与直接 import 的 pub 函数）/
//! shutdown / exit。

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use linx_syntax::ast::*;
use linx_syntax::{build_cst, Cst, CstNode, ItemSpan};
use linx_syntax::lexer::lex;
use linx_syntax::parse;
use linx_syntax::token::{Kw, Tok, Token};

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
        Ok(0) => ExitCode::SUCCESS,
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("error[E-LSP] {e}");
            ExitCode::from(1)
        }
    }
}

fn serve() -> Result<i32, String> {
    let stdin = io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut writer = stdout.lock();
    let mut server = Server::default();
    let mut exit_code = 0i32;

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
            Outcome::Exit(code) => {
                exit_code = code;
                break;
            }
        }
    }
    Ok(exit_code)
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
    Exit(i32),
}

#[derive(Default)]
struct CacheState {
    entries: HashMap<String, CachedAnalysis>,
    hits: u64,
    misses: u64,
}

struct CachedAnalysis {
    hash: u64,
    /// 缓存时的文档文本（供跨依赖 CST 级红绿判定检查引用了哪些符号）。
    text: String,
    diags: Vec<Diag>,
    /// 直接 import 的依赖文件路径（规范化键），用于编辑依赖时使缓存失效。
    deps: Vec<String>,
    /// 本文件导出接口（pub 项）的指纹：仅当接口变化时才失效依赖它的文档缓存。
    interface: u64,
}

#[derive(Clone, Debug)]
struct CstPatch {
    kind: String,
    line: u32,
    start: usize,
    end: usize,
    text: String,
}

fn cst_node_patch(n: &CstNode) -> CstPatch {
    let mut t: String = n.text.chars().take(120).collect();
    if n.text.chars().count() > 120 {
        t.push('…');
    }
    CstPatch {
        kind: n.kind.as_str().to_string(),
        line: n.line,
        start: n.start,
        end: n.end,
        text: t,
    }
}

fn item_patch(i: &ItemSpan) -> CstPatch {
    CstPatch {
        kind: "item".to_string(),
        line: i.line,
        start: i.start,
        end: i.end,
        text: i.name.clone(),
    }
}

fn patch_json(p: &CstPatch) -> Json {
    Json::obj(vec![
        ("kind", Json::Str(p.kind.clone())),
        ("line", Json::Int(p.line as i64)),
        ("start", Json::Int(p.start as i64)),
        ("end", Json::Int(p.end as i64)),
        ("text", Json::Str(p.text.clone())),
    ])
}

#[derive(Clone)]
struct CstSnapshot {
    cst: Cst,
    red: Vec<CstPatch>,
    green: Vec<CstPatch>,
    errors: Vec<CstPatch>,
}

#[derive(Default)]
struct CstStats {
    red: u64,
    green: u64,
}

#[derive(Default)]
struct Server {
    /// uri → 当前缓冲区文本（未保存的编辑覆盖磁盘内容）。
    docs: HashMap<String, String>,
    shutdown: bool,
    initialized: bool,
    /// initialize 传入的工作区根（rootUri 与 workspaceFolders）。
    roots: Vec<String>,
    /// 查询图缓存：按文件路径缓存诊断结果与直接依赖；编辑/打开/关闭时按依赖反向失效。
    cache: RefCell<CacheState>,
    /// CST 级红绿增量：每个文档的错误恢复 CST 与最近一次编辑的红/绿节点。
    csts: RefCell<HashMap<String, CstSnapshot>>,
    cst_stats: RefCell<CstStats>,
}

impl Server {
    /// 取（或重算并缓存）某文档的分析诊断；内容哈希相同直接命中。
    fn cached_diags(&self, path: &str, text: &str) -> Vec<Diag> {
        let key = norm_key(path);
        let hash = fnv1a(text.as_bytes());
        {
            let mut c = self.cache.borrow_mut();
            let hit = c
                .entries
                .get(&key)
                .filter(|e| e.hash == hash)
                .map(|e| e.diags.clone());
            if let Some(d) = hit {
                c.hits += 1;
                return d;
            }
            c.misses += 1;
        }
        let diags = analyze_source(path, text);
        let deps = import_dep_paths(path, text);
        let interface = interface_hash(text);
        self.cache.borrow_mut().entries.insert(
            key,
            CachedAnalysis {
                hash,
                text: text.to_string(),
                diags: diags.clone(),
                deps,
                interface,
            },
        );
        diags
    }

    /// 对比新旧 CST 顶层条目哈希，返回发生变化的条目名（CST 级红节点）。
    fn cst_changed_items(&self, uri: &str, new_text: &str) -> Vec<String> {
        let old = self.csts.borrow().get(uri).map(|s| s.cst.clone());
        let new_cst = build_cst(new_text);
        let old_map: HashMap<String, u64> = old
            .map(|o| o.items.into_iter().map(|i| (i.name, i.hash)).collect())
            .unwrap_or_default();
        new_cst
            .items
            .into_iter()
            .filter(|i| old_map.get(&i.name) != Some(&i.hash))
            .map(|i| i.name)
            .collect()
    }

    /// 某文件被打开/编辑/关闭：删除它自己的缓存；仅当导出接口指纹变化（或未知）时
    /// 才反向失效直接依赖它的文档缓存；进一步按 CST 条目差异判定导入方是否真正引用了
    /// 变化的符号（未引用则保持绿色缓存）。
    fn invalidate_path(&self, path: &str, new_text: Option<&str>) {
        let key = norm_key(path);
        let new_iface = match new_text {
            Some(t) => Some(interface_hash(t)),
            None => std::fs::read_to_string(path).ok().map(|t| interface_hash(&t)),
        };
        let changed = {
            let c = self.cache.borrow();
            match (c.entries.get(&key).map(|e| e.interface), new_iface) {
                (Some(old), Some(new)) => old != new,
                // 没有旧记录或读不到新内容：保守失效依赖方
                _ => true,
            }
        };
        let uri = format!("file:///{key}");
        let changed_items = new_text
            .map(|t| self.cst_changed_items(&uri, t))
            .unwrap_or_default();
        let mut c = self.cache.borrow_mut();
        if changed {
            c.entries.retain(|k, e| {
                if k == &key {
                    return false;
                }
                if !e.deps.iter().any(|d| d == &key) {
                    return true;
                }
                // 跨依赖 CST 红绿增量：只失效引用了变化条目的导入方。
                if changed_items.is_empty() {
                    return false;
                }
                !changed_items.iter().any(|name| e.text.contains(name.as_str()))
            });
        } else {
            c.entries.remove(&key);
        }
    }

    /// 基于 CST 节点区间计算本次编辑的红色（受影响）与绿色（复用）节点。
    fn update_cst(&self, uri: &str, text: &str, change: Option<(usize, usize)>) {
        let old = self.csts.borrow().get(uri).map(|s| s.cst.clone());
        let cst = build_cst(text);
        let (start, end) = change.unwrap_or((0, text.len()));
        let red: Vec<CstPatch> = cst
            .dirty_nodes(start, end)
            .iter()
            .take(64)
            .map(|n| cst_node_patch(n))
            .collect();
        let old_items: HashMap<(String, u64), bool> = old
            .as_ref()
            .map(|o| {
                o.items
                    .iter()
                    .map(|i| ((i.name.clone(), i.hash), true))
                    .collect()
            })
            .unwrap_or_default();
        let green: Vec<CstPatch> = cst
            .green_items(start, end)
            .iter()
            .filter(|i| old_items.contains_key(&(i.name.clone(), i.hash)))
            .take(64)
            .map(|i| item_patch(i))
            .collect();
        let errors: Vec<CstPatch> = cst.error_nodes().iter().map(|n| cst_node_patch(n)).collect();
        let mut st = self.cst_stats.borrow_mut();
        st.red += red.len() as u64;
        st.green += green.len() as u64;
        drop(st);
        self.csts.borrow_mut().insert(
            uri.to_string(),
            CstSnapshot {
                cst,
                red,
                green,
                errors,
            },
        );
    }

    fn handle(&mut self, msg: Json) -> Outcome {
        let method = msg.get("method").and_then(Json::as_str).unwrap_or("");
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(Json::Null);

        if method.is_empty() {
            return match id {
                Some(id) => Outcome::Send(error_reply(id, -32600, "请求缺少 method")),
                None => Outcome::None,
            };
        }

        if self.shutdown && method != "exit" {
            return match id {
                Some(id) => Outcome::Send(error_reply(id, -32600, "服务器已收到 shutdown")),
                None => Outcome::None,
            };
        }

        match method {
            "initialize" => {
                self.roots.clear();
                if let Some(root) = params.get("rootUri").and_then(Json::as_str) {
                    self.roots.push(root.to_string());
                }
                if let Some(folders) = params.get("workspaceFolders").and_then(Json::as_array) {
                    for f in folders {
                        if let Some(uri) = f.get("uri").and_then(Json::as_str) {
                            if !self.roots.iter().any(|r| r == uri) {
                                self.roots.push(uri.to_string());
                            }
                        }
                    }
                }
                self.initialized = true;
                Outcome::Send(reply(
                    id.unwrap_or(Json::Null),
                    Json::obj(vec![
                        (
                            "capabilities",
                            Json::obj(vec![
                                ("positionEncoding", Json::Str("utf-16".to_string())),
                                ("textDocumentSync", Json::Int(2)),
                                ("hoverProvider", Json::Bool(true)),
                                ("definitionProvider", Json::Bool(true)),
                                ("referencesProvider", Json::Bool(true)),
                                ("documentSymbolProvider", Json::Bool(true)),
                                ("workspaceSymbolProvider", Json::Bool(true)),
                                (
                                    "completionProvider",
                                    Json::obj(vec![(
                                        "triggerCharacters",
                                        Json::Arr(vec![
                                            Json::Str(".".to_string()),
                                            Json::Str(":".to_string()),
                                        ]),
                                    )]),
                                ),
                                ("inlayHintProvider", Json::Bool(true)),
                                (
                                    "semanticTokensProvider",
                                    Json::obj(vec![
                                        (
                                            "legend",
                                            Json::obj(vec![
                                                (
                                                    "tokenTypes",
                                                    Json::Arr(
                                                        [
                                                            "keyword",
                                                            "function",
                                                            "type",
                                                            "variable",
                                                            "number",
                                                            "string",
                                                            "operator",
                                                            "lifetime",
                                                        ]
                                                        .iter()
                                                        .map(|s| Json::Str(s.to_string()))
                                                        .collect(),
                                                    ),
                                                ),
                                                ("tokenModifiers", Json::Arr(Vec::new())),
                                            ]),
                                        ),
                                        ("full", Json::Bool(true)),
                                    ]),
                                ),
                                ("codeActionProvider", Json::Bool(true)),
                                (
                                    "diagnosticProvider",
                                    Json::obj(vec![
                                        ("interFileDependencies", Json::Bool(false)),
                                        ("workspaceDiagnostics", Json::Bool(false)),
                                    ]),
                                ),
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
                ))
            }
            "initialized"
            | "$/cancelRequest"
            | "workspace/didChangeWatchedFiles"
            | "workspace/didChangeConfiguration" => Outcome::None,
            "shutdown" => {
                self.shutdown = true;
                Outcome::Send(reply(id.unwrap_or(Json::Null), Json::Null))
            }
            "exit" => Outcome::Exit(if self.shutdown { 0 } else { 1 }),
            "textDocument/didOpen" => {
                if let (Some(uri), Some(text)) = (
                    params.get_path("textDocument.uri").and_then(Json::as_str),
                    params.get_path("textDocument.text").and_then(Json::as_str),
                ) {
                    self.docs.insert(uri.to_string(), text.to_string());
                    self.update_cst(uri, text, None);
                    self.invalidate_path(&uri_to_path(uri), Some(text));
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
                    // 增量同步：按顺序应用每个 contentChange（带 range 为局部替换，否则全文替换）。
                    let mut text = self
                        .docs
                        .get(uri)
                        .cloned()
                        .or_else(|| self.text_for(uri))
                        .unwrap_or_default();
                    let mut change_range: Option<(usize, usize)> = None;
                    for (ci, ch) in changes.iter().enumerate() {
                        let new_text = ch.get("text").and_then(Json::as_str).unwrap_or("");
                        let range = ch.get("range").and_then(|r| {
                            Some((
                                r.get_path("start.line")?.as_i64()? as u32,
                                r.get_path("start.character")?.as_i64()? as u32,
                                r.get_path("end.line")?.as_i64()? as u32,
                                r.get_path("end.character")?.as_i64()? as u32,
                            ))
                        });
                        if changes.len() == 1 {
                            change_range = range.map(|(sl, sc, el, ec)| {
                                let a = pos_to_offset(&text, sl, sc);
                                let b = pos_to_offset(&text, el, ec);
                                (a.min(b), a.max(b).max(a.min(b) + new_text.len()))
                            });
                        } else {
                            let _ = ci;
                            change_range = None;
                        }
                        text = match range {
                            Some((sl, sc, el, ec)) => {
                                apply_incremental(&text, sl, sc, el, ec, new_text)
                            }
                            None => new_text.to_string(),
                        };
                    }
                    // 先按旧 CST 判定跨依赖红绿条目，再更新当前文档的 CST 快照。
                    self.invalidate_path(&uri_to_path(uri), Some(&text));
                    self.docs.insert(uri.to_string(), text.clone());
                    self.update_cst(uri, &text, change_range);
                }
                Outcome::Send(self.publish(uri))
            }
            "textDocument/didClose" => {
                let Some(uri) = params.get_path("textDocument.uri").and_then(Json::as_str) else {
                    return Outcome::None;
                };
                self.docs.remove(uri);
                self.csts.borrow_mut().remove(uri);
                self.invalidate_path(&uri_to_path(uri), None);
                Outcome::Send(publish_diagnostics(uri, &[]))
            }
            "textDocument/hover" => {
                let Some(uri) = params.get_path("textDocument.uri").and_then(Json::as_str) else {
                    return invalid_params(id, "hover 缺少 textDocument.uri");
                };
                let Some((line, ch)) = position_param(&params) else {
                    return invalid_params(id, "hover 缺少合法的 position");
                };
                let _ = (uri, line, ch);
                let result = self.hover(&params).map_or(Json::Null, |v| v);
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            "textDocument/definition" => {
                if uri_param(&params).is_none() || position_param(&params).is_none() {
                    return invalid_params(id, "definition 缺少 textDocument.uri 或 position");
                }
                let result = self.definition(&params).map_or(Json::Null, |v| v);
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            "textDocument/references" => {
                let Some(uri) = uri_param(&params) else {
                    return invalid_params(id, "references 缺少 textDocument.uri");
                };
                let Some((line, ch)) = position_param(&params) else {
                    return invalid_params(id, "references 缺少合法的 position");
                };
                let include_decl = matches!(
                    params
                        .get_path("context.includeDeclaration")
                        .cloned(),
                    Some(Json::Bool(true)) | None
                );
                let result = self
                    .references(uri, line, ch, include_decl)
                    .map_or(Json::Null, |v| Json::Arr(v));
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            "textDocument/documentSymbol" => {
                let Some(uri) = uri_param(&params) else {
                    return invalid_params(id, "documentSymbol 缺少 textDocument.uri");
                };
                let result = self
                    .document_symbol(uri)
                    .map_or(Json::Null, |v| Json::Arr(v));
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            "textDocument/diagnostic" => {
                let Some(uri) = uri_param(&params) else {
                    return invalid_params(id, "diagnostic 缺少 textDocument.uri");
                };
                let result = self.pull_diagnostic(uri);
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            "workspace/symbol" => {
                let query = params
                    .get("query")
                    .and_then(Json::as_str)
                    .unwrap_or("");
                let result = self.workspace_symbol(query);
                Outcome::Send(reply(id.unwrap_or(Json::Null), Json::Arr(result)))
            }
            "linx/stats" => {
                let c = self.cache.borrow();
                let st = self.cst_stats.borrow();
                let snaps = self.csts.borrow();
                let cst_errors: u64 = snaps.values().map(|s| s.errors.len() as u64).sum();
                Outcome::Send(reply(
                    id.unwrap_or(Json::Null),
                    Json::obj(vec![
                        ("cacheEntries", Json::Int(c.entries.len() as i64)),
                        ("cacheHits", Json::Int(c.hits as i64)),
                        ("cacheMisses", Json::Int(c.misses as i64)),
                        ("cstRedNodes", Json::Int(st.red as i64)),
                        ("cstGreenNodes", Json::Int(st.green as i64)),
                        ("cstErrorNodes", Json::Int(cst_errors as i64)),
                    ]),
                ))
            }
            "linx/cst" => {
                let Some(uri) = uri_param(&params) else {
                    return invalid_params(id, "linx/cst 缺少 textDocument.uri");
                };
                let snap = self.csts.borrow().get(uri).cloned();
                let result = match snap {
                    Some(s) => Json::obj(vec![
                        ("red", Json::Arr(s.red.iter().map(patch_json).collect())),
                        ("green", Json::Arr(s.green.iter().map(patch_json).collect())),
                        ("errorNodes", Json::Arr(s.errors.iter().map(patch_json).collect())),
                        (
                            "items",
                            Json::Arr(
                                s.cst
                                    .items
                                    .iter()
                                    .map(|i| Json::obj(vec![
                                        ("name", Json::Str(i.name.clone())),
                                        ("line", Json::Int(i.line as i64)),
                                        ("start", Json::Int(i.start as i64)),
                                        ("end", Json::Int(i.end as i64)),
                                        ("hash", Json::Int(i.hash as i64)),
                                    ]))
                                    .collect(),
                            ),
                        ),
                    ]),
                    None => Json::Null,
                };
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            "textDocument/completion" => {
                let Some(uri) = uri_param(&params) else {
                    return invalid_params(id, "completion 缺少 textDocument.uri");
                };
                let Some((line, ch)) = position_param(&params) else {
                    return invalid_params(id, "completion 缺少合法的 position");
                };
                let result = self
                    .completion(uri, line, ch)
                    .map_or(Json::Arr(Vec::new()), Json::Arr);
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            "textDocument/inlayHint" => {
                let Some(uri) = uri_param(&params) else {
                    return invalid_params(id, "inlayHint 缺少 textDocument.uri");
                };
                let range = params.get("range").and_then(|r| {
                    Some((
                        r.get_path("start.line")?.as_i64()? as u32,
                        r.get_path("end.line")?.as_i64()? as u32,
                    ))
                });
                let result = self
                    .inlay_hints(uri, range)
                    .map_or(Json::Arr(Vec::new()), Json::Arr);
                Outcome::Send(reply(id.unwrap_or(Json::Null), result))
            }
            "textDocument/semanticTokens/full" => {
                let Some(uri) = uri_param(&params) else {
                    return invalid_params(id, "semanticTokens 缺少 textDocument.uri");
                };
                let data = self.semantic_tokens(uri).unwrap_or_default();
                Outcome::Send(reply(
                    id.unwrap_or(Json::Null),
                    Json::obj(vec![("data", Json::Arr(data.into_iter().map(Json::Int).collect()))]),
                ))
            }
            "textDocument/codeAction" => {
                let Some(uri) = uri_param(&params) else {
                    return invalid_params(id, "codeAction 缺少 textDocument.uri");
                };
                let result = self.code_actions(uri);
                Outcome::Send(reply(id.unwrap_or(Json::Null), Json::Arr(result)))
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
        let diags = self.cached_diags(&path, &text);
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

        let module = parse_lenient(&text)?;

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

        let module = parse_lenient(&text)?;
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

    /// pull 诊断（LSP 3.17 `textDocument/diagnostic`）：与 push 共用 `analyze_source`。
    fn pull_diagnostic(&self, uri: &str) -> Json {
        let text = self.text_for(uri).unwrap_or_default();
        let path = uri_to_path(uri);
        let diags = if text.is_empty() && !Path::new(&path).exists() {
            Vec::new()
        } else {
            self.cached_diags(&path, &text)
        };
        let items: Vec<Json> = diags.iter().map(|d| to_lsp_diag(&text, d)).collect();
        let result_id = format!("{}:{}", text.len(), items.len());
        Json::obj(vec![
            ("kind", Json::Str("full".to_string())),
            ("resultId", Json::Str(result_id)),
            ("items", Json::Arr(items)),
        ])
    }

    /// `textDocument/documentSymbol`：按 token 结构给出模块项与成员（含 range/selectionRange）。
    fn document_symbol(&self, uri: &str) -> Option<Vec<Json>> {
        let text = self.text_for(uri)?;
        let tokens = lex(&text).ok()?;
        let lines = source_lines(&text);
        let syms = scan_symbols(&text, &tokens);
        Some(syms.iter().map(|s| sym_to_json(s, &lines)).collect())
    }

    /// `textDocument/references`：当前文档中的同名标识符；限定符指向直接 import 时也搜索目标模块。
    fn references(
        &self,
        uri: &str,
        line0: u32,
        char0: u32,
        include_decl: bool,
    ) -> Option<Vec<Json>> {
        let text = self.text_for(uri)?;
        let line = line_str(&text, line0)?;
        let byte_col = utf16_to_byte(line, char0);
        let (qualifier, name, _, _) = ident_chain_at(line, byte_col)?;
        let tokens = lex(&text).ok()?;
        let mut locs = Vec::new();
        collect_refs_in(uri, &text, &tokens, &name, include_decl, &mut locs);

        if let Some(q) = qualifier {
            if let Ok(module) = parse(&text) {
                let path = uri_to_path(uri);
                if q != module.name {
                    if let Some((target_path, target_uri)) =
                        imported_target(&module, &path, &q)
                    {
                        let target_text = self
                            .text_for(&target_uri)
                            .or_else(|| std::fs::read_to_string(&target_path).ok())
                            .unwrap_or_default();
                        if let Ok(target_tokens) = lex(&target_text) {
                            collect_refs_in(
                                &target_uri,
                                &target_text,
                                &target_tokens,
                                &name,
                                include_decl,
                                &mut locs,
                            );
                        }
                    }
                }
            }
        }
        Some(locs)
    }

    /// `textDocument/completion`：关键字、内建函数/方法、模块符号、导入模块名与局部标识符。
    fn completion(&self, uri: &str, line0: u32, char0: u32) -> Option<Vec<Json>> {
        let text = self.text_for(uri)?;
        let line = line_str(&text, line0)?;
        let byte_col = utf16_to_byte(line, char0);
        let before = &line[..byte_col.min(line.len())];
        let member = before
            .chars()
            .rev()
            .take_while(|c| is_ident_char(*c))
            .count();
        let prefix_start = before.len() - member;
        let prefix: String = before[prefix_start..].to_string();
        let is_member = before[..prefix_start].ends_with('.');

        let mut items: Vec<Json> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let push = |label: &str, kind: i64, detail: &str, seen: &mut Vec<String>, items: &mut Vec<Json>| {
            if !prefix.is_empty() && !label.starts_with(&prefix) {
                return;
            }
            if seen.iter().any(|s| s == label) {
                return;
            }
            if items.len() >= 200 {
                return;
            }
            seen.push(label.to_string());
            items.push(Json::obj(vec![
                ("label", Json::Str(label.to_string())),
                ("kind", Json::Int(kind)),
                ("detail", Json::Str(detail.to_string())),
            ]));
        };

        if is_member {
            for m in BUILTIN_METHODS {
                push(m, 2, "method", &mut seen, &mut items);
            }
            return Some(items);
        }
        for k in KEYWORDS {
            push(k, 14, "keyword", &mut seen, &mut items);
        }
        for b in BUILTIN_FUNCS {
            push(b, 3, "builtin fn", &mut seen, &mut items);
        }
        if let Ok(module) = parse(&text) {
            for imp in &module.imports {
                let name = imp
                    .alias
                    .clone()
                    .unwrap_or_else(|| {
                        Path::new(&imp.path)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("module")
                            .to_string()
                    });
                push(&name, 9, "module", &mut seen, &mut items);
            }
        }
        if let Ok(tokens) = lex(&text) {
            for s in scan_symbols(&text, &tokens) {
                let kind = match s.kind {
                    12 => 3,
                    23 => 22,
                    10 => 13,
                    11 => 8,
                    _ => 6,
                };
                let detail = s.detail.clone().unwrap_or_default();
                push(&s.name, kind, &detail, &mut seen, &mut items);
                for c in &s.children {
                    let ck = match c.kind {
                        5 => 5,
                        22 => 8,
                        _ => 2,
                    };
                    push(&c.name, ck, "member", &mut seen, &mut items);
                }
            }
            for t in &tokens {
                if let Tok::Ident(name) = &t.kind {
                    if name != &prefix {
                        push(name, 6, "variable", &mut seen, &mut items);
                    }
                }
            }
        }
        Some(items)
    }

    /// `textDocument/inlayHint`：未标注类型的 `let`/`var` 绑定显示推断类型。
    fn inlay_hints(&self, uri: &str, range: Option<(u32, u32)>) -> Option<Vec<Json>> {
        let text = self.text_for(uri)?;
        let module = parse_lenient(&text)?;
        let path = uri_to_path(uri);
        let (deps, _) = linx_types::resolve_imports(Path::new(&path), &module);
        let hints = linx_types::infer_binding_hints_with_deps(&module, &deps);
        let tokens = lex(&text).ok()?;
        let lines = source_lines(&text);
        let mut out = Vec::new();
        for (line1, name, ty) in hints {
            let line0 = line1.saturating_sub(1);
            if let Some((a, b)) = range {
                if line0 < a || line0 > b {
                    continue;
                }
            }
            let Some(line) = lines.get(line0 as usize) else {
                continue;
            };
            let tok = tokens
                .iter()
                .find(|t| t.line == line1 && matches!(&t.kind, Tok::Ident(s) if s == &name));
            let start = match tok {
                Some(t) => char_col_to_utf16(line, t.col.saturating_sub(1) as usize),
                None => match line.find(&name) {
                    Some(b) => byte_to_utf16(line, b),
                    None => continue,
                },
            };
            let end = start + name.encode_utf16().count() as u32;
            out.push(Json::obj(vec![
                (
                    "position",
                    Json::obj(vec![
                        ("line", Json::Int(line0 as i64)),
                        ("character", Json::Int(end as i64)),
                    ]),
                ),
                ("label", Json::Str(format!(": {ty}"))),
                ("kind", Json::Int(1)),
                ("paddingLeft", Json::Bool(false)),
            ]));
        }
        Some(out)
    }

    /// `textDocument/semanticTokens/full`：按源码 token 生成 delta 编码的语义高亮。
    fn semantic_tokens(&self, uri: &str) -> Option<Vec<i64>> {
        let text = self.text_for(uri)?;
        let tokens = lex(&text).ok()?;
        let lines = source_lines(&text);
        let mut data: Vec<i64> = Vec::new();
        let mut prev_line = 0u32;
        let mut prev_start = 0u32;
        for (i, t) in tokens.iter().enumerate() {
            if matches!(t.kind, Tok::Eof) {
                break;
            }
            let line0 = t.line.saturating_sub(1);
            let line = lines.get(line0 as usize).copied().unwrap_or("");
            let char_idx = t.col.saturating_sub(1) as usize;
            let start = char_col_to_utf16(line, char_idx);
            let ty = semantic_kind(&tokens, i);
            if ty < 0 {
                continue;
            }
            let len = token_utf16_len(&t.kind, line, char_idx);
            if len == 0 {
                continue;
            }
            let delta_line = line0.saturating_sub(prev_line);
            let delta_start = if delta_line == 0 {
                start.saturating_sub(prev_start)
            } else {
                start
            };
            data.push(delta_line as i64);
            data.push(delta_start as i64);
            data.push(len as i64);
            data.push(ty as i64);
            data.push(0);
            prev_line = line0;
            prev_start = start;
        }
        Some(data)
    }

    /// `textDocument/codeAction`：按诊断码给出安全的 quick fix（当前：`let`→`var`、删除上向 import）。
    fn code_actions(&self, uri: &str) -> Vec<Json> {
        let Some(text) = self.text_for(uri) else {
            return Vec::new();
        };
        let path = uri_to_path(uri);
        let diags = self.cached_diags(&path, &text);
        let lines = source_lines(&text);
        let mut out = Vec::new();
        for d in &diags {
            let lsp_diag = to_lsp_diag(&text, d);
            match d.code {
                "E-ASSIGN-IMMUTABLE" => {
                    // 诊断落在赋值行；回溯找到对应变量的 `let` 声明行并把 `let` 改成 `var`。
                    let diag_line = d.line.saturating_sub(1);
                    let var_name = d
                        .message
                        .split('`')
                        .nth(1)
                        .unwrap_or("")
                        .to_string();
                    let mut found: Option<(u32, &str, usize)> = None;
                    for i in (0..=diag_line).rev() {
                        let Some(l) = lines.get(i as usize) else {
                            continue;
                        };
                        let Some(b) = l.find("let ") else {
                            continue;
                        };
                        let name: String = l[b + 4..]
                            .chars()
                            .take_while(|c| c.is_alphanumeric() || *c == '_')
                            .collect();
                        if name == var_name {
                            found = Some((i, l, b));
                            break;
                        }
                    }
                    let Some((line0, line, byte)) = found else {
                        continue;
                    };
                    let start = byte_to_utf16(line, byte);
                    let end = start + 3;
                    let edit = Json::obj(vec![(
                        "changes",
                        Json::obj(vec![(
                            uri,
                            Json::Arr(vec![Json::obj(vec![
                                (
                                    "range",
                                    range_json(line0, start, line0, end),
                                ),
                                ("newText", Json::Str("var".to_string())),
                            ])]),
                        )]),
                    )]);
                    out.push(Json::obj(vec![
                        ("title", Json::Str("将 `let` 改为 `var`".to_string())),
                        ("kind", Json::Str("quickfix".to_string())),
                        ("diagnostics", Json::Arr(vec![lsp_diag])),
                        ("edit", edit),
                    ]));
                }
                "E-UPWARD-IMPORT" => {
                    let line0 = d.line.saturating_sub(1);
                    let Some(line) = lines.get(line0 as usize) else {
                        continue;
                    };
                    let end = line.encode_utf16().count() as u32;
                    let edit = Json::obj(vec![(
                        "changes",
                        Json::obj(vec![(
                            uri,
                            Json::Arr(vec![Json::obj(vec![
                                ("range", range_json(line0, 0, line0, end)),
                                ("newText", Json::Str(String::new())),
                            ])]),
                        )]),
                    )]);
                    out.push(Json::obj(vec![
                        ("title", Json::Str("删除该 import（.lin 不能依赖 .linx）".to_string())),
                        ("kind", Json::Str("quickfix".to_string())),
                        ("diagnostics", Json::Arr(vec![lsp_diag])),
                        ("edit", edit),
                    ]));
                }
                _ => {}
            }
        }
        out
    }

    /// `workspace/symbol`：在 initialize 的根目录（以及打开缓冲区）中按名称子串搜索顶层符号。
    fn workspace_symbol(&self, query: &str) -> Vec<Json> {
        let needle = query.to_lowercase();
        let mut files: Vec<(String, String)> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut count = 0usize;
        for root in &self.roots {
            let path = uri_to_path(root);
            collect_symbol_files(Path::new(&path), &mut files, &mut seen, 0, &mut count);
        }
        for (uri, text) in &self.docs {
            if !files.iter().any(|(u, _)| u == uri) {
                files.push((uri.clone(), text.clone()));
            }
        }
        let mut out = Vec::new();
        for (uri, text) in files {
            let Ok(tokens) = lex(&text) else { continue };
            let lines = source_lines(&text);
            for s in scan_symbols(&text, &tokens) {
                let mut all = vec![(s.name.clone(), s.kind, s.line, s.sel_start, s.sel_end)];
                for c in &s.children {
                    all.push((c.name.clone(), c.kind, c.line, c.sel_start, c.sel_end));
                }
                for (name, kind, line, start, end) in all {
                    if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                        continue;
                    }
                    let loc = location_json(&uri, range_json(line, start, line, end));
                    out.push(Json::obj(vec![
                        ("name", Json::Str(name)),
                        ("kind", Json::Int(kind)),
                        ("location", loc),
                    ]));
                    if out.len() >= 200 {
                        return out;
                    }
                }
            }
            let _ = &lines;
        }
        out
    }
}

fn invalid_params(id: Option<Json>, msg: &str) -> Outcome {
    Outcome::Send(error_reply(id.unwrap_or(Json::Null), -32602, msg))
}

fn uri_param(params: &Json) -> Option<&str> {
    params.get_path("textDocument.uri").and_then(Json::as_str)
}

fn position_param(params: &Json) -> Option<(u32, u32)> {
    let line = params.get_path("position.line")?.as_i64()?;
    let ch = params.get_path("position.character")?.as_i64()?;
    if line < 0 || ch < 0 {
        return None;
    }
    Some((line as u32, ch as u32))
}

fn source_lines(text: &str) -> Vec<&str> {
    text.split('\n').map(|l| l.trim_end_matches('\r')).collect()
}

fn char_col_to_utf16(line: &str, char_col: usize) -> u32 {
    line.chars()
        .take(char_col)
        .map(|c| c.len_utf16() as u32)
        .sum()
}

/// 符号扫描结果（行号 0 基；列按 UTF-16）。
#[derive(Clone)]
struct Sym {
    name: String,
    kind: i64,
    detail: Option<String>,
    line: u32,
    end_line: u32,
    sel_line: u32,
    sel_start: u32,
    sel_end: u32,
    children: Vec<Sym>,
}

impl Sym {
    fn single_line(name: String, kind: i64, detail: Option<String>, tok: &Token, lines: &[&str]) -> Sym {
        let line = tok.line.saturating_sub(1);
        let text = lines.get(line as usize).copied().unwrap_or("");
        let start = char_col_to_utf16(text, tok.col.saturating_sub(1) as usize);
        let end = start + name.encode_utf16().count() as u32;
        Sym {
            name,
            kind,
            detail,
            line,
            end_line: line,
            sel_line: line,
            sel_start: start,
            sel_end: end,
            children: Vec::new(),
        }
    }
}

fn token_ident(tokens: &[Token], i: usize) -> Option<(&str, &Token)> {
    match tokens.get(i).map(|t| &t.kind) {
        Some(Tok::Ident(s)) => Some((s.as_str(), &tokens[i])),
        _ => None,
    }
}

fn brace_layout(tokens: &[Token]) -> (Vec<i32>, HashMap<usize, usize>) {
    let mut depths = Vec::with_capacity(tokens.len());
    let mut pairs = HashMap::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut depth = 0i32;
    for (i, t) in tokens.iter().enumerate() {
        depths.push(depth);
        match t.kind {
            Tok::LBrace => {
                stack.push(i);
                depth += 1;
            }
            Tok::RBrace => {
                if let Some(open) = stack.pop() {
                    pairs.insert(open, i);
                    depth -= 1;
                }
            }
            _ => {}
        }
    }
    (depths, pairs)
}

fn decl_name_after(tokens: &[Token], kw_idx: usize) -> Option<(&str, usize)> {
    let mut j = kw_idx + 1;
    if matches!(tokens.get(kw_idx).map(|t| &t.kind), Some(Tok::Kw(Kw::Fn))) {
        // `fn name`：紧跟标识符
    }
    if let Some((s, _)) = token_ident(tokens, j) {
        return Some((s, j));
    }
    while j < tokens.len() {
        if let Some((s, _)) = token_ident(tokens, j) {
            return Some((s, j));
        }
        if matches!(tokens[j].kind, Tok::LBrace | Tok::Semi) {
            return None;
        }
        j += 1;
    }
    None
}

/// 顶层项（深度 0）及结构体字段 / 枚举变体 / trait·impl 方法（body 深度 1）。
fn scan_symbols(text: &str, tokens: &[Token]) -> Vec<Sym> {
    let lines = source_lines(text);
    let (depths, pairs) = brace_layout(tokens);
    let last_line = lines.len().saturating_sub(1) as u32;
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        if depths[i] != 0 {
            i += 1;
            continue;
        }
        let (kind, detail, name, name_idx, start_idx): (i64, Option<String>, String, usize, usize) =
            match &tokens[i].kind {
                Tok::Kw(Kw::Fn) => {
                    let Some((n, ni)) = decl_name_after(tokens, i) else {
                        i += 1;
                        continue;
                    };
                    (12, Some("fn".to_string()), n.to_string(), ni, i)
                }
                Tok::Kw(Kw::Spec) => {
                    // spec fn name
                    let mut j = i + 1;
                    if !matches!(tokens.get(j).map(|t| &t.kind), Some(Tok::Kw(Kw::Fn))) {
                        i += 1;
                        continue;
                    }
                    let Some((n, ni)) = top_ident_in(tokens, j + 1) else {
                        i += 1;
                        continue;
                    };
                    j = ni;
                    let _ = j;
                    (12, Some("spec fn".to_string()), n.to_string(), ni, i)
                }
                Tok::Kw(Kw::Lemma) => {
                    let Some((n, ni)) = top_ident_in(tokens, i + 1) else {
                        i += 1;
                        continue;
                    };
                    (12, Some("lemma".to_string()), n.to_string(), ni, i)
                }
                Tok::Kw(Kw::Struct) => {
                    let Some((n, ni)) = top_ident_in(tokens, i + 1) else {
                        i += 1;
                        continue;
                    };
                    (23, Some("struct".to_string()), n.to_string(), ni, i)
                }
                Tok::Kw(Kw::Enum) => {
                    let Some((n, ni)) = top_ident_in(tokens, i + 1) else {
                        i += 1;
                        continue;
                    };
                    (10, Some("enum".to_string()), n.to_string(), ni, i)
                }
                Tok::Kw(Kw::Trait) => {
                    let Some((n, ni)) = top_ident_in(tokens, i + 1) else {
                        i += 1;
                        continue;
                    };
                    (11, Some("trait".to_string()), n.to_string(), ni, i)
                }
                Tok::Kw(Kw::Impl) => {
                    let mut j = i + 1;
                    // 跳过 impl 的泛型参数 `<...>`
                    if matches!(tokens.get(j).map(|t| &t.kind), Some(Tok::Lt)) {
                        let mut angle = 1i32;
                        j += 1;
                        while j < tokens.len() && angle > 0 {
                            match tokens[j].kind {
                                Tok::Lt => angle += 1,
                                Tok::Gt => angle -= 1,
                                Tok::Shr => angle -= 2,
                                Tok::LBrace if depths[j] == 0 => break,
                                _ => {}
                            }
                            j += 1;
                        }
                    }
                    let mut parts: Vec<String> = Vec::new();
                    while j < tokens.len() {
                        match &tokens[j].kind {
                            Tok::LBrace if depths[j] == 0 => break,
                            Tok::Ident(s) => parts.push(s.clone()),
                            Tok::Kw(Kw::For) => parts.push("for".to_string()),
                            Tok::ColonColon => {
                                if let Some(last) = parts.last_mut() {
                                    last.push_str("::");
                                }
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                    let name = if parts.is_empty() {
                        "impl".to_string()
                    } else {
                        format!("impl {}", parts.join(" "))
                    };
                    (5, Some("impl".to_string()), name, i, i)
                }
                Tok::Kw(Kw::Type) => {
                    let Some((n, ni)) = top_ident_in(tokens, i + 1) else {
                        i += 1;
                        continue;
                    };
                    (26, Some("type".to_string()), n.to_string(), ni, i)
                }
                Tok::Kw(Kw::Const) => {
                    let Some((n, ni)) = top_ident_in(tokens, i + 1) else {
                        i += 1;
                        continue;
                    };
                    (14, Some("const".to_string()), n.to_string(), ni, i)
                }
                Tok::Kw(Kw::Static) => {
                    let Some((n, ni)) = top_ident_in(tokens, i + 1) else {
                        i += 1;
                        continue;
                    };
                    (14, Some("static".to_string()), n.to_string(), ni, i)
                }
                _ => {
                    i += 1;
                    continue;
                }
            };

        // 找本项的 body `{ ... }`
        let mut open: Option<usize> = None;
        let mut j = start_idx;
        while j < tokens.len() {
            if depths[j] == 0 && matches!(tokens[j].kind, Tok::LBrace) {
                open = Some(j);
                break;
            }
            if depths[j] == 0
                && j > start_idx
                && matches!(tokens[j].kind, Tok::Kw(Kw::Fn | Kw::Struct | Kw::Enum | Kw::Trait))
            {
                break;
            }
            j += 1;
        }
        let close = open.and_then(|o| pairs.get(&o).copied());
        let end_line = close
            .map(|c| tokens[c].line.saturating_sub(1))
            .unwrap_or(last_line)
            .min(last_line);

        let name_tok = &tokens[name_idx.min(tokens.len() - 1)];
        let mut sym = Sym::single_line(name, kind, detail, name_tok, &lines);
        sym.line = tokens[start_idx].line.saturating_sub(1);
        sym.end_line = end_line;

        if let (Some(o), Some(c)) = (open, close) {
            let detail_kind = sym.detail.as_deref();
            let mut children = Vec::new();
            if matches!(detail_kind, Some("struct")) {
                let mut k = o + 1;
                while k < c {
                    if depths[k] == 1 {
                        if let Tok::Ident(fname) = &tokens[k].kind {
                            let next_is_colon = matches!(tokens.get(k + 1).map(|t| &t.kind), Some(Tok::Colon));
                            if next_is_colon {
                                let ftok = &tokens[k];
                                children.push(Sym::single_line(
                                    fname.clone(),
                                    8,
                                    None,
                                    ftok,
                                    &lines,
                                ));
                            }
                        }
                    }
                    k += 1;
                }
            } else if matches!(detail_kind, Some("enum")) {
                let mut k = o + 1;
                while k < c {
                    if depths[k] == 1 {
                        if let Tok::Ident(vname) = &tokens[k].kind {
                            let prev = if k > 0 { Some(&tokens[k - 1].kind) } else { None };
                            let next = tokens.get(k + 1).map(|t| &t.kind);
                            let ok_prev = !matches!(prev, Some(Tok::At | Tok::ColonColon | Tok::Colon));
                            let ok_next = matches!(
                                next,
                                Some(Tok::Comma | Tok::LParen | Tok::LBrace | Tok::RBrace)
                            );
                            if ok_prev && ok_next {
                                children.push(Sym::single_line(
                                    vname.clone(),
                                    22,
                                    None,
                                    &tokens[k],
                                    &lines,
                                ));
                            }
                        }
                    }
                    k += 1;
                }
            } else if matches!(detail_kind, Some("trait")) || matches!(detail_kind, Some("impl")) {
                let mut k = o + 1;
                while k < c {
                    if depths[k] == 1 && matches!(tokens[k].kind, Tok::Kw(Kw::Fn)) {
                        if let Some((mname, mi)) = top_ident_in(tokens, k + 1) {
                            children.push(Sym::single_line(
                                mname.to_string(),
                                6,
                                Some("fn".to_string()),
                                &tokens[mi],
                                &lines,
                            ));
                        }
                    }
                    k += 1;
                }
            }
            sym.children = children;
        }
        out.push(sym);
        i = close.map(|c| c + 1).unwrap_or(i + 1);
    }
    let _ = text;
    out
}

fn top_ident_in(tokens: &[Token], from: usize) -> Option<(&str, usize)> {
    let mut j = from;
    while j < tokens.len() {
        match &tokens[j].kind {
            Tok::Ident(s) => return Some((s.as_str(), j)),
            Tok::LBrace | Tok::Semi | Tok::RParen => return None,
            _ => j += 1,
        }
    }
    None
}

fn sym_to_json(s: &Sym, lines: &[&str]) -> Json {
    let end_text = lines
        .get(s.end_line as usize)
        .copied()
        .unwrap_or("");
    let end_char = end_text.encode_utf16().count() as u32;
    let range = range_json(s.line, 0, s.end_line.max(s.line), end_char);
    let selection = range_json(s.sel_line, s.sel_start, s.sel_line, s.sel_end);
    let mut fields = vec![
        ("name", Json::Str(s.name.clone())),
        ("kind", Json::Int(s.kind)),
        ("range", range),
        ("selectionRange", selection),
    ];
    if let Some(d) = &s.detail {
        fields.push(("detail", Json::Str(d.clone())));
    }
    if !s.children.is_empty() {
        fields.push((
            "children",
            Json::Arr(s.children.iter().map(|c| sym_to_json(c, lines)).collect()),
        ));
    }
    Json::obj(fields)
}

fn collect_refs_in(
    uri: &str,
    text: &str,
    tokens: &[Token],
    name: &str,
    include_decl: bool,
    out: &mut Vec<Json>,
) {
    let lines = source_lines(text);
    for (i, t) in tokens.iter().enumerate() {
        let Tok::Ident(s) = &t.kind else { continue };
        if s != name {
            continue;
        }
        let is_decl = i > 0
            && matches!(
                tokens[i - 1].kind,
                Tok::Kw(
                    Kw::Fn
                        | Kw::Struct
                        | Kw::Enum
                        | Kw::Trait
                        | Kw::Type
                        | Kw::Const
                        | Kw::Static
                        | Kw::Lemma
                )
            );
        if is_decl && !include_decl {
            continue;
        }
        let line0 = t.line.saturating_sub(1);
        let line_text = lines.get(line0 as usize).copied().unwrap_or("");
        let start = char_col_to_utf16(line_text, t.col.saturating_sub(1) as usize);
        let end = start + s.encode_utf16().count() as u32;
        out.push(location_json(uri, range_json(line0, start, line0, end)));
    }
}

fn imported_target(module: &Module, path: &str, qualifier: &str) -> Option<(PathBuf, String)> {
    let base = Path::new(path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    for imp in &module.imports {
        let target = base.join(&imp.path);
        let Ok(src) = std::fs::read_to_string(&target) else {
            continue;
        };
        let Ok(m) = parse(&src) else { continue };
        let matches_name = imp.alias.as_deref() == Some(qualifier) || m.name == qualifier;
        if matches_name {
            let display = normalize_path(&target);
            return Some((target, path_to_uri(&display)));
        }
    }
    None
}

fn collect_symbol_files(
    dir: &Path,
    out: &mut Vec<(String, String)>,
    seen: &mut Vec<String>,
    depth: usize,
    count: &mut usize,
) {
    if depth > 16 || *count > 400 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if *count > 400 {
            break;
        }
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        if p.is_dir() {
            collect_symbol_files(&p, out, seen, depth + 1, count);
        } else if p.is_file() {
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
            if ext != "lin" && ext != "linx" {
                continue;
            }
            let display = normalize_path(&p);
            let uri = path_to_uri(&display);
            if seen.iter().any(|u| u == &uri) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&p) {
                seen.push(uri.clone());
                out.push((uri, text));
                *count += 1;
            }
        }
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

fn parse_lenient(text: &str) -> Option<Module> {
    match parse(text) {
        Ok(m) => Some(m),
        Err(_) => linx_syntax::parse_recovering(text).0,
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// 规范化文件路径键（存在则 canonicalize，否则统一分隔符；大小写按平台保留）。
fn norm_key(path: &str) -> String {
    let raw = match std::fs::canonicalize(path) {
        Ok(p) => p.to_string_lossy().replace('\\', "/"),
        Err(_) => path.replace('\\', "/"),
    };
    // Windows canonicalize 返回 `\\?\C://...`，去掉 verbatim 前缀以便与 LSP file:/// URI 对齐。
    raw.strip_prefix("//?/").unwrap_or(&raw).to_string()
}

/// 解析文档源码中的直接 import，返回规范化依赖路径（用于缓存反向失效）。
/// 导出接口指纹：仅哈希 `pub` 顶层项的 AST 调试表示；解析失败时退回全文哈希。
fn interface_hash(text: &str) -> u64 {
    let Some(module) = parse_lenient(text) else {
        return fnv1a(text.as_bytes());
    };
    let mut buf = String::new();
    for item in &module.items {
        if !item.is_pub {
            continue;
        }
        // 只取导出签名/字段/变体，不包含函数体与行号，避免实现体变化误判。
        match &item.kind {
            ItemKind::Fn(f) => {
                buf.push_str(&format!(
                    "fn {} {:?} {:?} -> {:?}\n",
                    f.name, f.generics, f.params, f.ret
                ));
            }
            ItemKind::Struct(st) => {
                buf.push_str(&format!("struct {:?}\n", st));
            }
            ItemKind::Enum(e) => {
                buf.push_str(&format!("enum {:?}\n", e));
            }
            ItemKind::Const(c) | ItemKind::Static(c) => {
                buf.push_str(&format!("const {:?}\n", c));
            }
            ItemKind::TypeAlias(t) => {
                buf.push_str(&format!("type {:?}\n", t));
            }
            other => {
                buf.push_str(&format!("{:?}\n", other));
            }
        }
    }
    fnv1a(buf.as_bytes())
}

fn import_dep_paths(path: &str, text: &str) -> Vec<String> {
    let Ok(module) = parse(text) else {
        return Vec::new();
    };
    let base = Path::new(path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let mut out = Vec::new();
    for imp in &module.imports {
        let joined = base.join(&imp.path);
        let key = norm_key(&joined.to_string_lossy());
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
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


const KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "else", "enum", "extern", "false", "fn", "for",
    "ghost", "if", "impl", "import", "in", "lemma", "let", "loop", "match", "module", "mut",
    "pre", "post", "proof", "pub", "requires", "ensures", "invariant", "decreases", "return",
    "self", "Self", "spec", "spawn", "scope", "static", "struct", "trait", "true", "type",
    "unsafe", "var", "while", "forall", "exists", "admit", "apply", "assert", "have", "result",
];

const BUILTIN_FUNCS: &[&str] = &[
    "println", "print", "eprintln", "println", "panic", "assert", "min", "max", "abs", "len",
    "Some", "None", "Ok", "Err", "Vec::new", "String::new", "String::from",
];

const BUILTIN_METHODS: &[&str] = &[
    "len", "is_empty", "push", "pop", "get", "set", "insert", "remove", "swap", "truncate",
    "resize", "extend", "fill", "clear", "contains", "first", "last", "sort", "reverse",
    "clone", "to_vec", "to_string", "as_str", "trim", "trim_start", "trim_end", "to_lowercase",
    "to_uppercase", "starts_with", "ends_with", "find", "replace", "split", "split_whitespace",
    "lines", "chars", "char_at", "slice", "repeat", "join", "as_bytes", "parse_i64",
    "parse_f64", "unwrap", "unwrap_or", "is_some", "is_none", "is_ok", "is_err", "ok", "err",
    "expect", "map", "and_then", "map_err", "sort_by", "copy_from_slice", "push_str",
];

/// 把增量编辑的 `(line, utf16 character)` 范围替换应用到整段文本。
fn apply_incremental(
    text: &str,
    start_line: u32,
    start_char: u32,
    end_line: u32,
    end_char: u32,
    new_text: &str,
) -> String {
    let a = pos_to_offset(text, start_line, start_char);
    let b = pos_to_offset(text, end_line, end_char);
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    let mut out = String::with_capacity(text.len() + new_text.len());
    out.push_str(&text[..a]);
    out.push_str(new_text);
    out.push_str(&text[b..]);
    out
}

fn pos_to_offset(text: &str, line: u32, utf16_col: u32) -> usize {
    let mut cur_line = 0u32;
    let mut line_start = 0usize;
    for (i, ch) in text.char_indices() {
        if cur_line == line {
            break;
        }
        if ch == '\n' {
            cur_line += 1;
            line_start = i + 1;
        }
    }
    if cur_line < line {
        return text.len();
    }
    let rest = &text[line_start..];
    let line_end = rest.find('\n').map(|i| line_start + i).unwrap_or(text.len());
    let line_str = &text[line_start..line_end];
    let mut units = 0u32;
    for (i, ch) in line_str.char_indices() {
        if units >= utf16_col {
            return line_start + i;
        }
        let w = ch.len_utf16() as u32;
        if units + w > utf16_col {
            return line_start + i;
        }
        units += w;
    }
    line_end
}

fn semantic_kind(tokens: &[Token], i: usize) -> i32 {
    match &tokens[i].kind {
        Tok::Kw(_) => 0,
        Tok::Ident(_) => {
            let prev = if i > 0 { Some(&tokens[i - 1].kind) } else { None };
            let next = tokens.get(i + 1).map(|t| &t.kind);
            let decl_type = matches!(
                prev,
                Some(Tok::Kw(Kw::Struct))
                    | Some(Tok::Kw(Kw::Enum))
                    | Some(Tok::Kw(Kw::Trait))
                    | Some(Tok::Kw(Kw::Impl))
                    | Some(Tok::Kw(Kw::Type))
            );
            if decl_type {
                2
            } else if matches!(next, Some(Tok::LParen)) {
                1
            } else if matches!(prev, Some(Tok::Dot)) {
                1
            } else {
                let name = match &tokens[i].kind {
                    Tok::Ident(s) => s,
                    _ => "",
                };
                if name.chars().next().map_or(false, |c| c.is_uppercase()) {
                    2
                } else {
                    3
                }
            }
        }
        Tok::Lifetime(_) => 7,
        Tok::Int(_) | Tok::Float(_) => 4,
        Tok::Str(_) | Tok::Char(_) => 5,
        Tok::Eof => -1,
        other => {
            if other.symbol().is_empty() {
                -1
            } else {
                6
            }
        }
    }
}

fn token_utf16_len(kind: &Tok, line: &str, char_idx: usize) -> u32 {
    match kind {
        Tok::Ident(s) | Tok::Lifetime(s) | Tok::Int(s) | Tok::Float(s) => {
            let extra = if matches!(kind, Tok::Lifetime(_)) { 1 } else { 0 };
            s.encode_utf16().count() as u32 + extra
        }
        Tok::Kw(k) => k.as_str().encode_utf16().count() as u32,
        Tok::Str(_) | Tok::Char(_) => {
            let chars: Vec<char> = line.chars().collect();
            if chars.is_empty() {
                return 0;
            }
            let quote = if matches!(kind, Tok::Str(_)) { '"' } else { '\'' };
            let start = char_idx.min(chars.len().saturating_sub(1));
            let mut len = 0u32;
            let mut i = start;
            let mut escaped = false;
            while i < chars.len() {
                let c = chars[i];
                len += c.len_utf16() as u32;
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == quote && i > start {
                    break;
                }
                i += 1;
            }
            len
        }
        Tok::Eof => 0,
        other => other.symbol().encode_utf16().count() as u32,
    }
}
