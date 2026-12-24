use std::fmt;

/// An error or warning: where, what, and how to fix it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Diag {
    /// 1-based; 0 if it concerns the whole script.
    pub line: u32,
    pub msg: String,
    pub fix: Option<String>,
    /// The line that called the function with this line. Part of `msg` in a finished report.
    pub(crate) caller: Option<u32>,
}

impl Diag {
    pub fn new(line: u32, msg: impl Into<String>) -> Self { Self { line, msg: msg.into(), fix: None, caller: None } }
    pub fn fix(self, f: impl Into<String>) -> Self { Self { fix: Some(f.into()), ..self } }
}

impl fmt::Display for Diag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line > 0 { write!(f, "line {}: ", self.line)?; }
        f.write_str(&self.msg)?;
        if let Some(x) = &self.fix { write!(f, "\n  fix: {x}")?; }
        Ok(())
    }
}

/// The candidate closest to `word`, if close enough to be a likely slip.
/// Optimal string alignment distance (Damerau 1964): a swap counts as one edit.
pub fn closest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let w: Vec<char> = word.to_lowercase().chars().take(40).collect();
    let limit = match w.len() { 0..=2 => 1, 3..=5 => 2, _ => 3 };
    let mut best = None;
    for c in candidates {
        let k: Vec<char> = c.to_lowercase().chars().collect();
        if k.len().abs_diff(w.len()) > limit { continue; }
        let mut rows = vec![vec![0usize; k.len() + 1]; w.len() + 1];
        for (i, row) in rows.iter_mut().enumerate() { row[0] = i; }
        for (j, cell) in rows[0].iter_mut().enumerate() { *cell = j; }
        for i in 1..=w.len() {
            for j in 1..=k.len() {
                let mut d = (rows[i - 1][j] + 1).min(rows[i][j - 1] + 1).min(rows[i - 1][j - 1] + usize::from(w[i - 1] != k[j - 1]));
                if i > 1 && j > 1 && w[i - 1] == k[j - 2] && w[i - 2] == k[j - 1] { d = d.min(rows[i - 2][j - 2] + 1); }
                rows[i][j] = d;
            }
        }
        let d = rows[w.len()][k.len()];
        // Most of the word must stay: `zz` is not a slip for `XZ`.
        if d <= limit && 2 * d < w.len().max(k.len()) && best.is_none_or(|(b, _)| d < b) { best = Some((d, c)); }
    }
    best.map(|(_, c)| c)
}

/// Shortest decimal that keeps six significant digits; exact for integers below 1e15.
pub fn num(x: f64) -> String {
    if x == 0.0 { return "0".into(); }
    if !x.is_finite() { return if x.is_nan() { "nan".into() } else if x > 0.0 { "inf".into() } else { "-inf".into() }; }
    if x.fract() == 0.0 && x.abs() < 1e15 { return format!("{x}"); }
    let e = x.abs().log10().floor() as i32;
    if !(-5..15).contains(&e) { return format!("{x:.5e}"); }
    let s = format!("{x:.*}", (5 - e).max(0) as usize);
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".into() } else { s.into() }
}

/// A number with as many digits as it takes to see that it is not quite the other one.
pub fn beside(x: f64, other: f64) -> String {
    let s = format!("{x:.*}", (1.0 - (x - other).abs().log10().floor()).clamp(0.0, 12.0) as usize);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').into() } else { s }
}

/// The largest size that works, rounded down to one that is good to write.
pub fn below(x: f64) -> f64 { let p = if x < 0.1 { 1e4 } else { 1e2 }; (x * p).floor() / p }

pub fn point(p: kern_math::Vec3) -> String { format!("[{},{},{}]", num(p.x), num(p.y), num(p.z)) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        for (x, s) in [(1.0, "1"), (-0.0, "0"), (0.1 + 0.2, "0.3"), (12345.678, "12345.7"), (1234567.89, "1234568"), (1e-9, "1.00000e-9"), (-2.5, "-2.5"), (99999.96, "100000")] {
            assert_eq!(num(x), s);
        }
    }

    #[test]
    fn numbers_beside_others() {
        for (x, o, s) in [(39.9996, 40.0, "39.9996"), (120.00003, 120.0, "120.00003"), (7.9999963, 8.0, "7.9999963"), (14.000167, 14.0, "14.00017"), (30.0, 40.0, "30"), (1.0, 1.0, "1")] { assert_eq!(beside(x, o), s); }
        for (x, s) in [(2.70710678, 2.7), (4.5, 4.5), (0.0499999, 0.0499), (0.5, 0.5), (12.0, 12.0)] { assert_eq!(below(x), s); }
    }

    #[test]
    fn suggestions() {
        let c = ["fillet", "chamfer", "box", "cylinder"];
        assert_eq!(closest("filet", c), Some("fillet"));
        assert_eq!(closest("bxo", c), Some("box"));
        assert_eq!(closest("cilinder", c), Some("cylinder"));
        assert_eq!(closest("gear", c), None);
    }
}
