//! Canonical style, chosen for few tokens (measured in tools/tokens): spaces only between
//! words, and one per block level. Works on tokens, so comments stay where they are.
use crate::deep::{SOURCE_LEVELS, deep, no_thread};
use crate::diag::Diag;
use crate::lex::{KEYWORDS, Tok, Token, lex};
use crate::parse;

const WIDTH: usize = 100;

/// The script in canonical style, or its syntax errors. Formatting twice changes nothing,
/// and the result means the same as the input.
pub fn format(src: &str) -> Result<String, Vec<Diag>> { deep(SOURCE_LEVELS, || format_here(src)).unwrap_or_else(|| Err(vec![no_thread()])) }

fn format_here(src: &str) -> Result<String, Vec<Diag>> {
    let parsed = parse::parse_here(src);
    if !parsed.errors.is_empty() { return Err(parsed.errors); }
    let lexed = lex(src);
    let mut all: Vec<Token> = lexed.tokens;
    all.extend(lexed.comments);
    // An indent belongs before the token it starts at; a comment never shares its offset.
    all.sort_by_key(|t| (t.start, matches!(t.tok, Tok::Eof)));
    let mut f = Writer { src, out: String::new(), columns: vec![0], blank: false };
    let mut line: Vec<&Token> = vec![];
    for (i, t) in all.iter().enumerate() {
        match t.tok {
            Tok::Indent => f.columns.push(column(src, t.start)),
            Tok::Dedent => { f.columns.pop(); }
            Tok::Newline => {
                // The comment at the end of a line comes before its newline token.
                f.statement(&line);
                line.clear();
            }
            Tok::Eof => {}
            Tok::Comment if line.is_empty() => {
                let col = column(src, t.start);
                let next_indents = all[i..].iter().find(|t| t.tok != Tok::Comment).is_some_and(|t| t.tok == Tok::Indent);
                let open = f.columns.iter().skip(1).filter(|c| **c <= col).count();
                let level = if next_indents && col > f.columns[f.columns.len() - 1] { open + 1 } else { open };
                f.blank_line(t);
                f.indent(level);
                f.out += text(src, t);
                f.out.push('\n');
            }
            _ => line.push(t),
        }
    }
    f.statement(&line);
    Ok(f.out)
}

fn column(src: &str, at: usize) -> usize {
    let start = src[..at].rfind('\n').map_or(0, |i| i + 1);
    src[start..at].bytes().map(|b| match b { b'\t' => 4, b' ' => 1, _ => 0 }).sum()
}

fn text<'a>(src: &'a str, t: &Token) -> &'a str { match t.tok { Tok::Op(o) => o, _ => src[t.start..t.end].trim_end() } }

struct Writer<'a> {
    src: &'a str,
    out: String,
    columns: Vec<usize>,
    blank: bool,
}

impl Writer<'_> {
    fn indent(&mut self, level: usize) { for _ in 0..level { self.out.push(' '); } }

    /// Keeps one of the blank lines before a statement or comment.
    fn blank_line(&mut self, t: &Token) {
        let before = self.src[..t.start].trim_end_matches([' ', '\t']);
        self.blank = before.bytes().rev().take_while(|b| b.is_ascii_whitespace()).filter(|b| *b == b'\n').count() > 1;
        if self.blank && !self.out.is_empty() { self.out.push('\n'); }
    }

    fn statement(&mut self, line: &[&Token]) {
        let Some(first) = line.first() else { return };
        self.blank_line(first);
        let level = self.columns.len() - 1;
        self.indent(level);
        let (code, tail) = match line { [code @ .., t] if t.tok == Tok::Comment => (code, Some(*t)), _ => (line, None) };
        let inner_comment = code.iter().any(|t| t.tok == Tok::Comment);
        let flat = if inner_comment { None } else { Some(self.join(code, None)) };
        match flat {
            Some(s) if level + s.len() <= WIDTH || code.iter().all(|t| t.line == first.line) => self.out += &s,
            _ => { let s = self.join(code, Some(level)); self.out += &s; }
        }
        if let Some(t) = tail { self.out.push(' '); self.out += text(self.src, t); }
        self.out.push('\n');
    }

    /// One statement; with a level, line breaks inside brackets stay.
    fn join(&self, code: &[&Token], breaks: Option<usize>) -> String {
        let mut s = String::new();
        let mut depth = 0usize;
        let mut prev: Option<&Token> = None;
        for t in code {
            let closes = matches!(t.tok, Tok::Op(")" | "]"));
            if closes { depth = depth.saturating_sub(1); }
            if let Some(p) = prev {
                if let (Some(level), true) = (breaks, t.line > p.line) {
                    s.push('\n');
                    for _ in 0..level + if closes && depth == 0 { 0 } else { 2 } { s.push(' '); }
                } else if p.tok != Tok::Comment && space(p, t, depth) || t.tok == Tok::Comment {
                    s.push(' ');
                }
            }
            s += text(self.src, t);
            if matches!(t.tok, Tok::Op("(" | "[")) { depth += 1; }
            prev = Some(t);
        }
        s
    }
}

