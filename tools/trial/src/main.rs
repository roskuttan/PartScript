//! Lets a model that has never seen the language make parts with nothing but the `kern` server,
//! and checks the exported files against volumes and sizes that were worked out by hand.
//!
//! A file with tasks has parts like this. Below the line stands plain arithmetic in the same
//! language: volume `v`, size `s` in any order, number of solids `n` (1 if missing).
//! Something in the wrong place can keep all three, so attempts at the same part are also
//! compared with each other in area and centre of mass.
//!
//! ```text
//! # washer
//! A flat washer: outer diameter 24, hole 13, 2.5 thick.
//! ---
//! v=pi/4*(24**2-13**2)*2.5
//! s=[24,24,2.5]
//! ```
#[allow(dead_code)]
#[path = "../../../crates/kern-cli/src/json.rs"]
mod json;

use json::{Json, map};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const USAGE: &str = "\
trial KERN TASKS OUT [--model NAME] [--jobs N] [--times N] [--only part,part]

KERN is the `kern` program, TASKS a file with parts, OUT a new folder for what happens.";
const SYSTEM: &str = "You make CAD parts with the kern tools. Answer in one short sentence.";

struct Task { name: String, text: String, truth: String }

/// One script the model sent, and what it got back.
struct Run { script: String, answer: String, ok: bool }

struct Outcome { runs: Vec<Run>, verdict: Result<(), String>, /// Area, and the centre of mass from the middle of the box.
    shape: String, tokens: f64, seconds: f64 }

fn tasks(s: &str) -> Result<Vec<Task>, String> {
    s.split("\n# ").map(|t| t.trim_start_matches("# ").trim()).filter(|t| !t.is_empty()).map(|t| {
        let (name, rest) = t.split_once('\n').ok_or(format!("{t}: a name without a part"))?;
        let (text, truth) = rest.split_once("\n---\n").ok_or(format!("{name}: no line with ---"))?;
        Ok(Task { name: name.trim().into(), text: text.trim().into(), truth: truth.trim().into() })
    }).collect()
}

fn main() -> ExitCode {
    match trial() { Ok(true) => ExitCode::SUCCESS, Ok(false) => ExitCode::FAILURE, Err(e) => { eprintln!("{e}"); ExitCode::from(2) } }
}

fn trial() -> Result<bool, String> {
    let (mut files, mut model, mut jobs, mut times, mut only) = (vec![], "haiku".to_string(), 6usize, 1usize, None::<String>);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--model" => model = value()?,
            "--jobs" => jobs = value()?.parse().map_err(|_| "--jobs needs a number")?,
            "--times" => times = value()?.parse().map_err(|_| "--times needs a number")?,
            "--only" => only = Some(value()?),
            _ => files.push(PathBuf::from(a)),
        }
    }
    let [kern, list, out] = &files[..] else { return Err(USAGE.into()) };
    let kern = kern.canonicalize().map_err(|e| format!("{}: {e}", kern.display()))?;
    let mut all = tasks(&std::fs::read_to_string(list).map_err(|e| format!("{}: {e}", list.display()))?)?;
    if let Some(o) = only { all.retain(|t| o.split(',').any(|n| n == t.name)); }
    std::fs::create_dir(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let out = out.canonicalize().map_err(|e| e.to_string())?;
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, String, Result<Outcome, String>)> = std::thread::scope(|s| {
        let work = || {
            let mut v = vec![];
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= all.len() * times { return v; }
                let t = &all[i % all.len()];
                let name = if times > 1 { format!("{}-{}", t.name, i / all.len() + 1) } else { t.name.clone() };
                let r = attempt(&kern, t, &out.join(&name), &model);
                v.push((i % all.len(), name, r));
            }
        };
        let threads: Vec<_> = (0..jobs.clamp(1, 32)).map(|_| s.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    });
    done.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    report(&done)
}

