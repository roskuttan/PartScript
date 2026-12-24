mod common;
use common::*;

/// A plate with a boss on top, a pocket, two holes and rounded corners.
const PART: &str = "plate=box(80,60,10)
plate.fillet(5,Z,name=\"corner\")
boss=cylinder(12,20).at(-20,0,10)
pocket=box(20,20,4).at(20,0,6)
b=plate+boss-pocket
b.hole(6,at=[[30,20],[30,-20]],on=plate,name=\"mount\")
";

fn sel(s: &str) -> String { out(&format!("{PART}b.{s}")).pop().unwrap().split_once(": ").unwrap().1.to_string() }
fn fails(s: &str) -> String { errors(&format!("{PART}b.{s}")).join("\n") }

#[test]
fn sides_and_levels() {
    assert_eq!(sel("faces(top)"), "1 face: 1 flat Z");
    assert_eq!(sel("edges(top)"), "1 edge: 1 circle r 12");
    // The pocket's rim borders the plate's top face too.
    assert_eq!(sel("edges(plate,top,line)"), "8 edges: 2 line X len 20, 2 line X len 80, 2 line Y len 20, 2 line Y len 60");
    assert_eq!(sel("edges(plate,top,line,not pocket)"), "4 edges: 2 line X len 80, 2 line Y len 60");
    assert_eq!(sel("faces(right)"), "1 face: 1 flat X");
    assert_eq!(sel("faces(left,right)"), "2 faces: 1 flat -X, 1 flat X");
    assert_eq!(sel("edges(right,Z)"), "2 edges: 2 line Z len 10");
    // The pocket's floor faces up; it is still the pocket's bottom.
    assert_eq!(sel("faces(pocket,bottom)"), "1 face: 1 flat Z");
    assert_eq!(sel("faces(z=6)"), "1 face: 1 flat Z");
    assert_eq!(sel("faces(facing(Z))"), "3 faces: 3 flat Z");
    assert_eq!(sel("faces(facing(Z),z=[5,10])"), "2 faces: 2 flat Z");
}

#[test]
fn features() {
    assert_eq!(sel("faces(\"mount\")"), "2 faces: 2 round r 3 concave");
    assert_eq!(sel("faces(new)"), sel("faces(\"mount\")"));
    assert_eq!(sel("edges(\"mount\",top)"), "2 edges: 2 circle r 3");
    assert_eq!(sel("faces(\"corner\")"), "4 faces: 4 round r 5");
    assert_eq!(sel("edges(boss,concave)"), "1 edge: 1 circle r 12");
    assert_eq!(sel("faces(boss,round)"), "1 face: 1 round r 12");
    assert_eq!(sel("faces(boss,\"mount\")"), "4 faces: 2 round r 3 concave, 1 flat Z, 1 round r 12");
    assert_eq!(sel("faces(plate,not \"corner\",flat)"), "6 faces: 1 flat -X, 1 flat -Y, 1 flat -Z, 1 flat X, 1 flat Y, 1 flat Z");
}

#[test]
fn kinds_sizes_and_logic() {
    assert_eq!(sel("faces(round,r=3)"), "2 faces: 2 round r 3 concave");
    assert_eq!(sel("faces(round,d=[5,7])"), "2 faces: 2 round r 3 concave");
    assert_eq!(sel("faces(round,convex,r=12)"), "1 face: 1 round r 12");
    assert_eq!(sel("edges(line,len=80)"), "4 edges: 4 line X len 80");
    assert_eq!(sel("edges(X,Y,len=[60,80])"), "8 edges: 4 line X len 80, 4 line Y len 60");
    assert_eq!(sel("edges(top or bottom,line)"), "4 edges: 2 line X len 80, 2 line Y len 60");
    assert_eq!(sel("edges(bottom and circle)"), "2 edges: 2 circle r 3");
    assert_eq!(sel("edges(circle,near(-20,0,30))"), "1 edge: 1 circle r 12");
    let all = sel("faces()");
    assert_eq!(sel(&format!("faces(n={})", all.split(' ').next().unwrap())), all);
}

#[test]
fn a_corner_edge_needs_and() {
    assert_eq!(out("b=box(1,2,3)\nb.edges(top and right)\nb.edges(top,right)"), ["b.edges(top and right): 1 edge: 1 line Y len 2", "b.edges(top,right): 7 edges: 4 line Y len 2, 2 line X len 1, 2 line Z len 3".replace("7 edges: 4 line Y len 2", "7 edges: 3 line Y len 2").as_str()]);
}

#[test]
fn names_survive_moves_and_copies() {
    let s = "pin=cylinder(2,10)
b=box(40,40,5)
b+=[pin.at(10),pin.at(-10)]
one=cylinder(1,20).at(0,10)
b-=one
b.rotate(X,90)
b.at(100)
b.faces(pin,round)
b.faces(one,round)
b.faces(one.at(0),round)
ring=b.around(3)
u=union(ring)
u.faces(one,round)";
    assert_eq!(out(s), ["b.faces(pin,round): 2 faces: 2 round r 2", "b.faces(one,round): 1 face: 1 round r 1 concave", "b.faces(one.at(0),round): 1 face: 1 round r 1 concave", "u.faces(one,round): 3 faces: 3 round r 1 concave"]);
}

#[test]
fn a_miss_lists_what_exists() {
    assert_eq!(fails("fillet(1,\"mount\",line)"), "7: fillet: no edges match `\"mount\",line` | choose from: that feature has 4 circle r 3");
    assert_eq!(fails("faces(top,round)"), "7: faces: no faces match `top,round` | choose from: the body has 4 round r 5, 3 flat Z, 2 flat -X, 2 flat -Y, 2 flat X, 2 flat Y, ...");
    assert_eq!(fails("edges(circle,near(30,0,10)).fillet(1)"), "7: fillet: `circle,near(30,0,10)` is ambiguous: 2 edges are equally near | move the point or add a selector; they are circle r 3 at [30,20,10], circle r 3 at [30,-20,10]");
    assert_eq!(fails("edges(top,n=2)"), "7: edges: `top,n=2` matches 1 edge, not 2 | narrow it, or change n; matched circle r 12 at [-20,0,30]");
    assert_eq!(fails("faces(\"rim\")"), "7: no feature is named \"rim\" | known names: \"corner\", \"mount\"");
    assert_eq!(fails("faces(Z)"), "7: Z selects edges, not faces | write facing(Z), top or bottom");
    assert_eq!(fails("edges(\">Z\")"), "7: no feature is named \">Z\" | write top without quotes");
    assert_eq!(fails("fillet(1,box(1,1,1))"), "7: `box(1,1,1)` names a body that is not part of this one | add it with + or cut it with - first, then select");
}

#[test]
fn counting_nothing_is_not_an_error() { assert_eq!(out("b=box(1,1,1)\nprint(b.faces(round).count,len(b.edges(Z)))"), ["0 4"]); }