fn keyword(t: &Token) -> bool { matches!(t.tok, Tok::Op(o) if KEYWORDS.contains(&o)) }
fn ends_value(t: &Token) -> bool { matches!(t.tok, Tok::Num(_) | Tok::Str(_) | Tok::FStr(..) | Tok::Name | Tok::Op(")" | "]" | "True" | "False" | "None")) }
fn wordy(t: &Token) -> bool { matches!(t.tok, Tok::Num(_) | Tok::Str(_) | Tok::FStr(..) | Tok::Name) || keyword(t) }

fn space(a: &Token, b: &Token, depth: usize) -> bool {
    if let Tok::Op(")" | "]" | "," | ":" | "." | ";") = b.tok { return false; }
    match a.tok {
        // The colon of a one-line block, not of a slice.
        Tok::Op(":") => depth == 0,
        // `True)` ends a value; `and (` does not.
        Tok::Op(_) if keyword(a) => !ends_value(a) || wordy(b),
        _ => wordy(a) && wordy(b) || ends_value(a) && keyword(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(s: &str) -> Vec<Tok> { lex(s).tokens.into_iter().map(|t| if let Tok::FStr(s, _) = t.tok { Tok::FStr(s, 0) } else { t.tok }).collect() }

    #[test]
    fn canonical_style() {
        let cases = [
            ("b=box( 1 , 2,3 )", "b=box(1,2,3)\n"),
            ("a  =  -  1 -2", "a=-1-2\n"),
            ("a = b[ 0 ]  ;c=2", "a=b[0];c=2\n"),
            ("for x in [ 1,2 ] :\n      b -= f( x+1 , r = - 3 )   # hole\n\n\n\n\nb . volume", "for x in [1,2]:\n b-=f(x+1,r=-3) # hole\n\nb.volume\n"),
            ("if(a==1)and not(b):pass", "if (a==1) and not (b): pass\n"),
            ("x = [\n  1,  # one\n  2\n]\n", "x=[\n  1, # one\n  2\n]\n"),
            ("x = f(\n  1,\n  2\n)\n", "x=f(1,2)\n"),
            ("def f(a,b = 2) :\n\t# note\n\treturn a if a>b else true", "def f(a,b=2):\n # note\n return a if a>b else True\n"),
            ("y = a**-2 * (3)", "y=a**-2*(3)\n"),
            ("print( f'{a:.2f}' , \"b\" )", "print(f'{a:.2f}',\"b\")\n"),
            ("y=l[1:-1]", "y=l[1:-1]\n"),
        ];
        for (a, b) in cases {
            assert_eq!(format(a).unwrap(), b, "from {a:?}");
            assert_eq!(format(b).unwrap(), b);
            assert_eq!(tokens(a), tokens(b), "{a:?}");
        }
    }

    #[test]
    fn long_lines_keep_their_breaks() {
        let long = format!("p=[\n  {},\n  {}\n]\n", ["[100,200]"; 8].join(","), ["[300,400]"; 8].join(","));
        assert_eq!(super::format(&long).unwrap(), long);
    }

    #[test]
    fn broken_scripts_are_not_formatted() { assert_eq!(format("a = (1").unwrap_err().len(), 1); }
}
