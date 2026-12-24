//! Finds results that somebody rounded by hand before writing them into a script. Faces placed
//! with them do not quite meet, and sizes are not quite what was asked for.
use crate::diag::{Diag, beside, num};
use crate::kernel::{FaceInfo, FaceKind};
use crate::lex::{Tok, lex_part};
use crate::talk::Whole;
use kern_math::Vec3;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// More of them than this are data, such as the points of a measured curve.
const DATA: usize = 12;
/// Steps of up to so many millimetres let bodies overlap or cuts reach out. Some programs need that,
/// so it is a habit of many who write scripts.
const HAIR: f64 = 0.02;

/// Factors that are looked up or worked out by hand.
const FACTORS: [(&str, f64); 4] = [("sin(45)", FRAC_1_SQRT_2), ("sin(60)", 0.866_025_403_784_438_6), ("tan(30)", 0.577_350_269_189_625_8), ("pi", PI)];

fn is_multiple(x: f64, of: f64) -> bool { let n = x / of; (n - n.round()).abs() < 1e-7 * n.max(1.0) }

/// A number with two to six decimals, and how many it has. Fractions of a millimetre or an inch,
/// and thousandths of an inch, are chosen and not calculated, so they are left out.
fn decimals(text: &str) -> Option<(f64, usize)> {
    let text = text.strip_suffix("mm").unwrap_or(text);
    let part = text.split_once('.')?.1.trim_end_matches('0');
    if !(2..=6).contains(&part.len()) || !part.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let x: f64 = text.replace('_', "").parse().ok()?;
    [1.0 / 64.0, 25.4 / 64.0, 0.0254].iter().all(|of| !is_multiple(x, *of)).then_some((x, part.len()))
}

/// A simple multiple of one of the factors that gives `x` when it is cut or rounded to so many
/// decimals.
fn formula(x: f64, decimals: usize) -> Option<String> {
    let (last, step) = (0.1f64.powi(decimals as i32), if decimals > 2 { 0.5 } else { 1.0 });
    FACTORS.iter().find_map(|(name, f)| {
        let k = (x / f / step).round() * step;
        // With two decimals many numbers are close to some multiple, so only the likely ones count.
        let likely = decimals > 2 || k % 5.0 == 0.0 || *name == "pi" && k <= 2.0;
        let off = (k * f - x).abs();
        (k > 0.0 && likely && off < last && off > 1e-9 * x).then(|| if k == 1.0 { name.to_string() } else { format!("{}*{name}", num(k)) })
    })
}

/// Numbers such as 1.225, and sizes with a little play such as 10.005.
fn chosen(x: f64) -> bool { is_multiple(x, 0.025) || is_multiple(x, 0.005) && (2.0 * x - (2.0 * x).round()).abs() < 0.1001 }

/// Whether a number looks like a rounded result, and of what if that is easy to say.
fn rounded(text: &str) -> Option<Option<String>> {
    let (x, n) = decimals(text)?;
    let f = formula(x, n);
    // At least three digits that count.
    (f.is_some() || n > 2 && x > 0.01 && x * 10f64.powi(n as i32) > 99.5 && !chosen(x)).then_some(f)
}

/// A number in a script.
struct Literal<'a> { text: &'a str, x: f64, line: u32, /// Something is multiplied with it or divided by it.
    factor: bool, /// It is the distance of an `offset`.
    play: bool, /// It is in a list, such as a coordinate of a point.
    listed: bool }

/// The numbers of the parts from `known` on.
fn literals(w: &Whole, known: usize) -> impl Iterator<Item = Literal<'_>> {
    (known..w.starts.len()).flat_map(|i| {
        let (text, from, line) = w.text(i);
        let all = lex_part(text, from, line).tokens;
        let factor = |i: usize| all.get(i).is_some_and(|t| matches!(t.tok, Tok::Op("*" | "/")));
        let play = |i: usize| {
            let open = if i > 0 && matches!(all[i - 1].tok, Tok::Op("-")) { i - 1 } else { i };
            open > 1 && matches!(all[open - 1].tok, Tok::Op("(")) && &text[all[open - 2].start..all[open - 2].end] == "offset"
        };
        let mut depth = 0;
        let found: Vec<Literal<'_>> = all.iter().enumerate().filter_map(|(i, t)| {
            match t.tok { Tok::Op("[") => depth += 1, Tok::Op("]") => depth -= 1, _ => {} }
            let Tok::Num(x) = t.tok else { return None };
            Some(Literal { text: &text[t.start..t.end], x, line: t.line, factor: factor(i + 1) || i > 0 && factor(i - 1), play: play(i), listed: depth > 0 })
        }).collect();
        found
    })
}

