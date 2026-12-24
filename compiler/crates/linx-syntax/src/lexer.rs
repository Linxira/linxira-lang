use crate::token::{Diagnostic, Kw, Tok, Token};

pub struct Lexer<'a> {
    chars: Vec<char>,
    src: &'a str,
    idx: usize,
    line: u32,
    col: u32,
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str) -> Self {
        Self {
            chars: src.chars().collect(),
            src,
            idx: 0,
            line: 1,
            col: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.idx).copied()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.idx + n).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.idx += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }

    fn err(&self, line: u32, col: u32, msg: impl Into<String>) -> Diagnostic {
        Diagnostic::new(line, col, msg)
    }

    fn skip_ws_and_comments(&mut self) -> Result<bool, Diagnostic> {
        let mut newline = false;
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    if c == '\n' {
                        newline = true;
                    }
                    self.bump();
                }
                Some('/') if self.peek_at(1) == Some('/') => {
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                Some('/') if self.peek_at(1) == Some('*') => {
                    let (l, c) = (self.line, self.col);
                    self.bump();
                    self.bump();
                    let mut depth = 1usize;
                    while depth > 0 {
                        match self.peek() {
                            Some('/') if self.peek_at(1) == Some('*') => {
                                self.bump();
                                self.bump();
                                depth += 1;
                            }
                            Some('*') if self.peek_at(1) == Some('/') => {
                                self.bump();
                                self.bump();
                                depth -= 1;
                            }
                            Some('\n') => {
                                newline = true;
                                self.bump();
                            }
                            Some(_) => {
                                self.bump();
                            }
                            None => {
                                return Err(self.err(l, c, "块注释未闭合：缺少 `*/`"));
                            }
                        }
                    }
                }
                _ => break,
            }
        }
        Ok(newline)
    }

    fn lex_number(&mut self, newline: bool) -> Result<Token, Diagnostic> {
        let (line, col) = (self.line, self.col);
        let mut text = String::new();

        if self.peek() == Some('0')
            && matches!(self.peek_at(1), Some('x' | 'X' | 'b' | 'B' | 'o' | 'O'))
        {
            text.push(self.bump().unwrap());
            let radix_ch = self.bump().unwrap();
            text.push(radix_ch);
            let radix = match radix_ch {
                'x' | 'X' => 16,
                'b' | 'B' => 2,
                _ => 8,
            };
            let mut digits = 0usize;
            while let Some(c) = self.peek() {
                if c == '_' {
                    text.push(self.bump().unwrap());
                } else if c.is_digit(radix) {
                    digits += 1;
                    text.push(self.bump().unwrap());
                } else {
                    break;
                }
            }
            if digits == 0 {
                return Err(self.err(line, col, "进制字面量缺少数字"));
            }
            self.lex_suffix(&mut text);
            return Ok(Token {
                kind: Tok::Int(text),
                line,
                col,
                newline_before: newline,
            });
        }

        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '_' {
                text.push(self.bump().unwrap());
            } else {
                break;
            }
        }

        let mut is_float = false;
        if self.peek() == Some('.') && self.peek_at(1).map_or(false, |c| c.is_ascii_digit()) {
            is_float = true;
            text.push(self.bump().unwrap());
            while let Some(c) = self.peek() {
                if c.is_ascii_digit() || c == '_' {
                    text.push(self.bump().unwrap());
                } else {
                    break;
                }
            }
        }
        if is_float && matches!(self.peek(), Some('e' | 'E')) {
            let save = (self.idx, self.line, self.col);
            let mut exp = String::new();
            exp.push(self.bump().unwrap());
            if matches!(self.peek(), Some('+' | '-')) {
                exp.push(self.bump().unwrap());
            }
            let mut has_digit = false;
            while let Some(c) = self.peek() {
                if c.is_ascii_digit() {
                    has_digit = true;
                    exp.push(self.bump().unwrap());
                } else {
                    break;
                }
            }
            if has_digit {
                text.push_str(&exp);
            } else {
                self.idx = save.0;
                self.line = save.1;
                self.col = save.2;
            }
        }
        self.lex_suffix(&mut text);

        let kind = if is_float {
            Tok::Float(text)
        } else {
            Tok::Int(text)
        };
        Ok(Token {
            kind,
            line,
            col,
            newline_before: newline,
        })
    }

    fn lex_suffix(&mut self, text: &mut String) {
        // 数字后缀：i8/i16/i32/i64/i128/isize/u8/u16/u32/u64/u128/usize/f32/f64
        let save = (self.idx, self.line, self.col);
        let mut suffix = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == '_' {
                suffix.push(c);
                self.bump();
            } else {
                break;
            }
        }
        let valid = matches!(
            suffix.as_str(),
            "i8" | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "f32"
                | "f64"
        );
        if valid {
            text.push_str(&suffix);
        } else {
            self.idx = save.0;
            self.line = save.1;
            self.col = save.2;
        }
    }

    fn lex_string(&mut self, newline: bool) -> Result<Token, Diagnostic> {
        let (line, col) = (self.line, self.col);
        self.bump(); // opening quote
        let mut content = String::new();
        loop {
            match self.peek() {
                None => return Err(self.err(line, col, "字符串未闭合：缺少 `\"`")),
                Some('"') => {
                    self.bump();
                    break;
                }
                Some('\\') => {
                    content.push(self.bump().unwrap());
                    match self.bump() {
                        Some(c) => content.push(c),
                        None => return Err(self.err(line, col, "字符串转义未完成")),
                    }
                }
                Some(c) => {
                    content.push(self.bump().unwrap());
                    let _ = c;
                }
            }
        }
        Ok(Token {
            kind: Tok::Str(content),
            line,
            col,
            newline_before: newline,
        })
    }

    fn lex_char(&mut self, newline: bool) -> Result<Token, Diagnostic> {
        let (line, col) = (self.line, self.col);
        self.bump(); // opening '
        let ch = match self.peek() {
            None => return Err(self.err(line, col, "字符字面量未闭合")),
            Some('\\') => {
                self.bump();
                let esc = self
                    .bump()
                    .ok_or_else(|| self.err(line, col, "字符转义未完成"))?;
                match esc {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    '0' => '\0',
                    '\\' => '\\',
                    '\'' => '\'',
                    '"' => '"',
                    other => return Err(self.err(line, col, format!("不支持的转义 `\\{other}`"))),
                }
            }
            Some(c) => {
                self.bump();
                c
            }
        };
        if self.peek() != Some('\'') {
            return Err(self.err(self.line, self.col, "字符字面量缺少结尾 `'`"));
        }
        self.bump();
        Ok(Token {
            kind: Tok::Char(ch),
            line,
            col,
            newline_before: newline,
        })
    }

    fn lex_lifetime(&mut self, newline: bool) -> Result<Token, Diagnostic> {
        let (line, col) = (self.line, self.col);
        self.bump(); // '
        let mut name = String::new();
        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '_' {
                name.push(c);
                self.bump();
            } else {
                break;
            }
        }
        if name.is_empty() {
            return Err(self.err(line, col, "预期生命周期名（如 `'a`）"));
        }
        Ok(Token {
            kind: Tok::Lifetime(name),
            line,
            col,
            newline_before: newline,
        })
    }

    pub fn lex(mut self) -> Result<Vec<Token>, Diagnostic> {
        let mut out = Vec::new();
        loop {
            let newline = self.skip_ws_and_comments()?;
            let (line, col) = (self.line, self.col);
            let Some(c) = self.peek() else {
                out.push(Token {
                    kind: Tok::Eof,
                    line,
                    col,
                    newline_before: newline,
                });
                return Ok(out);
            };

            let kind = if c.is_ascii_digit() {
                return_after_push(&mut out, self.lex_number(newline)?);
                continue;
            } else if c == '"' {
                return_after_push(&mut out, self.lex_string(newline)?);
                continue;
            } else if c == '\'' {
                // 区分字符字面量与生命周期：'x' / '\n' 是字符，'a 是生命周期
                let is_char = if self.peek_at(1) == Some('\\') {
                    true
                } else {
                    self.peek_at(1).is_some() && self.peek_at(2) == Some('\'')
                };
                if is_char {
                    return_after_push(&mut out, self.lex_char(newline)?);
                } else {
                    return_after_push(&mut out, self.lex_lifetime(newline)?);
                }
                continue;
            } else if c.is_alphabetic() || c == '_' {
                let mut text = String::new();
                while let Some(ch) = self.peek() {
                    if ch.is_alphanumeric() || ch == '_' {
                        text.push(ch);
                        self.bump();
                    } else {
                        break;
                    }
                }
                let tok = if text == "_" {
                    Tok::Underscore
                } else if let Some(kw) = Kw::from_str(&text) {
                    Tok::Kw(kw)
                } else {
                    Tok::Ident(text)
                };
                Tok::clone(&tok)
            } else {
                self.lex_punct(line, col)?
            };

            out.push(Token {
                kind,
                line,
                col,
                newline_before: newline,
            });
        }
    }

    fn lex_punct(&mut self, line: u32, col: u32) -> Result<Tok, Diagnostic> {
        let c = self.peek().unwrap();
        let c1 = self.peek_at(1);
        let c2 = self.peek_at(2);

        // 三字符
        let three = match (c, c1, c2) {
            ('<', Some('='), Some('>')) => Some((Tok::Iff, 3)),
            ('<', Some('<'), Some('=')) => Some((Tok::ShlEq, 3)),
            ('>', Some('>'), Some('=')) => Some((Tok::ShrEq, 3)),
            ('.', Some('.'), Some('=')) => Some((Tok::DotDotEq, 3)),
            _ => None,
        };
        if let Some((tok, n)) = three {
            for _ in 0..n {
                self.bump();
            }
            return Ok(tok);
        }

        // 二字符
        let two = match (c, c1) {
            (':', Some(':')) => Some(Tok::ColonColon),
            (':', Some('=')) => Some(Tok::ColonEq),
            ('.', Some('.')) => Some(Tok::DotDot),
            ('-', Some('>')) => Some(Tok::Arrow),
            ('=', Some('>')) => Some(Tok::FatArrow),
            ('=', Some('=')) => Some(Tok::EqEq),
            ('!', Some('=')) => Some(Tok::Ne),
            ('<', Some('=')) => Some(Tok::Le),
            ('>', Some('=')) => Some(Tok::Ge),
            ('&', Some('&')) => Some(Tok::AmpAmp),
            ('|', Some('|')) => Some(Tok::PipePipe),
            ('<', Some('<')) => Some(Tok::Shl),
            ('>', Some('>')) => Some(Tok::Shr),
            ('+', Some('=')) => Some(Tok::PlusEq),
            ('-', Some('=')) => Some(Tok::MinusEq),
            ('*', Some('=')) => Some(Tok::StarEq),
            ('/', Some('=')) => Some(Tok::SlashEq),
            ('%', Some('=')) => Some(Tok::PercentEq),
            ('&', Some('=')) => Some(Tok::AmpEq),
            ('|', Some('=')) => Some(Tok::PipeEq),
            ('^', Some('=')) => Some(Tok::CaretEq),
            _ => None,
        };
        if let Some(tok) = two {
            self.bump();
            self.bump();
            return Ok(tok);
        }

        self.bump();
        Ok(match c {
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            '{' => Tok::LBrace,
            '}' => Tok::RBrace,
            '[' => Tok::LBracket,
            ']' => Tok::RBracket,
            ',' => Tok::Comma,
            ';' => Tok::Semi,
            ':' => Tok::Colon,
            '.' => Tok::Dot,
            '@' => Tok::At,
            '?' => Tok::Question,
            '=' => Tok::Eq,
            '<' => Tok::Lt,
            '>' => Tok::Gt,
            '+' => Tok::Plus,
            '-' => Tok::Minus,
            '*' => Tok::Star,
            '/' => Tok::Slash,
            '%' => Tok::Percent,
            '&' => Tok::Amp,
            '|' => Tok::Pipe,
            '^' => Tok::Caret,
            '!' => Tok::Bang,
            other => {
                let _ = self.src;
                return Err(self.err(line, col, format!("无法识别的字符 `{other}`")));
            }
        })
    }
}

fn return_after_push(out: &mut Vec<Token>, tok: Token) {
    out.push(tok);
}

pub fn lex(src: &str) -> Result<Vec<Token>, Diagnostic> {
    Lexer::new(src).lex()
}
