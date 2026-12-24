//! What the runner relies on: operations leave their inputs alone, give the same result every
//! time and on any number of threads, and can run at the same time on the same body.
use crate::common::*;
use kern_math::{Frame, Transform, Vec3};
use kern_occt::Occt;
use kern_script::kernel::{BoolOp, Cancel, Chamfer, Ctx, EdgeKind, FaceKind, Format, Kernel, Part};
use kern_script::{Options, Runner};
use std::sync::Arc;

const PART: &str = "b=box(60,40,20)\nb.fillet(5,Z)\nb+=cylinder(8,15).at(-10,0,20)\nb-=cylinder(4,50).at(-10,0,-1)\nb-=cylinder(5,10).at(15,0,12)\n";

fn cx(feature: u32) -> Ctx { Ctx::new(feature, Cancel::new()) }

/// The body as the port writes it down, with everything in it.
fn print_of(b: &Body) -> Vec<u8> { Occt.write(&cx(0), Format::Step, &[Part { name: "b", bodies: std::slice::from_ref(b) }]).unwrap() }

/// New names for all features of a body.
fn renamed(b: &Body, by: u32) -> Vec<(u32, u32)> {
    let (f, e) = (Occt.faces(b).unwrap(), Occt.edges(b).unwrap());
    let mut all: Vec<u32> = f.iter().map(|f| f.origin.feature).chain(f.iter().flat_map(|f| f.also.iter().copied())).chain(e.iter().map(|e| e.origin.feature)).chain(e.iter().flat_map(|e| e.also.iter().copied())).collect();
    all.sort();
    all.dedup();
    all.into_iter().map(|i| (i, i + by)).collect()
}

