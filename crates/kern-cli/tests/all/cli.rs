//! The commands that people type.
use std::io::Write;
use std::process::{Command, Stdio};

fn kern(args: &[&str], input: &str) -> (Option<i32>, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_kern")).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    (o.status.code(), String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap())
}

fn folder(name: &str) -> std::path::PathBuf {
    let d = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn run_writes_beside_the_script_and_loads_from_there() {
    let d = folder("run");
    let f = d.join("a.kern");
    std::fs::write(&f, "a=box(10,10,10)\nexport(a,\"a.step\")\n").unwrap();
    assert_eq!(kern(&["run", f.to_str().unwrap()], ""), (Some(0), "exported a.step\n".into(), String::new()));
    let g = d.join("b.kern");
    std::fs::write(&g, "b=load(\"a.step\")+box(10,10,10).at(5,0,0)\nb.volume\n").unwrap();
    assert_eq!(kern(&["run", g.to_str().unwrap(), "--threads", "2"], ""), (Some(0), "b.volume = 1500\n".into(), String::new()));
    let (code, out, _) = kern(&["run", "-"], "b=box(1,1)\n");
    assert!(code == Some(1) && out.starts_with("line 1: "), "{out}");
}

/// One thread cannot use more processor time than has passed. Every pool that forgets the option breaks this.
#[cfg(target_os = "linux")]
#[test]
fn one_thread_is_one_thread() {
    let d = folder("one-thread");
    let start = std::time::Instant::now();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/enclosure.kern");
    let mut c = Command::new(env!("CARGO_BIN_EXE_kern")).args(["run", script, "--threads", "1", "--out"]).arg(&d).stdout(Stdio::piped()).spawn().unwrap();
    std::io::Read::read_to_end(&mut c.stdout.take().unwrap(), &mut vec![]).unwrap();
    let stat = format!("/proc/{}/stat", c.id());
    // The times stay there until somebody waits for the ended program.
    let read = || std::fs::read_to_string(&stat).unwrap().rsplit_once(") ").unwrap().1.split(' ').map(str::to_owned).collect::<Vec<_>>();
    while read()[0] != "Z" { std::thread::yield_now(); }
    let passed = start.elapsed().as_secs_f64();
    let used = read()[11..13].iter().map(|t| t.parse::<f64>().unwrap()).sum::<f64>() / 100.0;
    assert!(c.wait().unwrap().success());
    assert!(used > 0.2, "too short to tell: {used} s");
    assert!(used <= 1.02 * passed + 0.03, "{used} s of processor time in {passed} s");
}

#[test]
fn check_and_fmt() {
    assert_eq!(kern(&["check", "-"], "b=box(1,2,3)\nb\n").0, Some(0));
    let (code, out, _) = kern(&["check", "-"], "b=bix(1,2,3)\nb\n");
    assert!(code == Some(1) && out.contains("line 1") && out.contains("box"), "{out}");
    assert_eq!(kern(&["fmt", "-"], "b = box( 1, 2 ,3 )\nif 1 < 2 :\n    b . volume\n"), (Some(0), "b=box(1,2,3)\nif 1<2:\n b.volume\n".into(), String::new()));
    let f = folder("fmt").join("a.kern");
    std::fs::write(&f, "b = box(1, 2, 3)\n").unwrap();
    assert_eq!(kern(&["fmt", f.to_str().unwrap()], "").0, Some(0));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "b=box(1,2,3)\n");
}

#[test]
fn wrong_use_explains_itself() {
    for (args, says) in [(&["run"][..], "one file"), (&["fly"], "no command fly"), (&["run", "x", "--fast"], "no option --fast"), (&["run", "/none/x.kern"], "cannot read"), (&["run", "-", "--threads", "0"], "--threads"), (&[], "kern run FILE")] {
        let (code, _, err) = kern(args, "");
        assert!(code == Some(2) && err.contains(says), "{args:?}: {err}");
    }
    assert!(kern(&["--help"], "").1.contains("kern serve"));
    assert!(kern(&["guide"], "").1.contains("**Selectors**"));
}
