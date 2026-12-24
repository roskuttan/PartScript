//! Tokens. Lines and indentation work as in Python: a statement ends at the end of its
//! line unless a bracket is open, and a block is indented further than its header.
use crate::diag::Diag;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f64),
    Str(String),
    /// Raw text between the quotes and its offset in the source.
    FStr(String, usize),
    Name,
    /// Reserved words and punctuation.
    Op(&'static str),
    Newline,
    Indent,
    Dedent,
    Comment,
    /// A piece that could not be read; already reported.
    Bad,
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub start: usize,
    pub end: usize,
    pub line: u32,
}

pub const KEYWORDS: [&str; 21] = [
    "and", "or", "not", "if", "elif", "else", "for", "while", "in", "is", "def", "return", "break", "continue", "pass", "assert", "True", "False", "None", "import", "from",
];
/// Longest first.
const PUNCT: [&str; 35] = [
    "**=", "//=", "**", "//", "+=", "-=", "*=", "/=", "&=", "%=", "|=", "==", "!=", "<=", ">=", "&&", "||", "+", "-", "*", "/", "%", "&", "|", "<", ">", "=", "(", ")", "[", "]", ",", ":", ".", ";",
];
/// Nothing after this error is read.
pub const TOO_DEEP: &str = "blocks are nested too deep";
const MAX_INDENT: usize = 30;

pub struct Lexed {
    /// Without comments; ends with `Eof`.
    pub tokens: Vec<Token>,
    /// In source order.
    pub comments: Vec<Token>,
    pub errors: Vec<Diag>,
}

struct Lexer<'a> {
    src: &'a str,
    b: &'a [u8],
    i: usize,
    line: u32,
    /// Lines before the text, for messages that name one.
    before: u32,
    out: Lexed,
    indents: Vec<usize>,
    /// Open brackets: the character, its line, and the indentation of its statement.
    open: Vec<(u8, u32, usize)>,
}

pub fn lex(src: &str) -> Lexed { lex_part(src, 0, 1) }

/// Reads from the byte `from`, which starts the line `line`, to the end.
pub fn lex_part(src: &str, from: usize, line: u32) -> Lexed {
    let mut l = Lexer { src, b: src.as_bytes(), i: from, line, before: line - 1, out: Lexed { tokens: vec![], comments: vec![], errors: vec![] }, indents: vec![0], open: vec![] };
    if src[from..].starts_with('\u{feff}') { l.i += 3; }
    l.run();
    l.out
}

