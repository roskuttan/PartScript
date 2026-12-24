//! Tables of numbers from text files, as spreadsheets and measuring programs write them.

#[derive(Clone, Debug, PartialEq)]
pub enum Cell { Num(f64), Text(String) }

pub fn is_name(file: &str) -> bool { file.rsplit_once('.').is_some_and(|(_, e)| ["csv", "tsv", "txt"].iter().any(|x| e.eq_ignore_ascii_case(x))) }

/// The rows. Empty lines, lines that start with `#` and a first line of titles are left out.
pub fn rows(bytes: &[u8]) -> Vec<Vec<Cell>> {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    // Where the comma is the decimal sign, columns are separated by semicolons.
    let sign = [';', '\t', ','].into_iter().find(|s| lines.iter().any(|l| cells(l, Some(*s)).len() > 1));
    let mut rows: Vec<Vec<Cell>> = lines.iter().map(|l| cells(l, sign).into_iter().map(|c| cell(c, sign)).collect()).collect();
    let titles = |r: &Vec<Cell>| r.iter().all(|c| matches!(c, Cell::Text(_)));
    if rows.first().is_some_and(titles) { rows.remove(0); }
    if rows.iter().all(titles) { rows.clear(); }
    rows
}

/// A separator between quotes belongs to the text. Without one, blanks separate.
fn cells(line: &str, sign: Option<char>) -> Vec<String> {
    let Some(sign) = sign else { return line.split_whitespace().map(str::to_string).collect() };
    let (mut out, mut quoted) = (vec![String::new()], false);
    for c in line.chars() {
        if c == '"' { quoted = !quoted; } else if c == sign && !quoted { out.push(String::new()); } else if let Some(l) = out.last_mut() { l.push(c); }
    }
    out
}

fn cell(s: String, sign: Option<char>) -> Cell {
    let s = s.trim();
    let point = if sign != Some(',') && !s.contains('.') && s.matches(',').count() == 1 { s.replace(',', ".") } else { s.to_string() };
    // Words such as `inf` are no numbers here.
    let digits = point.starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c)) && point.contains(|c: char| c.is_ascii_digit());
    match point.parse::<f64>() { Ok(x) if digits && x.is_finite() => Cell::Num(x), _ => Cell::Text(s.into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_as_programs_write_them() {
        let show = |s: &str| rows(s.as_bytes()).iter().map(|r| r.iter().map(|c| match c { Cell::Num(x) => x.to_string(), Cell::Text(t) => format!("'{t}'") }).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("|");
        for (text, want) in [
            ("1,2\n3,4.5\n", "1 2|3 4.5"),
            ("\u{feff}x;y\r\n1,5;-2\r\n\r\n3;4,25\r\n", "1.5 -2|3 4.25"),
            ("x\ty\n1\t2", "1 2"),
            ("# measured\n 97.74  120.19\n299.24 119.84", "97.74 120.19|299.24 119.84"),
            ("name,x\n\"M4, long\",1e1\nfoot,+.5", "'M4, long' 10|'foot' 0.5"),
            ("5\n6", "5|6"), ("1,,3", "1 '' 3"), ("1.5,2", "1.5 2"), ("inf,1", "'inf' 1"), ("a,b\nc,d", ""), ("", ""), ("# 1,2", ""),
        ] { assert_eq!(show(text), want, "{text:?}"); }
        assert!(is_name("a.CSV") && is_name("b.c.txt") && !is_name("a.step") && !is_name("csv"));
    }
}
