//! The server as an LLM's client sees it: lines in, lines out.
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Client { child: Child, to: Option<ChildStdin>, from: BufReader<ChildStdout> }

impl Client {
    fn new(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kern")).arg("serve").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (to, from) = (child.stdin.take(), BufReader::new(child.stdout.take().unwrap()));
        Self { child, to, from }
    }
    fn send(&mut self, m: &str) { writeln!(self.to.as_mut().unwrap(), "{m}").unwrap(); }
    fn line(&mut self) -> String { let mut s = String::new(); self.from.read_line(&mut s).unwrap(); s.trim_end().into() }
    fn ask(&mut self, m: &str) -> String { self.send(m); self.line() }
    /// Text of a tool's answer, still in JSON quoting, and whether it is an error.
    fn call(&mut self, id: u32, tool: &str, arguments: &str) -> (String, bool) {
        let a = self.ask(&format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{tool}","arguments":{arguments}}}}}"#));
        assert!(a.starts_with(&format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{"content":[{{"type":"text","text":""#)), "{a}");
        let text = a.split_once(r#""text":""#).unwrap().1.rsplit_once(r#""}],"isError":"#).unwrap();
        (text.0.into(), text.1.starts_with("true"))
    }
}

impl Drop for Client { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

fn folder(name: &str) -> String {
    let d = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&d).unwrap();
    d.to_str().unwrap().into()
}

#[test]
fn a_picture_comes_with_the_answer() {
    let mut c = Client::new(&["--out", &folder("picture")]);
    let a = c.ask(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"run","arguments":{"script":"b=box(9,9,9)\nexport(b,\"b.png\")"}}}"#);
    // The first bytes of every PNG file.
    assert!(a.contains(r#"{"type":"text","text":"exported b.png"},{"type":"image","data":"iVBORw0KGgo"#) && a.ends_with(r#""mimeType":"image/png"}],"isError":false}}"#), "{}", &a[..a.len().min(300)]);
}

#[test]
fn a_whole_conversation() {
    let out = folder("talk");
    let mut c = Client::new(&["--out", &out]);
    let hello = c.ask(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#);
    assert!(hello.contains(r#""protocolVersion":"2025-06-18""#) && hello.contains(r#""tools":{}"#), "{hello}");
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    let tools = c.ask(r#"{"jsonrpc":"2.0","id":"a","method":"tools/list"}"#);
    for t in ["guide", "run", "edit"] { assert!(tools.contains(&format!(r#"{{"name":"{t}""#)), "{tools}"); }
    assert!(c.call(1, "guide", "{}").0.contains("CAD in short scripts"));
    assert_eq!(c.call(2, "run", r#"{"script":"b=box(10,10,10)\nb.hole(4)\nb.volume"}"#), ("b.volume = 874.336".into(), false));
    assert_eq!(c.call(3, "edit", r#"{"edits":[{"old":"hole(4)","new":"hole(2)"},{"old":"b.volume","new":"b.volume\nexport(b,\"b.step\")"}]}"#), (r"b.volume = 968.584\nexported b.step".into(), false));
    assert!(std::fs::read_to_string(format!("{out}/b.step")).unwrap().starts_with("ISO-10303-21;"));
    // What does not fit changes nothing.
    assert_eq!(c.call(4, "edit", r#"{"edits":[{"old":"b","new":"c"}]}"#), (r"edit 1: `b` occurs 6 times in the script, nothing was changed".into(), true));
    assert_eq!(c.call(5, "run", r#"{"script":"b=box(1,1)"}"#).1, true);
    // The exported file holds something else now.
    assert_eq!(c.call(6, "edit", r#"{"edits":[{"old":"1,1","new":"1,1,1"}]}"#), (r"warning, b.step still holds the earlier `b`\n  fix: export again\nok".into(), false));
    // The next script may use what this one made, and a change further up counts for both.
    let (text, bad) = c.call(10, "run", r#"{"script":"b+=box(1,1,2).at(1)\nb.volume"}"#);
    assert!(!bad && text.starts_with(r"(goes on from the script before)\nb.volume = 3"), "{text}");
    let (text, bad) = c.call(11, "edit", r#"{"edits":[{"old":"1,1,1","new":"1,1,5"}]}"#);
    assert!(!bad && text.starts_with("b.volume = 7"), "{text}");
    let (text, bad) = c.call(12, "run", r#"{"script":"print(b.volume,q)"}"#);
    assert!(bad && text.contains("`q` is not defined"), "{text}");
    let (text, bad) = c.call(13, "run", r#"{"script":"q=2\nprint(q)"}"#);
    assert_eq!((text.as_str(), bad), ("2", false));
    // Nothing is left of a script with an error, until it is corrected.
    assert!(c.call(14, "run", r#"{"script":"q=3\nq.volume"}"#).1);
    let (text, bad) = c.call(15, "run", r#"{"script":"print(q)"}"#);
    assert!(bad && text.starts_with("`q` is not there, because"), "{text}");
    assert!(c.call(16, "edit", r#"{"edits":[{"old":"q.volume","new":"q.area"}]}"#).1);
    assert_eq!(c.call(17, "edit", r#"{"edits":[{"old":"q.area","new":"q+=1"}]}"#), ("ok".into(), false));
    assert_eq!(c.call(18, "run", r#"{"script":"print(q)"}"#), (r"(goes on from the script before)\n4".into(), false));
    assert!(c.call(7, "run", "{}").1);
    assert_eq!(c.ask(r#"{"jsonrpc":"2.0","id":8,"method":"ping"}"#), r#"{"jsonrpc":"2.0","id":8,"result":{}}"#);
    // An answer that is still open when the input ends is given.
    c.send(r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"run","arguments":{"script":"print(7)"}}}"#);
    c.to = None;
    assert!(c.line().contains(r#""text":"7""#));
    assert_eq!(c.line(), "");
    assert!(c.child.wait().unwrap().success());
}

#[test]
fn nonsense_is_refused_and_the_server_goes_on() {
    let mut c = Client::new(&["--out", &folder("nonsense")]);
    for (m, code) in [("{", "-32700"), ("[1]", "-32600"), (r#"{"id":1}"#, "-32600"), (r#"{"id":1,"method":"tools/fly"}"#, "-32601"), (r#"{"id":1,"method":"tools/call","params":{"name":"fly"}}"#, "-32602"), (r#"{"id":1,"method":"tools/call"}"#, "-32602")] {
        let a = c.ask(m);
        assert!(a.contains(&format!(r#""code":{code}"#)), "{m}: {a}");
    }
    c.send("");
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/unknown"}"#);
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":77}}"#);
    assert_eq!(c.call(2, "run", r#"{"script":"print(1+1)"}"#), ("2".into(), false));
}

#[test]
fn a_long_script_is_stopped_or_cancelled() {
    let mut c = Client::new(&["--out", &folder("long"), "--limit", "1"]);
    let long = r#"{"script":"b=box(9,9,9)\nfor i in range(100000):\n b=b.rotate(Z,1)+sphere(5).at(i/1000,0,0)\nb.volume"}"#;
    let t = std::time::Instant::now();
    let (text, bad) = c.call(1, "run", long);
    assert!(bad && text.contains("time limit"), "{text}");
    assert!(t.elapsed().as_secs() < 15);
    // The answer to a cancelled request is left out, the next one comes.
    c.send(&format!(r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"run","arguments":{long}}}}}"#));
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}}"#);
    assert_eq!(c.call(3, "run", r#"{"script":"print(5)"}"#), ("5".into(), false));
}

/// Only on Linux, because the worker is found through `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn a_lost_worker_is_replaced() {
    let mut c = Client::new(&["--out", &folder("lost")]);
    assert_eq!(c.call(1, "run", r#"{"script":"print(1)"}"#).0, "1");
    // End the process that runs the scripts, as a crash would.
    let kids = std::fs::read_to_string(format!("/proc/{0}/task/{0}/children", c.child.id())).unwrap();
    for k in kids.split_whitespace() { assert!(Command::new("kill").args(["-9", k]).status().unwrap().success()); }
    let mut last = c.call(2, "run", r#"{"script":"print(2)"}"#);
    // It may have died while it was handed the script.
    if last.1 { assert!(last.0.contains("crashed"), "{last:?}"); last = c.call(3, "run", r#"{"script":"print(2)"}"#); }
    assert_eq!(last, ("2".into(), false));
}
