//! `kern`: runs, checks and formats scripts, and serves them to LLMs.
mod host;
mod json;
mod serve;

use host::Host;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const GUIDE: &str = include_str!("../../../docs/LANGUAGE-LLM.md");

const USAGE: &str = "\
kern run FILE     runs a script; exported files go beside it
kern check FILE   finds mistakes without running
kern fmt FILE     writes the script in the canonical style
kern guide        prints the language guide to give to an LLM
kern serve        serves an LLM over standard input and output (MCP)

FILE may be - for standard input.
--out DIR         folder for exported files
--in DIR          folder with the files that scripts may read
--threads N       processor threads to use; all by default
--limit SECONDS   stops a script after this time; `serve` starts with 60
--time            prints how long the run took";

struct Args { command: String, files: Vec<String>, host: Host, time: bool }

fn args() -> Result<Args, String> {
    let mut a = Args { command: String::new(), files: vec![], host: Host::default(), time: false };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        let mut value = || it.next().ok_or(format!("{x} needs a value"));
        match x.as_str() {
            "-h" | "--help" | "help" => a.command = "help".into(),
            "--out" => a.host.out = Some(value()?.into()),
            "--in" => a.host.inputs = Some(value()?.into()),
            "--threads" => a.host.threads = value()?.parse().ok().filter(|n| (1..=1024).contains(n)).ok_or("--threads needs a number from 1 to 1024")?,
            "--limit" => a.host.limit = Some(value()?.parse().ok().filter(|s: &f64| *s > 0.0 && *s < 1e9).map(Duration::from_secs_f64).ok_or("--limit needs a number of seconds")?),
            "--time" => a.time = true,
            _ if x.starts_with("--") => return Err(format!("there is no option {x}")),
            _ if a.command.is_empty() => a.command = x,
            _ => a.files.push(x),
        }
    }
    Ok(a)
}

fn read(file: &str) -> Result<String, String> {
    let mut s = String::new();
    if file == "-" { std::io::stdin().read_to_string(&mut s) } else { std::fs::File::open(file).and_then(|mut f| f.read_to_string(&mut s)) }.map_err(|e| format!("cannot read {file}: {e}"))?;
    Ok(s)
}

/// Folder of a script, for its files.
fn beside(file: &str) -> PathBuf {
    match Path::new(file).parent() { Some(p) if file != "-" && !p.as_os_str().is_empty() => p.into(), _ => ".".into() }
}

fn main() -> ExitCode {
    let a = match args() { Ok(a) => a, Err(e) => { eprintln!("{e}\n\n{USAGE}"); return ExitCode::from(2); } };
    let done = match (a.command.as_str(), a.files.len()) {
        ("run", 1) => run(a),
        ("check", 1..) => check(&a.files),
        ("fmt", 1..) => format(&a.files),
        ("guide", 0) => { print!("{GUIDE}"); Ok(true) }
        ("serve", 0) => serve::serve(a.host).map(|()| true).map_err(|e| e.to_string()),
        ("worker", 0) => { host::work(a.host); Ok(true) }
        ("help", _) => { println!("{USAGE}"); Ok(true) }
        ("", _) => Err(USAGE.into()),
        ("run", _) => Err("run takes one file".into()),
        ("check" | "fmt", _) => Err(format!("{} needs a file", a.command)),
        (c @ ("guide" | "serve" | "worker"), _) => Err(format!("{c} takes no file")),
        (c, _) => Err(format!("there is no command {c}\n\n{USAGE}")),
    };
    match done { Ok(true) => ExitCode::SUCCESS, Ok(false) => ExitCode::FAILURE, Err(e) => { eprintln!("{e}"); ExitCode::from(2) } }
}

fn run(mut a: Args) -> Result<bool, String> {
    let src = read(&a.files[0])?;
    a.host.out.get_or_insert_with(|| beside(&a.files[0]));
    a.host.inputs.get_or_insert_with(|| beside(&a.files[0]));
    let mut r = a.host.runner();
    let t = Instant::now();
    let (text, ok) = a.host.run(&mut r, &kern_script::Talk::restore(vec![src], 0), &Default::default());
    let t = t.elapsed();
    print!("{text}");
    let _ = std::io::stdout().flush();
    if a.time { eprintln!("{:.1} ms", t.as_secs_f64() * 1e3); }
    Ok(ok)
}

fn check(files: &[String]) -> Result<bool, String> {
    let mut ok = true;
    for f in files {
        for e in kern_script::check(&read(f)?) {
            ok = false;
            if files.len() > 1 { print!("{f}: "); }
            println!("{e}");
        }
    }
    if ok && std::io::stdout().is_terminal() { println!("ok"); }
    Ok(ok)
}

fn format(files: &[String]) -> Result<bool, String> {
    let mut ok = true;
    for f in files {
        let old = read(f)?;
        match kern_script::format(&old) {
            Ok(new) if f == "-" => print!("{new}"),
            Ok(new) => if new != old { std::fs::write(f, new).map_err(|e| format!("cannot write {f}: {e}"))?; },
            Err(e) => { ok = false; for e in e { eprintln!("{f}: {e}"); } }
        }
    }
    Ok(ok)
}
