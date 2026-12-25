//! Parse, check, evaluate, model, export: one call, one report.
use crate::ast::Name;
use crate::check;
use crate::deep::{SOURCE_LEVELS, deep, no_thread};
use crate::diag::{Diag, num, point};
use crate::engine::{Cache, Engine, Stats};
use crate::eval::{Around, Eval, ExportJob, Limits, Piece};
use crate::exec::{Fail, Val};
use crate::kernel::{Cancel, Ctx, ErrorKind, Format, Kernel, Part};
use crate::rounded;
use crate::sig::Words;
use crate::talk::{Talk, Whole};
use crate::value::{NodeId, Value};
use crate::world::World;
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// Errors shown per run. More would cost tokens and are mostly consequences.
const MAX_ERRORS: usize = 10;

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub limits: Limits,
    pub cancel: Cancel,
    /// Folder for `export`. `None`: the files are only returned in the report.
    pub export_dir: Option<PathBuf>,
    /// Files that `load` can read, by name.
    pub inputs: BTreeMap<String, Arc<[u8]>>,
    /// Threads for modelling. `None`: the global pool of rayon, whatever pool the caller is in.
    pub pool: Option<Arc<rayon::ThreadPool>>,
}

pub struct ExportFile {
    pub name: String,
    pub bytes: Vec<u8>,
    /// Where it was written, if there is an export folder.
    pub path: Option<PathBuf>,
}

pub struct Report<B> {
    /// Lines the script printed, with their line numbers.
    pub output: Vec<(u32, String)>,
    /// Empty if the script ran completely. By line.
    pub errors: Vec<Diag>,
    pub warnings: Vec<Diag>,
    /// Variables that hold bodies at the end, by name.
    pub bodies: Vec<(String, Arc<Vec<B>>)>,
    /// Empty if there was any error.
    pub exports: Vec<ExportFile>,
    pub stats: Stats,
}

impl<B> Report<B> {
    fn empty() -> Self { Self { output: vec![], errors: vec![], warnings: vec![], bodies: vec![], exports: vec![], stats: Stats::default() } }
    pub fn ok(&self) -> bool { self.errors.is_empty() }
}

/// The text to give back to an LLM: output, then warnings and errors.
impl<B> fmt::Display for Report<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (_, s) in &self.output { writeln!(f, "{s}")?; }
        for e in &self.exports { writeln!(f, "exported {}", e.name)?; }
        for w in self.warnings.iter().take(MAX_ERRORS) { writeln!(f, "warning, {w}")?; }
        for e in self.errors.iter().take(MAX_ERRORS) { writeln!(f, "{e}")?; }
        if self.errors.len() > MAX_ERRORS { writeln!(f, "{} more errors", self.errors.len() - MAX_ERRORS)?; }
        if self.errors.is_empty() && self.output.is_empty() && self.exports.is_empty() { writeln!(f, "ok")?; }
        Ok(())
    }
}

/// `None` for an unknown file type.
pub fn format_of(file: &str) -> Option<Format> {
    match file.rsplit_once('.')?.1.to_ascii_lowercase().as_str() { "step" | "stp" => Some(Format::Step), "stl" => Some(Format::Stl), "3mf" => Some(Format::ThreeMf), "png" => Some(Format::Png), _ => None }
}

/// Runs scripts on one kernel and remembers results between runs. Scripts
/// are evaluated on a thread of their own, modelling runs in [`Options::pool`].
pub struct Runner<K: Kernel> {
    kernel: K,
    cache: Cache<K::Body>,
    written: Vec<Written>,
}

/// A file that an earlier run wrote, and what the variables it came from held when that run ended.
struct Written { file: String, from: Vec<(Name, Vec<u128>)> }

impl<K: Kernel> Runner<K> {
    /// With a cache of 1 GB.
    pub fn new(kernel: K) -> Self { Self::with_cache(kernel, 1 << 30) }
    /// The cache may exceed `max_bytes` during a run, by the results of that run.
    pub fn with_cache(kernel: K, max_bytes: usize) -> Self { Self { kernel, cache: Cache::new(max_bytes), written: vec![] } }
    pub fn kernel(&self) -> &K { &self.kernel }
    pub fn clear_cache(&mut self) { self.cache.clear(); }
    /// Entries and bytes held.
    pub fn cache_size(&self) -> (usize, usize) { (self.cache.len(), self.cache.bytes()) }

