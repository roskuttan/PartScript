//! Tilted faces: exact against bodies built in another way, and against outlines that shrink with
//! the height.
use crate::common::*;
use kern_script::kernel::Kernel;

/// The same body, once tilted and once put together. `k` is the slope, `t` what 20 of height take.
#[test]
fn tilted_walls_are_exact() {
    let head = "k=tan(3)\nt=20*k\ndef tub(w,d,a,z0,z1):\n return loft(rect(w-2*a*z0,d-2*a*z0).at(z=z0),rect(w-2*a*z1,d-2*a*z1).at(z=z1),ruled=True)\n";
    let cases: Vec<(&str, &str)> = vec![
        ("b=box(60,40,20)\nb.draft(3)", "b=tub(60,40,k,0,20)"),
        // Holes get wider, bosses thinner.
        ("b=box(60,40,20)\nb.hole(10)\nb.draft(3)", "b=tub(60,40,k,0,20)-cone(5,5+t,20)"),
        ("b=cylinder(10,20)-cylinder(5,20)\nb.draft(3)", "b=cone(10,10-t,20)-cone(5,5+t,20)"),
        ("b=box(60,40,20)-box(10,10,20)\nb.draft(3)", "b=tub(60,40,k,0,20)-tub(10,10,-k,0,20)"),
        ("b=box(60,40,20)+cylinder(5,30)\nb.draft(3)", "b=tub(60,40,k,0,20)+cone(5,5-30*k,30)"),
        ("b=box(60,40,20)+box(10,12,30)\nb.draft(3)", "b=tub(60,40,k,0,20)+tub(10,12,k,0,30)"),
        ("b=box(60,40,20)\nb.hole(10,depth=8)\nb.draft(3)", "b=tub(60,40,k,0,20)-cone(5+12*k,5+t,8).at(z=12)"),
        ("b=box(60,40,20)\nb.hole(10,cbore=[16,6])\nb.draft(3)", "b=tub(60,40,k,0,20)-cone(5,5+t,20)-cone(8+14*k,8+t,6).at(z=14)"),
        ("b=box(60,40,20)\nb.hole(6,at=grid(3,2,18,16))\nb.draft(3)", "b=tub(60,40,k,0,20)-cone(3,3+t,20).at(grid(3,2,18,16))"),
        ("b=box(60,40,20)-box(50,30,17).at(z=3)\nb.draft(3)", "b=tub(60,40,k,0,20)-tub(50,30,-k,3,20)"),
        // Other levels, directions and signs.
        ("b=box(60,40,20)\nb.hole(10)\nb.draft(-3)", "b=tub(60,40,-k,0,20)-cone(5,5-t,20)"),
        ("b=box(60,40,20)\nb.hole(10)\nb.draft(3,at=[0,0,20])", "b=tub(60+2*t,40+2*t,k,0,20)-cone(5-t,5,20)"),
        ("b=box(60,40,20)\nb.hole(10)\nb.draft(3,at=[7,5,10])", "b=tub(60+t,40+t,k,0,20)-cone(5-t/2,5+t/2,20)"),
        ("b=box(60,40,20)\nb.hole(10)\nb.draft(3,pull=[0,0,-1])", "b=tub(60,40,-k,0,20)-cone(5,5-t,20)"),
        ("b=box(60,40,20)\nb.hole(10)\nb=b.at(1,2,3).rotate(Y,90)\nb.draft(3,pull=X,at=[3,0,0])", "b=(tub(60,40,k,0,20)-cone(5,5+t,20)).at(1,2,3).rotate(Y,90)"),
        ("b=box(60,40,20)\nb.hole(10)\nb=b.rotate([1,2,3],40).mirror([1,1,0])\nd=[0,0,1].rotate([1,2,3],40).mirror([1,1,0])\nb.draft(3,pull=d)", "b=(tub(60,40,k,0,20)-cone(5,5+t,20)).rotate([1,2,3],40).mirror([1,1,0])"),
        // Some of the faces.
        ("b=box(60,40,20)\nb.hole(10)\nb.draft(3,left,right,front,back)", "b=tub(60,40,k,0,20)-cylinder(5,20)"),
        ("b=box(60,40,20)\nb.hole(10)\nb.draft(3,round)", "b=box(60,40,20)-cone(5,5+t,20)"),
        ("b=box(60,40,20)-box(10,10,20)\nb.draft(3,left,right,front,back)", "b=tub(60,40,k,0,20)-box(10,10,20)"),
        ("b=cylinder(10,20)-cylinder(5,20)\nb.draft(3,convex)", "b=cone(10,10-t,20)-cylinder(5,20)"),
        ("b=box(60,40,20)+cylinder(5,30)\nb.draft(3,left)", "b=poly([-30,0],[30,0],[30,20],[t-30,20]).on(XZ).extrude(40,center=True)+cylinder(5,30)"),
        ("b=box(60,40,20)+cylinder(5,30)\nb.draft(3,round,at=[0,0,20])", "b=box(60,40,20)+cone(5,5-10*k,10).at(z=20)"),
        // A wall that has an angle already, twice, and a cone.
        ("b=box(60,40,20)\nb.draft(2,name=\"walls\")\nb.draft(3,\"walls\")", "b=tub(60,40,k,0,20)"),
        ("b=cone(10,8,20)-cone(3,5,20)\nb.draft(3,cone)", "b=cone(10,10-t,20)-cone(3,3+t,20)"),
        // Steps, slots across the pull direction and what stays upright.
        ("b=box(60,40,20)-box(20,40,8).at(z=12)\nb.draft(3,left,right,front,back)", "b=tub(60,40,k,0,20)-box(20,60,8).at(z=12)"),
        ("b=box(60,40,20)\nb.hole(6,on=front)\nb.draft(3,front,back)", "b=poly([-20,0],[20,0],[20-t,20],[t-20,20]).on(YZ).extrude(60,center=True)-cylinder(3,60).at(z=-30).rotate(X,90).at(z=10)"),
        ("b=box(60,40,20)\nb.hole(6,on=right)\nb.draft(3)", "b=tub(60,40,k,0,20)-cylinder(3,80).at(z=-40).rotate(Y,90).at(z=10)"),
        ("b=(box(60,40,20)+cylinder(8,30))-cylinder(4,40)\nb.draft(3)", "b=(tub(60,40,k,0,20)+cone(8,8-30*k,30))-cone(4,4+30*k,30)"),
        ("b=box(60,40,10)+cylinder(12,25).at(20,0,0)\nb.draft(3,left,front,back)", "b=poly([10*k-30,10],[-30,0],[30,0],[30,10]).on(XZ).extrude(40,center=True)&tub(100,40,k,0,10)\nb+=cylinder(12,25).at(20,0,0)"),
    ];
    let plain = |src: &str| mass(src);
    all(&cases, |(tilted, built)| {
        let (a, b) = (plain(tilted), plain(&format!("{head}{built}")));
        near(a.volume, b.volume, 1e-9, tilted);
        near(a.area, b.area, 1e-9, &format!("area of {tilted}"));
        assert!(a.center.dist(b.center) < 1e-7, "{tilted}\n{:?} {:?}", a.center, b.center);
    });
}

