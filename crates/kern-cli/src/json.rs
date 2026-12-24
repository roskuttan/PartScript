//! JSON (RFC 8259), as much as the server needs.
use std::fmt::{self, Write};

#[derive(Clone, Debug, PartialEq)]
pub enum Json { Null, Bool(bool), Num(f64), Str(String), List(Vec<Json>), Map(Vec<(String, Json)>) }

const MAX_DEPTH: usize = 128;

impl Json {
    pub fn parse(s: &str) -> Option<Json> {
        let mut p = Parser { s: s.as_bytes(), text: s, i: 0 };
        let v = p.value(0)?;
        p.space();
        (p.i == p.s.len()).then_some(v)
    }
    pub fn get(&self, key: &str) -> Option<&Json> { match self { Json::Map(m) => m.iter().rev().find(|e| e.0 == key).map(|e| &e.1), _ => None } }
    pub fn str(&self) -> Option<&str> { match self { Json::Str(s) => Some(s), _ => None } }
    pub fn list(&self) -> Option<&[Json]> { match self { Json::List(l) => Some(l), _ => None } }
}

impl From<&str> for Json { fn from(s: &str) -> Self { Json::Str(s.into()) } }
impl From<String> for Json { fn from(s: String) -> Self { Json::Str(s) } }
impl From<bool> for Json { fn from(b: bool) -> Self { Json::Bool(b) } }
impl From<f64> for Json { fn from(x: f64) -> Self { Json::Num(x) } }
impl From<Vec<Json>> for Json { fn from(l: Vec<Json>) -> Self { Json::List(l) } }

/// An object from its entries.
pub fn map<const N: usize>(e: [(&str, Json); N]) -> Json { Json::Map(e.into_iter().map(|(k, v)| (k.into(), v)).collect()) }

struct Parser<'a> { s: &'a [u8], text: &'a str, i: usize }

impl Parser<'_> {
    fn space(&mut self) { while matches!(self.s.get(self.i), Some(b' ' | b'\t' | b'\n' | b'\r')) { self.i += 1; } }
    fn eat(&mut self, c: u8) -> bool { self.space(); let y = self.s.get(self.i) == Some(&c); if y { self.i += 1; } y }
    fn word(&mut self, w: &str, v: Json) -> Option<Json> { let y = self.s[self.i..].starts_with(w.as_bytes()); self.i += w.len(); y.then_some(v) }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > MAX_DEPTH { return None; }
        self.space();
        match *self.s.get(self.i)? {
            b'n' => self.word("null", Json::Null),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'"' => Some(Json::Str(self.string()?)),
            b'[' => {
                self.i += 1;
                let mut l = vec![];
                if self.eat(b']') { return Some(Json::List(l)); }
                loop { l.push(self.value(depth + 1)?); if self.eat(b']') { return Some(Json::List(l)); } if !self.eat(b',') { return None; } }
            }
            b'{' => {
                self.i += 1;
                let mut m = vec![];
                if self.eat(b'}') { return Some(Json::Map(m)); }
                loop {
                    self.space();
                    let k = self.string()?;
                    if !self.eat(b':') { return None; }
                    m.push((k, self.value(depth + 1)?));
                    if self.eat(b'}') { return Some(Json::Map(m)); }
                    if !self.eat(b',') { return None; }
                }
            }
            b'-' | b'0'..=b'9' => {
                let a = self.i;
                while matches!(self.s.get(self.i), Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')) { self.i += 1; }
                self.text[a..self.i].parse().ok().filter(|x: &f64| x.is_finite()).map(Json::Num)
            }
            _ => None,
        }
    }

    fn string(&mut self) -> Option<String> {
        if self.s.get(self.i) != Some(&b'"') { return None; }
        self.i += 1;
        let mut out = String::new();
        loop {
            let a = self.i;
            while !matches!(self.s.get(self.i)?, b'"' | b'\\' | 0..=31) { self.i += 1; }
            out.push_str(&self.text[a..self.i]);
            let c = self.s[self.i];
            self.i += 1;
            match c {
                b'"' => return Some(out),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    out.push(match e {
                        b'n' => '\n', b't' => '\t', b'r' => '\r', b'b' => '\u{8}', b'f' => '\u{c}',
                        b'"' | b'\\' | b'/' => e as char,
                        b'u' => {
                            let mut x = self.hex()?;
                            if (0xd800..0xdc00).contains(&x) && self.s[self.i..].starts_with(b"\\u") {
                                let back = self.i;
                                self.i += 2;
                                let y = self.hex()?;
                                if (0xdc00..0xe000).contains(&y) { x = 0x10000 + ((x - 0xd800) << 10) + (y - 0xdc00); } else { self.i = back; }
                            }
                            char::from_u32(x).unwrap_or('\u{fffd}')
                        }
                        _ => return None,
                    });
                }
                _ => return None,
            }
        }
    }

    fn hex(&mut self) -> Option<u32> {
        let h = self.text.get(self.i..self.i + 4)?;
        self.i += 4;
        if h.bytes().all(|b| b.is_ascii_hexdigit()) { u32::from_str_radix(h, 16).ok() } else { None }
    }
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Num(x) => write!(f, "{x}"),
            Json::Str(s) => quoted(f, s),
            Json::List(l) => { f.write_char('[')?; for (i, v) in l.iter().enumerate() { if i > 0 { f.write_char(',')?; } write!(f, "{v}")?; } f.write_char(']') }
            Json::Map(m) => { f.write_char('{')?; for (i, (k, v)) in m.iter().enumerate() { if i > 0 { f.write_char(',')?; } quoted(f, k)?; write!(f, ":{v}")?; } f.write_char('}') }
        }
    }
}

fn quoted(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    f.write_char('"')?;
    for c in s.chars() {
        match c { '"' => f.write_str("\\\"")?, '\\' => f.write_str("\\\\")?, '\n' => f.write_str("\\n")?, '\t' => f.write_str("\\t")?, '\r' => f.write_str("\\r")?, c if (c as u32) < 32 => write!(f, "\\u{:04x}", c as u32)?, c => f.write_char(c)? }
    }
    f.write_char('"')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes() {
        let s = r#"{"a":[1,-2.5,1000,true,false,null],"b":"q\"\\\n\t\u0001é😀","c":{},"d":[]}"#;
        let v = Json::parse(s).unwrap();
        assert_eq!(v.to_string(), s);
        assert_eq!(Json::parse(" { \"x\" : [ 1e3 , \"\\ud83d\\ude00\\/\" ] } ").unwrap().to_string(), "{\"x\":[1000,\"😀/\"]}");
        assert_eq!(v.get("b").and_then(Json::str).unwrap().chars().last(), Some('😀'));
    }

    #[test]
    fn refuses_what_is_not_json() {
        for s in ["", "{", "[1,]", "{\"a\"}", "{a:1}", "\"a", "\"\\x\"", "01x", "nul", "[1] 2", "\"\n\"", "1e999", "\"\\u12\"", "\"\\u+123\"", &"[".repeat(1000)] { assert_eq!(Json::parse(s), None, "{s}"); }
    }
}
