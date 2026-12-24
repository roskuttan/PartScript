//! Runs the examples in the documentation; also used by the tests of the real kernel.
use kern_script::{Kernel, Options, Report, format};

pub fn read(name: &str) -> String { std::fs::read_to_string(format!("{}/../../docs/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }

/// `(language, text)` of the fenced blocks.
pub fn blocks(doc: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let mut open = false;
    for l in doc.lines() {
        if let Some(lang) = l.strip_prefix("```") {
            open = !open;
            if open { out.push((lang.into(), String::new())); }
        } else if open {
            let b = &mut out.last_mut().unwrap().1;
            b.push_str(l);
            b.push('\n');
        }
    }
    assert!(!open);
    out
}

/// The document with the text of some blocks, given by their number, replaced.
fn replaced(doc: &str, new: &std::collections::BTreeMap<usize, String>) -> String {
    let (mut out, mut n, mut open) = (String::new(), 0, false);
    for l in doc.lines() {
        let fence = l.starts_with("```");
        if fence && open { n += 1; }
        if fence || !open || !new.contains_key(&n) { out += l; out.push('\n'); }
        if fence && !open && let Some(t) = new.get(&n) { out += t; }
        if fence { open = !open; }
    }
    out
}

/// Every example must run, or fail if it is marked so, and be in the canonical style. With
/// `compare`, the output shown below it must be the real one. `motor` is the file it loads.
/// `KERN_BLESS=1` writes the real output into the document instead of complaining.
#[allow(dead_code)]
pub fn examples<K: Kernel>(name: &str, motor: &[u8], compare: bool, run: impl Fn(&str, &Options) -> Report<K::Body>) {
    let mut opt = Options::default();
    opt.inputs.insert("motor.step".into(), motor.into());
    opt.inputs.insert("holes.csv".into(), (*b"x,y,d\n-20,0,4.5\n20,0,4.5\n0,12.5,6\n").into());
    let all = blocks(&read(name));
    assert!(all.len() > 1);
    let mut wrong = vec![];
    let mut real = std::collections::BTreeMap::new();
    let bless = std::env::var_os("KERN_BLESS").is_some();
    for (i, (lang, src)) in all.iter().enumerate() {
        if !lang.starts_with("kern") { continue; }
        let r = run(src, &opt);
        if r.ok() == (lang == "kern-error") || !r.warnings.is_empty() { wrong.push(format!("{src}\n{r}")); continue; }
        if lang == "kern" && format(src).as_deref() != Ok(src) { wrong.push(format!("not in canonical style:\n{}", format(src).unwrap())); }
        if let Some((_, want)) = all.get(i + 1).filter(|b| b.0 == "text" && compare) {
            let got: String = if r.ok() { r.output.iter().map(|o| format!("{}\n", o.1)).collect() } else { r.to_string() };
            if got != *want { if bless { real.insert(i + 1, got); } else { wrong.push(format!("{src}\ngot\n{got}\nwant\n{want}")); } }
        }
    }
    if !real.is_empty() { std::fs::write(format!("{}/../../docs/{name}", env!("CARGO_MANIFEST_DIR")), replaced(&read(name), &real)).unwrap(); }
    assert!(wrong.is_empty(), "{}", wrong.join("\n------\n"));
}