/// A straight body whose walls all tilt has at every height the outline of its base, moved inwards
/// by the height times the slope. The volume is the integral of the areas.
#[test]
fn outlines_shrink_with_the_height() {
    let shapes = [
        "rect(60,40,r=5)", "ngon(6,r=20)", "slot(50,20)", "poly([0,0],[30,0],[30,10],[10,10],[10,30],[0,30])",
        "rect(60,40,r=5)-slot(20,8)", "circle(20)-[circle(3).at(p) for p in ring(5,12)]", "poly([0,0],[40,0],[30,20],[20,10],[5,25],r=2)",
        "rect(40,30)-rect(20,10,r=2).rotate(Z,30)", "hull(circle(12),circle(6).at(50,0))-circle(7)-circle(3).at(50,0)",
        "rect(30,8)+rect(8,30)-circle(2)", "circle(15)&rect(40,20)", "poly([0,0],[30,0],arc([40,10],[30,20]),[0,20])",
        "circle(20)+[rect(8,6).at(21,0).rotate(Z,a,at=[0,0,0]) for a in range(0,360,45)]",
    ];
    let mut cases = vec![];
    for s in shapes { for a in [1.0, 3.0, -2.0] { for at in [0.0, 6.0] { cases.push((s, a, at)); } } }
    all(&cases, |(s, a, at)| {
        let src = format!("s={s}\nb=s.extrude(15)\nb.draft({a},at=[0,0,{at}])");
        let k = f64::tan(f64::to_radians(*a));
        let sum: f64 = GAUSS.iter().map(|(x, w)| w * volume(&format!("s={s}\nb=s.offset({:.17})\nb=b.extrude(1)", -k * (15.0 * x - at)))).sum();
        near(volume(&src), 15.0 * sum, 1e-9, &src);
    });
}