type Op = (&'static str, fn(&Body, &Body) -> Vec<Body>);

/// Everything that takes bodies.
fn operations() -> Vec<Op> {
    fn pick(b: &Body, f: impl Fn(&kern_script::kernel::EdgeInfo) -> bool) -> Vec<usize> { Occt.edges(b).unwrap().iter().enumerate().filter(|e| f(e.1)).map(|e| e.0).collect() }
    fn flat(b: &Body, n: Vec3) -> Vec<usize> { Occt.faces(b).unwrap().iter().enumerate().filter(|f| matches!(f.1.kind, FaceKind::Flat { normal } if normal.dot(n) > 0.99)).map(|f| f.0).collect() }
    vec![
        ("join", |b, t| Occt.boolean(&cx(9), BoolOp::Union, &[b], &[t]).unwrap()),
        ("cut", |b, t| Occt.boolean(&cx(9), BoolOp::Difference, &[b], &[t]).unwrap()),
        ("common", |b, t| Occt.boolean(&cx(9), BoolOp::Intersection, &[b], &[t]).unwrap()),
        ("section", |b, _| Occt.section(&cx(9), b, &Frame::from_z(Vec3::new(0.0, 0.0, 10.0), Vec3::Z).unwrap()).unwrap()),
        ("round", |b, _| vec![Occt.fillet(&cx(9), b, &pick(b, |e| matches!(e.kind, EdgeKind::Circle { .. }) && e.mid.z > 34.0).into_iter().map(|e| (e, 1.0)).collect::<Vec<_>>()).unwrap()]),
        ("chamfer", |b, _| vec![Occt.chamfer(&cx(9), b, &pick(b, |e| matches!(e.kind, EdgeKind::Circle { .. }) && e.mid.z > 34.0).into_iter().map(|e| (e, Chamfer { d1: 1.0, d2: 1.0, face: Some(Occt.edges(b).unwrap()[e].faces[0]) })).collect::<Vec<_>>()).unwrap()]),
        ("shell", |b, _| vec![Occt.shell(&cx(9), b, &flat(b, -Vec3::Z), 1.0).unwrap()]),
        ("closed shell", |b, _| vec![Occt.shell(&cx(9), b, &[], 1.0).unwrap()]),
        ("grow", |b, _| vec![Occt.offset(&cx(9), b, 0.5).unwrap()]),
        ("shrink", |b, _| vec![Occt.offset(&cx(9), b, -0.5).unwrap()]),
        ("move", |b, _| vec![Occt.transform(&cx(9), b, &Transform::translation(Vec3::new(1.0, 2.0, 3.0)), &renamed(b, 100)).unwrap()]),
        ("mirror", |b, _| vec![Occt.transform(&cx(9), b, &Transform::mirror(Vec3::ZERO, Vec3::X).unwrap(), &renamed(b, 0)).unwrap()]),
        ("ask", |b, t| { Occt.distance(&cx(9), b, t).unwrap(); Occt.contains(b, Vec3::ZERO).unwrap(); Occt.check(b).unwrap(); vec![] }),
        ("mesh", |b, _| { Occt.write(&cx(9), Format::Stl, &[Part { name: "b", bodies: std::slice::from_ref(b) }]).unwrap(); vec![] }),
    ]
}

#[test]
fn inputs_stay_as_they_were() {
    all(&operations(), |(name, op)| {
        let (b, t) = (bodies(PART, "b").remove(0), bodies("t=sphere(9).at(30,0,15)", "t").remove(0));
        let before = (print_of(&b), print_of(&t));
        op(&b, &t);
        assert!(before == (print_of(&b), print_of(&t)), "{name} changed its input");
    });
}

#[test]
fn many_at_a_time_give_what_one_gives() {
    let (b, t) = (bodies(PART, "b").remove(0), bodies("t=sphere(9).at(30,0,15)", "t").remove(0));
    let ops = operations();
    let made = |op: &Op| op.1(&b, &t).iter().map(print_of).collect::<Vec<_>>();
    let alone: Vec<Vec<Vec<u8>>> = ops.iter().map(made).collect();
    // Each three times, all mixed, on the very same two bodies.
    let jobs: Vec<usize> = (0..3 * ops.len()).map(|i| i % ops.len()).collect();
    all(&jobs, |i| assert!(made(&ops[*i]) == alone[*i], "{} differs when others run beside it", ops[*i].0));
}

#[test]
fn threads_do_not_change_the_result() {
    let src = format!("{PART}b.shell(1.5,bottom)\nc=b.at(100,0,0).scale(0.5)\nd=[sphere(3).at(i*9,0,0)-cylinder(1,9) for i in range(6)]\nb.fillet(1,circle,z=35)\nb\nc\nexport([b,c]+d,\"x.step\")\nexport(b,\"b.stl\")\n");
    let with = |n: usize| {
        let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap());
        let r = Runner::new(Occt).run(&src, &Options { pool: Some(pool), ..Options::default() });
        assert!(r.ok(), "{r}");
        (r.to_string(), r.exports.into_iter().map(|e| e.bytes).collect::<Vec<_>>())
    };
    let one = with(1);
    for n in [1, 2, 12] { assert!(with(n) == one, "{n} threads"); }
}

#[test]
fn an_edited_script_gives_what_a_fresh_run_gives() {
    let mut kept = Runner::new(Occt);
    let mut last = 0;
    for d in ["3", "4", "3.5", "3"] {
        let src = format!("a=box(40,40,10)\na.hole({d},at=grid(3,3,10))\na.fillet(2,Z,outer)\nb=a+cylinder(5,30).at(z=5)\nb\n");
        let r = kept.run(&src, &Options::default());
        assert_eq!(r.to_string(), run(&src).to_string());
        assert!(last == 0 || r.stats.computed < last, "{:?}", r.stats);
        if last == 0 { last = r.stats.computed; }
    }
}

#[test]
fn a_cancelled_operation_says_so() {
    let b = bodies(PART, "b").remove(0);
    let c = cx(9);
    c.cancel.cancel();
    let e = Occt.shell(&c, &b, &[], 1.0).err().or_else(|| Occt.boolean(&c, BoolOp::Union, &[&b], &[&b]).err()).unwrap();
    assert_eq!(e.kind, kern_script::kernel::ErrorKind::Cancelled);
}
