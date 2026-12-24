//! Moved faces and walls: exact against bodies built in another way, and against the law that
//! a body grows by its area times the distance.
use crate::common::*;
use std::f64::consts::PI;

/// Each face moves with speed 1, so the volume changes with the speed of the area.
#[test]
fn a_body_grows_by_its_area() {
    // Script, distance, and where on the way faces vanish: the area has a kink there.
    let cases: Vec<(&str, f64, Vec<f64>)> = vec![
        ("b=box(30,30,10)", 2.0, vec![]),
        ("b=box(30,30,10)", -4.0, vec![]),
        ("b=cylinder(10,20)", -4.0, vec![]),
        ("b=cone(10,5,20)", 3.0, vec![]),
        ("b=cone(10,5,20)", -2.0, vec![]),
        ("b=cone(10,0,20)", 1.0, vec![]),
        ("b=cone(10,0,20)", -1.0, vec![]),
        ("b=sphere(10)", -3.0, vec![]),
        ("b=torus(10,3)", -2.0, vec![]),
        ("b=torus(10,3)", 2.0, vec![]),
        ("b=ngon(5,r=10).extrude([2,1,12])", -1.0, vec![]),
        ("b=box(30,30,10)\nb.hole(4)", -1.0, vec![]),
        ("b=box(30,30,10)\nb.hole(4)", 1.0, vec![]),
        ("b=box(30,30,10)\nb.hole(4)", 3.0, vec![2.0]),
        ("b=box(30,30,10)\nb.hole(4,depth=6)", -1.5, vec![]),
        ("b=box(30,30,10)\nb.hole(4,depth=6)", 1.0, vec![]),
        ("b=box(30,30,10)\nb.hole(4,depth=6)", 3.0, vec![2.0]),
        ("b=box(30,30,10)\nb.hole(4,cbore=[6,3])", -0.5, vec![]),
        ("b=box(30,30,10)\nb.hole(4,cbore=[6,3])", 0.5, vec![]),
        ("b=box(30,30,10)\nb.hole(4,csink=[8,90])", -0.5, vec![]),
        ("b=box(30,30,10)\nb.hole(4,csink=[8,90])", 0.5, vec![]),
        ("b=box(30,30,10)\nb.hole(4,depth=6,csink=[8,90])", -0.5, vec![]),
        ("b=box(30,30,10)\nb.chamfer(1,top)", -1.0, vec![]),
        ("b=box(30,30,10)\nb.chamfer(1,top)", 1.0, vec![]),
        ("b=box(30,30,10)\nb.chamfer(1,top,d2=2,on=top)", -0.5, vec![]),
        ("b=cylinder(10,20)\nb.chamfer(1,top)", -1.0, vec![]),
        ("b=cylinder(10,20)\nb.chamfer(1,top)", -2.5, vec![1.0 / (2.0 - 2f64.sqrt())]),
        ("b=box(30,30,10)\nb.chamfer(1,top)", -2.5, vec![1.0 / (2.0 - 2f64.sqrt())]),
        ("b=box(30,30,10)\nb.chamfer(1,Z)", -2.5, vec![1.0 / (2.0 - 2f64.sqrt())]),
        ("b=box(30,30,10)\nb.fillet(2,Z)", -1.0, vec![]),
        ("b=box(30,30,10)\nb.fillet(2,Z)", 1.0, vec![]),
        ("b=box(30,30,10)\nb.fillet(2,Z)", -3.0, vec![2.0]),
        ("b=box(30,30,10)\nb.fillet(2)", -1.0, vec![]),
        ("b=box(30,30,10)\nb.fillet(2)", 1.0, vec![]),
        ("b=box(30,30,10)\nb.fillet(2)", -3.0, vec![2.0]),
        ("b=box(30,30,10)\nb.fillet(2,Z)\nb.fillet(1,top)", -0.5, vec![]),
        ("b=box(30,30,10)\nb.fillet(2,Z)\nb.fillet(1,top)", 0.5, vec![]),
        ("b=box(30,30,10)\nb.fillet(2,Z)\nb.fillet(1,top)", -1.5, vec![1.0]),
        ("b=box(30,30,10)\nb.fillet(2,Z)\nb.fillet(1,top)", -2.5, vec![1.0, 2.0]),
        ("b=cylinder(10,20)\nb.fillet(3,top)", -1.0, vec![]),
        ("b=cylinder(10,20)\nb.fillet(3,top)", 1.0, vec![]),
        ("b=cylinder(10,20)\nb.fillet(3,top)", -4.0, vec![3.0]),
        ("b=box(30,30,10)+cylinder(5,20)", -1.0, vec![]),
        ("b=box(30,30,10)+cylinder(5,20)", 1.0, vec![]),
        ("b=box(30,30,10)+cylinder(2,20)", -3.0, vec![2.0]),
        ("b=(box(30,30,10)+cylinder(5,20)).fillet(2,concave)", -1.0, vec![]),
        ("b=(box(30,30,10)+cylinder(5,20)).fillet(2,concave)", 1.0, vec![]),
        ("b=(box(30,30,10)+cylinder(5,20)).fillet(2,concave)", 3.0, vec![2.0]),
        ("b=box(30,20,10)+box(10,10,25)", -1.0, vec![]),
        ("b=box(30,20,10)+box(10,10,25)", 1.0, vec![]),
        ("b=box(30,20,10)+box(2,10,25)", -2.0, vec![1.0]),
        ("b=box(30,30,10)-cylinder(5,20)", 1.0, vec![]),
        ("b=box(30,30,20)+cylinder(6,40).rotate(Y,90).at(0,0,10)", 0.5, vec![]),
        ("b=box(30,30,20)+cylinder(6,40).rotate(Y,90).at(0,0,10)", -0.5, vec![]),
        ("b=cylinder(10,30)+cylinder(5,20).rotate(Y,90).at(0,0,15)", -0.7, vec![]),
        ("b=cylinder(10,30)+cylinder(5,20).rotate(Y,90).at(0,0,15)", 0.7, vec![]),
        ("b=cylinder(10,30)-cylinder(4,40).rotate(Y,90).at(-20,0,15)", 0.7, vec![]),
        ("b=cylinder(10,30)&box(30,30,30).rotate(Y,20)", -0.7, vec![]),
        ("b=box(20,20,20).draft(5,left,right,front,back)", -1.5, vec![]),
        ("b=box(20,20,20)&sphere(12).at(0,0,10)", -0.5, vec![]),
        ("b=(circle(5)-circle(3)).sweep(path([0,0,0],[0,0,20],[30,0,20],r=8))", 0.5, vec![]),
        ("b=(circle(5)-circle(3)).sweep(path([0,0,0],[0,0,20],[30,0,20],r=8))", -0.5, vec![]),
        ("b=box(30,30,10)\nb.fillet(2,Z)\nb.hole(4,at=grid(2,2,15,15),depth=5)", -0.5, vec![]),
        // Free-form faces, with sharp and smooth edges.
        ("b=loft(rect(20,20),circle(8).at(0,0,30))", -0.5, vec![]),
        ("b=loft(rect(20,20),circle(8).at(0,0,30))", 0.5, vec![]),
        ("b=loft(rect(20,20,r=3),rect(12,12,r=3).at(0,0,15),rect(20,20,r=3).at(0,0,30))", -0.5, vec![]),
        ("b=loft(circle(10),circle(5).at(0,0,15),circle(9).at(0,0,30))", -0.7, vec![]),
        ("b=loft(rect(20,20),rect(20,20).rotate(Z,45).at(0,0,30))", 0.5, vec![]),
        ("b=loft(ngon(6,r=10),circle(6).at(0,0,20))", -0.5, vec![]),
        ("b=poly([0,0],[30,0],spline([35,10],[30,20]),[0,20]).extrude(10)", -1.0, vec![]),
        ("b=poly([5,0],spline([12,10],[6,20]),[0,20],[0,0]).revolve()", 0.5, vec![]),
        ("b=ellipse(10,5).extrude(10)", -0.5, vec![]),
        ("b=circle(2).sweep(path([0,0,0],spline([10,0,20],[0,0,40],[10,10,60])))", 0.5, vec![]),
        ("b=circle(1).sweep(helix(10,5,4))", 0.5, vec![]),
        ("b=rect(6,6).sweep(helix(20,10,2))", -0.5, vec![]),
        ("b=box(30,30,10)+loft(circle(6),rect(6,6).at(0,0,20)).at(z=5)", 0.5, vec![]),
    ];
    all(&cases, |(src, d, kinks)| {
        let mut cuts = vec![0.0];
        cuts.extend(kinks.iter().map(|k| k / d.abs()));
        cuts.push(1.0);
        let start = volume(src);
        let end = volume(&format!("{src}\nb.offset({d})"));
        let mut grown = 0.0;
        for w in cuts.windows(2) { for (x, g) in GAUSS { let t = w[0] + (w[1] - w[0]) * x; grown += g * (w[1] - w[0]) * d * mass(&format!("{src}\nb.offset({})", d * t)).area; } }
        near(end - start, grown, 1e-7, &format!("{src}\nb.offset({d})"));
    });
}

