use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kw {
    As,
    Break,
    Const,
    Continue,
    Else,
    Enum,
    Extern,
    False,
    Fn,
    For,
    Ghost,
    If,
    Impl,
    Import,
    In,
    Lemma,
    Let,
    Loop,
    Match,
    Module,
    Mut,
    Pre,
    Post,
    Proof,
    Pub,
    Requires,
    Ensures,
    Invariant,
    Decreases,
    Return,
    SelfUpper,
    SelfLower,
    Spec,
    Spawn,
    Scope,
    Static,
    Struct,
    Trait,
    True,
    Type,
    Unsafe,
    Var,
    While,
    Forall,
    Exists,
}

impl Kw {
    pub fn from_str(s: &str) -> Option<Kw> {
        Some(match s {
            "as" => Kw::As,
            "break" => Kw::Break,
            "const" => Kw::Const,
            "continue" => Kw::Continue,
            "else" => Kw::Else,
            "enum" => Kw::Enum,
            "extern" => Kw::Extern,
            "false" => Kw::False,
            "fn" => Kw::Fn,
            "for" => Kw::For,
            "ghost" => Kw::Ghost,
            "if" => Kw::If,
            "impl" => Kw::Impl,
            "import" => Kw::Import,
            "in" => Kw::In,
            "lemma" => Kw::Lemma,
            "let" => Kw::Let,
            "loop" => Kw::Loop,
            "match" => Kw::Match,
            "module" => Kw::Module,
            "mut" => Kw::Mut,
            "pre" => Kw::Pre,
            "post" => Kw::Post,
            "proof" => Kw::Proof,
            "pub" => Kw::Pub,
            "requires" => Kw::Requires,
            "ensures" => Kw::Ensures,
            "invariant" => Kw::Invariant,
            "decreases" => Kw::Decreases,
            "return" => Kw::Return,
            "Self" => Kw::SelfUpper,
            "self" => Kw::SelfLower,
            "spec" => Kw::Spec,
            "spawn" => Kw::Spawn,
            "scope" => Kw::Scope,
            "static" => Kw::Static,
            "struct" => Kw::Struct,
            "trait" => Kw::Trait,
            "true" => Kw::True,
            "type" => Kw::Type,
            "unsafe" => Kw::Unsafe,
            "var" => Kw::Var,
            "while" => Kw::While,
            "forall" => Kw::Forall,
            "exists" => Kw::Exists,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kw::As => "as",
            Kw::Break => "break",
            Kw::Const => "const",
            Kw::Continue => "continue",
            Kw::Else => "else",
            Kw::Enum => "enum",
            Kw::Extern => "extern",
            Kw::False => "false",
            Kw::Fn => "fn",
            Kw::For => "for",
            Kw::Ghost => "ghost",
            Kw::If => "if",
            Kw::Impl => "impl",
            Kw::Import => "import",
            Kw::In => "in",
            Kw::Lemma => "lemma",
            Kw::Let => "let",
            Kw::Loop => "loop",
            Kw::Match => "match",
            Kw::Module => "module",
            Kw::Mut => "mut",
            Kw::Pre => "pre",
            Kw::Post => "post",
            Kw::Proof => "proof",
            Kw::Pub => "pub",
            Kw::Requires => "requires",
            Kw::Ensures => "ensures",
            Kw::Invariant => "invariant",
            Kw::Decreases => "decreases",
            Kw::Return => "return",
            Kw::SelfUpper => "Self",
            Kw::SelfLower => "self",
            Kw::Spec => "spec",
            Kw::Spawn => "spawn",
            Kw::Scope => "scope",
            Kw::Static => "static",
            Kw::Struct => "struct",
            Kw::Trait => "trait",
            Kw::True => "true",
            Kw::Type => "type",
            Kw::Unsafe => "unsafe",
            Kw::Var => "var",
            Kw::While => "while",
            Kw::Forall => "forall",
            Kw::Exists => "exists",
        }
    }
}

impl fmt::Display for Kw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Lifetime(String),
    Int(String),
    Float(String),
    Str(String),
    Char(char),
    Kw(Kw),

    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Semi,
    Colon,
    ColonColon,
    ColonEq,
    Dot,
    DotDot,
    DotDotEq,
    Arrow,
    FatArrow,
    Iff,
    At,
    Question,
    Underscore,

