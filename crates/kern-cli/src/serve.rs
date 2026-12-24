//! A server for LLMs that speaks the Model Context Protocol over standard input and output:
//! one JSON-RPC message per line.
use crate::host::{Host, Worker};
use crate::json::{Json, map};
use kern_script::Talk;
use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// Newest first. A client that asks for another one gets the newest.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// How long a script may take, unless the host says otherwise.
const LIMIT: Duration = Duration::from_secs(60);
/// Time for a stopped script to end by itself before its process is ended.
const GRACE: Duration = Duration::from_secs(3);

const INSTRUCTIONS: &str = "CAD by short scripts. Call `guide` once before writing the first script. Send the script with `run`; later ones can use its variables. To change it, send only the changed pieces with `edit`, which is cheaper and recomputes only what the change affects.";

enum Event { Line(String), End, /// From the worker with that number: an answer, or its end.
    Worker(u64, Option<(String, bool)>) }

enum Ask { Run(String), /// Old and new text.
    Edit(Vec<(String, String)>) }

/// A request that waits for its turn. What it means depends on how those before it end.
struct Job { id: Json, ask: Ask }

struct Running {
    id: Json,
    since: Instant,
    /// What the script goes on from, which its sender may not have meant.
    from: Option<String>,
}

struct Server {
    host: Host,
    events: Sender<Event>,
    /// What was sent last, with what it goes on from; `edit` changes it.
    talk: Talk,
    waiting: VecDeque<Job>,
    running: Option<Running>,
    /// Asked to stop, and since when.
    stopping: Option<Instant>,
    worker: Option<Worker>,
    number: u64,
}