    pub fn run(&mut self, src: &str, opt: &Options) -> Report<K::Body> { self.run_whole(&Whole::new(&[src]), 0, opt, None) }

    /// Runs a script that can also use the words of a host.
    pub fn run_in(&mut self, world: &mut dyn World, src: &str, opt: &Options) -> Report<K::Body> { self.run_whole(&Whole::new(&[src]), 0, opt, Some(world)) }

    /// Runs a script that was sent in parts. Those that ran before are carried out again, mostly
    /// from the cache, but print and export nothing. Lines are counted from the start of the
    /// last part; lines of earlier parts are quoted instead.
    pub fn go_on(&mut self, talk: &Talk, opt: &Options) -> Report<K::Body> { self.run_whole(&Whole::new(&talk.parts()), talk.known(), opt, None) }

    fn run_whole(&mut self, whole: &Whole, known: usize, opt: &Options, world: Option<Around<'_>>) -> Report<K::Body> {
        let levels = SOURCE_LEVELS.max(opt.limits.depth as usize);
        let mut r = deep(levels, || self.run_here(whole, known, opt, world)).unwrap_or_else(|| Report { errors: vec![no_thread()], ..Report::empty() });
        for d in r.errors.iter_mut().chain(&mut r.warnings) { count_lines(d, whole); }
        let old = whole.before(whole.starts.len() - 1);
        for o in &mut r.output { o.0 = o.0.saturating_sub(old); }
        r
    }

