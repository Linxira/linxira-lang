use crate::ast::*;
use crate::lexer::lex;
use crate::token::{Diagnostic, Kw, Tok, Token};

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
    no_struct: bool,
    no_fat_arrow: bool,
    /// 容错模式：块内语句出错时记录诊断并跳到下一条语句，而不是立即失败。
    recovering: bool,
    /// 容错模式收集到的语法诊断。
    diags: Vec<Diagnostic>,
}

pub fn parse(src: &str) -> Result<Module, Diagnostic> {
    let toks = lex(src)?;
    let mut p = Parser {
        toks,
        pos: 0,
        no_struct: false,
        no_fat_arrow: false,
        recovering: false,
        diags: Vec::new(),
    };
    p.parse_file()
}

/// 条目级错误恢复解析：跳过出错的顶层条目并继续解析后续条目，
/// 返回部分模块与全部语法诊断（供 LSP 在存在语法错误时继续提供符号/补全/hover）。
/// 注意：当前恢复粒度是顶层 `fn/struct/enum/...` 条目；出错条目本身被丢弃，
/// 同一函数体内的后续合法条目不会被保留（这不是完整 CST，后续可细化到语句级）。
pub fn parse_recovering(src: &str) -> (Option<Module>, Vec<Diagnostic>) {
    let toks = match lex(src) {
        Ok(t) => t,
        Err(d) => return (None, vec![d]),
    };
    let mut p = Parser {
        toks,
        pos: 0,
        no_struct: false,
        no_fat_arrow: false,
        recovering: true,
        diags: Vec::new(),
    };
    match p.parse_file_recovering() {
        Ok((m, diags)) => (Some(m), diags),
        Err(d) => (None, vec![d]),
    }
}

/// 块内一步解析结果：普通语句或尾表达式。
enum BlockStep {
    Stmt(Stmt),
    Tail(Expr),
}

/// 解析单个表达式（供字符串插值等场景复用）。
pub fn parse_expr(src: &str) -> Result<Expr, Diagnostic> {
    let toks = lex(src)?;
    let mut p = Parser {
        toks,
        pos: 0,
        no_struct: false,
        no_fat_arrow: false,
        recovering: false,
        diags: Vec::new(),
    };
    let e = p.parse_expr()?;
    if !p.at(&Tok::Eof) {
        return Err(p.err("表达式后有多余内容"));
    }
    Ok(e)
}

impl Parser {
    // ----------------------------- 基础操作 -----------------------------

    fn peek(&self) -> &Token {
        let i = self.pos.min(self.toks.len() - 1);
        &self.toks[i]
    }

