//! Broken, hostile and endless scripts: always an answer, soon, and never a panic.
mod common;
use common::*;
use kern_script::{Cancel, Options, Recorder, Runner, check, format, parse};
use std::time::{Duration, Instant};

const PIECES: &[&str] = &[
    "(", ")", "[", "]", ",", ":", "\n", "\n ", "\n  ", "\n   ", "\t", " ", ".", "=", "==", "+=", "-=", "**", "*", "//", "/", "%", "&", "|", "<", ">=", "!=", ";", "#", "#x\n", "\"", "'", "\"\"\"", "f\"{", "}\"", "f\"{a:.2f}\"", "\\", "\\\n",
    "0", "1", "2.5", "1e400", "1e-9", "-1", "5mm", "90deg", "9999999999", "0x1F", ".5", "1..2", "for", "in", "while", "if", "elif", "else", "def", "return", "break", "continue", "pass", "assert", "and", "or", "not", "True", "None", "lambda", "import", "class",
    "a", "b", "i", "é", "\u{0}", "\u{feff}", "日本", "🔩", "“", "box(1,2,3)", "b.fillet(1,Z)", "b.hole(2)", "b.edges(top)", "b.volume", "X", "Z", "XY", "top", "round", "circle", "near(0,0,1)", "n=2", "r=1", "at=", "name=\"q\"", "\"q\"", "grid(2,2,5)", "ring(3,4)", "poly([0,0],[1,0],[1,1])", ".extrude(2)", ".revolve()", ".sweep(p)", "path([0,0],[5,0],[5,5],r=1)", ".around(3)", ".at([[1,2],[3,4]])", ".on(b,right)", "range(3)", "export(b,\"x.step\")", "len(", "print(", "[x for x in range(3)]",
];

fn small() -> Options {
    let mut o = Options::default();
    o.limits.steps = 20_000;
    o.limits.items = 20_000;
    o.limits.ops = 300;
    o
}

/// Runs every stage and checks what must hold for any text.
fn stress(runner: &mut Runner<Recorder>, src: &str, opt: &Options) {
    let t = Instant::now();
    let parsed = parse(src);
    let errors = check(src);
    assert!(parsed.errors.iter().all(|e| errors.contains(e)));
    match format(src) {
        Ok(f) => {
            assert!(parsed.errors.is_empty());
            assert_eq!(format(&f).as_deref(), Ok(f.as_str()), "formatting twice differs:\n{src:?}\n{f:?}");
            let again = parse(&f);
            assert_eq!(shape(&parsed.stmts, src), shape(&again.stmts, &f), "formatting changed the meaning:\n{src:?}\n{f:?}");
        }
        Err(_) => assert!(!parsed.errors.is_empty()),
    }
    let r = runner.run(src, opt);
    assert!(errors.is_empty() || !r.ok());
    let lines = src.lines().count() as u32 + 1;
    for d in &r.errors {
        assert!(d.line <= lines && !d.msg.is_empty() && !d.msg.contains("{sel}") && !d.msg.contains("panicked"), "{src:?}\n{d}");
        assert!(d.to_string().len() < 700, "{src:?}\n{d}");
    }
    assert!(t.elapsed() < Duration::from_secs(5), "slow: {:?} for {src:?}", t.elapsed());
}

/// The syntax tree as text without positions.
fn shape(stmts: &[kern_script::ast::Stmt], _src: &str) -> String {
    let s = format!("{stmts:?}");
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(i) = ["line: ", "span: "].iter().filter_map(|k| rest.find(k)).min() {
        out += &rest[..i];
        rest = &rest[i + 6..];
        rest = &rest[rest.find(if rest.starts_with('(') { ')' } else { ',' }).filter(|j| rest.starts_with('(') || !rest[..*j].contains('}')).unwrap_or_else(|| rest.find(' ').unwrap_or(rest.len()))..];
    }
    out + rest
}

