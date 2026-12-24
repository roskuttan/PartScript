//! Recursive descent parser. A bad statement is reported once and skipped to the end of
//! its line, so one run reports every broken line.
use crate::ast::*;
use crate::deep::{SOURCE_LEVELS, deep, no_thread};
use crate::diag::Diag;
use crate::lex::{self, Tok, Token};
use crate::sig::{FILTERS, takes_selectors};
use std::collections::BTreeSet;
use std::sync::Arc;

/// Keeps every recursive walk of the tree within a small stack.
const MAX_DEPTH: u16 = 100;
/// Parameters of one function, or named arguments of one call.
const MAX_NAMED: usize = 40;

#[derive(Default)]
pub struct Parsed {
    pub stmts: Vec<Stmt>,
    pub errors: Vec<Diag>,
    /// Names on lines that failed to parse. The checker does not call them undefined.
    pub lost: BTreeSet<Name>,
    /// Those that such a line would have given a value.
    pub unset: BTreeSet<Name>,
}

pub fn parse(src: &str) -> Parsed {
    deep(SOURCE_LEVELS, || parse_here(src)).unwrap_or_else(|| Parsed { errors: vec![no_thread()], ..Parsed::default() })
}

/// For callers that are inside [`deep`] already.
pub(crate) fn parse_here(src: &str) -> Parsed { parse_part(src, 0, 1) }

/// The text from the byte `from`, which starts the line `line`, to the end.
pub(crate) fn parse_part(src: &str, from: usize, line: u32) -> Parsed {
    let lexed = lex::lex_part(src, from, line);
    let mut p = Parser { src, toks: lexed.tokens, i: 0, errors: lexed.errors, lost: BTreeSet::new(), unset: BTreeSet::new(), nest: 0, base: 0, selecting: false, in_def: false, in_loop: false };
    let mut stmts = vec![];
    loop {
        match p.peek() {
            Tok::Eof => break,
            Tok::Newline | Tok::Dedent => p.i += 1,
            Tok::Indent => {
                p.fail("this line is indented but opens no block", "remove the indentation");
                p.i += 1;
            }
            _ => p.statement(&mut stmts),
        }
    }
    p.errors.sort_by_key(|d| d.line);
    Parsed { stmts, errors: p.errors, lost: p.lost, unset: p.unset }
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    i: usize,
    errors: Vec<Diag>,
    lost: BTreeSet<Name>,
    unset: BTreeSet<Name>,
    nest: u16,
    /// Offset of `src` in the script, for the values inside f-strings.
    base: usize,
    /// Between the brackets of a call that takes selectors.
    selecting: bool,
    in_def: bool,
    in_loop: bool,
}

/// The error is already in `errors`.
struct Reported;
type PResult<T> = Result<T, Reported>;