    fn peek_nth(&self, n: usize) -> &Token {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i]
    }

    fn bump(&mut self) -> Token {
        let t = self.peek().clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn at(&self, k: &Tok) -> bool {
        &self.peek().kind == k
    }

    fn at_kw(&self, k: Kw) -> bool {
        self.peek().kind == Tok::Kw(k)
    }

    fn eat(&mut self, k: &Tok) -> bool {
        if self.at(k) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, k: Kw) -> bool {
        if self.at_kw(k) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn err(&self, msg: impl Into<String>) -> Diagnostic {
        let t = self.peek();
        Diagnostic::new(t.line, t.col, msg)
    }

    fn expect(&mut self, k: &Tok, what: &str) -> Result<(), Diagnostic> {
        if self.at(k) {
            self.bump();
            Ok(())
        } else {
            let t = self.peek();
            Err(Diagnostic::new(
                t.line,
                t.col,
                format!("预期{what}，但遇到{}", t.kind.describe()),
            ))
        }
    }

    fn expect_kw(&mut self, k: Kw, what: &str) -> Result<(), Diagnostic> {
        if self.at_kw(k) {
            self.bump();
            Ok(())
        } else {
            let t = self.peek();
            Err(Diagnostic::new(
                t.line,
                t.col,
                format!("预期{what} (`{k}`)，但遇到{}", t.kind.describe()),
            ))
        }
    }

    fn expect_ident(&mut self) -> Result<String, Diagnostic> {
        match self.peek().kind.clone() {
            Tok::Ident(s) => {
                self.bump();
                Ok(s)
            }
            _ => {
                let t = self.peek();
                Err(Diagnostic::new(
                    t.line,
                    t.col,
                    format!("预期标识符，但遇到{}", t.kind.describe()),
                ))
            }
        }
    }

    fn expect_string(&mut self) -> Result<String, Diagnostic> {
        match self.peek().kind.clone() {
            Tok::Str(s) => {
                self.bump();
                Ok(s)
            }
            _ => {
                let t = self.peek();
                Err(Diagnostic::new(
                    t.line,
                    t.col,
                    format!("预期字符串字面量，但遇到{}", t.kind.describe()),
                ))
            }
        }
    }

    /// 消耗一个 `>`；把 `>>` 拆成两个 `>`，以支持 `Vec<Vec<u8>>`。
    fn eat_gt(&mut self) -> Result<(), Diagnostic> {
        match self.peek().kind.clone() {
            Tok::Gt => {
                self.bump();
                Ok(())
            }
            Tok::Shr => {
                let t = self.peek().clone();
                self.toks[self.pos] = Token {
                    kind: Tok::Gt,
                    line: t.line,
                    col: t.col,
                    newline_before: t.newline_before,
                };
                self.toks.insert(
                    self.pos + 1,
                    Token {
                        kind: Tok::Gt,
                        line: t.line,
                        col: t.col + 1,
                        newline_before: false,
                    },
                );
                self.bump();
                Ok(())
            }
            Tok::Ge => {
                let t = self.peek().clone();
                self.toks[self.pos] = Token {
                    kind: Tok::Gt,
                    line: t.line,
                    col: t.col,
                    newline_before: t.newline_before,
                };
                self.toks.insert(
                    self.pos + 1,
                    Token {
                        kind: Tok::Eq,
                        line: t.line,
                        col: t.col + 1,
                        newline_before: false,
                    },
                );
                self.bump();
                Ok(())
            }
            _ => self.expect(&Tok::Gt, " `>`"),
        }
    }

    fn skip_semis(&mut self) {
        while self.at(&Tok::Semi) {
            self.bump();
        }
    }

    // ----------------------------- 文件与模块 -----------------------------

    fn parse_file(&mut self) -> Result<Module, Diagnostic> {
        self.expect_kw(Kw::Module, "模块声明")?;
        let name = self.expect_ident()?;
        let mut attrs = Vec::new();
        // 模块属性只属于声明行；换行后的 `@` 是下一个条目的属性。
        while self.at(&Tok::At) && !self.peek().newline_before {
            attrs.push(self.parse_attr()?);
        }

        let mut imports = Vec::new();
        while self.at_kw(Kw::Import) {
            imports.push(self.parse_import()?);
        }

        let mut items = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&Tok::Eof) {
                break;
            }
            items.push(self.parse_item()?);
        }

        Ok(Module {
            name,
            attrs,
            imports,
            items,
        })
    }

    /// 容错版 `parse_file`：模块头/属性严格解析；import 与顶层条目出错时记录诊断、
    /// 跳到下一行行首的顶层条目起始 token 继续解析。
    fn parse_file_recovering(&mut self) -> Result<(Module, Vec<Diagnostic>), Diagnostic> {
        self.expect_kw(Kw::Module, "模块声明")?;
        let name = self.expect_ident()?;
        let mut attrs = Vec::new();
        while self.at(&Tok::At) && !self.peek().newline_before {
            attrs.push(self.parse_attr()?);
        }
        let mut imports = Vec::new();
        while self.at_kw(Kw::Import) {
            let start = self.pos;
            match self.parse_import() {
                Ok(i) => imports.push(i),
                Err(d) => {
                    self.diags.push(d);
                    self.recover_to_next_line_item();
                    if self.pos <= start {
                        self.bump();
                    }
                }
            }
        }
        let mut items = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&Tok::Eof) {
                break;
            }
            let start = self.pos;
            match self.parse_item() {
                Ok(item) => items.push(item),
                Err(d) => {
                    self.diags.push(d);
                    self.recover_to_next_line_item();
                    if self.pos <= start {
                        self.bump();
                    }
                }
            }
        }
        Ok((
            Module {
                name,
                attrs,
                imports,
                items,
            },
            std::mem::take(&mut self.diags),
        ))
    }

    fn at_top_item_start(&self) -> bool {
        matches!(
            self.peek().kind,
            Tok::Kw(
                Kw::Fn
                    | Kw::Unsafe
                    | Kw::Spec
                    | Kw::Lemma
                    | Kw::Struct
                    | Kw::Enum
                    | Kw::Trait
                    | Kw::Impl
                    | Kw::Type
                    | Kw::Const
                    | Kw::Static
                    | Kw::Extern
                    | Kw::Pub
                    | Kw::Import
            ) | Tok::At
        )
    }

    /// 错误恢复同步点：跳过当前出错条目剩余 token，停在下一行行首（col == 1）
    /// 的顶层条目关键字/属性/import，或文件末尾。至少消费一个 token 保证前进。
    fn recover_to_next_line_item(&mut self) {
        if self.at(&Tok::Eof) {
            return;
        }
        let start_line = self.peek().line;
        self.bump();
        while !self.at(&Tok::Eof) {
            let t = self.peek();
            if t.newline_before && t.col <= 1 && t.line > start_line && self.at_top_item_start() {
                break;
            }
            self.bump();
        }
    }

    fn parse_import(&mut self) -> Result<Import, Diagnostic> {
        let line = self.peek().line;
        self.expect_kw(Kw::Import, "`import`")?;
        let path = self.expect_string()?;
        let alias = if self.eat_kw(Kw::As) {
            Some(self.expect_ident()?)
        } else {
            None
        };
        Ok(Import { path, alias, line })
    }

    fn parse_attr(&mut self) -> Result<Attr, Diagnostic> {
        self.expect(&Tok::At, "`@`")?;
        let name = self.expect_ident()?;
        let mut args = Vec::new();
        if self.eat(&Tok::LParen) {
            while !self.at(&Tok::RParen) {
                let arg = match self.peek().kind.clone() {
                    Tok::Str(s) => {
                        self.bump();
                        AttrArg::Str(s)
                    }
                    Tok::Int(s) => {
                        self.bump();
                        AttrArg::Int(s)
                    }
                    Tok::Ident(id) => {
                        self.bump();
                        if self.eat(&Tok::Eq) {
                            let v = match self.peek().kind.clone() {
                                Tok::Ident(v) => {
                                    self.bump();
                                    v
                                }
                                _ => {
                                    return Err(self.err("属性参数 `=` 后预期标识符"));
                                }
                            };
                            AttrArg::KeyVal(id, v)
                        } else {
                            AttrArg::Name(id)
                        }
                    }
                    _ => return Err(self.err("无法解析属性参数")),
                };
                args.push(arg);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(&Tok::RParen, "`)`")?;
        }
        Ok(Attr { name, args })
    }

    fn parse_attrs(&mut self) -> Result<Vec<Attr>, Diagnostic> {
        let mut attrs = Vec::new();
        while self.at(&Tok::At) {
            attrs.push(self.parse_attr()?);
        }
        Ok(attrs)
    }

    // ------------------------------- 条目 ---------------------------------

    fn parse_item(&mut self) -> Result<Item, Diagnostic> {
        let attrs = self.parse_attrs()?;
        let is_pub = self.eat_kw(Kw::Pub);
        let kind = match self.peek().kind.clone() {
            Tok::Kw(Kw::Fn) | Tok::Kw(Kw::Unsafe) => ItemKind::Fn(self.parse_fn_item()?),
            Tok::Kw(Kw::Spec) => ItemKind::SpecFn(self.parse_spec_fn()?),
            Tok::Kw(Kw::Lemma) => ItemKind::Lemma(self.parse_lemma()?),
            Tok::Kw(Kw::Struct) => ItemKind::Struct(self.parse_struct()?),
            Tok::Kw(Kw::Enum) => ItemKind::Enum(self.parse_enum()?),
            Tok::Kw(Kw::Trait) => ItemKind::Trait(self.parse_trait()?),
            Tok::Kw(Kw::Impl) => ItemKind::Impl(self.parse_impl()?),
            Tok::Kw(Kw::Type) => ItemKind::TypeAlias(self.parse_type_alias()?),
            Tok::Kw(Kw::Const) => ItemKind::Const(self.parse_const()?),
            Tok::Kw(Kw::Static) => ItemKind::Static(self.parse_const()?),
            Tok::Kw(Kw::Extern) => ItemKind::ExternBlock(self.parse_extern_block()?),
            _ => {
                let t = self.peek();
                return Err(Diagnostic::new(
                    t.line,
                    t.col,
                    format!(
                        "预期条目（fn/struct/enum/trait/impl/type/const/static/extern/spec/lemma），但遇到{}",
                        t.kind.describe()
                    ),
                ));
            }
        };
        Ok(Item {
            attrs,
            is_pub,
            kind,
        })
    }

    fn parse_fn_item(&mut self) -> Result<FnItem, Diagnostic> {
        let line = self.peek().line;
        let contract = if self.at_kw(Kw::Unsafe) {
            Some(self.parse_contract()?)
        } else {
            None
        };
        self.expect_kw(Kw::Fn, "`fn`")?;
        let name = self.expect_ident()?;
        let generics = self.parse_generics()?;
        let params = self.parse_params()?;
        let ret = if self.eat(&Tok::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let effects = if self.at(&Tok::Bang) {
            self.parse_effects()?
        } else {
            Vec::new()
        };
        let specs = self.parse_specs()?;
        let body = self.parse_block()?;
        let proof = if self.at_kw(Kw::Proof) {
            Some(self.parse_proof_block()?)
        } else {
            None
        };
        Ok(FnItem {
            contract,
            name,
            line,
            generics,
            params,
            ret,
            effects,
            specs,
            body,
            proof,
        })
    }

    fn parse_fn_sig(&mut self) -> Result<FnSig, Diagnostic> {
        let contract = if self.at_kw(Kw::Unsafe) {
            Some(self.parse_contract()?)
        } else {
            None
        };
        self.expect_kw(Kw::Fn, "`fn`")?;
        let name = self.expect_ident()?;
        let generics = self.parse_generics()?;
        let params = self.parse_params()?;
        let ret = if self.eat(&Tok::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let effects = if self.at(&Tok::Bang) {
            self.parse_effects()?
        } else {
            Vec::new()
        };
        let specs = self.parse_specs()?;
        Ok(FnSig {
            contract,
            name,
            generics,
            params,
            ret,
            effects,
            specs,
        })
    }

    fn parse_contract(&mut self) -> Result<Contract, Diagnostic> {
        self.expect_kw(Kw::Unsafe, "`unsafe`")?;
        self.expect(&Tok::LBracket, "`[`")?;
        let mut clauses = Vec::new();
        loop {
            let kind = if self.eat_kw(Kw::Pre) {
                "pre".to_string()
            } else if self.eat_kw(Kw::Post) {
                "post".to_string()
            } else {
                let t = self.peek();
                return Err(Diagnostic::new(
                    t.line,
                    t.col,
                    format!(
                        "预期契约子句 `pre:` 或 `post:`，但遇到{}",
                        t.kind.describe()
                    ),
                ));
            };
            self.expect(&Tok::Colon, "`:`")?;
            let expr = self.parse_expr()?;
            clauses.push(ContractClause { kind, expr });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(&Tok::RBracket, "`]`")?;
        Ok(Contract { clauses })
    }

    fn parse_effects(&mut self) -> Result<Vec<Eff>, Diagnostic> {
        self.expect(&Tok::Bang, "`!`")?;
        let mut effs = Vec::new();
        loop {
            let name = self.parse_path_name()?;
            let args = if self.at(&Tok::Lt) {
                self.parse_type_args()?
            } else {
                Vec::new()
            };
            effs.push(Eff { name, args });
            if !self.eat(&Tok::Plus) {
                break;
            }
        }
        Ok(effs)
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, Diagnostic> {
        self.expect(&Tok::LParen, "`(`")?;
        let mut params = Vec::new();
        while !self.at(&Tok::RParen) {
            let ghost = self.eat_kw(Kw::Ghost);
            let kind = if !ghost && self.at_kw(Kw::SelfLower) {
                self.bump();
                ParamKind::Receiver("self".to_string())
            } else if !ghost
                && self.at_kw(Kw::Mut)
                && self.peek_nth(1).kind == Tok::Kw(Kw::SelfLower)
            {
                self.bump();
                self.bump();
                ParamKind::Receiver("mut self".to_string())
            } else if !ghost && self.at(&Tok::Amp) {
                self.bump();
                let mut recv = String::from("&");
                if let Tok::Lifetime(lt) = self.peek().kind.clone() {
                    self.bump();
                    recv.push('\'');
                    recv.push_str(&lt);
                    recv.push(' ');
                }
                if self.eat_kw(Kw::Mut) {
                    recv.push_str("mut ");
                }
                if !self.at_kw(Kw::SelfLower) {
                    return Err(self.err("预期 `self`（接收者）"));
                }
                self.bump();
                recv.push_str("self");
                ParamKind::Receiver(recv)
            } else {
                let name = self.expect_ident()?;
                self.expect(&Tok::Colon, "`:`")?;
                let ty = self.parse_type()?;
                ParamKind::Normal { name, ty }
            };
            params.push(Param { ghost, kind });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(&Tok::RParen, "`)`")?;
        Ok(params)
    }

    fn parse_generics(&mut self) -> Result<Generics, Diagnostic> {
        if !self.at(&Tok::Lt) {
            return Ok(Generics { params: Vec::new() });
        }
        self.bump();
        let mut params = Vec::new();
        while !self.at(&Tok::Gt) {
            match self.peek().kind.clone() {
                Tok::Lifetime(lt) => {
                    self.bump();
                    params.push(GenericParam::Lifetime(lt));
                }
                Tok::Ident(name) => {
                    self.bump();
                    let mut bounds = Vec::new();
                    if self.eat(&Tok::Colon) {
                        loop {
                            bounds.push(self.parse_bound()?);
                            if !self.eat(&Tok::Plus) {
                                break;
                            }
                        }
                    }
                    params.push(GenericParam::Type { name, bounds });
                }
                Tok::Gt => break,
                Tok::Shr => break,
                _ => return Err(self.err("预期泛型参数（标识符或生命周期）")),
            }
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.eat_gt()?;
        Ok(Generics { params })
    }

    fn parse_bound(&mut self) -> Result<String, Diagnostic> {
        if let Tok::Lifetime(lt) = self.peek().kind.clone() {
            self.bump();
            return Ok(format!("'{lt}"));
        }
        let name = self.parse_path_name()?;
        if self.at(&Tok::Lt) {
            let args = self.parse_type_args()?;
            let rendered: Vec<String> = args.iter().map(render_type).collect();
            Ok(format!("{}<{}>", name, rendered.join(", ")))
        } else {
            Ok(name)
        }
    }

    fn parse_type_args(&mut self) -> Result<Vec<Type>, Diagnostic> {
        self.expect(&Tok::Lt, "`<`")?;
        let mut args = Vec::new();
        while !self.at(&Tok::Gt) && !matches!(self.peek().kind, Tok::Shr | Tok::Ge) {
            args.push(self.parse_type()?);
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.eat_gt()?;
        Ok(args)
    }

    fn parse_specs(&mut self) -> Result<Vec<SpecClause>, Diagnostic> {
        let mut specs = Vec::new();
        loop {
            let kind = match self.peek().kind {
                Tok::Kw(Kw::Requires) => "requires",
                Tok::Kw(Kw::Ensures) => "ensures",
                Tok::Kw(Kw::Invariant) => "invariant",
                Tok::Kw(Kw::Decreases) => "decreases",
                _ => break,
            };
            self.bump();
            // 规格表达式以 `{`（函数体/循环体）或下一个规格关键字结束，
            // 因此这里禁止把 `{` 解析成结构体字面量。
            let expr = self.parse_expr_cond()?;
            specs.push(SpecClause {
                kind: kind.to_string(),
                expr,
            });
        }
        Ok(specs)
    }

    fn parse_spec_fn(&mut self) -> Result<SpecFnItem, Diagnostic> {
        self.expect_kw(Kw::Spec, "`spec`")?;
        self.expect_kw(Kw::Fn, "`fn`")?;
        let name = self.expect_ident()?;
        let generics = self.parse_generics()?;
        let params = self.parse_params()?;
        self.expect(&Tok::Arrow, "`->`")?;
        let ret = self.parse_type()?;
        let body = self.parse_block()?;
        Ok(SpecFnItem {
            name,
            generics,
            params,
            ret,
            body,
        })
    }

    fn parse_lemma(&mut self) -> Result<LemmaItem, Diagnostic> {
        self.expect_kw(Kw::Lemma, "`lemma`")?;
        let name = self.expect_ident()?;
        let generics = self.parse_generics()?;
        let params = self.parse_params()?;
        let specs = self.parse_specs()?;
        let proof = self.parse_proof_block()?;
        Ok(LemmaItem {
            name,
            generics,
            params,
            specs,
            proof,
        })
    }

    fn parse_proof_block(&mut self) -> Result<Vec<ProofStmt>, Diagnostic> {
        if self.at_kw(Kw::Proof) {
            self.bump();
        }
        self.expect(&Tok::LBrace, "`{`")?;
        let mut stmts = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&Tok::RBrace) {
                break;
            }
            match self.peek().kind.clone() {
                Tok::Ident(s) if s == "admit" => {
                    self.bump();
                    stmts.push(ProofStmt::Admit);
                }
                Tok::Ident(s) if s == "assert" => {
                    self.bump();
                    stmts.push(ProofStmt::Assert(self.parse_expr()?));
                }
                Tok::Ident(s) if s == "apply" => {
                    self.bump();
                    stmts.push(ProofStmt::Apply(self.parse_expr()?));
                }
                Tok::Ident(s) if s == "have" => {
                    self.bump();
                    let name = self.expect_ident()?;
                    self.expect(&Tok::Colon, "`:`")?;
                    let claim = self.parse_expr()?;
                    let by = if matches!(&self.peek().kind, Tok::Ident(b) if b == "by") {
                        self.bump();
                        Some(self.parse_expr()?)
                    } else {
                        None
                    };
                    stmts.push(ProofStmt::Have { name, claim, by });
                }
                _ => return Err(self.err("预期证明语句（admit/assert/apply/have）")),
            }
        }
        self.expect(&Tok::RBrace, "`}`")?;
        Ok(stmts)
    }

    fn parse_field(&mut self) -> Result<Field, Diagnostic> {
        let attrs = self.parse_attrs()?;
        let is_pub = self.eat_kw(Kw::Pub);
        let name = self.expect_ident()?;
        self.expect(&Tok::Colon, "`:`")?;
        let ty = self.parse_type()?;
        Ok(Field {
            attrs,
            is_pub,
            name,
            ty,
        })
    }

    fn parse_struct(&mut self) -> Result<StructItem, Diagnostic> {
        self.expect_kw(Kw::Struct, "`struct`")?;
        let name = self.expect_ident()?;
        let generics = self.parse_generics()?;
        self.expect(&Tok::LBrace, "`{`")?;
        let mut fields = Vec::new();
        while !self.at(&Tok::RBrace) {
            fields.push(self.parse_field()?);
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(&Tok::RBrace, "`}`")?;
        Ok(StructItem {
            name,
            generics,
            fields,
        })
    }

    fn parse_enum(&mut self) -> Result<EnumItem, Diagnostic> {
        self.expect_kw(Kw::Enum, "`enum`")?;
        let name = self.expect_ident()?;
        let generics = self.parse_generics()?;
        self.expect(&Tok::LBrace, "`{`")?;
        let mut variants = Vec::new();
        while !self.at(&Tok::RBrace) {
            let attrs = self.parse_attrs()?;
            let vname = self.expect_ident()?;
            let fields = if self.eat(&Tok::LParen) {
                let mut tys = Vec::new();
                while !self.at(&Tok::RParen) {
                    tys.push(self.parse_type()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RParen, "`)`")?;
                VariantFields::Tuple(tys)
            } else if self.eat(&Tok::LBrace) {
                let mut fields = Vec::new();
                while !self.at(&Tok::RBrace) {
                    fields.push(self.parse_field()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RBrace, "`}`")?;
                VariantFields::Struct(fields)
            } else {
                VariantFields::Unit
            };
            variants.push(Variant {
                attrs,
                name: vname,
                fields,
            });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(&Tok::RBrace, "`}`")?;
        Ok(EnumItem {
            name,
            generics,
            variants,
        })
    }

    fn parse_trait(&mut self) -> Result<TraitItem, Diagnostic> {
        self.expect_kw(Kw::Trait, "`trait`")?;
        let name = self.expect_ident()?;
        let generics = self.parse_generics()?;
        let mut bounds = Vec::new();
        if self.eat(&Tok::Colon) {
            loop {
                bounds.push(self.parse_bound()?);
                if !self.eat(&Tok::Plus) {
                    break;
                }
            }
        }
        self.expect(&Tok::LBrace, "`{`")?;
        let mut members = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&Tok::RBrace) {
                break;
            }
            let attrs = self.parse_attrs()?;
            let is_pub = self.eat_kw(Kw::Pub);
            let sig = self.parse_fn_sig()?;
            members.push(TraitMember { attrs, is_pub, sig });
        }
        self.expect(&Tok::RBrace, "`}`")?;
        Ok(TraitItem {
            name,
            generics,
            bounds,
            members,
        })
    }

    fn parse_impl(&mut self) -> Result<ImplItem, Diagnostic> {
        self.expect_kw(Kw::Impl, "`impl`")?;
        let generics = self.parse_generics()?;
        let first_ty = self.parse_type()?;
        let (trait_ty, self_ty) = if self.eat_kw(Kw::For) {
            let second = self.parse_type()?;
            (Some(first_ty), second)
        } else {
            (None, first_ty)
        };
        self.expect(&Tok::LBrace, "`{`")?;
        let mut methods = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&Tok::RBrace) {
                break;
            }
            let attrs = self.parse_attrs()?;
            let is_pub = self.eat_kw(Kw::Pub);
            let f = self.parse_fn_item()?;
            methods.push(Method { attrs, is_pub, f });
        }
        self.expect(&Tok::RBrace, "`}`")?;
        Ok(ImplItem {
            generics,
            trait_ty,
            self_ty,
            methods,
        })
    }

    fn parse_type_alias(&mut self) -> Result<TypeAliasItem, Diagnostic> {
        self.expect_kw(Kw::Type, "`type`")?;
        let name = self.expect_ident()?;
        let generics = self.parse_generics()?;
        self.expect(&Tok::Eq, "`=`")?;
        let ty = self.parse_type()?;
        Ok(TypeAliasItem { name, generics, ty })
    }

    fn parse_const(&mut self) -> Result<ConstItem, Diagnostic> {
        self.bump(); // const / static
        let name = self.expect_ident()?;
        self.expect(&Tok::Colon, "`:`")?;
        let ty = self.parse_type()?;
        self.expect(&Tok::Eq, "`=`")?;
        let value = self.parse_expr()?;
        Ok(ConstItem { name, ty, value })
    }

    fn parse_extern_block(&mut self) -> Result<ExternBlock, Diagnostic> {
        self.expect_kw(Kw::Extern, "`extern`")?;
        let abi = self.expect_string()?;
        self.expect(&Tok::LBrace, "`{`")?;
        let mut items = Vec::new();
        loop {
            self.skip_semis();
            if self.at(&Tok::RBrace) {
                break;
            }
            let attrs = self.parse_attrs()?;
            let is_pub = self.eat_kw(Kw::Pub);
            let contract = if self.at_kw(Kw::Unsafe) {
                Some(self.parse_contract()?)
            } else {
                None
            };
            self.expect_kw(Kw::Fn, "`fn`")?;
            let name = self.expect_ident()?;
            let params = self.parse_params()?;
            let ret = if self.eat(&Tok::Arrow) {
                Some(self.parse_type()?)
            } else {
                None
            };
            let specs = self.parse_specs()?;
            items.push(ExternItem {
                attrs,
                is_pub,
                contract,
                name,
                params,
                ret,
                specs,
            });
        }
        self.expect(&Tok::RBrace, "`}`")?;
        Ok(ExternBlock { abi, items })
    }

    // ------------------------------- 类型 ---------------------------------

    fn parse_type(&mut self) -> Result<Type, Diagnostic> {
        match self.peek().kind.clone() {
            Tok::Amp => {
                self.bump();
                let lifetime = if let Tok::Lifetime(lt) = self.peek().kind.clone() {
                    self.bump();
                    Some(lt)
                } else {
                    None
                };
                let mutable = self.eat_kw(Kw::Mut);
                let inner = self.parse_type()?;
                Ok(Type::Ref {
                    lifetime,
                    mutable,
                    inner: Box::new(inner),
                })
            }
            Tok::Star => {
                self.bump();
                let mutable = if self.eat_kw(Kw::Mut) {
                    true
                } else if self.eat_kw(Kw::Const) {
                    false
                } else {
                    return Err(self.err("预期 `const` 或 `mut`（裸指针类型）"));
                };
                let inner = self.parse_type()?;
                Ok(Type::Ptr {
                    mutable,
                    inner: Box::new(inner),
                })
            }
            Tok::LBracket => {
                self.bump();
                let inner = self.parse_type()?;
                if self.eat(&Tok::Semi) {
                    let len = self.parse_expr()?;
                    self.expect(&Tok::RBracket, "`]`")?;
                    Ok(Type::Array(Box::new(inner), Box::new(len)))
                } else {
                    self.expect(&Tok::RBracket, "`]`")?;
                    Ok(Type::Slice(Box::new(inner)))
                }
            }
            Tok::LParen => {
                self.bump();
                let mut tys = Vec::new();
                while !self.at(&Tok::RParen) {
                    tys.push(self.parse_type()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RParen, "`)`")?;
                Ok(Type::Tuple(tys))
            }
            Tok::Bang => {
                self.bump();
                Ok(Type::Never)
            }
            Tok::Kw(Kw::Fn) => {
                self.bump();
                self.expect(&Tok::LParen, "`(`")?;
                let mut params = Vec::new();
                while !self.at(&Tok::RParen) {
                    params.push(self.parse_type()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RParen, "`)`")?;
                let ret = if self.eat(&Tok::Arrow) {
                    Some(Box::new(self.parse_type()?))
                } else {
                    None
                };
                let effects = if self.at(&Tok::Bang) {
                    self.parse_effects()?
                } else {
                    Vec::new()
                };
                Ok(Type::Fn {
                    params,
                    ret,
                    effects,
                })
            }
            Tok::Ident(_) | Tok::Kw(Kw::SelfUpper) | Tok::Kw(Kw::SelfLower) => {
                let path = self.parse_type_path_bare()?;
                let args = if self.at(&Tok::Lt) {
                    self.parse_type_args()?
                } else {
                    Vec::new()
                };
                Ok(Type::Named { path, args })
            }
            _ => {
                let t = self.peek();
                Err(Diagnostic::new(
                    t.line,
                    t.col,
                    format!("预期类型，但遇到{}", t.kind.describe()),
                ))
            }
        }
    }

    /// 解析类型中的 `a::b::c` 路径，**不吞掉**后面的泛型实参：
    /// `Chan<i64>` 应得到 `Named { path: "Chan", args: [i64] }`。
    fn parse_type_path_bare(&mut self) -> Result<String, Diagnostic> {
        let mut s = self.parse_segment_name()?;
        while self.at(&Tok::ColonColon)
            && matches!(
                self.peek_nth(1).kind,
                Tok::Ident(_) | Tok::Kw(Kw::SelfUpper) | Tok::Kw(Kw::SelfLower)
            )
        {
            self.bump();
            let seg = self.parse_segment_name()?;
            s.push_str("::");
            s.push_str(&seg);
        }
        Ok(s)
    }

    /// 解析 `a::b::c` 风格的名称路径（类型、效果、模式中使用）。
    fn parse_path_name(&mut self) -> Result<String, Diagnostic> {
        let mut s = self.parse_segment_name()?;
        if self.at(&Tok::Lt) {
            let args = self.parse_type_args()?;
            let rendered: Vec<String> = args.iter().map(render_type).collect();
            s.push_str(&format!("<{}>", rendered.join(", ")));
        }
        while self.at(&Tok::ColonColon)
            && matches!(
                self.peek_nth(1).kind,
                Tok::Ident(_) | Tok::Kw(Kw::SelfUpper) | Tok::Kw(Kw::SelfLower)
            )
        {
            self.bump();
            let seg = self.parse_segment_name()?;
            s.push_str("::");
            s.push_str(&seg);
            if self.at(&Tok::Lt) {
                let args = self.parse_type_args()?;
                let rendered: Vec<String> = args.iter().map(render_type).collect();
                s.push_str(&format!("<{}>", rendered.join(", ")));
            }
        }
        Ok(s)
    }

    fn parse_segment_name(&mut self) -> Result<String, Diagnostic> {
        match self.peek().kind.clone() {
            Tok::Ident(s) => {
                self.bump();
                Ok(s)
            }
            Tok::Kw(Kw::SelfUpper) => {
                self.bump();
                Ok("Self".to_string())
            }
            Tok::Kw(Kw::SelfLower) => {
                self.bump();
                Ok("self".to_string())
            }
            _ => {
                let t = self.peek();
                Err(Diagnostic::new(
                    t.line,
                    t.col,
                    format!("预期标识符，但遇到{}", t.kind.describe()),
                ))
            }
        }
    }

    // ------------------------------- 语句 ---------------------------------

    fn parse_block(&mut self) -> Result<Block, Diagnostic> {
        self.expect(&Tok::LBrace, "`{`")?;
        let mut stmts = Vec::new();
        let mut tail = None;
        let mut tail_line = None;
        loop {
            self.skip_semis();
            if self.at(&Tok::RBrace) {
                break;
            }
            if self.at(&Tok::Eof) {
                return Err(self.err("块未闭合：缺少 `}`"));
            }
            let line = self.peek().line;
            let start = self.pos;
            match self.parse_block_stmt(line) {
                Ok(BlockStep::Stmt(stmt)) => stmts.push(SpannedStmt { stmt, line }),
                Ok(BlockStep::Tail(expr)) => {
                    tail = Some(Box::new(expr));
                    tail_line = Some(line);
                    break;
                }
                Err(d) => {
                    if self.recovering {
                        self.diags.push(d);
                        self.recover_stmt(start);
                        if self.pos <= start {
                            self.bump();
                        }
                    } else {
                        return Err(d);
                    }
                }
            }
        }
        self.expect(&Tok::RBrace, "`}`")?;
        Ok(Block {
            stmts,
            tail,
            tail_line,
        })
    }

    /// 语句级错误恢复同步点：跳过当前出错语句剩余 token，停在：
    /// - 当前块的 `}`（让 parse_block 正常收尾）；
    /// - 文件末尾；
    /// - 下一行行首且列号不大于当前语句起始列（即在同层或更外层开始的新语句）。
    fn recover_stmt(&mut self, start: usize) {
        if self.at(&Tok::Eof) {
            return;
        }
        let start_col = self.toks.get(start).map(|t| t.col).unwrap_or(1);
        if self.at(&Tok::RBrace) {
            return;
        }
        self.bump();
        while !self.at(&Tok::Eof) {
            if self.at(&Tok::RBrace) {
                break;
            }
            let t = self.peek();
            if t.newline_before && t.col <= start_col {
                break;
            }
            self.bump();
        }
    }

    fn parse_block_stmt(&mut self, line: u32) -> Result<BlockStep, Diagnostic> {
        let _ = line;
        let ghost = self.at_kw(Kw::Ghost);
        if ghost || self.at_kw(Kw::Let) || self.at_kw(Kw::Var) {
            if ghost {
                self.bump();
            }
            let is_let = self.at_kw(Kw::Let);
            if is_let || self.at_kw(Kw::Var) {
                let is_let = self.at_kw(Kw::Let);
                self.bump();
                let pat = self.parse_pattern()?;
                let ty = if self.eat(&Tok::Colon) {
                    Some(self.parse_type()?)
                } else {
                    None
                };
                if is_let {
                    self.expect(&Tok::Eq, "`=`")?;
                    let init = self.parse_expr()?;
                    return Ok(BlockStep::Stmt(Stmt::Let {
                        ghost,
                        pat,
                        ty,
                        init,
                    }));
                } else {
                    let init = if self.eat(&Tok::Eq) {
                        Some(self.parse_expr()?)
                    } else {
                        None
                    };
                    return Ok(BlockStep::Stmt(Stmt::Var {
                        ghost,
                        pat,
                        ty,
                        init,
                    }));
                }
            } else {
                return Err(self.err("`ghost` 后只允许 `let` 或 `var`"));
            }
        }

        if self.at_kw(Kw::While) {
            self.bump();
            if self.eat_kw(Kw::Let) {
                let pat = self.parse_pattern()?;
                self.expect(&Tok::Eq, "`=`")?;
                let value = self.parse_expr_cond()?;
                let body = self.parse_block()?;
                return Ok(BlockStep::Stmt(Stmt::WhileLet { pat, value, body }));
            }
            let cond = self.parse_expr_cond()?;
            let specs = self.parse_specs()?;
            let body = self.parse_block()?;
            return Ok(BlockStep::Stmt(Stmt::While { cond, specs, body }));
        }

        if self.at_kw(Kw::For) {
            self.bump();
            if matches!(self.peek().kind, Tok::Ident(_))
                && self.peek_nth(1).kind == Tok::ColonEq
            {
                let init_name = self.expect_ident()?;
                self.bump(); // :=
                let init = self.parse_expr()?;
                self.expect(&Tok::Semi, "`;`")?;
                let cond = self.parse_expr_cond()?;
                self.expect(&Tok::Semi, "`;`")?;
                let step_name = self.expect_ident()?;
                let step_op = match self.peek().kind.assign_op() {
                    Some(op) => {
                        self.bump();
                        op.to_string()
                    }
                    None => return Err(self.err("预期赋值运算符（`=`/`+=` 等）")),
                };
                let step = self.parse_expr()?;
                let body = self.parse_block()?;
                return Ok(BlockStep::Stmt(Stmt::ForC {
                    init_name,
                    init,
                    cond,
                    step_name,
                    step_op,
                    step,
                    body,
                }));
            } else {
                let pat = self.parse_pattern()?;
                self.expect_kw(Kw::In, "`in`")?;
                let iter = self.parse_expr_cond()?;
                let body = self.parse_block()?;
                return Ok(BlockStep::Stmt(Stmt::ForIn { pat, iter, body }));
            }
        }

        // 短变量声明 `x := e`
        if matches!(self.peek().kind, Tok::Ident(_)) && self.peek_nth(1).kind == Tok::ColonEq {
            let name = self.expect_ident()?;
            self.bump();
            let init = self.parse_expr()?;
            return Ok(BlockStep::Stmt(Stmt::Var {
                ghost: false,
                pat: Pattern::Ident(name),
                ty: None,
                init: Some(init),
            }));
        }

        let expr = self.parse_expr()?;
        if let Some(op) = self.peek().kind.assign_op() {
            self.bump();
            let value = self.parse_expr()?;
            return Ok(BlockStep::Stmt(Stmt::Assign {
                target: expr,
                op: op.to_string(),
                value,
            }));
        }
        if self.at(&Tok::RBrace) {
            return Ok(BlockStep::Tail(expr));
        }
        Ok(BlockStep::Stmt(Stmt::Expr(expr)))
    }

    fn parse_expr_cond(&mut self) -> Result<Expr, Diagnostic> {
        let old = self.no_struct;
        self.no_struct = true;
        let e = self.parse_expr();
        self.no_struct = old;
        e
    }

    // ------------------------------ 表达式 --------------------------------

    fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_or()?;
        loop {
            let op = match self.peek().kind {
                Tok::FatArrow if !self.no_fat_arrow => "=>",
                Tok::Iff => "<=>",
                Tok::DotDot => "..",
                Tok::DotDotEq => "..=",
                _ => break,
            };
            self.bump();
            let rhs = self.parse_or()?;
            lhs = Expr::Binary {
                op: op.to_string(),
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_and()?;
        while self.at(&Tok::PipePipe) {
            self.bump();
            let rhs = self.parse_and()?;
            lhs = bin("||", lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_cmp()?;
        while self.at(&Tok::AmpAmp) {
            self.bump();
            let rhs = self.parse_cmp()?;
            lhs = bin("&&", lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_cmp(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_bitor()?;
        loop {
            let op = match self.peek().kind {
                Tok::EqEq => "==",
                Tok::Ne => "!=",
                Tok::Lt => "<",
                Tok::Le => "<=",
                Tok::Gt => ">",
                Tok::Ge => ">=",
                _ => break,
            };
            self.bump();
            let rhs = self.parse_bitor()?;
            lhs = bin(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_bitor(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_bitxor()?;
        while self.at(&Tok::Pipe) {
            self.bump();
            let rhs = self.parse_bitxor()?;
            lhs = bin("|", lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_bitand()?;
        while self.at(&Tok::Caret) {
            self.bump();
            let rhs = self.parse_bitand()?;
            lhs = bin("^", lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_shift()?;
        while self.at(&Tok::Amp) {
            self.bump();
            let rhs = self.parse_shift()?;
            lhs = bin("&", lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_add()?;
        loop {
            let op = match self.peek().kind {
                Tok::Shl => "<<",
                Tok::Shr => ">>",
                _ => break,
            };
            self.bump();
            let rhs = self.parse_add()?;
            lhs = bin(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek().kind {
                Tok::Plus => "+",
                Tok::Minus => "-",
                _ => break,
            };
            self.bump();
            let rhs = self.parse_mul()?;
            lhs = bin(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_cast()?;
        loop {
            let op = match self.peek().kind {
                Tok::Star => "*",
                Tok::Slash => "/",
                Tok::Percent => "%",
                _ => break,
            };
            self.bump();
            let rhs = self.parse_cast()?;
            lhs = bin(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_cast(&mut self) -> Result<Expr, Diagnostic> {
        let mut e = self.parse_unary()?;
        while self.at_kw(Kw::As) {
            self.bump();
            let ty = self.parse_type()?;
            e = Expr::Cast {
                expr: Box::new(e),
                ty,
            };
        }
        Ok(e)
    }

    fn parse_unary(&mut self) -> Result<Expr, Diagnostic> {
        match self.peek().kind {
            Tok::Bang => {
                self.bump();
                let e = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: "!".to_string(),
                    expr: Box::new(e),
                })
            }
            Tok::Minus => {
                self.bump();
                let e = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: "-".to_string(),
                    expr: Box::new(e),
                })
            }
            Tok::Amp => {
                self.bump();
                let mutable = self.eat_kw(Kw::Mut);
                let e = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: if mutable { "&mut" } else { "&" }.to_string(),
                    expr: Box::new(e),
                })
            }
            Tok::Star => {
                self.bump();
                let e = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: "*".to_string(),
                    expr: Box::new(e),
                })
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<Expr, Diagnostic> {
        let mut e = self.parse_primary()?;
        loop {
            match self.peek().kind.clone() {
                Tok::LParen if !self.peek().newline_before => {
                    self.bump();
                    let args = self.parse_args_after_lparen()?;
                    e = Expr::Call {
                        callee: Box::new(e),
                        args,
                    };
                }
                Tok::Dot => {
                    self.bump();
                    match self.peek().kind.clone() {
                        Tok::Ident(name) => {
                            self.bump();
                            if self.at(&Tok::LParen) && !self.peek().newline_before {
                                self.bump();
                                let args = self.parse_args_after_lparen()?;
                                e = Expr::MethodCall {
                                    recv: Box::new(e),
                                    name,
                                    args,
                                };
                            } else {
                                e = Expr::Field {
                                    recv: Box::new(e),
                                    name,
                                };
                            }
                        }
                        Tok::Int(idx) => {
                            self.bump();
                            e = Expr::TupleIndex {
                                recv: Box::new(e),
                                index: idx,
                            };
                        }
                        _ => return Err(self.err("`.` 后预期字段名或方法名")),
                    }
                }
                Tok::LBracket if !self.peek().newline_before => {
                    self.bump();
                    let index = self.parse_expr()?;
                    self.expect(&Tok::RBracket, "`]`")?;
                    e = Expr::Index {
                        recv: Box::new(e),
                        index: Box::new(index),
                    };
                }
                Tok::Question => {
                    self.bump();
                    e = Expr::Try(Box::new(e));
                }
                _ => break,
            }
        }
        Ok(e)
    }

    fn parse_args_after_lparen(&mut self) -> Result<Vec<Expr>, Diagnostic> {
        let mut args = Vec::new();
        while !self.at(&Tok::RParen) {
            args.push(self.parse_expr()?);
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(&Tok::RParen, "`)`")?;
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<Expr, Diagnostic> {
        let tok = self.peek().clone();
        match tok.kind {
            Tok::Int(s) => {
                self.bump();
                Ok(Expr::Int(s))
            }
            Tok::Float(s) => {
                self.bump();
                Ok(Expr::Float(s))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Expr::Str(s))
            }
            Tok::Char(c) => {
                self.bump();
                Ok(Expr::Char(c))
            }
            Tok::Kw(Kw::True) => {
                self.bump();
                Ok(Expr::Bool(true))
            }
            Tok::Kw(Kw::False) => {
                self.bump();
                Ok(Expr::Bool(false))
            }
            Tok::LParen => {
                self.bump();
                if self.eat(&Tok::RParen) {
                    return Ok(Expr::Unit);
                }
                let first = self.parse_expr()?;
                if self.eat(&Tok::Comma) {
                    let mut elems = vec![first];
                    while !self.at(&Tok::RParen) {
                        elems.push(self.parse_expr()?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(&Tok::RParen, "`)`")?;
                    Ok(Expr::Tuple(elems))
                } else {
                    self.expect(&Tok::RParen, "`)`")?;
                    Ok(first)
                }
            }
            Tok::LBracket => {
                self.bump();
                if self.eat(&Tok::RBracket) {
                    return Ok(Expr::Array(Vec::new()));
                }
                let first = self.parse_expr()?;
                if self.eat(&Tok::Semi) {
                    let len = self.parse_expr()?;
                    self.expect(&Tok::RBracket, "`]`")?;
                    Ok(Expr::ArrayRepeat {
                        value: Box::new(first),
                        len: Box::new(len),
                    })
                } else {
                    let mut elems = vec![first];
                    while self.eat(&Tok::Comma) {
                        if self.at(&Tok::RBracket) {
                            break;
                        }
                        elems.push(self.parse_expr()?);
                    }
                    self.expect(&Tok::RBracket, "`]`")?;
                    Ok(Expr::Array(elems))
                }
            }
            Tok::LBrace => Ok(Expr::Block(self.parse_block()?)),
            Tok::Kw(Kw::Loop) => {
                self.bump();
                let block = self.parse_block()?;
                Ok(Expr::Loop(block))
            }
            Tok::Kw(Kw::If) => self.parse_if_expr(),
            Tok::Kw(Kw::Match) => self.parse_match_expr(),
            Tok::Kw(Kw::Scope) => {
                self.bump();
                let block = self.parse_block()?;
                Ok(Expr::Scope(block))
            }
            Tok::Kw(Kw::Spawn) => {
                self.bump();
                let e = self.parse_expr()?;
                Ok(Expr::Spawn(Box::new(e)))
            }
            Tok::Kw(Kw::Unsafe) => {
                let contract = self.parse_contract()?;
                let body = self.parse_block()?;
                Ok(Expr::Unsafe {
                    clauses: contract.clauses,
                    body,
                })
            }
            Tok::Kw(Kw::Forall) | Tok::Kw(Kw::Exists) => {
                let kind = if self.at_kw(Kw::Forall) {
                    "forall"
                } else {
                    "exists"
                }
                .to_string();
                self.bump();
                self.expect(&Tok::Pipe, "`|`")?;
                let mut binds = Vec::new();
                while !self.at(&Tok::Pipe) {
                    let pat = self.parse_pattern()?;
                    self.expect(&Tok::Colon, "`:`")?;
                    let ty = self.parse_type()?;
                    binds.push((pat, ty));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::Pipe, "`|`")?;
                let body = self.parse_expr()?;
                Ok(Expr::Quant {
                    kind,
                    binds,
                    body: Box::new(body),
                })
            }
            Tok::Kw(Kw::Return) => {
                self.bump();
                if self.at(&Tok::RBrace)
                    || self.at(&Tok::Semi)
                    || self.at(&Tok::Eof)
                    || self.peek().newline_before
                {
                    Ok(Expr::Return(None))
                } else {
                    Ok(Expr::Return(Some(Box::new(self.parse_expr()?))))
                }
            }
            Tok::Kw(Kw::Break) => {
                self.bump();
                Ok(Expr::Break)
            }
            Tok::Kw(Kw::Continue) => {
                self.bump();
                Ok(Expr::Continue)
            }
            Tok::PipePipe => {
                self.bump();
                let body = self.parse_expr()?;
                Ok(Expr::Closure {
                    params: Vec::new(),
                    body: Box::new(body),
                })
            }
            Tok::Pipe => {
                self.bump();
                let mut params = Vec::new();
                while !self.at(&Tok::Pipe) {
                    let name = self.expect_ident()?;
                    let ty = if self.eat(&Tok::Colon) {
                        Some(self.parse_type()?)
                    } else {
                        None
                    };
                    params.push((name, ty));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::Pipe, "`|`")?;
                let body = self.parse_expr()?;
                Ok(Expr::Closure {
                    params,
                    body: Box::new(body),
                })
            }
            Tok::Ident(_) | Tok::Kw(Kw::SelfUpper) | Tok::Kw(Kw::SelfLower) => {
                let path = self.parse_path_expr()?;
                if self.at(&Tok::LBrace) && !self.no_struct {
                    self.bump();
                    let mut fields = Vec::new();
                    while !self.at(&Tok::RBrace) {
                        let name = self.expect_ident()?;
                        let value = if self.eat(&Tok::Colon) {
                            Some(self.parse_expr()?)
                        } else {
                            None
                        };
                        fields.push((name, value));
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(&Tok::RBrace, "`}`")?;
                    Ok(Expr::StructLit { path, fields })
                } else {
                    Ok(Expr::Path(path))
                }
            }
            _ => Err(Diagnostic::new(
                tok.line,
                tok.col,
                format!("预期表达式，但遇到{}", tok.kind.describe()),
            )),
        }
    }

    fn parse_path_expr(&mut self) -> Result<String, Diagnostic> {
        let mut s = self.parse_segment_name()?;
        if self.at(&Tok::ColonColon) && self.peek_nth(1).kind == Tok::Lt {
            self.bump();
            let args = self.parse_type_args()?;
            let rendered: Vec<String> = args.iter().map(render_type).collect();
            s.push_str(&format!("::<{}>", rendered.join(", ")));
        }
        while self.at(&Tok::ColonColon)
            && matches!(
                self.peek_nth(1).kind,
                Tok::Ident(_) | Tok::Kw(Kw::SelfUpper) | Tok::Kw(Kw::SelfLower)
            )
        {
            self.bump();
            let seg = self.parse_segment_name()?;
            s.push_str("::");
            s.push_str(&seg);
            if self.at(&Tok::ColonColon) && self.peek_nth(1).kind == Tok::Lt {
                self.bump();
                let args = self.parse_type_args()?;
                let rendered: Vec<String> = args.iter().map(render_type).collect();
                s.push_str(&format!("::<{}>", rendered.join(", ")));
            }
        }
        Ok(s)
    }

    fn parse_if_expr(&mut self) -> Result<Expr, Diagnostic> {
        self.expect_kw(Kw::If, "`if`")?;
        if self.eat_kw(Kw::Let) {
            let pat = self.parse_pattern()?;
            self.expect(&Tok::Eq, "`=`")?;
            let value = self.parse_expr_cond()?;
            let then = self.parse_block()?;
            let else_ = self.parse_else()?;
            Ok(Expr::IfLet {
                pat,
                value: Box::new(value),
                then,
                else_,
            })
        } else {
            let cond = self.parse_expr_cond()?;
            let then = self.parse_block()?;
            let else_ = self.parse_else()?;
            Ok(Expr::If {
                cond: Box::new(cond),
                then,
                else_,
            })
        }
    }

    fn parse_else(&mut self) -> Result<Option<Box<Expr>>, Diagnostic> {
        if self.eat_kw(Kw::Else) {
            if self.at_kw(Kw::If) {
                Ok(Some(Box::new(self.parse_if_expr()?)))
            } else {
                Ok(Some(Box::new(Expr::Block(self.parse_block()?))))
            }
        } else {
            Ok(None)
        }
    }

    fn parse_match_expr(&mut self) -> Result<Expr, Diagnostic> {
        self.expect_kw(Kw::Match, "`match`")?;
        let scrutinee = self.parse_expr_cond()?;
        self.expect(&Tok::LBrace, "`{`")?;
        let mut arms = Vec::new();
        loop {
            while self.at(&Tok::Comma) || self.at(&Tok::Semi) {
                self.bump();
            }
            if self.at(&Tok::RBrace) {
                break;
            }
            let pat = self.parse_pattern()?;
            let guard = if self.eat_kw(Kw::If) {
                let old = self.no_fat_arrow;
                self.no_fat_arrow = true;
                let g = self.parse_expr();
                self.no_fat_arrow = old;
                Some(g?)
            } else {
                None
            };
            self.expect(&Tok::FatArrow, "`=>`")?;
            let body = self.parse_expr()?;
            self.eat(&Tok::Comma);
            arms.push(MatchArm { pat, guard, body });
        }
        self.expect(&Tok::RBrace, "`}`")?;
        Ok(Expr::Match {
            scrutinee: Box::new(scrutinee),
            arms,
        })
    }

    // ------------------------------- 模式 ---------------------------------

    fn parse_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        match self.peek().kind.clone() {
            Tok::Underscore => {
                self.bump();
                Ok(Pattern::Wild)
            }
            Tok::Int(_)
            | Tok::Float(_)
            | Tok::Str(_)
            | Tok::Char(_)
            | Tok::Kw(Kw::True | Kw::False) => {
                let e = self.parse_primary()?;
                Ok(Pattern::Lit(Box::new(e)))
            }
            Tok::Minus => {
                self.bump();
                match self.peek().kind.clone() {
                    Tok::Int(s) => {
                        self.bump();
                        Ok(Pattern::Lit(Box::new(Expr::Unary {
                            op: "-".to_string(),
                            expr: Box::new(Expr::Int(s)),
                        })))
                    }
                    Tok::Float(s) => {
                        self.bump();
                        Ok(Pattern::Lit(Box::new(Expr::Unary {
                            op: "-".to_string(),
                            expr: Box::new(Expr::Float(s)),
                        })))
                    }
                    _ => Err(self.err("`-` 后预期数字字面量")),
                }
            }
            Tok::LParen => {
                self.bump();
                let mut pats = Vec::new();
                while !self.at(&Tok::RParen) {
                    pats.push(self.parse_pattern()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RParen, "`)`")?;
                Ok(Pattern::Tuple(pats))
            }
            Tok::Ident(_) | Tok::Kw(Kw::SelfUpper) => {
                let mut path = self.parse_segment_name()?;
                while self.at(&Tok::ColonColon)
                    && matches!(
                        self.peek_nth(1).kind,
                        Tok::Ident(_) | Tok::Kw(Kw::SelfUpper)
                    )
                {
                    self.bump();
                    let seg = self.parse_segment_name()?;
                    path.push_str("::");
                    path.push_str(&seg);
                }
                if self.eat(&Tok::LParen) {
                    let mut pats = Vec::new();
                    while !self.at(&Tok::RParen) {
                        pats.push(self.parse_pattern()?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(&Tok::RParen, "`)`")?;
                    Ok(Pattern::Variant { path, fields: pats })
                } else if self.at(&Tok::LBrace) {
                    self.bump();
                    let mut fields = Vec::new();
                    while !self.at(&Tok::RBrace) {
                        let name = self.expect_ident()?;
                        let p = if self.eat(&Tok::Colon) {
                            Some(self.parse_pattern()?)
                        } else {
                            None
                        };
                        fields.push((name, p));
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(&Tok::RBrace, "`}`")?;
                    Ok(Pattern::Struct { path, fields })
                } else if !path.contains("::")
                    && path
                        .chars()
                        .next()
                        .map_or(false, |c| c.is_lowercase() || c == '_')
                {
                    Ok(Pattern::Ident(path))
                } else {
                    Ok(Pattern::Variant {
                        path,
                        fields: Vec::new(),
                    })
                }
            }
            _ => {
                let t = self.peek();
                Err(Diagnostic::new(
                    t.line,
                    t.col,
                    format!("预期模式，但遇到{}", t.kind.describe()),
                ))
            }
        }
    }
}

fn bin(op: &str, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary {
        op: op.to_string(),
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

pub fn render_type(t: &Type) -> String {
    match t {
        Type::Ref {
            lifetime,
            mutable,
            inner,
        } => {
            let mut s = String::from("&");
            if let Some(lt) = lifetime {
                s.push('\'');
                s.push_str(lt);
                s.push(' ');
            }
            if *mutable {
                s.push_str("mut ");
            }
            s.push_str(&render_type(inner));
            s
        }
        Type::Ptr { mutable, inner } => {
            format!(
                "*{} {}",
                if *mutable { "mut" } else { "const" },
                render_type(inner)
            )
        }
        Type::Slice(inner) => format!("[{}]", render_type(inner)),
        Type::Array(inner, len) => format!("[{}; {:?}]", render_type(inner), len),
        Type::Tuple(tys) => {
            let parts: Vec<String> = tys.iter().map(render_type).collect();
            format!("({})", parts.join(", "))
        }
        Type::Never => "!".to_string(),
        Type::Fn {
            params,
            ret,
            effects,
        } => {
            let parts: Vec<String> = params.iter().map(render_type).collect();
            let mut s = format!("fn({})", parts.join(", "));
            if let Some(r) = ret {
                s.push_str(" -> ");
                s.push_str(&render_type(r));
            }
            if !effects.is_empty() {
                let e: Vec<&str> = effects.iter().map(|e| e.name.as_str()).collect();
                s.push_str(" ! ");
                s.push_str(&e.join(" + "));
            }
            s
        }
        Type::Named { path, args } => {
            if args.is_empty() {
                path.clone()
            } else {
                let parts: Vec<String> = args.iter().map(render_type).collect();
                format!("{}<{}>", path, parts.join(", "))
            }
        }
    }
}