fn report(done: &[(usize, String, Result<Outcome, String>)]) -> Result<bool, String> {
    let (mut right, mut first, mut runs, mut tokens, mut seconds) = (0, 0, 0, 0.0, 0.0);
    // Attempts that never got to a part say nothing about the language, so they are not counted.
    let mut lost: Vec<(&str, usize)> = vec![];
    for (_, name, r) in done {
        match r {
            Err(e) => match lost.iter_mut().find(|l| l.0 == e.trim()) { Some(l) => l.1 += 1, None => lost.push((e.trim(), 1)) },
            Ok(o) => {
                let clean = o.runs.first().is_some_and(|r| r.ok);
                let good = o.verdict.is_ok();
                println!("{name:<12} {:<6} scripts {} tokens {:>5} seconds {:>5.1} {}", if good { "right" } else { "WRONG" }, o.runs.len(), o.tokens, o.seconds, o.verdict.as_ref().err().map_or("", |e| e));
                for r in o.runs.iter().filter(|r| !r.ok) { println!("    {}", r.answer.lines().find(|l| l.starts_with("line ") || l.starts_with("edit ")).or(r.answer.lines().last()).unwrap_or("")); }
                right += good as usize;
                first += (clean && good && o.runs.len() == 1) as usize;
                runs += o.runs.len();
                tokens += o.tokens;
                seconds += o.seconds;
            }
        }
    }
    let same = done.iter().filter_map(|d| Some((d.0, d.1.as_str(), d.2.as_ref().ok().filter(|o| o.verdict.is_ok())?.shape.as_str()))).collect::<Vec<_>>();
    for w in same.windows(2).filter(|w| w[0].0 == w[1].0 && w[0].2 != w[1].2) { println!("{} and {} differ in area or centre of mass: {} / {}", w[0].1, w[1].1, w[0].2, w[1].2); }
    for (why, n) in &lost { println!("{n} of {} attempts did not take place: {why}", done.len()); }
    let n = done.len() - lost.iter().map(|l| l.1).sum::<usize>();
    if n == 0 { return Err("nothing was measured".into()); }
    println!("\n{right} of {n} right, {first} with a single script; {:.1} scripts, {:.0} tokens and {:.1} seconds each", runs as f64 / n as f64, tokens / n as f64, seconds / n as f64);
    Ok(right == done.len())
}

fn attempt(kern: &Path, t: &Task, dir: &Path, model: &str) -> Result<Outcome, String> {
    let io = |e: std::io::Error| e.to_string();
    std::fs::create_dir(dir).map_err(io)?;
    let place = dir.to_string_lossy().into_owned();
    let server = map([("mcpServers", map([("kern", map([("command", kern.to_string_lossy().into_owned().into()), ("args", ["serve", "--threads", "4", "--out", &place].map(Json::from).to_vec().into())]))]))]);
    let done = Command::new("claude").current_dir(dir).stdin(Stdio::null())
        .args(["-p", &format!("{}\n\nSizes are in mm. Export it as part.step.", t.text), "--model", model, "--tools", "", "--setting-sources", "", "--strict-mcp-config", "--mcp-config", &server.to_string()])
        .args(["--allowedTools", "mcp__kern__guide,mcp__kern__run,mcp__kern__edit", "--no-session-persistence", "--system-prompt", SYSTEM, "--output-format", "stream-json", "--verbose"])
        .output().map_err(|e| format!("claude: {e}"))?;
    let log = String::from_utf8_lossy(&done.stdout);
    std::fs::write(dir.join("log.jsonl"), log.as_bytes()).map_err(io)?;
    let (runs, tokens, seconds) = follow(&log).map_err(|e| format!("{e} {}", String::from_utf8_lossy(&done.stderr).trim()))?;
    for (i, r) in runs.iter().enumerate() { std::fs::write(dir.join(format!("{}.kern", i + 1)), format!("{}\n", r.script.trim_end())).map_err(io)?; }
    let (verdict, shape) = judge(kern, t, dir)?;
    Ok(Outcome { runs, verdict, shape, tokens, seconds })
}