impl Parser<'_> {
    fn peek(&self) -> &Tok { &self.toks[self.i].tok }
    fn next_is(&self, k: usize, op: &str) -> bool { matches!(self.toks.get(self.i + k), Some(Token { tok: Tok::Op(o), .. }) if *o == op) }
    fn is(&self, op: &str) -> bool { self.next_is(0, op) }
    fn eat(&mut self, op: &str) -> bool { let y = self.is(op); if y { self.i += 1; } y }
    fn line(&self) -> u32 { self.toks[self.i].line }
    fn text(&self, t: &Token) -> &str { &self.src[t.start..t.end] }

    fn fail(&mut self, msg: impl Into<String>, fix: impl Into<String>) -> Reported {
        // `Bad` marks a piece the lexer has already reported.
        let bad = *self.peek() == Tok::Bad || self.i > 0 && self.toks[self.i - 1].tok == Tok::Bad;
        if !bad { self.errors.push(Diag::new(self.line(), msg).fix(fix)); }
        Reported
    }

    fn found(&self) -> String {
        match self.peek() {
            Tok::Newline | Tok::Eof => "the end of the line".into(),
            Tok::Indent | Tok::Dedent => "a change of indentation".into(),
            _ => { let t: String = self.text(&self.toks[self.i]).chars().take(20).collect(); format!("`{t}`") }
        }
    }

    fn expect(&mut self, op: &str, after: &str) -> PResult<()> {
        if self.eat(op) { return Ok(()); }
        let f = self.found();
        let fix = if op == ":" && matches!(self.peek(), Tok::Op("=")) { "compare with ==".into() } else { format!("add `{op}`") };
        Err(self.fail(format!("expected `{op}` {after}, found {f}"), fix))
    }

    fn name(&mut self, what: &str) -> PResult<Name> {
        if *self.peek() == Tok::Name {
            let n = Arc::from(self.text(&self.toks[self.i]));
            self.i += 1;
            return Ok(n);
        }
        let f = self.found();
        let fix = if matches!(self.peek(), Tok::Op(k) if lex::KEYWORDS.contains(k)) { format!("{f} is a reserved word; pick another name") } else { "write a name here".into() };
        Err(self.fail(format!("expected {what}, found {f}"), fix))
    }

    fn statement(&mut self, out: &mut Vec<Stmt>) {
        let from = self.i;
        let line = self.line();
        let done = match self.peek() {
            Tok::Op("if") => self.if_stmt(),
            Tok::Op("for") => self.for_stmt(),
            Tok::Op("while") => self.while_stmt(),
            Tok::Op("def") => self.def_stmt(),
            _ => self.simple(),
        };
        match done {
            Ok(kind) => {
                out.push(Stmt { kind, line });
                // Compound statements end after their block.
                if matches!(self.toks[self.i - 1].tok, Tok::Dedent) { return; }
                match self.peek() {
                    Tok::Newline => self.i += 1,
                    Tok::Eof | Tok::Dedent => {}
                    Tok::Op(";") => { self.i += 1; }
                    _ => {
                        let f = self.found();
                        let fix = if *self.peek() == Tok::Op("=") { "use == to compare; a named argument goes inside ( )" } else { "one statement per line; put arguments in ( ) with commas" };
                        self.fail(format!("unexpected {f}"), fix);
                        self.skip(from);
                    }
                }
            }
            Err(Reported) => self.skip(from),
        }
    }

    /// Drops the rest of a broken line. A block below it is still parsed for its errors.
    fn skip(&mut self, from: usize) {
        while !matches!(self.peek(), Tok::Newline | Tok::Eof) { self.i += 1; }
        let line = &self.toks[from..self.i];
        let names = |t: &[Token]| t.iter().filter(|t| t.tok == Tok::Name).map(|t| Arc::from(self.text(t))).collect::<Vec<Name>>();
        let sets = |line: &[Token]| match line.iter().position(|t| !matches!(t.tok, Tok::Name | Tok::Op("," | "(" | ")"))) {
            Some(0) if line[0].tok == Tok::Op("def") => names(&line[1..line.len().min(2)]),
            Some(i) if line[i].tok == Tok::Op("=") => names(&line[..i]),
            _ => vec![],
        };
        // A bracket that was left open takes in the lines below it. What begins no further to the
        // right than this one was not meant as a part of it.
        let column = |t: &Token| t.start - self.src[..t.start].rfind('\n').map_or(0, |n| n + 1);
        let own = |i: &usize| *i == 0 || line[*i].line != line[i - 1].line && column(&line[*i]) <= column(&line[0]);
        let set: Vec<Name> = (0..line.len()).filter(own).flat_map(|i| sets(&line[i..])).collect();
        let all = names(line);
        self.lost.extend(all);
        self.unset.extend(set);
        if *self.peek() == Tok::Newline { self.i += 1; }
        if *self.peek() == Tok::Indent {
            let (d, l) = (self.in_def, self.in_loop);
            (self.in_def, self.in_loop) = (true, true);
            self.i += 1;
            let mut ignored = vec![];
            while !matches!(self.peek(), Tok::Dedent | Tok::Eof) { self.block_item(&mut ignored); }
            if *self.peek() == Tok::Dedent { self.i += 1; }
            assigned(&ignored, &mut self.unset);
            self.lost.extend(self.unset.iter().cloned());
            (self.in_def, self.in_loop) = (d, l);
        }
    }

    fn block_item(&mut self, out: &mut Vec<Stmt>) {
        match self.peek() {
            Tok::Newline => self.i += 1,
            Tok::Indent => {
                self.fail("this line is indented more than its block", "align it with the line above");
                self.i += 1;
                while !matches!(self.peek(), Tok::Dedent | Tok::Eof) { self.block_item(out); }
                if *self.peek() == Tok::Dedent { self.i += 1; }
            }
            _ => self.statement(out),
        }
    }

    fn block(&mut self, what: &str) -> PResult<Vec<Stmt>> {
        // Where an indented block follows, it is clear without the colon.
        let clear = *self.peek() == Tok::Newline && matches!(self.toks.get(self.i + 1), Some(Token { tok: Tok::Indent, .. }));
        if !clear { self.expect(":", &format!("after {what}"))?; }
        let mut body = vec![];
        if *self.peek() != Tok::Newline {
            let line = self.line();
            loop {
                let kind = self.simple()?;
                body.push(Stmt { kind, line });
                if !self.eat(";") || matches!(self.peek(), Tok::Newline | Tok::Eof) { break; }
            }
            return Ok(body);
        }
        if !matches!(self.toks.get(self.i + 1), Some(Token { tok: Tok::Indent, .. })) {
            if self.errors.iter().any(|e| e.msg == lex::TOO_DEEP) { return Err(Reported); }
            return Err(self.fail(format!("{what} has no body"), "indent the lines that belong to it"));
        }
        self.i += 2;
        while !matches!(self.peek(), Tok::Dedent | Tok::Eof) { self.block_item(&mut body); }
        if *self.peek() == Tok::Dedent { self.i += 1; }
        Ok(body)
    }

    fn loop_body(&mut self, what: &str) -> PResult<Vec<Stmt>> {
        let was = std::mem::replace(&mut self.in_loop, true);
        let b = self.block(what);
        self.in_loop = was;
        b
    }

    /// A one-line block leaves its newline; step over it only when `word` follows.
    fn follows(&mut self, word: &str) -> bool {
        let k = usize::from(*self.peek() == Tok::Newline);
        let yes = self.next_is(k, word);
        if yes { self.i += k + 1; }
        yes
    }

    fn if_stmt(&mut self) -> PResult<StmtKind> {
        self.i += 1;
        let mut arms = vec![];
        let cond = self.expr()?;
        arms.push((cond, self.block("`if`")?));
        loop {
            if self.follows("elif") {
                let cond = self.expr()?;
                arms.push((cond, self.block("`elif`")?));
            } else if self.follows("else") {
                if self.is("if") { return Err(self.fail("`else if` is not a word here", "write `elif`")); }
                return Ok(StmtKind::If { arms, other: self.block("`else`")? });
            } else {
                return Ok(StmtKind::If { arms, other: vec![] });
            }
        }
    }

    fn vars(&mut self) -> PResult<Vec<Name>> {
        let paren = self.eat("(");
        let mut v = vec![self.name("a variable name")?];
        while self.eat(",") { v.push(self.name("a variable name")?); }
        if paren { self.expect(")", "after the names")?; }
        Ok(v)
    }

    fn for_stmt(&mut self) -> PResult<StmtKind> {
        self.i += 1;
        let vars = self.vars()?;
        self.expect("in", "after the loop variable")?;
        let iter = self.expr()?;
        Ok(StmtKind::For { vars, iter, body: self.loop_body("`for`")? })
    }

    fn while_stmt(&mut self) -> PResult<StmtKind> {
        self.i += 1;
        let cond = self.expr()?;
        Ok(StmtKind::While { cond, body: self.loop_body("`while`")? })
    }

    fn def_stmt(&mut self) -> PResult<StmtKind> {
        let line = self.line();
        self.i += 1;
        if self.in_def { return Err(self.fail("a function inside a function is not supported", "move it to the top level")); }
        let name = self.name("a function name")?;
        self.expect("(", "after the function name")?;
        let mut params: Vec<(Name, Option<Expr>)> = vec![];
        while !self.is(")") {
            if params.len() == MAX_NAMED { return Err(self.fail("too many parameters", "pass a list")); }
            let p = self.name("a parameter name")?;
            if params.iter().any(|(q, _)| *q == p) { return Err(self.fail(format!("parameter `{p}` appears twice"), "rename one")); }
            // Type notes are read and ignored, as in Python.
            if self.eat(":") { self.expr()?; }
            let default = if self.eat("=") { Some(self.expr()?) } else { None };
            if default.is_none() && params.last().is_some_and(|(_, d)| d.is_some()) {
                return Err(self.fail(format!("`{p}` needs a default because the parameter before it has one"), "put it before the parameters with defaults"));
            }
            params.push((p, default));
            if !self.eat(",") { break; }
        }
        self.expect(")", "after the parameters")?;
        let was = (std::mem::replace(&mut self.in_def, true), std::mem::replace(&mut self.in_loop, false));
        let body = self.block(&format!("`def {name}`"));
        (self.in_def, self.in_loop) = was;
        Ok(StmtKind::Def(Arc::new(Def { name, params, body: body?, line })))
    }

    fn simple(&mut self) -> PResult<StmtKind> {
        match self.peek() {
            Tok::Op("pass") => { self.i += 1; return Ok(StmtKind::Pass); }
            Tok::Op(w @ ("break" | "continue")) => {
                let w = *w;
                if !self.in_loop { return Err(self.fail(format!("`{w}` outside a loop"), "remove it")); }
                self.i += 1;
                return Ok(if w == "break" { StmtKind::Break } else { StmtKind::Continue });
            }
            Tok::Op("return") => {
                if !self.in_def { return Err(self.fail("`return` outside a function", "remove it")); }
                self.i += 1;
                if matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::Op(";")) { return Ok(StmtKind::Return(None)); }
                return Ok(StmtKind::Return(Some(self.expr_list()?)));
            }
            Tok::Op("assert") => {
                self.i += 1;
                let e = self.expr()?;
                // Python's optional message is accepted; the condition is shown anyway.
                if self.eat(",") { self.expr()?; }
                return Ok(StmtKind::Assert(e));
            }
            Tok::Op("import" | "from") => return Err(self.fail("there are no imports", "remove the line; sin, sqrt, pi and all shapes are built in (angles in degrees)")),
            Tok::Op("elif" | "else") => { let f = self.found(); return Err(self.fail(format!("{f} has no matching `if`"), "align it with its `if`")); }
            _ => {}
        }
        if *self.peek() == Tok::Name && matches!(self.toks[self.i + 1].tok, Tok::Name | Tok::Num(_)) {
            let w = self.text(&self.toks[self.i]).to_string();
            return Err(match w.as_str() {
                "class" | "try" | "with" | "lambda" | "let" | "const" | "var" | "module" | "function" => {
                    let fix = match w.as_str() { "let" | "const" | "var" => "write `name = value`", "module" | "function" => "write `def name(a, b=2):`", _ => "use functions, lists and variables" };
                    self.fail(format!("`{w}` is not part of the language"), fix)
                }
                _ => self.fail(format!("missing brackets or operator after `{w}`"), format!("write {w}(...)")),
            });
        }
        let first = self.expr_list()?;
        if self.eat("=") {
            let kind = match first.kind {
                Kind::Name(n) => {
                    let (mut vars, mut value) = (vec![n], self.expr_list()?);
                    while self.is("=") {
                        let Kind::Name(n) = value.kind else { break };
                        self.i += 1;
                        vars.push(n);
                        value = self.expr_list()?;
                    }
                    if vars.len() == 1 { StmtKind::Assign { vars, value } } else { StmtKind::Same { vars, value } }
                }
                Kind::List(items) if !items.is_empty() && items.iter().all(|e| matches!(e.kind, Kind::Name(_))) => {
                    let vars = items.into_iter().filter_map(|e| if let Kind::Name(n) = e.kind { Some(n) } else { None }).collect();
                    let value = self.expr_list()?;
                    StmtKind::Assign { vars, value }
                }
                Kind::Index(list, index) if matches!(list.kind, Kind::Name(_)) => {
                    let Kind::Name(var) = list.kind else { return Err(Reported) };
                    let value = self.expr_list()?;
                    StmtKind::SetIndex { var, index: *index, value }
                }
                _ => { self.i -= 1; return Err(self.fail("only a name or `list[i]` can be assigned", "write `name = value`")); }
            };
            if self.is("=") { return Err(self.fail("only one `=` per line", "assign on two lines")); }
            return Ok(kind);
        }
        let op = match self.peek() {
            Tok::Op("+=") => BinOp::Add,
            Tok::Op("-=") => BinOp::Sub,
            Tok::Op("*=") => BinOp::Mul,
            Tok::Op("/=") => BinOp::Div,
            Tok::Op("//=") => BinOp::FloorDiv,
            Tok::Op("%=") => BinOp::Mod,
            Tok::Op("**=") => BinOp::Pow,
            Tok::Op("&=") => BinOp::And,
            Tok::Op("|=") => BinOp::Add,
            _ => return Ok(StmtKind::Expr(first)),
        };
        let Kind::Name(var) = first.kind else { return Err(self.fail("only a name can be changed this way", "write `name = ...`")) };
        self.i += 1;
        Ok(StmtKind::Aug { var, op, value: self.expr_list()? })
    }

    /// `a, b` without brackets is a list.
    fn expr_list(&mut self) -> PResult<Expr> {
        let start = self.i;
        let e = self.expr()?;
        if !self.is(",") { return Ok(e); }
        let mut v = vec![e];
        while self.eat(",") {
            if matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::Op("=" | ";")) { break; }
            v.push(self.expr()?);
        }
        self.node(start, Kind::List(v))
    }

    fn node(&mut self, start: usize, kind: Kind) -> PResult<Expr> {
        let t = &self.toks[start];
        let mut e = Expr { kind, line: t.line, span: (self.base + t.start, self.base + self.toks[self.i.max(start + 1) - 1].end), depth: 0 };
        let mut deep = 0;
        e.for_each_child(&mut |c| deep = deep.max(c.depth));
        e.depth = deep + 1;
        if e.depth > MAX_DEPTH {
            // Dropped here, while it is still shallow enough to drop recursively.
            return Err(self.fail("this expression is too long or nested too deep", "split it over several lines with names"));
        }
        Ok(e)
    }

    fn expr(&mut self) -> PResult<Expr> {
        self.nest += 1;
        let r = if self.nest > MAX_DEPTH { Err(self.fail("brackets are nested too deep", "split it over several lines with names")) } else { self.ternary() };
        self.nest -= 1;
        r
    }

    fn ternary(&mut self) -> PResult<Expr> {
        let start = self.i;
        let yes = self.or()?;
        // In a list, `for x in a if cond` puts the `if` after a complete expression too;
        // there it is a filter unless an `else` follows.
        if !self.is("if") || !self.else_ahead() { return Ok(yes); }
        self.i += 1;
        let cond = self.or()?;
        self.expect("else", "in `a if cond else b`")?;
        let no = self.expr()?;
        self.node(start, Kind::If { cond: Box::new(cond), yes: Box::new(yes), no: Box::new(no) })
    }

    fn else_ahead(&self) -> bool {
        let mut open = 0;
        for t in &self.toks[self.i + 1..] {
            match t.tok {
                Tok::Op("(" | "[") => open += 1,
                Tok::Op(")" | "]") if open == 0 => return false,
                Tok::Op(")" | "]") => open -= 1,
                Tok::Op("else") if open == 0 => return true,
                Tok::Op("for" | ",") if open == 0 => return false,
                Tok::Newline | Tok::Eof => return false,
                _ => {}
            }
        }
        false
    }

    fn or(&mut self) -> PResult<Expr> {
        let start = self.i;
        let mut v = vec![self.and()?];
        while self.eat("or") || self.eat("||") || self.selecting && self.eat("|") { v.push(self.and()?); }
        if v.len() == 1 { Ok(v.swap_remove(0)) } else { self.node(start, Kind::Or(v)) }
    }

    fn and(&mut self) -> PResult<Expr> {
        let start = self.i;
        let mut v = vec![self.not()?];
        while self.eat("and") || self.eat("&&") || self.selecting && self.eat("&") { v.push(self.not()?); }
        if v.len() == 1 { Ok(v.swap_remove(0)) } else { self.node(start, Kind::And(v)) }
    }

    fn not(&mut self) -> PResult<Expr> {
        let start = self.i;
        if !self.is("not") { return self.comparison(); }
        self.i += 1;
        self.nest += 1;
        let r = if self.nest > MAX_DEPTH { Err(self.fail("too many `not`", "simplify the condition")) } else { self.not() };
        self.nest -= 1;
        let r = r?;
        self.node(start, Kind::Not(Box::new(r)))
    }

    fn comparison(&mut self) -> PResult<Expr> {
        let start = self.i;
        if self.selecting && self.next_is(1, "=") && let Some(f) = self.filter() {
            self.i += 2;
            let v = self.binary(1)?;
            return self.node(start, Kind::Filter(f, Box::new(v)));
        }
        let first = self.binary(0)?;
        let mut rest = vec![];
        loop {
            let op = match self.peek() {
                Tok::Op("==") => CmpOp::Eq,
                Tok::Op("!=") => CmpOp::Ne,
                Tok::Op("<") => CmpOp::Lt,
                Tok::Op("<=") => CmpOp::Le,
                Tok::Op(">") => CmpOp::Gt,
                Tok::Op(">=") => CmpOp::Ge,
                Tok::Op("in") => CmpOp::In,
                Tok::Op("not") if self.next_is(1, "in") => { self.i += 1; CmpOp::NotIn }
                // `x is None`
                Tok::Op("is") if self.next_is(1, "not") => { self.i += 1; CmpOp::Ne }
                Tok::Op("is") => CmpOp::Eq,
                _ => break,
            };
            self.i += 1;
            rest.push((op, self.binary(0)?));
        }
        if rest.is_empty() { Ok(first) } else { self.node(start, Kind::Cmp(Box::new(first), rest)) }
    }

    fn binary(&mut self, level: usize) -> PResult<Expr> {
        const LEVELS: [&[(&str, BinOp)]; 3] = [
            &[("&", BinOp::And)],
            &[("+", BinOp::Add), ("-", BinOp::Sub)],
            &[("*", BinOp::Mul), ("/", BinOp::Div), ("//", BinOp::FloorDiv), ("%", BinOp::Mod)],
        ];
        if level == LEVELS.len() { return self.unary(); }
        let start = self.i;
        let mut a = self.binary(level + 1)?;
        while let Some((_, op)) = LEVELS[level].iter().find(|(t, _)| self.is(t)) {
            // `circle&z=5` in a selector: `and` goes on with it.
            if level == 0 && self.selecting && self.next_is(2, "=") { break; }
            self.i += 1;
            let b = self.binary(level + 1)?;
            a = self.node(start, Kind::Bin(*op, Box::new(a), Box::new(b)))?;
        }
        if level == 0 && self.is("|") && !self.selecting { return Err(self.fail("`|` is not an operator", "join bodies with +")); }
        Ok(a)
    }

    fn unary(&mut self) -> PResult<Expr> {
        let start = self.i;
        if !self.is("-") && !self.is("+") { return self.power(); }
        let neg = self.is("-");
        self.i += 1;
        self.nest += 1;
        let r = if self.nest > MAX_DEPTH { Err(self.fail("too many signs", "simplify the number")) } else { self.unary() };
        self.nest -= 1;
        let r = r?;
        if !neg { return Ok(r); }
        if let Kind::Num(x) = r.kind { return self.node(start, Kind::Num(-x)); }
        self.node(start, Kind::Neg(Box::new(r)))
    }

    fn power(&mut self) -> PResult<Expr> {
        let start = self.i;
        let a = self.postfix()?;
        if !self.eat("**") { return Ok(a); }
        self.nest += 1;
        let b = if self.nest > MAX_DEPTH { Err(self.fail("too many powers", "simplify")) } else { self.unary() };
        self.nest -= 1;
        let b = b?;
        self.node(start, Kind::Bin(BinOp::Pow, Box::new(a), Box::new(b)))
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let start = self.i;
        let mut e = self.atom()?;
        loop {
            if self.eat(".") {
                let name = self.name("a method name after `.`")?;
                let args = if self.eat("(") { Some(self.args(&name)?) } else { None };
                e = self.node(start, Kind::Method { recv: Box::new(e), name, args })?;
            } else if self.eat("[") {
                let a = if self.is(":") { None } else { Some(Box::new(self.expr()?)) };
                if self.eat(":") {
                    let b = if self.is("]") { None } else { Some(Box::new(self.expr()?)) };
                    self.expect("]", "after the slice")?;
                    e = self.node(start, Kind::Slice(Box::new(e), a, b))?;
                } else {
                    let Some(a) = a else { return Err(Reported) };
                    self.expect("]", "after the index")?;
                    e = self.node(start, Kind::Index(Box::new(e), a))?;
                }
            } else if self.is("(") {
                return Err(self.fail("this cannot be called", "only named functions and methods can be called"));
            } else {
                return Ok(e);
            }
        }
    }

    /// The next token as the name of a filter.
    fn filter(&self) -> Option<&'static str> {
        let t = &self.toks[self.i];
        if t.tok != Tok::Name { return None; }
        FILTERS.into_iter().find(|f| *f == self.text(t))
    }

    fn args(&mut self, of: &str) -> PResult<Vec<Arg>> {
        let before = std::mem::replace(&mut self.selecting, takes_selectors(of));
        let r = self.arguments();
        self.selecting = before;
        r
    }

    fn arguments(&mut self) -> PResult<Vec<Arg>> {
        let selecting = self.selecting;
        let mut v: Vec<Arg> = vec![];
        while !self.is(")") {
            if self.is("*") || self.is("**") { return Err(self.fail("`*` cannot unpack arguments", "pass the list itself")); }
            let (at, filter) = (self.i, selecting && self.filter().is_some());
            let mut name = if self.next_is(1, "=") { let n = self.name("an argument name")?; self.i += 1; Some(n) } else { None };
            if name.is_some() && v.iter().filter(|a| a.name.is_some()).count() >= MAX_NAMED { return Err(self.fail("too many named arguments", "pass a list")); }
            if let Some(n) = &name && v.iter().any(|a| a.name.as_ref() == Some(n)) { return Err(self.fail(format!("`{n}=` is given twice"), "remove one")); }
            let start = self.i;
            self.selecting = selecting || name.as_deref() == Some("on");
            let mut value = self.expr()?;
            if name.is_some() && filter && matches!(value.kind, Kind::And(_) | Kind::Or(_) | Kind::Bin(BinOp::And, ..)) {
                // `z=5 and circle` is a selector, not a value for z=.
                (self.i, name) = (at, None);
                value = self.expr()?;
            }
            if self.is("for") { value = self.comprehension(start, value)?; }
            v.push(Arg { name, value });
            if !self.eat(",") { break; }
        }
        self.expect_close(")")?;
        Ok(v)
    }

    fn expect_close(&mut self, close: &str) -> PResult<()> {
        if self.eat(close) { return Ok(()); }
        let f = self.found();
        Err(self.fail(format!("expected `,` or `{close}`, found {f}"), "separate items with commas"))
    }

    fn comprehension(&mut self, start: usize, elt: Expr) -> PResult<Expr> {
        let mut clauses = vec![];
        loop {
            if self.eat("for") {
                let vars = self.vars()?;
                self.expect("in", "after the loop variable")?;
                // Not a full expression: `if` here starts a filter.
                clauses.push(Clause::For { vars, iter: self.or()? });
            } else if self.eat("if") {
                clauses.push(Clause::If(self.or()?));
            } else {
                return self.node(start, Kind::Comp { elt: Box::new(elt), clauses });
            }
        }
    }

    fn items(&mut self, start: usize, close: &str) -> PResult<Expr> {
        let mut v = vec![];
        while !self.is(close) {
            let at = self.i;
            let e = self.expr()?;
            // `(a)` is just `a`; `(a,)` and `[a]` are lists.
            if close == ")" && v.is_empty() && self.eat(")") { return Ok(Expr { span: (self.base + self.toks[start].start, self.base + self.toks[self.i - 1].end), ..e }); }
            if self.is("for") {
                if !v.is_empty() { return Err(self.fail("`for` in a list needs one value before it", "write [[x,y] for x in a]")); }
                let mut c = self.comprehension(at, e)?;
                self.expect_close(close)?;
                c.span = (self.base + self.toks[start].start, self.base + self.toks[self.i - 1].end);
                return Ok(c);
            }
            v.push(e);
            if !self.eat(",") { break; }
        }
        self.expect_close(close)?;
        self.node(start, Kind::List(v))
    }

    fn atom(&mut self) -> PResult<Expr> {
        let start = self.i;
        let t = self.toks[start].clone();
        let kind = match t.tok {
            Tok::Num(x) => Kind::Num(x),
            Tok::Str(s) => Kind::Str(Arc::from(s)),
            Tok::FStr(raw, at) => { self.i += 1; let parts = self.fstring(&raw, at, t.line)?; return self.node(start, Kind::FStr(parts)); }
            Tok::Op("True") => Kind::Bool(true),
            Tok::Op("False") => Kind::Bool(false),
            Tok::Op("None") => Kind::None,
            Tok::Name => {
                let name: Name = Arc::from(self.text(&t));
                self.i += 1;
                if &*name == "lambda" { return Err(self.fail("`lambda` is not part of the language", "write a `def`")); }
                if self.eat("(") {
                    let args = self.args(&name)?;
                    return self.node(start, Kind::Call { name, args });
                }
                return self.node(start, Kind::Name(name));
            }
            Tok::Op("[") => { self.i += 1; return self.items(start, "]"); }
            Tok::Op("(") => {
                self.i += 1;
                return self.items(start, ")");
            }
            _ => {
                let f = self.found();
                let fix = if matches!(self.peek(), Tok::Op("=")) { "use == to compare" } else { "complete the expression" };
                return Err(self.fail(format!("expected a value, found {f}"), fix));
            }
        };
        self.i += 1;
        self.node(start, kind)
    }

    /// `raw` is the text between the quotes, `at` its offset in `self.src`.
    fn fstring(&mut self, raw: &str, at: usize, line: u32) -> PResult<Vec<FPart>> {
        let mut parts = vec![];
        let mut text = String::new();
        let mut chars = raw.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some((_, 'n')) => text.push('\n'),
                    Some((_, 't')) => text.push('\t'),
                    Some((_, x)) => text.push(x),
                    None => {}
                },
                '{' | '}' if chars.peek().is_some_and(|(_, d)| *d == c) => { text.push(c); chars.next(); }
                '}' => { self.errors.push(Diag::new(line, "`}` in an f-string closes nothing").fix("write }} for a brace")); return Err(Reported); }
                '{' => {
                    let mut open = 0i32;
                    let mut end = None;
                    let mut colon = None;
                    for (j, d) in chars.by_ref() {
                        match d {
                            '(' | '[' => open += 1,
                            ')' | ']' => open -= 1,
                            ':' if open == 0 && colon.is_none() => colon = Some(j),
                            '}' => { end = Some(j); break; }
                            _ => {}
                        }
                    }
                    let Some(end) = end else { self.errors.push(Diag::new(line, "`{` in an f-string is never closed").fix("add }")); return Err(Reported) };
                    let places = match colon.map(|c| &raw[c + 1..end]) {
                        None => None,
                        Some(spec) => match spec.strip_prefix('.').and_then(|s| s.strip_suffix('f')).and_then(|n| n.parse::<usize>().ok()).filter(|n| *n <= 15) {
                            Some(n) => Some(n),
                            None => { self.errors.push(Diag::new(line, format!("format `{spec}` is not supported")).fix("write {value:.2f} or {value}")); return Err(Reported); }
                        },
                    };
                    let code = &raw[i + 1..colon.unwrap_or(end)];
                    let value = self.sub_expr(code, self.base + at + i + 1, line)?;
                    if !text.is_empty() { parts.push(FPart::Text(std::mem::take(&mut text))); }
                    parts.push(FPart::Value(value, places));
                }
                c => text.push(c),
            }
        }
        if !text.is_empty() { parts.push(FPart::Text(text)); }
        Ok(parts)
    }

    fn sub_expr(&mut self, code: &str, base: usize, line: u32) -> PResult<Expr> {
        // An f-string inside an f-string would recurse without a limit on nesting.
        self.nest += 1;
        if self.nest > 8 && code.contains(['"', '\'']) { self.nest -= 1; return Err(self.fail("f-strings are nested too deep", "use a variable")); }
        let lexed = lex::lex(code.trim());
        let base = base + (code.len() - code.trim_start().len());
        let mut p = Parser { src: code.trim(), toks: lexed.tokens, i: 0, errors: lexed.errors, lost: BTreeSet::new(), unset: BTreeSet::new(), nest: self.nest, base, selecting: false, in_def: false, in_loop: false };
        let mut r = p.expr();
        if r.is_ok() && !matches!(p.peek(), Tok::Newline | Tok::Eof) {
            let f = p.found();
            r = Err(p.fail(format!("unexpected {f} in an f-string"), "put one value between { }"));
        }
        self.nest -= 1;
        let shift = line.saturating_sub(1);
        self.errors.extend(p.errors.into_iter().map(|d| Diag { line: d.line + shift, ..d }));
        r.map(|mut e| { shift_lines(&mut e, shift); e })
    }
}