pub fn serve(mut host: Host) -> io::Result<()> {
    host.limit.get_or_insert(LIMIT);
    let (tx, rx) = channel();
    let lines = tx.clone();
    std::thread::spawn(move || {
        for l in io::stdin().lock().lines() { let Ok(l) = l else { break }; if lines.send(Event::Line(l)).is_err() { return; } }
        let _ = lines.send(Event::End);
    });
    let mut s = Server { host, events: tx, talk: Talk::default(), waiting: VecDeque::new(), running: None, stopping: None, worker: None, number: 0 };
    // Warm up: the first script finds a worker that has started.
    s.worker()?;
    let mut ended = false;
    loop {
        // After the end of the input, what was asked for is still answered.
        if ended && s.running.is_none() && s.waiting.is_empty() { return Ok(()); }
        let e = match s.deadline() {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
        };
        match e {
            Ok(Event::Line(l)) => s.line(&l)?,
            Ok(Event::End) => ended = true,
            Ok(Event::Worker(n, done)) => if n == s.number { s.done(done)? },
            Err(RecvTimeoutError::Timeout) => s.late()?,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        s.next()?;
    }
}

fn say(m: &Json) -> io::Result<()> {
    let mut o = io::stdout().lock();
    writeln!(o, "{m}")?;
    o.flush()
}

fn result(id: Json, r: Json) -> io::Result<()> { say(&map([("jsonrpc", "2.0".into()), ("id", id), ("result", r)])) }
fn refuse(id: Json, code: f64, why: &str) -> io::Result<()> { say(&map([("jsonrpc", "2.0".into()), ("id", id), ("error", map([("code", code.into()), ("message", why.into())]))])) }
fn answer(id: Json, text: &str, ok: bool) -> io::Result<()> { answer_with(id, text, vec![], ok) }
fn answer_with(id: Json, text: &str, pictures: Vec<Json>, ok: bool) -> io::Result<()> {
    let content: Vec<Json> = std::iter::once(map([("type", "text".into()), ("text", text.trim_end().into())])).chain(pictures).collect();
    result(id, map([("content", content.into()), ("isError", (!ok).into())]))
}

fn base64(d: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for k in 0..4 { s.push(if k <= c.len() { SIGNS[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' }); }
    }
    s
}

fn text(what: &str) -> Json { map([("type", "string".into()), ("description", what.into())]) }
fn object<const N: usize>(p: [(&str, Json); N]) -> Json {
    let names = p.iter().map(|p| p.0.into()).collect::<Vec<Json>>();
    map([("type", "object".into()), ("properties", map(p)), ("required", names.into())])
}
fn tool(name: &str, what: &str, input: Json) -> Json { map([("name", name.into()), ("description", what.into()), ("inputSchema", input)]) }

fn tools() -> Json {
    let piece = object([("old", text("text that occurs exactly once in the script")), ("new", text("what replaces it"))]);
    vec![
        tool("guide", "How to write the scripts. Read it once before the first script.", object([])),
        tool("run", "Runs a CAD script and returns what it prints, or its errors with their lines and how to fix them. It can use the variables of earlier scripts.", object([("script", text("the script"))])),
        tool("edit", "Changes the script that was sent last, or the latest that has the text, and runs it again.", object([("edits", map([("type", "array".into()), ("items", piece)]))])),
    ].into()
}

/// The old and new text of each change, or what is wrong with one of them.
fn edits(e: Option<&Json>) -> Result<Vec<(String, String)>, String> {
    let Some(e) = e.and_then(Json::list).filter(|e| !e.is_empty()) else { return Err("edits must be a list of {old,new}".into()) };
    e.iter().enumerate().map(|(i, e)| match (e.get("old").and_then(Json::str), e.get("new").and_then(Json::str)) {
        (Some(old), Some(new)) => Ok((old.into(), new.into())),
        _ => Err(format!("edit {} needs old and new", i + 1)),
    }).collect()
}

impl Server {
    fn worker(&mut self) -> io::Result<&mut Worker> {
        if self.worker.is_none() {
            self.number += 1;
            let n = self.number;
            self.worker = Some(Worker::start(&self.host, self.events.clone(), move |r| Event::Worker(n, r))?);
        }
        self.worker.as_mut().ok_or(io::ErrorKind::BrokenPipe.into())
    }

    fn line(&mut self, l: &str) -> io::Result<()> {
        if l.trim().is_empty() { return Ok(()); }
        match Json::parse(l) {
            None => refuse(Json::Null, -32700.0, "this is not JSON"),
            Some(Json::List(l)) => l.iter().try_for_each(|m| self.message(m)),
            Some(m) => self.message(&m),
        }
    }

    fn message(&mut self, m: &Json) -> io::Result<()> {
        let id = m.get("id").filter(|i| **i != Json::Null).cloned();
        let Some(method) = m.get("method").and_then(Json::str) else {
            // An answer to a request; this server makes none.
            return if m.get("result").is_some() || m.get("error").is_some() { Ok(()) } else { refuse(id.unwrap_or(Json::Null), -32600.0, "this is not a request") };
        };
        let of = |k: &str| m.get("params").and_then(|p| p.get(k));
        let Some(id) = id else {
            if method == "notifications/cancelled" && let Some(i) = of("requestId") { self.cancel(i); }
            return Ok(());
        };
        match method {
            "initialize" => {
                let asked = of("protocolVersion").and_then(Json::str).unwrap_or_default();
                let version = VERSIONS.into_iter().find(|v| *v == asked).unwrap_or(VERSIONS[0]);
                result(id, map([
                    ("protocolVersion", version.into()),
                    ("capabilities", map([("tools", map([]))])),
                    ("serverInfo", map([("name", "kern".into()), ("version", env!("CARGO_PKG_VERSION").into())])),
                    ("instructions", format!("{INSTRUCTIONS} `export` takes a plain file name; the files go to {}", self.host.place().display()).into()),
                ]))
            }
            "ping" => result(id, map([])),
            "tools/list" => result(id, map([("tools", tools())])),
            "tools/call" => {
                let of = |k: &str| of("arguments").and_then(|a| a.get(k));
                match m.get("params").and_then(|p| p.get("name")).and_then(Json::str) {
                    Some("guide") => answer(id, crate::GUIDE, true),
                    Some("run") => match of("script").and_then(Json::str) {
                        Some(s) => { self.waiting.push_back(Job { id, ask: Ask::Run(s.into()) }); Ok(()) }
                        None => answer(id, "run needs the script", false),
                    },
                    Some("edit") => match edits(of("edits")) {
                        Ok(e) => { self.waiting.push_back(Job { id, ask: Ask::Edit(e) }); Ok(()) }
                        Err(e) => answer(id, &e, false),
                    },
                    n => refuse(id, -32602.0, &format!("there is no tool {}", n.unwrap_or("without a name"))),
                }
            }
            _ => refuse(id, -32601.0, &format!("there is no method {method}")),
        }
    }

    /// Hands the next script to the worker, if it is free.
    fn next(&mut self) -> io::Result<()> {
        while self.running.is_none() && let Some(Job { id, ask }) = self.waiting.pop_front() {
            let from = match ask {
                Ask::Run(s) => self.talk.send(&s),
                Ask::Edit(e) => self.talk.edit(&e.iter().map(|e| (e.0.as_str(), e.1.as_str())).collect::<Vec<_>>()).map(|()| None),
            };
            let from = match from { Ok(f) => f, Err(why) => { answer(id, &why, false)?; continue; } };
            let talk = self.talk.clone();
            // One that died while idle is replaced.
            if self.worker()?.run(&talk).is_err() { self.worker = None; self.worker()?.run(&talk)?; }
            self.running = Some(Running { id, since: Instant::now(), from });
        }
        Ok(())
    }

    fn done(&mut self, r: Option<(String, bool)>) -> io::Result<()> {
        if r.is_none() { self.worker = None; }
        let stopped = self.stopping.take().is_some();
        let Some(Running { id, from, .. }) = self.running.take() else { return Ok(()) };
        // Nobody waits for the answer to a request that was cancelled.
        if stopped { return Ok(()); }
        match r {
            Some((text, ok)) => { self.talk.ran(ok); answer_with(id, &from.map_or(text.clone(), |f| format!("({f})\n{text}")), self.pictures(&text), ok) }
            None => answer(id, "the kernel crashed in this script\n  fix: leave out the last change, or build that part in another way", false),
        }
    }

    /// The pictures that a script exported, for a client that cannot open files.
    fn pictures(&self, text: &str) -> Vec<Json> {
        let names = text.lines().filter_map(|l| l.strip_prefix("exported ")).filter(|n| n.to_ascii_lowercase().ends_with(".png") && !n.contains(['/', '\\', ':']));
        names.filter_map(|n| std::fs::read(self.host.place().join(n)).ok()).map(|d| map([("type", "image".into()), ("data", base64(&d).as_str().into()), ("mimeType", "image/png".into())])).collect()
    }

    fn cancel(&mut self, id: &Json) {
        self.waiting.retain(|j| j.id != *id);
        if self.running.as_ref().is_some_and(|r| r.id == *id) && self.stopping.is_none() {
            self.stopping = Some(Instant::now());
            if let Some(w) = &mut self.worker { w.cancel(); }
        }
    }

    /// When the running script must have ended.
    fn deadline(&self) -> Option<Instant> {
        let end = self.running.as_ref()?.since + self.host.limit.unwrap_or(LIMIT) + GRACE;
        Some(self.stopping.map_or(end, |s| end.min(s + GRACE)))
    }

    /// An operation does not stop: its process is ended.
    fn late(&mut self) -> io::Result<()> {
        self.worker = None;
        let stopped = self.stopping.take().is_some();
        if let Some(r) = self.running.take() && !stopped { answer(r.id, "stopped: the time limit was reached\n  fix: simplify the model", false)?; }
        self.worker()?;
        Ok(())
    }
}