#[test]
fn random_pieces() {
    let (mut rng, mut runner, opt) = (Rng(0x5eed_1), Runner::with_cache(Recorder::default(), 1 << 22), small());
    for _ in 0..30_000 {
        let n = 1 + rng.below(25);
        let s: String = (0..n).map(|_| *rng.pick(PIECES)).collect::<Vec<_>>().join(if rng.chance(50) { " " } else { "" });
        stress(&mut runner, &s, &opt);
    }
}

#[test]
fn random_bytes() {
    let (mut rng, mut runner, opt) = (Rng(0x5eed_2), Runner::with_cache(Recorder::default(), 1 << 22), small());
    for _ in 0..20_000 {
        let b: Vec<u8> = (0..rng.below(60)).map(|_| if rng.chance(90) { 9 + rng.below(118) as u8 } else { rng.next() as u8 }).collect();
        stress(&mut runner, &String::from_utf8_lossy(&b), &opt);
    }
}

#[test]
fn mutated_scripts() {
    let (mut rng, mut runner, opt) = (Rng(0x5eed_3), Runner::with_cache(Recorder::default(), 1 << 22), small());
    for _ in 0..20_000 {
        let mut s: Vec<char> = rng.pick(&SCRIPTS).chars().collect();
        for _ in 0..1 + rng.below(4) {
            let at = rng.below(s.len() + 1);
            match rng.below(5) {
                0 => { let end = (at + 1 + rng.below(6)).min(s.len()); s.drain(at..end); }
                1 => { let p: Vec<char> = rng.pick(PIECES).chars().collect(); s.splice(at..at, p); }
                2 => { let from = rng.below(s.len() + 1); let end = (from + rng.below(30)).min(s.len()); let c = s[from..end].to_vec(); s.splice(at..at, c); }
                3 if at < s.len() => { let b = rng.below(s.len()); s.swap(at, b); }
                _ => s.truncate(at.max(1)),
            }
            if s.is_empty() { s.push('b'); }
        }
        stress(&mut runner, &s.into_iter().collect::<String>(), &opt);
    }
}

/// Runs with the default limits and expects one message that contains `want`. The slowest takes half a
/// second; the rest is for a computer that is busy with other work.
fn stops(wrong: &mut Vec<String>, src: &str, want: &str) {
    let t = Instant::now();
    let e = errors(src);
    let s = &src[..src.len().min(60)];
    if e.len() != 1 || !e[0].contains(want) || t.elapsed() > Duration::from_secs(90) { wrong.push(format!("{s:?} {:?}: {e:?}", t.elapsed())); }
}

#[test]
fn endless_work_stops() {
    let mut w = vec![];
    stops(&mut w, "while True: pass", "steps");
    stops(&mut w, "i=0\nwhile i<1: i=i*1", "steps");
    stops(&mut w, "def f(n):\n return f(n)\nf(1)", "too deep");
    stops(&mut w, "def f(n):\n return [f(x) for x in [n]]\nf(1)", "too deep");
    stops(&mut w, "l=[1]\nwhile True: l=l+l", "too much memory");
    stops(&mut w, "l=[1]\nwhile True: l=[l,l]", "nested");
    stops(&mut w, "s=\"ab\"\nwhile True: s=s+s", "too much memory");
    stops(&mut w, "l=range(1e12)", "too long");
    stops(&mut w, "g=grid(1e6,1e6,1)", "must be 1 to 10000");
    stops(&mut w, "while True: print(1)", "prints too much");
    stops(&mut w, "i=0\nwhile True:\n i+=1\n b=box(i,1,1)", "operations");
    stops(&mut w, "b=box(1,1,1).around(1e9)", "must be 1 to 10000");
    stops(&mut w, "p=ngon(1e9,5)", "3 to 1000 sides");
    stops(&mut w, &format!("a={}1{}", "(".repeat(5000), ")".repeat(5000)), "nested too deep");
    stops(&mut w, &format!("a={}1", "-".repeat(5000)), "too many signs");
    stops(&mut w, &format!("a={}1", "not ".repeat(5000)), "too many `not`");
    stops(&mut w, &format!("a={}1{}", "[".repeat(100_000), "]".repeat(100_000)), "nested too deep");
    stops(&mut w, &"x".repeat(2 << 20), "longer than");
    assert!(w.is_empty(), "{}", w.join("\n"));
}