/// The scripts in a log of the `claude` command, tokens written and seconds taken.
/// An error if the model did not come to its end, for example because a usage limit was reached.
fn follow(log: &str) -> Result<(Vec<Run>, f64, f64), String> {
    let (mut runs, mut open, mut script): (Vec<Run>, Vec<(String, String)>, String) = (vec![], vec![], String::new());
    let num = |j: Option<&Json>| if let Some(Json::Num(x)) = j { *x } else { 0.0 };
    for m in log.lines().filter_map(Json::parse) {
        let of = |j: &Json, k: &str| j.get(k).and_then(Json::str).unwrap_or_default().to_string();
        for c in m.get("message").and_then(|m| m.get("content")).and_then(Json::list).unwrap_or_default() {
            let input = c.get("input");
            match (of(c, "type").as_str(), of(c, "name").trim_start_matches("mcp__kern__")) {
                ("tool_use", "run") => { script = input.map(|i| of(i, "script")).unwrap_or_default(); open.push((of(c, "id"), script.clone())); }
                ("tool_use", "edit") => {
                    // Like the server: all pieces or none.
                    let mut s = script.clone();
                    let good = input.and_then(|i| i.get("edits")).and_then(Json::list).unwrap_or_default().iter().all(|e| { let (old, new) = (of(e, "old"), of(e, "new")); let one = !old.is_empty() && s.matches(&old).count() == 1; if one { s = s.replacen(&old, &new, 1); } one });
                    if good { script = s; }
                    open.push((of(c, "id"), script.clone()));
                }
                ("tool_result", _) => {
                    let id = of(c, "tool_use_id");
                    let Some(i) = open.iter().position(|o| o.0 == id) else { continue };
                    let text = match c.get("content") { Some(Json::Str(s)) => s.clone(), Some(Json::List(l)) => l.iter().map(|x| of(x, "text")).collect::<Vec<_>>().join("\n"), _ => String::new() };
                    runs.push(Run { script: open.remove(i).1, answer: text, ok: c.get("is_error") != Some(&Json::Bool(true)) });
                }
                _ => {}
            }
        }
        if of(&m, "type") == "result" {
            if m.get("is_error") == Some(&Json::Bool(true)) { return Err(of(&m, "result").lines().next().unwrap_or("the model stopped with an error").to_string()); }
            return Ok((runs, num(m.get("usage").and_then(|u| u.get("output_tokens"))), num(m.get("duration_ms")) / 1e3));
        }
    }
    Err("the model did not finish".into())
}

/// Measures the exported file and compares it with the truth.
fn judge(kern: &Path, t: &Task, dir: &Path) -> Result<(Result<(), String>, String), String> {
    if !dir.join("part.step").exists() { return Ok((Err("nothing was exported".into()), String::new())); }
    let mut s = format!("n=1\n{}\n", t.truth);
    let _ = write!(s, "p=load(\"part.step\")\nprint((p.volume-v)/v)\nprint(max([abs(a-b) for a,b in zip(sorted(p.size),sorted(s))]))\nprint(p.valid and p.solids==n)\nprint(p.volume,v,p.size,s,p.solids)\nm=[(a+b)/2 for a,b in zip(p.box[0],p.box[1])]\nprint(round(p.area,2),sorted([round(abs(a-b),3) for a,b in zip(p.center,m)]))\n");
    let mut k = Command::new(kern).args(["run", "-", "--in"]).arg(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    k.stdin.take().ok_or("no input")?.write_all(s.as_bytes()).map_err(|e| e.to_string())?;
    let k = k.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&k.stdout).into_owned();
    let l: Vec<&str> = text.lines().collect();
    let [volume, size, sound, all, shape] = l[..] else { return Err(format!("cannot measure: {text}")) };
    let small = |x: &str, e: f64| x.parse::<f64>().is_ok_and(|x| x.abs() < e);
    let verdict = if small(volume, 1e-6) && small(size, 1e-3) && sound == "True" { Ok(()) } else { Err(format!("volume, right, size, right, solids: {all}")) };
    Ok((verdict, shape.into()))
}