/// The same body, once hollowed and once put together.
#[test]
fn walls_are_exact() {
    let cases: Vec<(&str, f64)> = vec![
        ("b=box(30,20,10)\nb.shell(1,top)", 6000.0 - 28.0 * 18.0 * 9.0),
        ("b=box(30,20,10)\nb.shell(1)", 6000.0 - 28.0 * 18.0 * 8.0),
        ("b=box(30,20,10)\nb.shell(1,top,bottom)", 6000.0 - 28.0 * 18.0 * 10.0),
        ("b=box(30,20,10)\nb.shell(1,top,front)", 6000.0 - 28.0 * 19.0 * 9.0),
        ("b=box(30,20,10)\nb.shell(1,top,front,right)", 6000.0 - 29.0 * 19.0 * 9.0),
        ("b=box(30,20,10)\nb.shell(1,left,front,right)", 6000.0 - 30.0 * 19.0 * 8.0),
        ("b=cylinder(10,20)\nb.shell(1,top)", PI * (2000.0 - 81.0 * 19.0)),
        ("b=cylinder(10,20)\nb.shell(1,top,bottom)", PI * (2000.0 - 81.0 * 20.0)),
        ("b=cylinder(10,20)\nb.shell(1)", PI * (2000.0 - 81.0 * 18.0)),
        ("b=sphere(10)\nb.shell(1)", 4.0 / 3.0 * PI * (1000.0 - 729.0)),
        ("b=torus(10,3)\nb.shell(1)", 2.0 * PI * PI * 10.0 * (9.0 - 4.0)),
        ("b=box(30,30,10)\nb.fillet(2,Z)\nb.shell(1,top)", (900.0 - 4.0 * (4.0 - PI)) * 10.0 - (784.0 - (4.0 - PI)) * 9.0),
        // The rounds are thinner than the wall: sharp inside.
        ("b=box(30,30,10)\nb.fillet(2,Z)\nb.shell(3,top)", (900.0 - 4.0 * (4.0 - PI)) * 10.0 - 576.0 * 7.0),
        ("b=box(30,30,10)\nb.fillet(2,Z)\nb.shell(2,top)", (900.0 - 4.0 * (4.0 - PI)) * 10.0 - 676.0 * 8.0),
        // Holes and bosses.
        ("b=box(30,30,10)\nb.hole(4)\nb.shell(1,top)", 9000.0 - 40.0 * PI - (784.0 - 9.0 * PI) * 9.0),
        ("b=box(30,30,20)\nb.hole(4,depth=10)\nb.shell(1,bottom)", 18000.0 - 40.0 * PI - (784.0 * 19.0 - 9.0 * PI * 10.0)),
        ("b=box(30,30,10)+cylinder(5,20)\nb.shell(1,bottom)", 9000.0 + 250.0 * PI - (784.0 * 9.0 + 16.0 * PI * 10.0)),
        ("b=box(30,30,10)+cylinder(5,20)\nb.shell(1)", 9000.0 + 250.0 * PI - (784.0 * 8.0 + 16.0 * PI * 10.0)),
        // Too thin to be hollow.
        ("b=box(30,30,10)+cylinder(1.5,30)\nb.shell(2,bottom)", 9000.0 + 45.0 * PI - 26.0 * 26.0 * 8.0),
        ("b=box(30,30,10)+box(3,20,20)\nb.shell(2,bottom)", 9000.0 + 600.0 - 26.0 * 26.0 * 8.0),
        ("b=box(30,30,10)+[cylinder(1.5,30).at(p) for p in grid(3,3,8)]\nb.shell(2,bottom)", 9000.0 + 9.0 * 45.0 * PI - 26.0 * 26.0 * 8.0),
        ("b=box(30,20,10)+box(10,10,25)\nb.shell(1,bottom)", 6000.0 + 1500.0 - (28.0 * 18.0 * 9.0 + 64.0 * 15.0)),
        ("b=box(30,20,10)+box(10,10,25)\nb.shell(1,bottom,top)", 6000.0 + 1500.0 - (28.0 * 18.0 * 9.0 + 64.0 * 16.0)),
        // An L: the wall follows the inside corner.
        ("b=poly([0,0],[30,0],[30,10],[10,10],[10,30],[0,30]).extrude(10)\nb.shell(1,top)", 5000.0 - (28.0 * 8.0 + 8.0 * 20.0) * 9.0),
        // A round that is thicker than the wall at the opening: cut straight through.
        ("b=cylinder(10,20)\nb.fillet(2,top)\nb.shell(1,top)", { let v = |r: f64, f: f64, h: f64| PI * r * r * h - 2.0 * PI * ((r - f) * f * f * (1.0 - PI / 4.0) + f * f * f / 6.0); v(10.0, 2.0, 20.0) - v(9.0, 1.0, 18.0) - 64.0 * PI }),
        ("b=box(30,20,10)\nb.fillet(2,Z)\nb.fillet(2,bottom)\nb.shell(1,top)", { let v = |r: f64, h: f64| { let (a, b) = (26.0, 16.0); (a * b + 2.0 * (a + b) * r + PI * r * r) * (h - r) + a * b * r + (a + b) * PI * r * r / 2.0 + 2.0 * PI * r * r * r / 3.0 }; v(2.0, 10.0) - v(1.0, 9.0) }),
        ("b=box(30,20,10)\nb.chamfer(1,Z)\nb.shell(1,top)", 5980.0 - 9.0 * (504.0 - 2.0 * (2f64.sqrt() - 1.0).powi(2))),
    ];
    all(&cases, |(src, v)| near(volume(src), *v, 1e-9, src));
}