/// A warning about such numbers in the parts of a script that did not run before. Lines in `said`
/// have a warning already.
pub(crate) fn numbers(w: &Whole, known: usize, said: &[u32]) -> Option<Diag> {
    let mut found: Vec<(&str, u32, Option<String>)> = vec![];
    for n in literals(w, known) {
        if said.contains(&n.line) || found.iter().any(|f| f.0 == n.text) { continue; }
        // Densities and the coefficients of formulas have many decimals of their own. A place with two
        // decimals was measured: it is hardly the length of an arc.
        let measured = |f: &Option<String>| n.listed && decimals(n.text).is_some_and(|d| d.1 == 2) && f.as_ref().is_some_and(|f| f.ends_with("pi"));
        if let Some(f) = rounded(n.text).filter(|f| (f.is_some() || !n.factor) && !measured(f)) { found.push((n.text, n.line, f)); }
    }
    if found.len() > DATA { return None; }
    let names: Vec<&str> = found.iter().map(|f| f.0).collect();
    let what = match names[..] {
        [] => return None,
        [a] => format!("{a} looks like a rounded result"),
        [a, b] => format!("{a} and {b} look like rounded results"),
        [a, b, ..] => format!("{a}, {b} and {} more look like rounded results", names.len() - 2),
    };
    let how = match (found.iter().find_map(|f| Some((f.0, f.2.as_ref()?))), names.len()) {
        (Some((_, f)), 1) => format!("unless it was given, write {f}"),
        (Some((n, f)), _) => format!("unless they were given, calculate them in the script, such as {f} for {n}"),
        (None, 1) => "unless it was given, calculate it in the script".into(),
        (None, _) => "unless they were given, calculate them in the script".into(),
    };
    Some(Diag::new(found[0].1, what).fix(how))
}

/// A number that may be to blame for a size that is not quite right.
pub(crate) fn suspect(w: &Whole) -> Option<&str> { literals(w, 0).map(|n| n.text).find(|n| decimals(n).is_some_and(|(x, _)| !is_multiple(x, 0.05))) }

/// A warning about a body that is almost, but not quite, so many half millimetres long.
pub(crate) fn size(line: u32, s: Vec3, suspect: &str) -> Option<Diag> {
    [("x", s.x), ("y", s.y), ("z", s.z)].into_iter().find_map(|(axis, l)| {
        let meant = (2.0 * l).round() / 2.0;
        let off = (l - meant).abs();
        // Less is within what curved faces are accurate to.
        if meant <= 0.0 || !(2e-5..2e-3).contains(&off) { return None; }
        Some(Diag::new(line, format!("the size in {axis} is {}, not quite {}", beside(l, meant), num(meant))).fix(format!("calculate numbers such as {suspect} in the script instead of rounding them")))
    })
}

/// The tiny steps of a script, such as the 0.01 in `.at(z=-0.01)`, and all its numbers.
pub(crate) struct Steps<'a> { tiny: Vec<Literal<'a>>, given: Vec<f64> }

pub(crate) fn steps(w: &Whole) -> Option<Steps<'_>> {
    let tiny: Vec<Literal<'_>> = literals(w, 0).filter(|n| !n.factor && !n.play && n.x > 0.0 && n.x <= HAIR).collect();
    (!tiny.is_empty()).then(|| Steps { given: literals(w, 0).map(|n| n.x).collect(), tiny })
}