impl Lexer<'_> {
    fn at(&self, k: usize) -> u8 { self.b.get(self.i + k).copied().unwrap_or(0) }
    fn push(&mut self, tok: Tok, start: usize) { self.out.tokens.push(Token { tok, start, end: self.i, line: self.line }); }
    fn err(&mut self, line: u32, msg: impl Into<String>, fix: impl Into<String>) { self.out.errors.push(Diag::new(line, msg).fix(fix)); }

    fn run(&mut self) {
        let mut line_start = true;
        loop {
            if line_start {
                line_start = false;
                if !self.indentation() { break; }
            }
            let start = self.i;
            let c = self.at(0);
            match c {
                0 if self.i >= self.b.len() => break,
                b' ' | b'\t' | b'\r' => self.i += 1,
                b'\\' if self.at(1) == b'\n' || (self.at(1) == b'\r' && self.at(2) == b'\n') => {
                    self.i += if self.at(1) == b'\n' { 2 } else { 3 };
                    self.line += 1;
                }
                b'#' => self.comment(),
                b'\n' => {
                    self.i += 1;
                    if self.open.is_empty() {
                        self.push(Tok::Newline, start);
                        self.line += 1;
                        line_start = true;
                    } else {
                        self.line += 1;
                        if self.bracket_was_left_open() {
                            self.close_all(start);
                            line_start = true;
                        }
                    }
                }
                b'"' | b'\'' => self.string(start, false),
                b'f' | b'F' | b'r' | b'R' if matches!(self.at(1), b'"' | b'\'') => {
                    self.i += 1;
                    self.string(start, c.eq_ignore_ascii_case(&b'f'));
                }
                b'0'..=b'9' => self.number(start),
                b'.' if self.at(1).is_ascii_digit() => self.number(start),
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                    while self.at(0).is_ascii_alphanumeric() || self.at(0) == b'_' { self.i += 1; }
                    let w = &self.src[start..self.i];
                    let w = match w { "true" => "True", "false" => "False", "none" | "null" => "None", w => w };
                    let tok = KEYWORDS.iter().find(|k| **k == w).map_or(Tok::Name, |k| Tok::Op(k));
                    self.push(tok, start);
                }
                _ => self.punct(start),
            }
        }
        let end = self.i;
        if !self.open.is_empty() { self.close_all(end); }
        if !matches!(self.out.tokens.last(), None | Some(Token { tok: Tok::Newline, .. })) { self.push(Tok::Newline, end); }
        while self.indents.len() > 1 {
            self.indents.pop();
            self.push(Tok::Dedent, end);
        }
        self.push(Tok::Eof, end);
    }

    fn comment(&mut self) {
        let start = self.i;
        while self.i < self.b.len() && self.at(0) != b'\n' { self.i += 1; }
        self.out.comments.push(Token { tok: Tok::Comment, start, end: self.i, line: self.line });
    }

    /// Reads the indentation of the next non-blank line. False at the end of the source.
    fn indentation(&mut self) -> bool {
        loop {
            let mut col = 0;
            loop {
                match self.at(0) {
                    b' ' => col += 1,
                    b'\t' => col += 4,
                    b'\r' => {}
                    _ => break,
                }
                self.i += 1;
            }
            match self.at(0) {
                b'\n' => { self.i += 1; self.line += 1; }
                b'#' => self.comment(),
                0 if self.i >= self.b.len() => return false,
                _ => {
                    let at = self.i;
                    let top = self.indents[self.indents.len() - 1];
                    if col > top {
                        if self.indents.len() > MAX_INDENT { self.err(self.line, TOO_DEEP, "use a function"); self.i = self.b.len(); return false; }
                        self.indents.push(col);
                        self.push(Tok::Indent, at);
                    }
                    while col < self.indents[self.indents.len() - 1] {
                        self.indents.pop();
                        self.push(Tok::Dedent, at);
                        let top = self.indents[self.indents.len() - 1];
                        if col > top {
                            self.err(self.line, "indentation matches no open block", format!("indent by {top} spaces"));
                            break;
                        }
                    }
                    return true;
                }
            }
        }
    }

    fn statement_column(&self) -> usize { self.indents[self.indents.len() - 1] }

    /// Called at the start of a line inside brackets: does a new statement start here?
    /// A word straight after a finished operand is never valid inside brackets, so then the
    /// bracket was forgotten, and reporting it here keeps the following lines readable.
    fn bracket_was_left_open(&self) -> bool {
        let line = self.src[self.i..].lines().next().unwrap_or("");
        let body = line.trim_start_matches([' ', '\t']);
        let col: usize = line[..line.len() - body.len()].bytes().map(|b| if b == b'\t' { 4 } else { 1 }).sum();
        let operand = matches!(self.out.tokens.last().map(|t| &t.tok), Some(Tok::Num(_) | Tok::Str(_) | Tok::FStr(..) | Tok::Name | Tok::Op(")" | "]")));
        if col > self.open[0].2 || !operand { return false; }
        let word = body.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(body, |n| &body[..n]);
        match word {
            "for" | "if" => body.trim_end().ends_with(':'),
            "and" | "or" | "not" | "else" | "in" | "is" => false,
            w => w.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'),
        }
    }

    fn close_all(&mut self, start: usize) {
        let (c, line, _) = self.open[0];
        let (c, close) = if c == b'(' { ('(', ')') } else { ('[', ']') };
        self.err(line, format!("`{c}` is never closed"), format!("add `{close}`"));
        // A bad token keeps the parser from reporting the same statement again.
        self.out.tokens.push(Token { tok: Tok::Bad, start, end: start, line });
        self.out.tokens.push(Token { tok: Tok::Newline, start, end: start, line });
        self.open.clear();
    }

    fn string(&mut self, start: usize, f: bool) {
        let q = self.at(0);
        if self.at(1) == q && self.at(2) == q { return self.docstring(start, q); }
        self.i += 1;
        let from = self.i;
        let mut s = String::new();
        loop {
            let c = self.at(0);
            if self.i >= self.b.len() || c == b'\n' {
                self.err(self.line, "text has no closing quote", "add the quote");
                return self.push(Tok::Bad, start);
            }
            if c == q { break; }
            if c == b'\\' && matches!(self.at(1), b'n' | b't' | b'\\' | b'"' | b'\'') {
                if !f { s.push(match self.at(1) { b'n' => '\n', b't' => '\t', x => x as char }); }
                self.i += 2;
                continue;
            }
            let ch = self.src[self.i..].chars().next().unwrap_or(' ');
            if !f { s.push(ch); }
            self.i += ch.len_utf8();
        }
        let raw = self.src[from..self.i].to_string();
        self.i += 1;
        self.push(if f { Tok::FStr(raw, from) } else { Tok::Str(s) }, start);
    }

    fn docstring(&mut self, start: usize, q: u8) {
        self.i += 3;
        let line = self.line;
        while self.i < self.b.len() && !(self.at(0) == q && self.at(1) == q && self.at(2) == q) {
            if self.at(0) == b'\n' { self.line += 1; }
            self.i += 1;
        }
        self.i = (self.i + 3).min(self.b.len());
        self.err(line, "triple quotes are not supported", "write comments with #");
        self.push(Tok::Bad, start);
    }

    fn number(&mut self, start: usize) {
        let digits = |l: &mut Self| while l.at(0).is_ascii_digit() || (l.at(0) == b'_' && l.at(1).is_ascii_digit()) { l.i += 1; };
        digits(self);
        if self.at(0) == b'.' && !(self.at(1).is_ascii_alphabetic() || self.at(1) == b'_' || self.at(1) == b'.') {
            self.i += 1;
            digits(self);
        }
        let e = usize::from(matches!(self.at(1), b'+' | b'-'));
        if matches!(self.at(0), b'e' | b'E') && self.at(1 + e).is_ascii_digit() {
            self.i += 1 + e;
            digits(self);
        }
        let text = self.src[start..self.i].replace('_', "");
        let unit = self.i;
        while self.at(0).is_ascii_alphanumeric() || self.at(0) == b'_' { self.i += 1; }
        let k = match &self.src[unit..self.i] {
            "" | "mm" | "deg" => 1.0,
            "cm" => 10.0,
            "in" => 25.4,
            u => {
                let fix = if u.starts_with(|c: char| c.is_ascii_digit()) { "check the digits".into() } else { format!("write {text}*{u}, or use mm, cm, in or deg") };
                self.err(self.line, format!("`{}` is not a number", &self.src[start..self.i]), fix);
                return self.push(Tok::Bad, start);
            }
        };
        match text.parse::<f64>() {
            Ok(x) if (x * k).is_finite() => self.push(Tok::Num(x * k), start),
            _ => {
                self.err(self.line, format!("`{text}` is not a usable number"), "check the digits");
                self.push(Tok::Bad, start);
            }
        }
    }

    fn punct(&mut self, start: usize) {
        if let Some(p) = PUNCT.iter().find(|p| self.b[self.i..].starts_with(p.as_bytes())) {
            self.i += p.len();
            match *p {
                "(" | "[" => { let col = self.statement_column(); self.open.push((p.as_bytes()[0], self.line, col)); }
                ")" | "]" => {
                    let want = if *p == ")" { b'(' } else { b'[' };
                    match self.open.pop() {
                        Some((o, ..)) if o == want => {}
                        Some((o, line, _)) => {
                            let (o, close) = if o == b'(' { ('(', ')') } else { ('[', ']') };
                            self.err(self.line, format!("`{p}` does not close `{o}` from line {}", line - self.before), format!("use `{close}`"));
                            return self.push(Tok::Bad, start);
                        }
                        None => {
                            self.err(self.line, format!("`{p}` closes nothing"), "remove it");
                            return self.push(Tok::Bad, start);
                        }
                    }
                }
                _ => {}
            }
            return self.push(Tok::Op(p), start);
        }
        let ch = self.src[self.i..].chars().next().unwrap_or(' ');
        self.i += ch.len_utf8();
        let fix = match ch {
            '{' | '}' => "blocks use `:` and indentation; lists use [ ]",
            '^' => "write a**b for a power",
            '!' => "write `not`",
            '?' => "write `a if cond else b`",
            '@' | '$' | '~' | '`' => "remove it",
            '\u{d7}' => "write *",
            '\u{b0}' => "angles are in degrees already; remove it",
            '\u{2018}' | '\u{2019}' | '\u{201c}' | '\u{201d}' => "use straight quotes",
            '\u{2212}' | '\u{2013}' | '\u{2014}' => "write -",
            _ => "use plain ASCII",
        };
        let shown = if ch.is_control() { ch.escape_default().to_string() } else { ch.to_string() };
        self.err(self.line, format!("`{shown}` is not part of the language"), fix);
        self.push(Tok::Bad, start);
    }
}