    fn run_here(&mut self, whole: &Whole, known: usize, opt: &Options, world: Option<Around<'_>>) -> Report<K::Body> {
        let mut report = Report::empty();
        let src = &whole.src;
        if src.len() > opt.limits.source_bytes {
            report.errors.push(Diag::new(0, format!("the script is longer than {} bytes", opt.limits.source_bytes)).fix("use loops and functions"));
            return report;
        }
        let parsed = whole.parse();
        let alone = world.is_none();
        report.errors = check::check_parsed(world.as_ref().map_or(Words::core(), |w| w.words()), &parsed, |l| whole.part(l));
        if !report.errors.is_empty() { return report; }

        let cancel = opt.cancel.for_run(opt.limits.time.map(|t| Instant::now() + t));
        let engine = Engine::new(&self.kernel, &mut self.cache, cancel, opt.limits.body_bytes, opt.pool.as_deref());
        let mut ev = Eval::new(engine, world.map(|w| w as _), whole, known, &opt.limits, &opt.inputs);
        ev.script(&parsed.stmts);

        let held = held_bodies(ev.globals.iter());
        let stopped = ev.eng.cancel.is_cancelled();
        let mut targets: BTreeSet<NodeId> = held.iter().flat_map(|(_, v)| v.iter().copied()).collect();
        targets.extend(ev.exports.iter().flat_map(|e| e.parts.iter().map(|p| p.1)));
        let roots = targets.clone();
        // Also what nothing uses, so that its errors are not hidden.
        targets.extend((0..ev.eng.graph.nodes.len() as NodeId).filter(|n| ev.eng.graph.node(*n).uses == 0));
        let targets: Vec<NodeId> = targets.into_iter().collect();
        if !stopped { ev.eng.run(&targets, &roots); }

        report.errors = std::mem::take(&mut ev.errors);
        let last = src.lines().count() as u32;
        if ev.eng.out_of_memory() && !report.errors.iter().any(|e| e.msg.contains("memory")) {
            report.errors.push(Diag::new(last, "stopped: the bodies need too much memory").fix("use fewer or simpler bodies"));
        } else if ev.eng.cancel.is_cancelled() && !report.errors.iter().any(|e| e.msg.contains("cancelled") || e.msg.contains("time limit")) {
            report.errors.push(if ev.eng.cancel.timed_out() { Diag::new(0, "stopped: the time limit was reached").fix("simplify the model") } else { Diag::new(0, "cancelled") });
        }
        report.errors.extend(ev.eng.errors());
        report.errors.sort();
        report.errors.dedup();
        // The same line in a loop fails in the same way many times.
        report.errors.dedup_by(|b, a| a.line != 0 && a.line == b.line);
        report.warnings = ev.eng.warnings();
        report.warnings.append(&mut ev.hints);
        // Those of the parts that ran before were told then.
        let old = whole.before(known);
        report.warnings.retain(|d| d.line > old || d.caller.is_some_and(|l| l > old));
        let said: Vec<u32> = report.warnings.iter().flat_map(|w| w.caller.into_iter().chain([w.line])).collect();
        // The numbers of a host may well be measured ones.
        if alone { report.warnings.extend(rounded::numbers(whole, known, &said)); }
        // An odd size is only the effect of a rounded number. The warnings about causes have a hint.
        if report.warnings.iter().all(|w| w.fix.is_none()) { report.warnings.extend(odd_size(&ev, whole)); }
        report.warnings.sort();
        report.warnings.dedup_by(|b, a| a.line == b.line);

        for (line, pieces) in &ev.out {
            let text: Option<String> = pieces.iter().map(|p| match p { Piece::Text(s) => Some(s.clone()), Piece::Node(n) => result_text(&ev.eng, *n) }).collect();
            // Output that depends on a failed operation is left out; the error explains it.
            if let Some(t) = text { report.output.push((*line, t)); }
        }
        if report.errors.is_empty() {
            self::export(&mut report, &ev, opt);
            let now = |n: &Name| held.iter().find(|h| h.0 == *n).map(|h| h.1.iter().map(|n| ev.eng.graph.node(*n).sem()).collect::<Vec<_>>());
            for (f, e) in report.exports.iter().zip(&ev.exports).filter(|(f, _)| f.path.is_some()) {
                self.written.retain(|w| !w.file.eq_ignore_ascii_case(&f.name));
                self.written.push(Written { file: f.name.clone(), from: e.vars.iter().filter_map(|n| Some((n.clone(), now(n)?))).collect() });
            }
            // After a correction without a new export the file still holds the mistake, which is easy
            // to miss. A script that exports something else knows what it does.
            if ev.exports.is_empty() {
                for w in &self.written {
                    let old: Vec<String> = w.from.iter().filter(|(n, was)| now(n).is_some_and(|k| k != *was)).map(|(n, _)| format!("`{n}`")).collect();
                    if !old.is_empty() { report.warnings.push(Diag::new(0, format!("{} still holds the earlier {}", w.file, old.join(" and "))).fix("export again")); }
                }
            }
        }
        for (name, nodes) in held {
            let mut all = vec![];
            for n in &nodes { if let Some(Ok(Val::Body(b))) = ev.eng.get(*n).map(|d| &d.val) { all.push(b.clone()); } }
            if all.len() != nodes.len() { continue; }
            let one = if all.len() == 1 { all.swap_remove(0) } else { Arc::new(all.iter().flat_map(|b| b.iter().cloned()).collect()) };
            report.bodies.push((name.to_string(), one));
        }
        report.stats = ev.eng.finish();
        report
    }
}

/// A warning about a body that the script shows or exports, if a face or a size is not quite where a
/// round number would put it.
fn odd_size<K: Kernel>(ev: &Eval<'_, K>, whole: &Whole) -> Option<Diag> {
    let suspect = rounded::suspect(whole)?;
    let (steps, k) = (rounded::steps(whole), ev.eng.kernel());
    let exported = ev.exports.iter().flat_map(|e| e.parts.iter().map(|p| (e.line, p.1)));
    ev.sized.iter().copied().chain(exported).find_map(|(line, n)| {
        let Ok(Val::Body(b)) = &ev.eng.get(n)?.val else { return None };
        if let Some(d) = steps.as_ref().and_then(|s| b.iter().find_map(|b| rounded::step(&k.faces(b).ok()?, s))) { return Some(d); }
        let all = b.iter().map(|b| k.bounds(b)).collect::<Result<Vec<_>, _>>().ok()?;
        rounded::size(line, all.into_iter().reduce(|a, b| a.union(b))?.size(), suspect)
    })
}