/// A warning about a face that lies such a step beside a round number, because a body was moved into
/// another one, or a cut out of it, without being longer.
pub(crate) fn step(faces: &[FaceInfo], s: &Steps<'_>) -> Option<Diag> {
    let even = |x: f64| is_multiple(x, 0.05);
    faces.iter().find_map(|f| {
        let FaceKind::Flat { normal: n } = f.kind else { return None };
        let (axis, x) = [("x", n.x, f.mid.x), ("y", n.y, f.mid.y), ("z", n.z, f.mid.z)].into_iter().find(|a| a.1.abs() > 1.0 - 1e-9).map(|a| (a.0, a.2))?;
        if even(x) || s.given.iter().any(|g| (g - x.abs()).abs() < 1e-7) { return None; }
        s.tiny.iter().find_map(|t| {
            let meant = [x - t.x, x + t.x].into_iter().find(|m| even(*m))?;
            Some(Diag::new(t.line, format!("{} puts a face at {axis}={}, not {}", t.text, beside(x, meant), num(meant))).fix("leave it out unless it is meant: bodies and cuts may end in the same plane"))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_results_and_chosen_numbers() {
        for (text, want) in [
            ("21.213", "30*sin(45)"), ("14.142", "20*sin(45)"), ("14.14", "20*sin(45)"), ("0.707", "sin(45)"), ("1.414", "2*sin(45)"), ("17.3205", "20*sin(60)"), ("8.66", "10*sin(60)"),
            ("8.083", "14*tan(30)"), ("8.0829", "14*tan(30)"), ("8.082", "14*tan(30)"), ("0.577", "tan(30)"), ("3.14", "pi"), ("3.1416", "pi"), ("6.283", "2*pi"), ("31.416", "10*pi"),
            ("8.787", ""), ("40.607", ""), ("45.607mm", ""), ("7.33212", ""), ("18.3303", ""), ("15.7735", ""), ("8.8453", ""), ("0.342", ""), ("8.845", ""), ("22.905", ""),
        ] { assert_eq!(rounded(text), Some((!want.is_empty()).then(|| want.to_string())), "{text}"); }
        for text in [
            "5", "2.5", "12.75", "7.33", "0.05", "0.001", "0.015", "1.005", "2.675", "0.125", "0.0625", "3.175", "9.525", "1.5875", "4.7625", "27.305", "2.54", "10.16", "0.254", "31.04", "47.14",
            "1.000", "8.500", "0.00785", "1e-3", "1.234e5", "0.625in", "1.2345cm", "40.6877933696228", "0.0000001", "100.25", "6.35", "10.005", "19.985", "12.545", "1.225",
        ] { assert_eq!(rounded(text), None, "{text}"); }
    }

    #[test]
    fn one_warning_names_them_all() {
        let say = |parts: &[&str], known, said: &[u32]| numbers(&Whole::new(parts), known, said).map(|d| d.to_string());
        assert_eq!(say(&["a=circle(5)\nb=a.at(21.213,8.787)\nc=a.at(8.787)"], 0, &[]).unwrap(), "line 2: 21.213 and 8.787 look like rounded results\n  fix: unless they were given, calculate them in the script, such as 30*sin(45) for 21.213");
        assert_eq!(say(&["a=21.213 # not 8.787"], 0, &[]).unwrap(), "line 1: 21.213 looks like a rounded result\n  fix: unless it was given, write 30*sin(45)");
        assert_eq!(say(&["a=[1.111,2.222,3.333,4.444]"], 0, &[]).unwrap(), "line 1: 1.111, 2.222 and 2 more look like rounded results\n  fix: unless they were given, calculate them in the script");
        // Only what is new, and only where nothing was said yet.
        assert_eq!(say(&["a=21.213", "b=a+8.787"], 1, &[]).unwrap(), "line 2: 8.787 looks like a rounded result\n  fix: unless it was given, calculate it in the script");
        assert_eq!(say(&["a=21.213", "b=a+8.787"], 1, &[2]), None);
        // Many of them are data.
        let table = (0..13).map(|i| format!("{}.1234", i)).collect::<Vec<_>>().join(",");
        assert_eq!(say(&[&format!("a=[{table}]")], 0, &[]), None);
        assert_eq!(say(&["print(\"21.213\",20*sin(45))"], 0, &[]), None);
        // Measured places are not lengths of arcs.
        assert_eq!(say(&["a=[[180.47,127.56],[109.96,111.91],[254.58,128.85]]"], 0, &[]), None);
        assert_eq!(say(&["a=[[0,0],[14.14,14.14]]"], 0, &[]).unwrap(), "line 1: 14.14 looks like a rounded result\n  fix: unless it was given, write 20*sin(45)");
        assert_eq!(say(&["a=[1,2]\nb=109.96"], 0, &[]).unwrap(), "line 2: 109.96 looks like a rounded result\n  fix: unless it was given, write 35*pi");
        // Factors count only if it is clear what they are.
        assert_eq!(say(&["m=b.volume*0.00785\ny=0.6*c*(0.2969*sqrt(x)-0.126*x-0.3516*x**2)\nd=p*1.0825/7.123"], 0, &[]), None);
        assert_eq!(say(&["x=20*0.7071"], 0, &[]).unwrap(), "line 1: 0.7071 looks like a rounded result\n  fix: unless it was given, write sin(45)");
        assert_eq!(say(&["x=20.1234-7.123**2"], 0, &[]).unwrap(), "line 1: 20.1234 and 7.123 look like rounded results\n  fix: unless they were given, calculate them in the script");
    }

    #[test]
    fn sizes_that_are_not_quite_round() {
        let say = |x| size(3, Vec3::new(10.0, x, 7.25), "18.33").map(|d| d.to_string());
        assert_eq!(say(39.9996).unwrap(), "line 3: the size in y is 39.9996, not quite 40\n  fix: calculate numbers such as 18.33 in the script instead of rounding them");
        assert!(say(120.00003).unwrap().contains("the size in y is 120.00003, not quite 120"));
        assert!(say(7.50057).unwrap().contains("the size in y is 7.50057, not quite 7.5"));
        for x in [40.0, 40.000001, 39.99, 33.3333, 0.0001, 7.251] { assert_eq!(say(x), None, "{x}"); }
        let who = |parts: &[&str]| suspect(&Whole::new(parts)).map(str::to_string);
        assert_eq!(who(&["a=2.5+0.75+1.05 # 3.33", "b=18.33+7.33"]).unwrap(), "18.33");
        assert_eq!(who(&["a=2.5+0.75+1.05+6.35+1.234567890"]), None);
    }

    #[test]
    fn steps_that_let_bodies_overlap() {
        let found = |parts: &[&str]| steps(&Whole::new(parts)).map_or(vec![], |s| s.tiny.iter().map(|t| (t.text.to_string(), t.line)).collect::<Vec<_>>());
        assert_eq!(found(&["a=b.at(z=-0.01)", "e = 0.001\nc=box(5,5,2+0.02).offset(1-0.015)"]), [("0.01".into(), 1), ("0.001".into(), 2), ("0.02".into(), 3), ("0.015".into(), 3)]);
        assert_eq!(found(&["a=b.offset(0.01).offset(-0.01)\nm=a.volume*0.01/0.02\nz=0.0\ny=0.05"]), []);
    }
}