/// A closed wall is the body without the same body made smaller.
#[test]
fn a_wall_and_its_core_fill_the_body() {
    let cases = [
        ("b=loft(rect(20,20),circle(8).at(0,0,30))", 0.5),
        ("b=loft(rect(20,20,r=3),rect(12,12,r=3).at(0,0,15),rect(20,20,r=3).at(0,0,30))", 1.0),
        ("b=circle(1).sweep(helix(10,5,4))", 0.3),
        ("b=box(30,30,10)+loft(circle(6),rect(6,6).at(0,0,20)).at(z=5)", 0.5),
        ("b=box(30,20,10)+box(10,10,25)\nb.fillet(2,concave)\nb.fillet(1,Z)", 0.8),
    ];
    all(&cases, |(src, t)| {
        let v = |more: &str| volume(&format!("{src}{more}"));
        near(v(&format!("\nb.shell({t})")) + v(&format!("\nb.offset({})", -t)), v(""), 1e-12, src);
    });
}

#[test]
fn a_wall_that_does_not_fit_says_how_thick_it_may_be() {
    let cases = [
        ("b=box(30,30,10)\nb.shell(12,top)", "use a wall of at most 9.9"),
        ("b=box(30,30,10)\nb.offset(-6)", "use -4.9"),
        ("b=sphere(5)\nb.shell(5)", "use a wall of at most 4.9"),
        // Only two loose plates would be left.
        ("b=box(30,20,10)\nb.shell(1,left,front,right,back)", "keep a face closed that joins them"),
    ];
    all(&cases, |(src, hint)| {
        let r = run(src);
        let text = r.to_string();
        assert!(!r.ok() && text.contains(hint), "{src}\n{text}");
    });
}
