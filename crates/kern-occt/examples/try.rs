//! Runs a script file (or standard input) and prints what the runner reports.
//! `try script.kern [export-folder]`
use kern_script::{Options, Runner};
use std::io::Read;

fn main() {
    let mut src = String::new();
    match std::env::args().nth(1) { Some(f) => src = std::fs::read_to_string(f).expect("cannot read the script"), None => { std::io::stdin().read_to_string(&mut src).unwrap(); } }
    let mut r = Runner::new(kern_occt::Occt);
    let mut o = Options::default();
    if let Some(d) = std::env::args().nth(2) { o.export_dir = Some(d.into()); }
    if let Some(d) = &o.export_dir { for f in std::fs::read_dir(d).into_iter().flatten().flatten() { if f.path().extension().is_some_and(|e| e == "step") { o.inputs.insert(f.file_name().to_string_lossy().into_owned(), std::fs::read(f.path()).unwrap().into()); } } }
    let t = std::time::Instant::now();
    let report = r.run(&src, &o);
    print!("{report}");
    eprintln!("{:.1} ms", t.elapsed().as_secs_f64() * 1e3);
}
