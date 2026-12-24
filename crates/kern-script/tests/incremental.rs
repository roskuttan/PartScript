//! A run that reuses results must report exactly what a run from nothing reports.
mod common;
use common::*;
use kern_script::{Options, Recorder, Report, Runner, Solid};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Everything a host can see, except the statistics.
fn seen(r: &Report<Solid>) -> String {
    let bodies: Vec<String> = r.bodies.iter().map(|(n, b)| format!("{n} {:?}", b.iter().map(|s| (s.log, s.volume, s.faces.len())).collect::<Vec<_>>())).collect();
    let files: Vec<String> = r.exports.iter().map(|e| format!("{} {:?}", e.name, String::from_utf8_lossy(&e.bytes))).collect();
    format!("{:?}\n{:?}\n{:?}\n{bodies:?}\n{files:?}", r.output, r.errors, r.warnings)
}

/// One random line; some are wrong on purpose. `n` bodies b0.. may exist.
fn line(rng: &mut Rng, n: usize) -> String {
    let b = format!("b{}", rng.below(n));
    let c = format!("b{}", rng.below(n));
    let x = |rng: &mut Rng| rng.below(30) as f64 / 2.0 - 4.0;
    let (p, q, r) = (x(rng), x(rng), x(rng));
    let side = *rng.pick(&["top", "bottom", "left", "right", "front", "back"]);
    match rng.below(22) {
        0 | 1 => format!("{b}=box({},{},{})", 10 + rng.below(10), 10 + rng.below(10), 5 + rng.below(9)),
        2 => format!("{b}=cylinder({},{})", 1 + rng.below(5), 5 + rng.below(20)),
        3 | 4 => format!("{b}-={c}"),
        5 | 6 => format!("{b}+={c}"),
        7 => format!("{b}={b}&{c}"),
        8 | 9 => format!("{b}.at({p},{q},{r})"),
        10 => format!("{b}.rotate({},{})", rng.pick(&["X", "Y", "Z"]), rng.pick(&[90, 45, 180])),
        11 => format!("{b}.fillet({},{})", rng.pick(&["0.5", "1", "9"]), rng.pick(&["Z", "top", "circle", "concave", "new"])),
        12 => format!("{b}.hole({},on={side},name=\"h{}\")", 1 + rng.below(3), rng.below(3)),
        13 => format!("{b}.edges({side}).count"),
        14 => format!("{b}.faces({c})"),
        15 => format!("{b}.volume"),
        16 => format!("{b}.faces(\"h{}\",round)", rng.below(3)),
        17 => format!("if {b}.volume>{}: {c}.at({p})", rng.below(3000)),
        18 => format!("for p in grid(2,1,{}): {b}-=cylinder(1,30).at(p)", 2 + rng.below(6)),
        19 => format!("{b}={c}"),
        20 => format!("{b}.shell({},{side})", rng.pick(&["0.5", "20"])),
        _ => format!("print({b}.box,dist({b},{c}))"),
    }
}

fn edits(seed: u64, rounds: usize, cache: usize) {
    let mut rng = Rng(seed);
    let mut lines: Vec<String> = (0..4).map(|i| format!("b{i}=box({},10,10)", 10 + i)).collect();
    while lines.len() < 14 {
        let l = line(&mut rng, 4);
        lines.push(l);
        if !run(&lines.join("\n")).ok() { lines.pop(); }
    }
    let opt = Options::default();
    let mut kept = Runner::with_cache(Recorder::default(), cache);
    let (mut good, mut reused) = (0, 0);
    let mut sound = lines.clone();
    for _ in 0..rounds {
        // The first four lines give every body a value.
        let at = 4 + rng.below(lines.len() - 3);
        match rng.below(4) {
            0 => { let l = line(&mut rng, 4); lines.insert(at, l); }
            1 if lines.len() > 6 && at < lines.len() => { lines.remove(at); }
            2 if at < lines.len() => lines.swap(at, 4),
            _ => { let i = at.min(lines.len() - 1); lines[i] = line(&mut rng, 4); }
        }
        if lines.len() > 30 { lines.truncate(20); }
        let src = lines.join("\n");
        let (a, b) = (kept.run(&src, &opt), Runner::new(Recorder::default()).run(&src, &opt));
        assert_eq!(seen(&a), seen(&b), "seed {seed}\n{src}");
        assert_eq!(b.stats.reused, 0);
        good += usize::from(a.ok());
        reused += a.stats.reused;
        // Broken scripts are compared too, but most of them are not built upon.
        if a.ok() { sound.clone_from(&lines); } else if rng.chance(60) { lines.clone_from(&sound); }
    }
    // Otherwise the comparison shows little.
    assert!(good > rounds / 5 && (reused > 0 || cache < 10_000), "{good} of {rounds} good, {reused} reused");
}