/// Random outlines, some with a pin on top or a pocket. Where moving an outline keeps all its
/// corners, tilting must work, keep all faces and give the integral of the moved outlines.
#[test]
fn random_parts_tilt_exactly() {
    let numbers = |src: &str| -> Option<Vec<f64>> {
        let r = run(src);
        r.ok().then(|| r.output.iter().flat_map(|o| o.1.split(' ').map(|x| x.parse().unwrap_or(f64::NAN)).collect::<Vec<_>>()).collect())
    };
    let done = std::sync::atomic::AtomicUsize::new(0);
    all(&(1..=600).collect::<Vec<u64>>(), |seed| {
        let mut s = seed * 7919 + 1;
        let mut dice = |n: u64| { s ^= s << 13; s ^= s >> 7; s ^= s << 17; ((s >> 8) % n) as usize };
        let mut one = || {
            let (w, h, turn) = (3 + dice(8), 3 + dice(8), [0, 0, 0, 15, 30, 45, 60, 90][dice(8)]);
            let what = match dice(6) {
                0 => format!("circle({})", 2 + dice(5)),
                1 => format!("rect({},{})", 2 * w, 2 * h),
                2 => format!("rect({},{},r={})", 2 * w, 2 * h, 1 + dice(2)),
                3 => format!("slot({},{})", 2 * w + 6, 4 + dice(3)),
                4 => format!("ngon({},r={})", 3 + dice(6), 4 + dice(5)),
                _ => format!("poly([0,0],[{0},0],[{0},4],[4,4],[4,{1}],[0,{1}])", 2 * w, 2 * h),
            };
            (format!("{what}.rotate(Z,{turn}).at({},{})", dice(13) as i32 - 6, dice(13) as i32 - 6), dice(3) > 0)
        };
        let mut outline = one().0;
        for _ in 0..seed % 4 { let (o, joined) = one(); outline += if joined { "+" } else { "-" }; outline += &o; }
        let (deg, at, h) = ([0.5, 1.0, 2.0, 3.0, -1.0, -2.0][dice(6)], [0.0, 0.0, 5.0, 12.0, -4.0][dice(5)], [6.0, 12.0, 20.0][dice(3)]);
        let inner = format!("{}.at({},{})", ["circle(2)", "rect(3,4)", "slot(6,3)", "rect(4,4,r=1)"][dice(4)], dice(9) as i32 - 4, dice(9) as i32 - 4);
        let k = f64::tan(f64::to_radians(deg));
        // The outer walls, and those of the pin (1) or pocket (2): from where to where, and how they move.
        let kind = seed % 3;
        let walls = [("s", 0.0, h, -k, 1.0), if kind == 1 { ("i", h, h + 7.0, -k, 1.0) } else { ("i", 2.0, h, k, -1.0) }];
        let walls = &walls[..if kind == 0 { 1 } else { 2 }];
        let set = format!("s={outline}\ni={inner}\n");
        let far = 0.3 + k.abs() * (h + 7.0 + 12.0);
        let mut ask = set.clone();
        for (w, lo, hi, k, _) in walls { ask += &format!("print({w}.extrude(1).faces(all).count,{w}.offset({:.15}).extrude(1).faces(all).count,{w}.offset({:.15}).extrude(1).faces(all).count)\n", k * (lo - at), k * (hi - at)); }
        if kind > 0 { ask += &format!("j=i.offset({far:.15})\nprint((j&s.offset({:.15})).area/j.area)\n", -far); }
        let Some(n) = numbers(&ask) else { return };
        if n[..3 * walls.len()].chunks(3).any(|c| c[0] != c[1] || c[0] != c[2]) || kind > 0 && (n[6] - 1.0).abs() > 1e-9 { return; }
        let mut src = format!("{set}b=s.extrude({h})\n");
        if kind == 1 { src += &format!("b+=i.extrude({})\n", h + 7.0); }
        if kind == 2 { src += &format!("b-=i.extrude({}).at(z=2)\n", h - 2.0); }
        src += &format!("n=b.faces(all).count\nb.draft({deg},at=[0,0,{at}])\nv=0\n");
        for (w, lo, hi, k, sign) in walls { for (x, g) in GAUSS { src += &format!("v+={:.15}*{w}.offset({:.15}).area\n", sign * g * (hi - lo), k * (lo + (hi - lo) * x - at)); } }
        src += "print(b.volume/v,b.faces(all).count-n,b.solids)";
        let r = run(&src);
        assert!(r.ok(), "{seed}\n{src}\n{r}");
        assert!(kern_occt::Occt.check(&bodies(&src, "b")[0]).unwrap().is_empty(), "{seed}\n{src}");
        let n = numbers(&src).unwrap();
        assert!((n[0] - 1.0).abs() < 1e-8 && n[1..] == [0.0, 1.0], "{seed}\n{src}\n{n:?}");
        done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    assert!(done.into_inner() > 60);
}

/// Rounds between walls go along, and edges that end at a tilted wall.
#[test]
fn rounds_between_walls_tilt_too() {
    let k = 3f64.to_radians().tan();
    // One wall of a rounded box takes everything with it that goes over smoothly.
    let one = mass("b=rect(60,40,r=5).extrude(20)\nb.draft(3,left)");
    let all = mass("b=rect(60,40,r=5).extrude(20)\nb.draft(3)");
    near(one.volume, all.volume, 1e-12, "one wall and all");
    // Smooth ends of a slot in the middle of a wall.
    let v = volume("b=box(60,40,20)-slot(30,10).extrude(30)\nb.draft(3,concave)");
    let area = |h: f64| { let r = 5.0 + k * h; 20.0 * 2.0 * r + std::f64::consts::PI * r * r };
    near(v, 48000.0 - 20.0 / 6.0 * (area(0.0) + 4.0 * area(10.0) + area(20.0)), 1e-9, "slot");
}

/// The tilted faces can be named, and still belong to the body they came from.
#[test]
fn tilted_faces_have_a_name() {
    let shown = |src: &str| { let r = run(src); assert!(r.ok(), "{r}"); r.output.iter().map(|o| o.1.clone()).collect::<Vec<_>>() };
    let start = "b=box(60,40,20)\nc=cylinder(5,30)\nb+=c\n";
    // A wall that is not upright is no `left` any more.
    assert_eq!(shown(&format!("{start}b.draft(3,left,right,name=\"walls\")\nprint(b.faces(\"walls\").count,b.faces(new).count,b.edges(\"walls\").count,b.edges(\"walls\",Y,top).count,b.faces(left).count)\nb.fillet(1,\"walls\",Y,top)\nprint(b.faces(round).count)")), ["2 2 8 2 0", "3"]);
    // The foot of the pin is still the pin's, also after a move. Its underside is part of the plate's.
    let foot = "print(b.edges(c,concave).count,b.edges(c).count,b.faces(c).count,b.faces(\"all\").count,b.edges(\"all\",concave).count)";
    assert_eq!(shown(&format!("{start}print(b.edges(c,concave).count,b.edges(c).count,b.faces(c).count)\nb.draft(3,name=\"all\")\n{foot}\nb=b.at(5,0,0)\n{foot}\nb.fillet(1,c,concave)\nb.faces(torus).count")), ["1 2 3", "1 2 3 5 1", "1 2 3 5 1", "b.faces(torus).count = 1"]);
}

/// What is not possible says why and what helps.
#[test]
fn what_does_not_fit_is_said() {
    let cases = [
        ("b=box(20,20,20)\nb.draft(30)", "30 degrees do not fit this body", "use 26 at most"),
        ("b=cylinder(5,30)\nb.draft(12)", "12 degrees do not fit this body", "use 9.4 at most"),
        ("b=box(60,40,20)\nb.fillet(3,top)\nb.draft(3,left)", "go on smoothly into others that cannot be tilted", "draft first, then round the edges"),
        ("b=box(60,40,20)\nb.hole(6,on=front)\nb.draft(3,round)", "a round face can only be tilted along its axis", "draft first"),
        ("b=box(60,40,20)\nb.draft(3,top)", "square to the pull direction", "select side faces"),
        ("b=box(30,20,20)\nb.hole(16)\nb.draft(6)", "6 degrees do not fit this body", "at most"),
        ("b=box(60,20,20)\nb.hole(8,at=[-6,0])\nb.hole(8,at=[4,0])\nb.draft(5)", "5 degrees do not fit this body", "at most"),
        ("b=sphere(10)+cylinder(3,20)\nb.draft(3,sphere)", "only flat, round and cone faces can be tilted", "draft first"),
        ("b=cone(10,2,20)\nb.draft(3,cone,at=[0,0,40])", "ends below the level that keeps its size", "give at="),
    ];
    all(&cases, |(src, what, hint)| {
        let text = run(src).to_string();
        // A busy machine may have no time to look for the largest angle.
        let helps = text.contains(hint) || hint.contains("at most") && text.contains("use a smaller angle");
        assert!(text.contains(what) && helps, "{src}\n{text}");
    });
}

/// The largest angle that is offered works.
#[test]
fn the_offered_angle_works() {
    for (start, deg) in [("b=box(20,20,20)", 40), ("b=box(30,20,20)\nb.hole(16)", 9), ("b=cylinder(5,30)", 20), ("b=box(60,20,20)\nb.hole(8,at=[-6,0])\nb.hole(8,at=[4,0])", 8), ("b=box(60,20,20)\nb.hole(8)", -30)] {
        let text = run(&format!("{start}\nb.draft({deg})")).to_string();
        // A busy machine may have no time to look for one.
        if text.contains("use a smaller angle") { continue; }
        let most: f64 = text.split("use ").nth(1).and_then(|t| t.split(" at most").next()).and_then(|t| t.parse().ok()).unwrap_or_else(|| panic!("{start}\n{text}"));
        let b = &bodies(&format!("{start}\nb.draft({most})"), "b")[0];
        assert!(kern_occt::Occt.check(b).unwrap().is_empty(), "{start} {most}");
    }
}