    Eq,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Amp,
    AmpAmp,
    Pipe,
    PipePipe,
    Caret,
    Bang,
    Shl,
    Shr,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,
    ShlEq,
    ShrEq,

    Eof,
}

impl Tok {
    pub fn describe(&self) -> String {
        match self {
            Tok::Ident(s) => format!("标识符 `{s}`"),
            Tok::Lifetime(s) => format!("生命周期 `'{s}`"),
            Tok::Int(s) => format!("整数 `{s}`"),
            Tok::Float(s) => format!("浮点数 `{s}`"),
            Tok::Str(_) => "字符串".to_string(),
            Tok::Char(c) => format!("字符 `{c}`"),
            Tok::Kw(k) => format!("关键字 `{k}`"),
            Tok::Eof => "文件结尾".to_string(),
            other => format!("`{}`", other.symbol()),
        }
    }

    pub fn symbol(&self) -> &'static str {
        match self {
            Tok::LParen => "(",
            Tok::RParen => ")",
            Tok::LBrace => "{",
            Tok::RBrace => "}",
            Tok::LBracket => "[",
            Tok::RBracket => "]",
            Tok::Comma => ",",
            Tok::Semi => ";",
            Tok::Colon => ":",
            Tok::ColonColon => "::",
            Tok::ColonEq => ":=",
            Tok::Dot => ".",
            Tok::DotDot => "..",
            Tok::DotDotEq => "..=",
            Tok::Arrow => "->",
            Tok::FatArrow => "=>",
            Tok::Iff => "<=>",
            Tok::At => "@",
            Tok::Question => "?",
            Tok::Underscore => "_",
            Tok::Eq => "=",
            Tok::EqEq => "==",
            Tok::Ne => "!=",
            Tok::Lt => "<",
            Tok::Le => "<=",
            Tok::Gt => ">",
            Tok::Ge => ">=",
            Tok::Plus => "+",
            Tok::Minus => "-",
            Tok::Star => "*",
            Tok::Slash => "/",
            Tok::Percent => "%",
            Tok::Amp => "&",
            Tok::AmpAmp => "&&",
            Tok::Pipe => "|",
            Tok::PipePipe => "||",
            Tok::Caret => "^",
            Tok::Bang => "!",
            Tok::Shl => "<<",
            Tok::Shr => ">>",
            Tok::PlusEq => "+=",
            Tok::MinusEq => "-=",
            Tok::StarEq => "*=",
            Tok::SlashEq => "/=",
            Tok::PercentEq => "%=",
            Tok::AmpEq => "&=",
            Tok::PipeEq => "|=",
            Tok::CaretEq => "^=",
            Tok::ShlEq => "<<=",
            Tok::ShrEq => ">>=",
            _ => "",
        }
    }

    /// 赋值运算符（语句级）。
    pub fn assign_op(&self) -> Option<&'static str> {
        Some(match self {
            Tok::Eq => "=",
            Tok::PlusEq => "+=",
            Tok::MinusEq => "-=",
            Tok::StarEq => "*=",
            Tok::SlashEq => "/=",
            Tok::PercentEq => "%=",
            Tok::AmpEq => "&=",
            Tok::PipeEq => "|=",
            Tok::CaretEq => "^=",
            Tok::ShlEq => "<<=",
            Tok::ShrEq => ">>=",
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: Tok,
    pub line: u32,
    pub col: u32,
    pub newline_before: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: u32,
    pub col: u32,
    pub message: String,
}

impl Diagnostic {
    pub fn new(line: u32, col: u32, message: impl Into<String>) -> Self {
        Self {
            line,
            col,
            message: message.into(),
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.message)
    }
}

impl std::error::Error for Diagnostic {}
