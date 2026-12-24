//! Bodies written and read again, and the triangles of a mesh.
use crate::common::*;
use kern_occt::Occt;
use kern_script::{Options, Runner};
use std::collections::HashMap;

const PARTS: [&str; 9] = [
    "b=box(60,40,20)\nb.fillet(5,Z)\nb.shell(2,top)",
    "b=box(30,30,10)\nb.hole(4,csink=[8,90])\nb.chamfer(1,top,outer)",
    "b=sphere(10)-cylinder(3,30).at(0,0,-15)",
    "b=torus(10,3)&box(30,30,30)",
    "b=cone(10,0,20)+sphere(4).at(0,0,18)",
    "b=loft(rect(20,20),circle(8).at(0,0,30))",
    "b=circle(1).sweep(helix(10,5,2))",
    "b=box(20,20,20)\nb.fillet(3)",
    "b=box(20,20,20)\nb.shell(2)",
];

#[test]
fn step_files_give_the_same_body_back() {
    all(&PARTS, |src| {
        let r = Runner::new(Occt).run(&format!("{src}\nexport(b,\"b.step\")"), &Options::default());
        assert!(r.ok(), "{src}\n{r}");
        let mut opt = Options::default();
        opt.inputs.insert("b.step".into(), r.exports[0].bytes.clone().into());
        let back = Runner::new(Occt).run("b=load(\"b.step\")\nb", &opt);
        assert!(back.ok(), "{src}\n{back}");
        let (want, got) = (run(&format!("{src}\nb")).to_string(), back.to_string());
        assert_eq!(got, want, "{src}");
    });
}

/// After a cut a bore could be written as the outer bound of a face, which is its outline.
#[test]
fn the_outline_of_a_face_is_its_outer_bound() {
    const CORNERS: [&str; 4] = ["0,-11,0", "0,11,0", "0,-11,14", "0,11,14"];
    // Cut across, so that the edges of the end faces are in no order.
    all(&[0b0111, 0b1011, 0b1101, 0b1110, 0b1111], |set| {
        let cuts: String = (0..4).filter(|k| set >> k & 1 == 1).map(|k| format!("b-=box(42,9,7).at({})\n", CORNERS[k])).collect();
        let src = format!("b=box(40,30,20)\n{cuts}b-=[cylinder(r,42,center=True,axis=X).at(0,y,z) for r,y,z in [[2,-4,5],[1.7,4,5],[3,0,13]]]\nb=b&box(90,90,90).at(42,0,-5)\nexport(b,\"b.step\")");
        let r = Runner::new(Occt).run(&src, &Options::default());
        assert!(r.ok(), "{src}\n{r}");
        let text = String::from_utf8(r.exports[0].bytes.clone()).unwrap();
        let edges = |bound: &str| {
            let id = bound.split(',').nth(1).unwrap();
            let edge_loop = text.lines().find(|l| l.split('=').next().unwrap().trim() == id).unwrap();
            edge_loop.matches('#').count() - 1
        };
        let bounds = |kind: &str| text.lines().filter(|l| l.contains(kind)).map(edges).collect::<Vec<_>>();
        assert!(bounds("FACE_OUTER_BOUND(").iter().all(|n| *n >= 4), "{src}\n{:?}", bounds("FACE_OUTER_BOUND("));
        assert_eq!(bounds("FACE_BOUND("), [1; 6], "{src}: three bores in both ends");
    });
}

#[test]
fn meshes_are_closed_and_close_to_the_body() {
    all(&PARTS, |src| {
        let r = Runner::new(Occt).run(&format!("{src}\nexport(b,\"b.stl\")"), &Options::default());
        assert!(r.ok(), "{src}\n{r}");
        let b = &r.exports[0].bytes;
        let n = u32::from_le_bytes(b[80..84].try_into().unwrap()) as usize;
        assert_eq!(b.len(), 84 + 50 * n, "{src}");
        let at = |t: usize, k: usize| -> [f32; 3] { std::array::from_fn(|i| f32::from_le_bytes(b[84 + 50 * t + 12 + 12 * k + 4 * i..][..4].try_into().unwrap())) };
        let mut sides: HashMap<([u32; 3], [u32; 3]), i32> = HashMap::new();
        let mut six = 0.0;
        for t in 0..n {
            let p = [at(t, 0), at(t, 1), at(t, 2)];
            let [a, b, c] = p.map(|p| p.map(f64::from));
            six += a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
            let k = p.map(|p| p.map(|x| (x + 0.0).to_bits()));
            for i in 0..3 { let (a, b) = (k[i], k[(i + 1) % 3]); if a < b { *sides.entry((a, b)).or_default() += 1; } else { *sides.entry((b, a)).or_default() -= 1; } }
        }
        assert!(sides.values().all(|s| *s == 0), "{src}: {} open sides", sides.values().filter(|s| **s != 0).count());
        near(six / 6.0, volume(src), 0.015, src);
    });
}

