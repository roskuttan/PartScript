//! What a script gets from outside: folders, threads and time. And the process that runs
//! scripts for the server, so that a crash or an endless operation costs one answer, not the
//! server.
use kern_occt::Occt;
use kern_script::{Cancel, Limits, Options, Runner, Talk};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Deep recursion in the kernel needs more than the usual 2 MB. Only what is touched costs memory.
const STACK: usize = 64 << 20;

#[derive(Clone, Default)]
pub struct Host { pub out: Option<PathBuf>, pub inputs: Option<PathBuf>, pub threads: usize, pub limit: Option<Duration> }

impl Host {
    fn folder(p: &Option<PathBuf>) -> &Path { p.as_deref().unwrap_or(Path::new(".")) }

    /// The full path of the folder for exported files.
    pub fn place(&self) -> PathBuf { let p = Self::folder(&self.out); std::path::absolute(p).unwrap_or(p.into()) }

    /// The one runner of this process. Its threads are the only ones that work: the language and the kernel share the number.
    pub fn runner(&self) -> Runner<Occt> {
        rayon::ThreadPoolBuilder::new().num_threads(self.threads).stack_size(STACK).build_global().expect("the system gives no threads");
        kern_occt::set_threads(self.threads);
        Runner::new(Occt)
    }

    /// What the script reports, and whether it ran without errors.
    pub fn run(&self, runner: &mut Runner<Occt>, talk: &Talk, cancel: &Cancel) -> (String, bool) {
        let inputs = self.inputs(&talk.parts().concat());
        let opt = Options { limits: Limits { time: self.limit, ..Limits::default() }, cancel: cancel.clone(), export_dir: Some(Self::folder(&self.out).into()), inputs, ..Options::default() };
        let r = runner.go_on(talk, &opt);
        (r.to_string(), r.ok())
    }

    /// The files that the script names.
    fn inputs(&self, src: &str) -> BTreeMap<String, Arc<[u8]>> {
        if !src.contains("load") && !src.contains("table") { return BTreeMap::new(); }
        let files = std::fs::read_dir(Self::folder(&self.inputs)).into_iter().flatten().flatten();
        files.filter_map(|f| {
            let name = f.file_name().into_string().ok()?;
            let end = name.rsplit_once('.')?.1.to_ascii_lowercase();
            if !matches!(end.as_str(), "step" | "stp" | "csv" | "tsv" | "txt") || !src.contains(&name) { return None; }
            Some((name, std::fs::read(f.path()).ok()?.into()))
        }).collect()
    }

    fn args(&self) -> Vec<std::ffi::OsString> {
        let mut a: Vec<std::ffi::OsString> = vec!["worker".into()];
        if self.threads > 0 { a.push("--threads".into()); a.push(self.threads.to_string().into()); }
        if let Some(p) = &self.out { a.push("--out".into()); a.push(p.into()); }
        if let Some(p) = &self.inputs { a.push("--in".into()); a.push(p.into()); }
        if let Some(l) = self.limit { a.push("--limit".into()); a.push(l.as_secs_f64().to_string().into()); }
        a
    }
}

/// Starts a message between the server and its worker. Anything else on that line, such as a
/// line that a library prints, is skipped.
const MARK: &[u8; 8] = b"\x02kern\x00\x01\n";

fn send(to: &mut impl Write, kind: u8, text: &str) -> io::Result<()> {
    let mut m = MARK.to_vec();
    m.push(kind);
    m.extend((text.len() as u64).to_le_bytes());
    m.extend(text.as_bytes());
    to.write_all(&m)?;
    to.flush()
}

fn receive(from: &mut impl Read) -> io::Result<(u8, String)> {
    let mut seen = [0u8; 8];
    let mut one = [0u8];
    while seen != *MARK { from.read_exact(&mut one)?; seen.rotate_left(1); seen[7] = one[0]; }
    let mut head = [0u8; 9];
    from.read_exact(&mut head)?;
    let n = u64::from_le_bytes(head[1..].try_into().expect("eight bytes"));
    let mut b = vec![];
    from.take(n).read_to_end(&mut b)?;
    if b.len() as u64 != n { return Err(io::ErrorKind::UnexpectedEof.into()); }
    Ok((head[0], String::from_utf8(b).map_err(|_| io::ErrorKind::InvalidData)?))
}

/// A script as one text: how many of its parts ran before and how long each is, then the parts.
fn pack(t: &Talk) -> String {
    let n: Vec<String> = t.parts().iter().map(|p| p.len().to_string()).collect();
    format!("{} {}\n{}", t.known(), n.join(" "), t.parts().concat())
}

fn unpack(s: &str) -> Option<Talk> {
    let (head, mut rest) = s.split_once('\n')?;
    let mut n = head.split_whitespace().map(|n| n.parse::<usize>().ok());
    let known = n.next()??;
    let mut parts = vec![];
    for n in n { let (p, r) = rest.split_at_checked(n?)?; parts.push(p.into()); rest = r; }
    Some(Talk::restore(parts, known))
}

/// The worker's side: runs the scripts that come in, one after another, until the input ends.
pub fn work(host: Host) {
    let mut session = host.runner();
    let current: Arc<Mutex<Cancel>> = Arc::default();
    let (tx, rx) = std::sync::mpsc::channel::<(String, Cancel)>();
    let last = current.clone();
    std::thread::spawn(move || {
        let mut i = io::BufReader::new(io::stdin().lock());
        while let Ok((kind, text)) = receive(&mut i) {
            let mut c = last.lock().unwrap_or_else(|e| e.into_inner());
            if kind == b'c' { c.cancel(); continue; }
            *c = Cancel::new();
            if tx.send((text, c.clone())).is_err() { break; }
        }
        // The server is gone.
        std::process::exit(0);
    });
    for (packed, cancel) in rx {
        let Some(talk) = unpack(&packed) else { return };
        let (text, ok) = host.run(&mut session, &talk, &cancel);
        if send(&mut io::stdout().lock(), if ok { b'y' } else { b'n' }, &text).is_err() { return; }
    }
}

/// The server's side of a worker.
pub struct Worker { child: Child, to: ChildStdin }

impl Worker {
    /// `done` gets every answer as `wrap(Some((text, ok)))`, and `wrap(None)` when the worker ends.
    pub fn start<T: Send + 'static>(host: &Host, done: Sender<T>, wrap: impl Fn(Option<(String, bool)>) -> T + Send + 'static) -> io::Result<Self> {
        let mut child = Command::new(std::env::current_exe()?).args(host.args()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?;
        let (to, from) = (child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?, child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?);
        std::thread::spawn(move || {
            let mut from = io::BufReader::new(from);
            while let Ok((kind, text)) = receive(&mut from) { if done.send(wrap(Some((text, kind == b'y')))).is_err() { return; } }
            let _ = done.send(wrap(None));
        });
        Ok(Self { child, to })
    }
    pub fn run(&mut self, talk: &Talk) -> io::Result<()> { send(&mut self.to, b'r', &pack(talk)) }
    pub fn cancel(&mut self) { let _ = send(&mut self.to, b'c', ""); }
}

impl Drop for Worker {
    fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); }
}