/// Values inside an f-string are parsed as their own text, starting at line 1.
fn shift_lines(e: &mut Expr, by: u32) {
    e.line += by;
    match &mut e.kind {
        Kind::Num(_) | Kind::Str(_) | Kind::Bool(_) | Kind::None | Kind::Name(_) => {}
        Kind::FStr(p) => p.iter_mut().for_each(|p| if let FPart::Value(e, _) = p { shift_lines(e, by) }),
        Kind::List(v) | Kind::And(v) | Kind::Or(v) => v.iter_mut().for_each(|e| shift_lines(e, by)),
        Kind::Comp { elt, clauses } => {
            shift_lines(elt, by);
            for c in clauses { match c { Clause::For { iter, .. } => shift_lines(iter, by), Clause::If(e) => shift_lines(e, by) } }
        }
        Kind::Neg(a) | Kind::Not(a) | Kind::Filter(_, a) => shift_lines(a, by),
        Kind::Bin(_, a, b) | Kind::Index(a, b) => { shift_lines(a, by); shift_lines(b, by); }
        Kind::Cmp(a, rest) => { shift_lines(a, by); rest.iter_mut().for_each(|(_, e)| shift_lines(e, by)); }
        Kind::If { cond, yes, no } => { shift_lines(cond, by); shift_lines(yes, by); shift_lines(no, by); }
        Kind::Call { args, .. } => args.iter_mut().for_each(|a| shift_lines(&mut a.value, by)),
        Kind::Method { recv, args, .. } => { shift_lines(recv, by); args.iter_mut().flatten().for_each(|a| shift_lines(&mut a.value, by)); }
        Kind::Slice(a, b, c) => { shift_lines(a, by); [b, c].into_iter().flatten().for_each(|e| shift_lines(e, by)); }
    }
}