#[test]
fn several_parts_keep_their_names() {
    let r = Runner::new(Occt).run("base=box(20,20,5)\nlid=box(20,20,2).at(0,0,10)\nexport([base,lid],\"set.step\")", &Options::default());
    let text = String::from_utf8(r.exports[0].bytes.clone()).unwrap();
    assert!(text.contains("'base'") && text.contains("'lid'"), "{text}");
}

#[test]
fn a_broken_file_is_an_error() {
    for bytes in [&b""[..], b"hello", b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n"] {
        let mut opt = Options::default();
        opt.inputs.insert("b.step".into(), bytes.into());
        let r = Runner::new(Occt).run("b=load(\"b.step\")\nb", &opt);
        assert!(!r.ok(), "{r}");
    }
}

/// An extruded round shape has one circle in two places; both rims have to stay where they are, also after a move or a join.
#[test]
fn round_walls_are_whole_in_print_files() {
    const ROUND: [&str; 12] = [
        "b=circle(30).extrude(16)", "b=circle(30).extrude(16).at(z=5)", "b=circle(30).extrude(-16)", "b=circle(30).at(1,0).extrude(16)",
        "b=circle(30).extrude(16)+cylinder(38,5)", "b=circle(38).extrude(5)+circle(30).extrude(16)", "b=cylinder(38,16)-circle(33).extrude(16)",
        "b=slot(40,10).extrude(5).rotate(X,30).at(7,8,9)", "b=ellipse(30,20).extrude(5).mirror(X)", "b=rect(30,30,r=5).extrude(16).scale(2)",
        "b=box(80,80,5)-circle(3).extrude(5).at([[0,0,0],[20,20,0]])", "b=(circle(9)-circle(4)).on(XZ).extrude(12)+box(30,4,30)",
    ];
    all(&ROUND, |src| {
        let r = Runner::new(Occt).run(&format!("{src}\nexport(b,\"b.stl\")"), &Options::default());
        assert!(r.ok(), "{src}\n{r}");
        let b = &r.exports[0].bytes;
        let at = |t: usize, k: usize| -> [f64; 3] { std::array::from_fn(|i| f32::from_le_bytes(b[84 + 50 * t + 12 + 12 * k + 4 * i..][..4].try_into().unwrap()).into()) };
        let mut six = 0.0;
        for t in 0..(b.len() - 84) / 50 { let [a, b, c] = [at(t, 0), at(t, 1), at(t, 2)]; six += a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0]); }
        near(six / 6.0, volume(src), 0.005, src);
    });
}

#[test]
fn a_picture_shows_every_part() {
    let r = Runner::new(Occt).run("a=box(20,20,5)\nb=cylinder(5,9).at(0,0,8)\nexport([a,b],\"look.png\")\nexport(a,\"a.png\")", &Options::default());
    assert!(r.ok(), "{r}");
    let [both, one] = &r.exports[..] else { panic!("{r}") };
    for f in [both, one] { assert!(f.bytes.starts_with(b"\x89PNG\r\n\x1a\n") && f.bytes[16..24] == [0, 0, 3, 232, 0, 0, 3, 32], "{}", f.name); }
    assert_ne!(both.bytes, one.bytes);
}

/// The archive itself is tested where it is written.
#[test]
fn slicers_get_named_parts() {
    let r = Runner::new(Occt).run("base=circle(20).extrude(5)\nlid=[box(20,20,2).at(0,0,10),sphere(4).at(40)]\nexport([base,lid],\"set.3mf\")\nexport(base,\"base.3mf\")", &Options::default());
    assert!(r.ok(), "{r}");
    for f in &r.exports { assert!(f.bytes.starts_with(b"PK\x03\x04") && f.bytes.len() > 1000, "{}", f.name); }
    assert!(r.exports[0].bytes.len() > r.exports[1].bytes.len());
}