#[test]
fn random_edits_give_the_same_as_full_runs() { for seed in 1..=40 { edits(seed * 7919, 60, 1 << 30); } }

#[test]
fn a_tiny_cache_changes_nothing_but_work() { for seed in 1..=15 { edits(seed * 104_729, 40, 20_000); edits(seed * 31, 40, 0); } }

#[test]
fn one_thread_gives_the_same_as_many() {
    let with = |p: &Arc<rayon::ThreadPool>, s: &str| run_with(s, &Options { pool: Some(p.clone()), ..Options::default() });
    let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap().into();
    let many = rayon::ThreadPoolBuilder::new().num_threads(8).build().unwrap().into();
    let mut rng = Rng(77);
    for _ in 0..300 {
        let mut s: Vec<String> = (0..4).map(|i| format!("b{i}=box({},10,10)", 10 + i)).collect();
        for _ in 0..12 { let l = line(&mut rng, 4); s.push(l); }
        let s = s.join("\n");
        assert_eq!(seen(&with(&one, &s)), seen(&with(&many, &s)), "{s}");
    }
}

#[test]
fn only_what_changed_runs_again() {
    let part = |a: i32, h: i32, note: &str| format!("a=box({a},20,10)\na.fillet(2,Z)\n{note}c=cylinder(5,{h})\nc.chamfer(1,top)\nb=a+c\nb.volume\n");
    let mut r = Runner::new(Recorder::default());
    let opt = Options::default();
    assert!(r.run(&part(30, 40, ""), &opt).ok());
    let first = r.kernel().calls();
    let again = r.run(&part(30, 40, "\n# comments and blank lines change nothing\n\n"), &opt);
    assert_eq!((again.stats.computed, r.kernel().calls()), (0, first));
    // A taller cylinder: cylinder, its chamfer and the union; not the plate.
    r.run(&part(30, 41, ""), &opt);
    assert_eq!(r.kernel().calls() - first, 3);
    // Back to the first version: everything is still known.
    let before = r.kernel().calls();
    r.run(&part(30, 40, ""), &opt);
    assert_eq!(r.kernel().calls(), before);
}

#[test]
fn the_cache_stays_within_its_bound() {
    let mut r = Runner::with_cache(Recorder::default(), 200_000);
    for i in 1..200 { assert!(r.run(&format!("b=box({i},20,10)\nb.fillet(0.1,Z)"), &Options::default()).ok()); }
    let (n, bytes) = r.cache_size();
    assert!(n > 10 && bytes <= 200_000, "{n} entries, {bytes} bytes");
    r.clear_cache();
    assert_eq!(r.cache_size(), (0, 0));
}

#[test]
fn many_holes_are_one_operation() {
    let mut r = Runner::new(Recorder::default());
    assert!(r.run("b=box(100,100,5)\nfor p in grid(8,8,10): b-=cylinder(2,5).at(p)\nb.volume", &Options::default()).ok());
    // The plate, one cylinder, 64 placements and a single cut.
    assert!(r.kernel().calls() <= 67, "{}", r.kernel().calls());
}

#[test]
fn independent_operations_run_in_parallel() {
    let opt = Options { pool: Some(Arc::new(rayon::ThreadPoolBuilder::new().num_threads(8).build().unwrap())), ..Options::default() };
    let mut r = Runner::new(Recorder::slow(Duration::from_millis(200)));
    let src: String = (1..=16).map(|i| format!("a{i}=box({i},1,1)\n")).collect();
    let t = Instant::now();
    assert!(r.run(&src, &opt).ok());
    // 16 operations of 200 ms: 3.2 s one after the other, 0.4 s on 8 threads. A busy computer that
    // starts threads late has added almost a second.
    assert!(r.kernel().most_parallel() >= 6 && t.elapsed() < Duration::from_millis(2400), "{} at once, {:?}", r.kernel().most_parallel(), t.elapsed());
}
