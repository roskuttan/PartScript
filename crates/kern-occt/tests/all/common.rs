//! Shared by the integration tests; each uses a part of it.
#![allow(dead_code)]
use kern_occt::Occt;
use kern_script::kernel::{Kernel, Mass};
use kern_script::{Options, Report, Runner};

pub type Body = <Occt as Kernel>::Body;

pub fn run(src: &str) -> Report<Body> { Runner::new(Occt).run(src, &Options::default()) }

fn of(r: &Report<Body>, src: &str, name: &str) -> Vec<Body> { r.bodies.iter().find(|b| b.0 == name).unwrap_or_else(|| panic!("no body {name} in\n{src}")).1.to_vec() }

/// The bodies that variable `name` holds after the script; panics on an error or warning.
pub fn bodies(src: &str, name: &str) -> Vec<Body> {
    let r = run(src);
    assert!(r.ok() && r.warnings.is_empty(), "{src}\n{r}");
    of(&r, src, name)
}

/// Volume, area and centroid of variable `b`, which must pass all checks.
pub fn mass(src: &str) -> Mass { total(src, bodies(src, "b")) }

/// The same where a warning, such as a cut in two, is fine.
pub fn mass_of_pieces(src: &str) -> Mass {
    let r = run(src);
    assert!(r.ok(), "{src}\n{r}");
    total(src, of(&r, src, "b"))
}

fn total(src: &str, bodies: Vec<Body>) -> Mass {
    let mut sum = Mass { volume: 0.0, area: 0.0, center: kern_math::Vec3::ZERO };
    for b in bodies {
        let bad = Occt.check(&b).unwrap();
        assert!(bad.is_empty(), "{src}\n{bad:?}");
        let m = Occt.mass(&b).unwrap();
        sum.center += m.center * m.volume;
        sum.volume += m.volume;
        sum.area += m.area;
    }
    sum.center = sum.center / sum.volume;
    sum
}

pub fn volume(src: &str) -> f64 { mass(src).volume }

/// Gauss points and weights on [0,1].
pub const GAUSS: [(f64, f64); 5] = [(0.046910077030668, 0.118463442528094), (0.230765344947158, 0.239314335249683), (0.5, 0.284444444444444), (0.769234655052842, 0.239314335249683), (0.953089922969332, 0.118463442528094)];

/// Runs `f` on all items, several at once, and reports every failure, not only the first.
pub fn all<T: Sync>(items: &[T], f: impl Fn(&T) + Sync) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::Mutex::new(vec![]);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(items.len());
    std::thread::scope(|s| for _ in 0..threads {
        s.spawn(|| loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(x) = items.get(i) else { return };
            if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(x))) {
                let m = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                bad.lock().unwrap().push((i, m));
            }
        });
    });
    let mut bad = bad.into_inner().unwrap();
    bad.sort();
    assert!(bad.is_empty(), "{} of {} failed\n{}", bad.len(), items.len(), bad.iter().map(|b| b.1.as_str()).collect::<Vec<_>>().join("\n---\n"));
}

pub fn near(got: f64, want: f64, rel: f64, what: &str) { assert!((got - want).abs() <= rel * want.abs().max(1e-3), "{what}\ngot {got}, want {want}, off by {:e}", (got - want).abs() / want.abs().max(1e-3)); }