/// Names a line as whoever sent the last part counts it, and quotes one of an earlier part.
fn count_lines(d: &mut Diag, w: &Whole) {
    let old = w.before(w.starts.len() - 1);
    if let Some(l) = d.caller.take() { d.msg += &if l > old { format!(" (called from line {})", l - old) } else { format!(" (called from the earlier line `{}`)", w.line(l)) }; }
    if d.line > old { d.line -= old; } else if d.line > 0 { d.msg = format!("the earlier line `{}`: {}", w.line(d.line), d.msg); d.line = 0; }
}

/// Variables that hold bodies or lists of bodies, by name.
fn held_bodies<'v>(globals: impl Iterator<Item = (&'v Name, &'v Value)>) -> Vec<(Name, Vec<NodeId>)> {
    fn collect(v: &Value, out: &mut Vec<NodeId>) {
        match v { Value::Body(b) => out.push(*b), Value::List(l) => l.items.iter().for_each(|v| collect(v, out)), _ => {} }
    }
    let mut all: Vec<(Name, Vec<NodeId>)> = globals.filter_map(|(n, v)| { let mut b = vec![]; collect(v, &mut b); (!b.is_empty()).then(|| (n.clone(), b)) }).collect();
    all.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    all
}

fn result_text<K: Kernel>(eng: &Engine<'_, K>, n: NodeId) -> Option<String> {
    Some(match eng.get(n)?.val.as_ref().ok()? {
        Val::Num(x) => num(*x),
        Val::Bool(b) => if *b { "True".into() } else { "False".into() },
        Val::Vec(v) => point(*v),
        Val::Bounds(b) => format!("[{},{}]", point(b.min), point(b.max)),
        Val::Text(s) => s.clone(),
        Val::Mass(m) => num(m.volume),
        Val::Body(_) | Val::Topo(_) => return None,
    })
}

fn export<K: Kernel>(report: &mut Report<K::Body>, ev: &Eval<'_, K>, opt: &Options) {
    let (eng, jobs) = (&ev.eng, &ev.exports);
    let one = |e: &ExportJob| {
        let fail = |m: String, fix: Option<String>| Diag { fix, ..Diag::new(e.line, format!("export: {m}")) };
        let bodies: Vec<Arc<Vec<K::Body>>> = e.parts.iter().filter_map(|(_, n)| match &eng.get(*n)?.val { Ok(Val::Body(b)) => Some(b.clone()), Ok(_) | Err(Fail::Op { .. } | Fail::Input | Fail::Cancelled) => None }).collect();
        if bodies.len() != e.parts.len() { return Err(fail("a body is missing".into(), None)); }
        let parts: Vec<Part<'_, K::Body>> = e.parts.iter().zip(&bodies).map(|((name, _), b)| Part { name, bodies: b }).collect();
        let Some(format) = format_of(&e.file) else { return Err(fail("unknown file type".into(), None)) };
        let cx = Ctx::new(0, eng.cancel.clone());
        let bytes = eng.kernel().write(&cx, format, &parts).map_err(|k| if k.kind == ErrorKind::Cancelled { Diag::new(0, "cancelled") } else { fail(k.message, k.hint) })?;
        Ok(ExportFile { name: e.file.clone(), bytes, path: None })
    };
    let made: Vec<Result<ExportFile, Diag>> = eng.in_pool(|| jobs.par_iter().map(one).collect());
    let mut files = vec![];
    for m in made { match m { Ok(f) => files.push(f), Err(d) => report.errors.push(d) } }
    if !report.errors.is_empty() { report.errors.dedup(); return; }
    if let Some(dir) = &opt.export_dir {
        for (f, e) in files.iter_mut().zip(&ev.exports) {
            // Written beside the target and renamed, so that no reader sees half a file and a
            // link with that name is replaced, not followed.
            let (tmp, to) = (dir.join(format!(".{}.{}.part", f.name, std::process::id())), dir.join(&f.name));
            let done = std::fs::remove_file(&tmp).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
                .and_then(|()| std::fs::File::create_new(&tmp)).and_then(|mut o| o.write_all(&f.bytes)).and_then(|()| std::fs::rename(&tmp, &to));
            match done {
                Ok(()) => f.path = Some(to),
                Err(x) => { let _ = std::fs::remove_file(&tmp); report.errors.push(Diag::new(e.line, format!("export: cannot write {}: {x}", f.name)).fix("this is a problem of the host, not of the script")); }
            }
        }
    }
    report.exports = files;
}