#[test]
fn long_scripts_take_linear_time() {
    // As much text one way as the other, in turns, because the computer may be busy.
    let time = |n: usize, line: &str| {
        let s: String = (0..n).map(|i| line.replace('#', &i.to_string())).collect();
        let t = Instant::now();
        for _ in 0..8000 / n { let e = check(&s); assert!(e.is_empty(), "{e:?}"); assert!(format(&s).is_ok()); }
        t.elapsed()
    };
    for line in ["a#=box(1,2,3)\n", "a#=[1,2,#]\nb#=a#[0]+1\n", "a#=1+1+1+1\nif a#==4:\n a#=5\n"] {
        let times: Vec<_> = (0..4).map(|_| (time(1000, line), time(8000, line))).collect();
        // Quadratic behaviour would show as 8.
        assert!(times.iter().map(|t| t.1).min() < times.iter().map(|t| t.0 * 3).min(), "{line:?}: {times:?}");
    }
}

#[test]
fn cancel_and_time_limit_stop_a_run() {
    let slow = || Runner::new(Recorder::slow(Duration::from_millis(300)));
    let src: String = (1..200).map(|i| format!("a{i}=box({i},1,1)\n")).collect();

    let mut opt = Options::default();
    opt.limits.time = Some(Duration::from_millis(100));
    let t = Instant::now();
    let r = slow().run(&src, &opt);
    assert!(t.elapsed() < Duration::from_secs(2) && r.errors.len() == 1 && r.errors[0].msg.contains("time limit"), "{r}");

    let opt = Options { cancel: Cancel::new(), ..Options::default() };
    let c = opt.cancel.clone();
    let h = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(100)); c.cancel(); });
    let t = Instant::now();
    let mut runner = slow();
    let r = runner.run(&src, &opt);
    h.join().unwrap();
    assert!(t.elapsed() < Duration::from_secs(2) && r.errors.len() == 1 && r.errors[0].msg == "cancelled", "{r}");

    // The evaluator itself can also be cancelled, and nothing cancelled is remembered.
    let mut opt = Options::default();
    opt.limits.time = Some(Duration::from_millis(50));
    opt.limits.steps = u64::MAX;
    let r = runner.run("while True: pass", &opt);
    assert!(r.errors[0].msg.contains("time limit"), "{r}");
    assert!(runner.run("a1=box(1,1,1)", &Options::default()).ok());
}

#[test]
fn body_memory_is_limited() {
    let mut opt = Options::default();
    opt.limits.body_bytes = 100_000;
    let r = run_with("for i in range(1,500):\n b=box(i,1,1)", &opt);
    assert!(r.errors.iter().any(|e| e.msg.contains("too much memory")), "{r}");
}

/// The host may call from a thread with little stack left.
#[test]
fn small_host_stacks_are_enough() {
    let scripts = [
        "def f(n):\n return [f(x) for x in [n+1]]\nf(1)".to_string(),
        "def f(n):\n if n>0:\n  for i in range(1):\n   if True: return (1+(2*f(n+1)))\nf(1)".into(),
        format!("def f(n): return {}f(n+1){}\nf(1)", "[".repeat(14), "]".repeat(14)),
        format!("a={}1{}", "(".repeat(95), ")".repeat(95)),
        (0..30).map(|i| format!("{}if True:\n", " ".repeat(i))).collect::<String>() + &" ".repeat(30) + "a=1\n",
        (0..500).map(|i| format!("{}if True:\n", " ".repeat(i))).collect::<String>(),
    ];
    std::thread::Builder::new().stack_size(128 << 10).spawn(move || {
        for (i, s) in scripts.iter().enumerate() {
            let (r, f) = (run(s), format(s));
            assert_eq!((r.errors.len(), f.is_ok()), [(1, true), (1, true), (1, true), (0, true), (0, true), (1, false)][i], "{i}: {r}");
        }
    }).unwrap().join().unwrap();
}
