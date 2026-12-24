mod common;
use common::*;
use kern_script::{Options, Recorder, Report, Runner, Solid, Talk};

#[test]
fn arithmetic_and_lists() {
    let cases = [
        ("1+2*3**2", "19"), ("-2**2", "-4"), ("7//2", "3"), ("-7%3", "2"), ("7/2", "3.5"), ("2**-1", "0.5"),
        ("1in", "25.4"), ("5cm", "50"), ("90deg", "90"), ("sin(30)", "0.5"), ("cos(90)", "0"), ("atan2(1,1)", "45"), ("asin(1)", "90"),
        ("sqrt(16)", "4"), ("round(2.567,1)", "2.6"), ("int(-3.7)", "-3"), ("min(3,[1,2])", "1"), ("max([1,5])", "5"), ("sum([1,2,3])", "6"),
        ("len([1,2,3])", "3"), ("range(3)", "[0,1,2]"), ("range(1,2,0.25)", "[1,1.25,1.5,1.75]"), ("range(0,1,0.1)[-1]", "0.9"), ("range(3,0,-1)", "[3,2,1]"),
        ("[1,2]+[3]", "[1,2,3]"), ("[1,2,3][1:]", "[2,3]"), ("[1,2,3][-1]", "3"), ("[x*y for x in [1,2] for y in [3,4] if x*y!=6]", "[3,4,8]"),
        ("zip([1,2],[3,4])", "[[1,3],[2,4]]"), ("enumerate([7,8])", "[[0,7],[1,8]]"), ("sorted([3,1,2])", "[1,2,3]"),
        ("1<2<3", "True"), ("1<2>3", "False"), ("0.1+0.2==0.3", "True"), ("2 in [1,2]", "True"), ("3 not in [1,2]", "True"), ("not 1==2 and True", "True"),
        ("4 if 1>2 else 5", "5"), ("grid(2,1,10)", "[[-5,0],[5,0]]"), ("ring(4,10)", "[[10,0],[0,10],[-10,0],[0,-10]]"), ("-Z", "[0,0,-1]"),
        ("\"a\"+\"b\"", "ab"), ("f\"{1/3:.2f} {{x}} {[1,2]}\"", "0.33 {x} [1,2]"), ("dist([0,0],[3,4])", "5"), ("hypot(3,4)", "5"), ("None", "None"),
        ("(1,2)", "[1,2]"), ("str(5)+\"mm\"", "5mm"), ("pi", "3.14159"), ("1e3", "1000"), ("1_000", "1000"),
    ];
    for (e, want) in cases { assert_eq!(out(&format!("x = {e}\nprint(x)")), [want], "{e}"); }
}

#[test]
fn control_flow_and_functions() {
    assert_eq!(out("t=0\nfor i in range(10):\n    if i==3: continue\n    if i==6: break\n    t+=i\nt"), ["t = 12"]);
    assert_eq!(out("def f(n): return 1 if n<2 else n*f(n-1)\nprint(f(6))"), ["720"]);
}

#[test]
fn variables_and_scopes() {
    assert_eq!(out("a,b=1,2\na,b=b,a\nprint(a,b)"), ["2 1"]);
    assert_eq!(out("k=3\ndef f(x):\n y=x*k\n return y\nprint(f(2))"), ["6"]);
    assert_eq!(out("l=[1,2]\nm=l\nl.append(3)\nl[0]=9\nprint(l,m)"), ["[9,2,3] [1,2]"]);
    assert_eq!(out("x=5\ny=[x for x in [1,2]]\nprint(x,y)"), ["5 [1,2]"]);
    assert_eq!(out("for i,p in enumerate(grid(2,1,4)): print(i,p[0])"), ["0 -2", "1 2"]);
    assert_eq!(out("def f(a,b,c=0): return [a,b,c]\nprint(f(b=1,2),f(1,c=5,2),box(d=1,2,3).size,box(4,4,4).fillet(name=\"q\",Z,1).faces(r=1,round).count)"), ["[2,1,0] [1,2,5] [2,1,3] 4"]);
    assert_eq!(out("print(1,\n  2, # note\n  3)"), ["1 2 3"]);
    assert_eq!(out("a=b=c=[1,2]\na.append(3)\nb=4\nprint(a,b,c)"), ["[1,2,3] 4 [1,2]"]);
    assert_eq!(out("def f():\n x=y=2;z=3\n x+=1\n return [x,y,z]\nprint(f())"), ["[3,2,3]"]);
}

#[test]
fn bodies_can_be_centred() {
    let cases = [
        ("box(4,6,8,center=True)", "[[-2,-3,-4],[2,3,4]]"), ("cylinder(2,10,center=True)", "[[-2,-2,-5],[2,2,5]]"), ("cylinder(d=4,h=10,center=True)", "[[-2,-2,-5],[2,2,5]]"),
        ("cylinder(2,10,center=False)", "[[-2,-2,0],[2,2,10]]"), ("cone(3,1,10,center=True)", "[[-3,-3,-5],[3,3,5]]"), ("cone(3,3,10,center=True)", "[[-3,-3,-5],[3,3,5]]"),
        ("cylinder(2,10,center=True).rotate(Y,90).at(z=7)", "[[-5,-2,5],[5,2,9]]"),
        ("cylinder(2,10,axis=X)", "[[0,-2,-2],[10,2,2]]"), ("cylinder(2,10,axis=-Y)", "[[-2,-10,-2],[2,0,2]]"), ("cylinder(2,10,axis=-Z)", "[[-2,-2,-10],[2,2,0]]"),
        ("cylinder(d=4,h=10,center=True,axis=Y)", "[[-2,-5,-2],[2,5,2]]"), ("cone(3,1,10,axis=[2,0,0])", "[[0,-3,-3],[10,3,3]]"), ("cone(3,3,10,axis=X,center=True)", "[[-5,-3,-3],[5,3,3]]"),
        ("torus(9,2,axis=X)", "[[-2,-11,-11],[2,11,11]]"), ("torus(9,2,axis=-Y).at(1)", "[[-10,-2,-11],[12,2,11]]"),
    ];
    for (b, want) in cases { assert_eq!(out(&format!("b={b}\nprint(b.box)")), [want], "{b}"); }
}

#[test]
fn points_move_like_bodies() {
    let cases = [
        ("ring(4,10).at(1,0,5)", "[[11,0,5],[1,10,5],[-9,0,5],[1,-10,5]]"), ("grid(2,1,10).at(1,2)", "[[-4,2],[6,2]]"), ("[3,4].at(z=2)", "[3,4,2]"),
        ("[10,0].rotate(Z,90)", "[0,10]"), ("[[1,2],[3,4]].mirror(X)", "[[-1,2],[-3,4]]"), ("[1,2,3].scale(2)", "[2,4,6]"), ("[10,0].around(4)", "[[10,0],[0,10],[-10,0],[0,-10]]"),
        ("grid(2,1,10).at([[0,0],[0,5]])", "[[[-5,0],[5,0]],[[-5,5],[5,5]]]"),
    ];
    for (e, want) in cases { assert_eq!(out(&format!("x={e}\nprint(x)")), [want], "{e}"); }
}

#[test]
fn what_a_body_answers_can_be_used_as_a_point() {
    let cases = [
        ("sphere(1).at(a.center).center", "[5,0,2]"), ("sphere(1).at(a.center,z=3).center", "[5,0,5]"), ("[s.center for s in sphere(1).at([p.center for p in [a,c]])]", "[[5,0,2],[0,7,1.5]]"),
        ("a.center.at(z=1)", "[5,0,3]"), ("dist(a.center,c.center)", "8.61684"), ("dist([0,0],c.center.at(z=-1.5))", "7"),
        ("hull([a.center,[0,0,2]],circle(1).at(0,0,2)).box", "[[-1,-1,2],[5,1,2]]"), ("hull(a.center,circle(1).at(0,0,2)).box", "[[-1,-1,2],[5,1,2]]"),
        ("a.edges(near(a.box[1]),Z).count", "1"), ("a.faces(near(a.center.at(z=9))).count", "1"), ("box(a.center,[9,9,9]).size", "[4,9,7]"), ("box(a.box[0],a.box[1]).size", "[4,4,4]"),
        ("circle(0.2).sweep(path([a.center,[5,0,20]])).solids", "1"), ("cylinder(1,5,axis=a.box[1].at(-7,-2)).size[2]", "5"), ("a.inside(a.center)", "True"),
        ("box(30,30,2).hole(1,at=[p.center for p in [a,c]]).faces(round).count", "2"), ("box(30,30,2).hole(1,at=a.center).faces(round).count", "1"),
    ];
    for (e, want) in cases { assert_eq!(out(&format!("a=box(4,4,4).at(5)\nc=cylinder(1,3).at(0,7)\nx={e}\nprint(x)")), [want], "{e}"); }
}

#[test]
fn selectors_take_the_signs_for_and_and_or() {
    let cases = [
        ("top&circle", "top and circle"), ("circle&z=5", "circle and z=5"), ("circle&z=5&r=2&convex", "circle and z=5 and r=2 and convex"), ("z=5&circle", "z=5 and circle"),
        ("top&right|bottom&left", "top and right or bottom and left"), ("circle&z=5|line&x=[-9,0]", "circle and z=5 or line and x=[-9,0]"), ("z=5&r=2", "z=5 and r=2"),
        ("(top|bottom)&circle", "(top or bottom) and circle"),
    ];
    for (a, b) in cases { assert_eq!(out(&format!("b=box(20,20,5)-cylinder(2,9)\nprint(b.edges({a}).count==b.edges({b}).count,b.edges({b}).count>0)")), ["True True"], "{a}"); }
    // Bodies keep their common part.
    assert_eq!(out("a=box(4,4,4)\nb=box(4,4,4).at(2)\nc=box(9,9,1)-(a&b)\nprint((a&b).size)"), ["[2,4,4]"]);
}

#[test]
fn a_shape_may_lie_where_its_path_starts() {
    let same = |a: &str, b: &str| assert_eq!(out(&format!("a={a}\nb={b}\nprint(a.volume==b.volume,a.box==b.box)")), ["True True"], "{a}");
    same("circle(1).at(10,0,0).sweep(helix(10,4,5))", "circle(1).sweep(helix(10,4,5))");
    same("rect(4,2).at(30,5).sweep(path([30,5,0],[30,5,20]))", "rect(4,2).sweep(path([30,5,0],[30,5,20]))");
}

#[test]
fn a_path_can_come_before_the_shape() {
    assert_eq!(out("p=helix(10,4,5)\na=circle(1).sweep(p)\nb=p.sweep(circle(1))\nprint(a.volume==b.volume,a.box==b.box,a.faces(all).count==b.faces(all).count)"), ["True True True"]);
}

#[test]
fn a_hull_goes_around_shapes_and_points() {
    let cases = [
        // The outline of a lever: two arcs and the tangents of both.
        ("a=hull(circle(12),circle(6).at(50,0))\nk=acos(6/50)\nprint(round(a.area-pi*(144*(180-k)+36*k)/180-18*sqrt(50**2-36),6),a.extrude(2).faces(all).count)", "0 6"),
        ("print(hull([0,0],[10,0],[10,5],[0,5],[3,3]).area)", "50"),
        ("print(hull([[0,0],[10,0],[10,5]],circle(1).at(2,2)).area)", "36.0182"),
        ("print(round(hull(circle(1).at(ring(6,10))).area-150*sqrt(3)-60-pi,6))", "0"),
        // Holes and dents go; the plane stays.
        ("print(hull(rect(20,20)-circle(5)-rect(9,9).at(8,0)).area)", "400"),
        ("print(hull(circle(3),circle(1).at(9,0)).on(XZ).box)", "[[-3,0,-3],[10,0,3]]"),
        ("print(hull(circle(3).on(XZ),circle(1).at(9,0).on(XZ),[0,0,7]).box)", "[[-3,0,-3],[10,0,7]]"),
    ];
    for (s, want) in cases { assert_eq!(out(s), [want], "{s}"); }
}

#[test]
fn arcs_go_on_smoothly() {
    assert_eq!(out("print(round(poly([-10,-4],[10,-4],arc([10,4]),[-10,4],arc([-10,-4])).area-160-16*pi,9))"), ["0"]);
    // The same bend in three ways.
    let bend = |p: &str| out(&format!("b=circle(2).sweep(path({p}))\nprint(b.volume,b.box,b.faces(all).count)")).remove(0);
    let want = bend("[0,0,0],[0,0,60],[50,0,60],r=30");
    for p in ["[0,0,0],[0,0,30],arc([30,0,60]),[50,0,60]", "[0,0,0],[0,0,30],arc([30,0,60],r=30),[50,0,60]", "[0,0,0],[0,0,30],arc([30-30*cos(45),0,30+30*sin(45)],[30,0,60]),[50,0,60]"] { assert_eq!(bend(p), want, "{p}"); }
}

/// The value of the last line is shown, whatever it is.
#[test]
fn the_last_line_is_shown() {
    assert!(out("b=box(2,2,2)\nc=box(2,2,2).at(1)\nb&c")[0].starts_with("b&c: volume 4,"));
    assert!(out("box(2,2,2).fillet(.5,Z)")[0].starts_with("box(2,2,2).fillet(.5,Z): volume"));
    assert!(out("rect(2,3)")[0].starts_with("rect(2,3) = 2D shape, area 6,"));
    // A change of a variable is still one, and shows nothing.
    assert_eq!(out("b=box(2,2,2)\nb.at(1)"), [""; 0]);
}

/// Parts are often joined to something else before they meet.
#[test]
fn only_pieces_that_stay_loose_are_named() {
    let mut runner = Runner::new(Recorder::default());
    let mut told = |src: &str| { let r = runner.run(src, &Options::default()); assert!(r.ok(), "{src}: {r}"); r.warnings.iter().map(|w| format!("{}: {}", w.line, w.msg)).collect::<Vec<_>>() };
    let two = "h=box(2,2,2)\nh+=box(2,2,2).at(9)\n";
    let none: [&str; 0] = [];
    for _ in 0..2 {
        assert_eq!(told(two), ["2: union: the joined bodies do not all touch: the result is 2 separate solids"]);
        assert_eq!(told(&format!("{two}h.volume\nh+=box(12,1,1).at(4)")), none);
        assert_eq!(told(&format!("{two}h.volume\nh+=box(1,1,1).at(20)")), ["4: union: the joined bodies do not all touch: the result is 3 separate solids"]);
        // As tools they need not touch each other.
        assert_eq!(told(&format!("{two}h.volume\nb=box(40,9,9)-h")), none);
        // Something else that is done to them settles nothing.
        assert_eq!(told(&format!("{two}h.at(3)\nh.volume")), ["2: union: the joined bodies do not all touch: the result is 2 separate solids"]);
    }
}

#[test]
fn a_rounded_width_across_flats_is_named() {
    let told = |s: &str| { let r = run(s); assert!(r.ok(), "{r}"); r.warnings.iter().map(|w| w.to_string()).collect::<Vec<_>>() };
    assert_eq!(told("a=ngon(6,r=8.083)"), ["line 1: ngon: r=8.083 looks like a rounded result for 14 across\n  fix: write ngon(6,across=14)"]);
    assert_eq!(told("def f(r): return ngon(8,r)\na=[f(5.412) for i in range(3)]"), ["line 1: ngon: r=5.412 looks like a rounded result for 10 across (called from line 2)\n  fix: write ngon(8,across=10)"]);
    for s in ["a=ngon(6,r=41)", "a=ngon(6,r=7/cos(30))", "a=ngon(6,r=7/0.8660254)", "a=ngon(6,across=14)", "a=ngon(6,r=8.1)", "a=ngon(5,r=6.18)", "a=ngon(6,r=8.01)"] { assert_eq!(told(s), [""; 0], "{s}"); }
}

/// Numbers that were calculated elsewhere and rounded are the most frequent reason for parts that
/// are not quite right.
#[test]
fn rounded_numbers_are_named() {
    let told = |s: &str| { let r = run(s); assert!(r.ok(), "{r}"); r.warnings.iter().map(|w| w.to_string()).collect::<Vec<_>>() };
    assert_eq!(told("a=box(9,9,9)\na=a.at(21.213,8.787)\na=a.at(8.787)"), ["line 2: 21.213 and 8.787 look like rounded results\n  fix: unless they were given, calculate them in the script, such as 30*sin(45) for 21.213"]);
    assert_eq!(told("a=box(9,9,9).at(20*sin(45),0.25)\n#14.142"), [""; 0]);
    // Two decimals prove nothing, but here they show in the result.
    let odd = "r=sqrt(18.33**2+8**2)\nb=box(2*r,9,9)\n";
    assert_eq!(told(&format!("{odd}b.volume")), [""; 0]);
    let said = |line| vec![format!("line {line}: the size in x is 39.99944, not quite 40\n  fix: calculate numbers such as 18.33 in the script instead of rounding them")];
    assert_eq!(told(&format!("{odd}b")), said(3));
    assert_eq!(told(&format!("{odd}b.volume\nexport(b,\"b.step\")")), said(4));
    assert_eq!(told("b=box(2*sqrt(18.3**2+8.1**2),9,9)\nb"), [""; 0]);
    assert_eq!(told(&format!("{odd}b-=box(1,1,1).at(99)\nb")), [vec!["line 3: cut: 1 of the cut bodies misses the part and cut nothing".to_string()], said(4)].concat());
    // It was told before.
    let (mut runner, mut talk) = (Runner::new(Recorder::default()), Talk::default());
    let mut send = |s: &str| { talk.send(s).unwrap(); let r = runner.go_on(&talk, &Options::default()); talk.ran(r.ok()); assert!(r.ok(), "{r}"); r.warnings.iter().map(|w| format!("{}: {}", w.line, w.msg)).collect::<Vec<_>>() };
    assert_eq!(send("b=box(9,9,21.213)\nb.volume"), ["1: 21.213 looks like a rounded result"]);
    assert_eq!(send("b.at(1)\nb.volume"), [""; 0]);
    assert_eq!(send("b.at(1)\nb.at(z=8.787)"), ["2: 8.787 looks like a rounded result"]);
    assert_eq!(send(&format!("c=b\n{odd}b")), ["4: the size in x is 39.99944, not quite 40"]);
}

/// What is sent next can use the variables of what ran before.
#[test]
fn a_script_goes_on_from_the_last_one() {
    let (mut runner, mut talk) = (Runner::new(Recorder::default()), Talk::default());
    fn ask(runner: &mut Runner<Recorder>, talk: &mut Talk) -> Report<Solid> { let r = runner.go_on(talk, &Options::default()); talk.ran(r.ok()); r }
    let shown = |r: &Report<Solid>| { assert!(r.ok(), "{r}"); r.output.iter().map(|(l, s)| format!("{l}: {s}")).collect::<Vec<_>>() };
    let mut send = |talk: &mut Talk, s: &str| { let on = talk.send(s).unwrap(); (on, ask(&mut runner, talk)) };
    let first = "b=box(10,10,10)\ndef f(r):\n c=box(9,9,9)\n c.fillet(r)\n return c\nprint(1)\nb.volume";
    let (on, r) = send(&mut talk, first);
    let (before, but) = (Some("goes on from the script before".to_string()), Some("goes on from what ran before the error".to_string()));
    assert_eq!((on, shown(&r)), (None, vec!["6: 1".into(), "7: b.volume = 1000".into()]));
    // Only what is new is printed, and lines are counted from its start.
    let (on, r) = send(&mut talk, "a=2\nb.hole(4)\nb.volume");
    assert_eq!((&on, shown(&r)), (&before, vec!["3: b.volume = 874.336".into()]));
    // An error in what ran before is quoted, because its line number would mean another line.
    let (on, r) = send(&mut talk, "x=1\ny=f(8)");
    assert_eq!(on, before);
    assert_eq!(r.errors.iter().map(|e| e.to_string()).collect::<Vec<_>>(), ["the earlier line `c.fillet(r)`: fillet: radius 8 is too large for an edge 9 long (called from line 2)\n  fix: use r of at most 4.5"]);
    // The good parts are still there, also if the one with the error did not need them.
    let (on, r) = send(&mut talk, "b.fillet(9,Z)");
    assert_eq!((on.as_deref(), r.errors[0].line, r.errors[0].msg.starts_with("fillet: radius 9")), (Some("uses `b` from an earlier script"), 1, true));
    let (on, r) = send(&mut talk, "print(f(1).volume<729,b.volume,a)");
    assert_eq!((on, shown(&r)), (but, vec!["1: True 874.336 2".into()]));
    // A change further up tells everything again that depends on it.
    talk.edit(&[("hole(4)", "hole(2)")]).unwrap();
    let r = ask(&mut runner, &mut talk);
    assert_eq!(shown(&r), ["0: b.volume = 968.584", "1: True 968.584 2"]);
    // Nothing of it is needed any more.
    let (on, r) = send_new(&mut runner, &mut talk, "b=box(1,1,1)\nb.volume");
    assert_eq!((on, shown(&r)), (None, vec!["2: b.volume = 1".into()]));
    // But it is not forgotten.
    let (on, r) = send_new(&mut runner, &mut talk, "print(f(1).volume<729,b.volume,a)");
    assert_eq!((on.as_deref(), shown(&r)), (Some("uses `a` and `f` from an earlier script"), vec!["1: True 1 2".into()]));
    fn send_new(runner: &mut Runner<Recorder>, talk: &mut Talk, s: &str) -> (Option<String>, Report<Solid>) { let on = talk.send(s).unwrap(); (on, ask(runner, talk)) }
}

/// The values are those that a notebook would have.
#[test]
fn scripts_see_the_latest_values() {
    let (mut runner, mut talk) = (Runner::new(Recorder::default()), Talk::default());
    let mut send = |s: &str| { talk.send(s).unwrap(); let r = runner.go_on(&talk, &Options::default()); talk.ran(r.ok()); assert!(r.ok(), "{r}"); r.output.into_iter().map(|o| o.1).collect::<Vec<_>>().join(" ") };
    send("h=10\nb=box(h,h,h)\nouter=box(4,4,4)\ninner=box(2,2,4)");
    send("h=20\nc=box(5,5,5)\ndef post(): return box(1,1,h)");
    send("b.at(z=1)");
    assert_eq!(send("c.at(z=h)\nprint(c.center[2],h)"), "22.5 20");
    assert_eq!(send("print(b.center[2],(outer-inner).volume)"), "6 48");
    send("h=30");
    assert_eq!(send("print(post().volume,c.center[2])"), "30 22.5");
}

/// Tilting a face makes it belong to one more step and takes it from none.
#[test]
fn a_tilted_face_keeps_its_body() {
    let src = "a=box(9,9,9)\nb=a.draft(3,left,name=\"d\")\nprint(b.faces(\"d\").count,b.edges(\"d\").count,b.faces(a).count,b.edges(a).count)\nc=b.at(1,0,0)\nprint(c.faces(\"d\").count,c.edges(\"d\").count,c.faces(a).count,c.edges(a).count,c.faces(b).count)";
    assert_eq!(out(src), ["1 4 6 12", "1 4 6 12 6"]);
}

/// Ways to write something that can only mean one thing.
#[test]
fn what_is_meant_is_clear() {
    let same = |a: &str, b: &str| assert_eq!(out(&format!("{a}\nprint(b.volume,b.area,b.box)")), out(&format!("{b}\nprint(b.volume,b.area,b.box)")), "{a}");
    same("b=None\nfor i in range(3):\n s=box(1,1,1).at(3*i)\n b=s if b is None else b+s", "b=box(1,1,1)+box(1,1,1).at(3)+box(1,1,1).at(6)");
    same("b=box(9,9,9)\nif b is not None: b.hole(2)", "b=box(9,9,9)\nb.hole(2)");
    // An indented block without its colon.
    same("b=box(9,9,9)\nfor i in [1,2]\n b.at(i)\nif b.volume>9\n b.hole(2)\nelse\n b.hole(3)", "b=box(9,9,9).at(3)\nb.hole(2)");
    same("def f(r)\n return cylinder(r,5)\nb=f(3)", "b=cylinder(3,5)");
    for sel in ["edges", "edges=all", "all", "edges=edges"] { same(&format!("b=box(9,9,9)\nb.chamfer(1,{sel})"), "b=box(9,9,9)\nb.chamfer(1)"); }
    same("b=box(9,9,9)\nb.fillet(1,edges=top,len=9)", "b=box(9,9,9)\nb.fillet(1,top,len=9)");
    same("b=box(9,9,9)\nb.shell(1,faces=top)", "b=box(9,9,9)\nb.shell(1,top)");
    // Drilling along an axis means from the side that it points to.
    for (dir, side) in [("X", "right"), ("-X", "left"), ("Y", "back"), ("-Y", "front"), ("Z", "top"), ("-Z", "bottom"), ("[2,0,0]", "right")] { same(&format!("b=box(9,8,7)\nb.hole(2,depth=3,on={dir})"), &format!("b=box(9,8,7)\nb.hole(2,depth=3,on={side})")); }
    same("b=box(9,8,7)\nb.hole(2,depth=3,side=left)", "b=box(9,8,7)\nb.hole(2,depth=3,on=left)");
    same("b=union(box(1,1,1).at(points=[[0,0],[5,0]]))", "b=union(box(1,1,1).at([[0,0],[5,0]]))");
    // Without faces, all that stand along the pull direction are tilted.
    for (pull, n) in [("", 4 + 1 + 3), (",pull=X", 4), (",pull=[1,1,0]", 2)] { assert_eq!(out(&format!("b=box(9,9,9)\nb.hole(2)\nb.fillet(1,Z,left,front)\nb.draft(3{pull})\nprint(b.faces(new).count)")), [n.to_string()], "{pull}"); }
}

/// Bodies with nothing in common make no body, but a question about it has an answer.
#[test]
fn the_volume_of_nothing_is_zero() {
    let s = "a=box(4,4,4)\nb=box(4,4,4).at(2)\nc=box(1,1,1).at(9)\n";
    assert_eq!(out(&format!("{s}print((a&b).volume,(a&c).volume,(a&[b,c]).volume()+1)\n(a&c).volume")), ["32 0 33", "(a&c).volume = 0"]);
    for bad in ["d=a&c\nd.volume", "(a&c).area", "d=a&c\nprint((a&c).volume)"] { let r = run(&format!("{s}{bad}")); assert!(r.errors.len() == 1 && r.errors[0].msg.contains("do not overlap"), "{bad}: {r}"); }
}

/// A correction without a new export leaves the old part in the file.
#[test]
fn a_file_that_is_out_of_date_is_named() {
    let dir = std::env::temp_dir().join(format!("kern-script-old-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let opt = Options { export_dir: Some(dir.clone()), ..Options::default() };
    let mut runner = Runner::new(Recorder::default());
    let mut told = |src: &str| { let r = runner.run(src, &opt); assert!(r.ok(), "{src}: {r}"); r.warnings.iter().map(|w| w.msg.clone()).collect::<Vec<_>>() };
    let none: [&str; 0] = [];
    assert_eq!(told("b=box(9,9,9)\nc=box(1,1,1)\nexport(b,\"b.step\")\nexport([c,b],\"two.step\")"), none);
    // Nothing changed, or something else is looked at.
    assert_eq!(told("b=box(9,9,9)\nprint(b.volume)"), none);
    assert_eq!(told("s=box(2,2,2)\ns"), none);
    assert_eq!(told("b=box(9,9,8)"), ["b.step still holds the earlier `b`", "two.step still holds the earlier `b`"]);
    assert_eq!(told("b=box(9,9,8)\nc=box(1,1,2)"), ["b.step still holds the earlier `b`", "two.step still holds the earlier `c` and `b`"]);
    // Variants of one part under several names are no mistake.
    assert_eq!(told("b=box(9,9,8)\nexport(b,\"low.step\")"), none);
    assert_eq!(told("b=box(9,9,8)\nc=box(1,1,1)\nexport(b,\"B.step\")\nexport([c,b],\"two.step\")"), none);
    assert_eq!(told("b=box(9,9,8)"), none);
    // Part of an expression: what counts is the variable.
    assert_eq!(told("b=box(9,9,8)\nexport(b.rotate(X,90),\"side.step\")"), none);
    assert_eq!(told("b=box(9,9,8)"), none);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn bodies_are_values_and_method_lines_change_their_variable() {
    assert_eq!(out("a=box(10,10,10)\nb=a\na.at(5)\nprint(a.box,b.box)"), ["[[0,-5,0],[10,5,10]] [[-5,-5,0],[5,5,10]]"]);
    assert_eq!(out("a=box(10,10,10)\nc=a.at(5)\nprint(a.center)"), ["[0,0,5]"]);
    assert_eq!(out("a=rect(4,5)\na.extrude(2)\na.volume"), ["a.volume = 40"]);
    assert_eq!(out("a=box(2,2,2)\na.edges(Z).fillet(0.5)\nprint(a.faces(round).count)"), ["4"]);
    assert_eq!(out("a=box(2,2,2)\na=a.fillet(0.5,Z)\nprint(a.faces(round).count)"), ["4"]);
    assert_eq!(out("a=box(2,2,2)\nb=a.cut(cylinder(0.5,2)).union(box(1,1,1).at(z=2))\nprint(b.solids,a.volume)"), ["1 8"]);
}

#[test]
fn placement() {
    let at = |s: &str, want: &str| assert_eq!(out(&format!("b=box(20,30,40)\nc={s}\nprint(c.box)")), [want], "{s}");
    at("box(2,4,6).on(b,right)", "[[10,-1,18],[16,1,22]]");
    at("box(2,4,6).on(b,left)", "[[-16,-1,18],[-10,1,22]]");
    at("box(2,4,6).on(b,front)", "[[-1,-21,18],[1,-15,22]]");
    at("box(2,4,6).on(b,back)", "[[-1,15,18],[1,21,22]]");
    at("box(2,4,6).on(b)", "[[-1,-2,40],[1,2,46]]");
    at("box(2,4,6).on(b,bottom)", "[[-1,-2,-6],[1,2,0]]");
    at("rect(2,4).on(b,right).extrude(6)", "[[10,-1,18],[16,1,22]]");
    at("rect(2,4).on(XZ).extrude(6)", "[[-1,-6,-2],[1,0,2]]");
    at("rect(2,4).on(YZ).extrude(6)", "[[0,-1,-2],[6,1,2]]");
    at("rect(2,4).extrude(6,center=True)", "[[-1,-2,-3],[1,2,3]]");
    at("rect(2,4).extrude(-6)", "[[-1,-2,-6],[1,2,0]]");
    at("box(2,4,6).rotate(X,90)", "[[-1,-6,-2],[1,0,2]]");
    at("box(2,4,6).rotate(-Z,90,at=[1,0])", "[[-1,0,0],[3,2,6]]");
    at("box(2,4,6).mirror(Z)", "[[-1,-2,-6],[1,2,0]]");
    at("box(2,4,6).scale(2)", "[[-2,-4,0],[2,4,12]]");
    at("box([1,2,3],[0,0,0])", "[[0,0,0],[1,2,3]]");
    at("circle(2).at(10,0).revolve()", "[[-12,-12,-2],[12,12,2]]");
    at("circle(2).on(XZ).at(10,0,0).revolve()", "[[-12,-12,-2],[12,12,2]]");
    at("poly([0,0],[5,0],[5,3]).revolve()", "[[-5,-5,0],[5,5,3]]");
    at("rect(2,4).at(5).revolve(axis=Y)", "[[-6,-2,-6],[6,2,6]]");
    at("cylinder(1,5).at([[0,0],[10,0]],z=3)[1]", "[[9,-1,3],[11,1,8]]");
    at("cylinder(1,5).at([10,0],z=3)", "[[9,-1,3],[11,1,8]]");
    at("cylinder(1,5).at([10,0,1],z=2)", "[[9,-1,3],[11,1,8]]");
    at("box(2,2,2).at(10).around(4)[2]", "[[-11,-1,0],[-9,1,2]]");
}

#[test]
fn volumes_through_the_recorder() {
    assert_eq!(out("b=box(10,10,10)\nb.hole(2)\nprint(round(1000-b.volume,6)==round(pi*10,6))"), ["True"]);
    assert_eq!(out("b=box(10,10,10)\nb.hole(2,depth=3,at=[[2,2],[-2,-2]])\nprint(round(1000-b.volume,6)==round(pi*6,6))"), ["True"]);
    assert_eq!(out("print(rect(10,10).revolve(180,axis=Y,at=[5,0]).volume>0, overlap(box(4,4,4),box(4,4,4).at(2)))"), ["True 32"]);
    assert_eq!(out("print((circle(2)-circle(1)).extrude(1).volume==3*pi, sum([box(1,1,1),box(1,1,1).at(1)]).volume)"), ["True 2"]);
    assert_eq!(out("a=box(1,1,1)\nb=box(1,1,1).at(5)\nprint(dist(a,b), a.dist(b), a.inside(0,0,0.5), a.valid)"), ["4 4 True True"]);
}

#[test]
fn holes_use_model_coordinates_on_every_side() {
    for (side, at, want) in [("top", "[1,2]", "[1,2,10]"), ("bottom", "[1,2]", "[1,2,0]"), ("right", "[1,2]", "[5,1,2]"), ("left", "[1,2]", "[-5,1,2]"), ("front", "[1,2]", "[1,-5,2]"), ("back", "[1,2]", "[1,5,2]"), ("top", "[1,2,99]", "[1,2,10]")] {
        let r = run(&format!("b=box(10,10,10)\nb.hole(1,at={at},depth=3,on={side},name=\"h\")\nb.edges(\"h\",{side},n=1)"));
        assert!(r.ok(), "{side} {r}");
        let wall = r.bodies[0].1[0].faces.iter().find(|f| f.convex == Some(false)).unwrap();
        let p: Vec<f64> = want[1..want.len() - 1].split(',').map(|x| x.parse().unwrap()).collect();
        let p = kern_math::Vec3::new(p[0], p[1], p[2]);
        let d = wall.bounds.size();
        // 3 deep from the skin, 1 wide, around the given point.
        assert!(wall.bounds.inflate(1e-9).contains(p) && (d.x + d.y + d.z - 5.0).abs() < 1e-9, "{side} {wall:?}");
    }
}

#[test]
fn exports_go_only_where_the_host_says() {
    let src = "a=box(1,2,3)\nb=a.at(5)\nexport([a,b],\"two.step\")\nexport(a,\"one.stl\")";
    let r = run(src);
    assert_eq!(r.exports.iter().map(|e| (e.name.as_str(), e.path.is_none())).collect::<Vec<_>>(), [("two.step", true), ("one.stl", true)]);
    let text = String::from_utf8(r.exports[0].bytes.clone()).unwrap();
    assert!(text.lines().nth(1).unwrap().starts_with("a ") && text.lines().nth(2).unwrap().starts_with("b "), "{text}");

    let dir = std::env::temp_dir().join(format!("kern-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let opt = Options { export_dir: Some(dir.clone()), ..Options::default() };
    // A link inside the folder must be replaced, not followed. On Windows making one needs special rights.
    #[cfg(unix)]
    let outside = dir.with_extension("outside");
    #[cfg(unix)]
    std::fs::write(&outside, "keep").and_then(|()| std::os::unix::fs::symlink(&outside, dir.join("one.stl"))).unwrap();
    let r = Runner::new(Recorder::default()).run(src, &opt);
    assert!(r.ok(), "{r}");
    assert_eq!(std::fs::read(dir.join("two.step")).unwrap(), r.exports[0].bytes);
    #[cfg(unix)]
    assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    for bad in [".x.step", "x", "x.txt", "", "x..step", "/tmp/", "/tmp/..", "../.x.step", "a/-x.step", "a/x\u{e4}.step"] {
        let r = Runner::new(Recorder::default()).run(&format!("export(box(1,1,1),\"{bad}\")"), &opt);
        assert_eq!(r.errors.len(), 1, "{bad}: {r}");
    }
    // A folder in the script changes nothing, and the answer says so.
    let other = dir.with_extension("other");
    std::fs::create_dir_all(&other).unwrap();
    for name in [&format!("{}/x.step", other.display()).replace('\\', "/"), &format!("../{}/x.step", other.file_name().unwrap().display()), "nowhere/x.step", "a\\\\x.step", "./x.step"] {
        let r = Runner::new(Recorder::default()).run(&format!("b=box(1,1,1)\nexport(b,\"{name}\")"), &opt);
        assert!(r.ok() && r.exports[0].path == Some(dir.join("x.step")), "{name}: {r}");
        assert_eq!(r.warnings.iter().map(|w| w.to_string()).collect::<Vec<_>>(), ["line 2: the host picks the folder, so x.step is there and not where the script says"], "{name}");
        std::fs::remove_file(dir.join("x.step")).unwrap();
    }
    assert_eq!((std::fs::read_dir(&dir).unwrap().count(), std::fs::read_dir(&other).unwrap().count()), (2, 0));
    std::fs::remove_dir(&other).unwrap();
    // Nothing is written when anything failed.
    let r = Runner::new(Recorder::default()).run("a=box(1,1,1)\nexport(a,\"new.step\")\na.fillet(9)", &opt);
    assert!(!r.ok() && r.exports.is_empty() && !dir.join("new.step").exists());
    std::fs::remove_dir_all(&dir).unwrap();
    #[cfg(unix)]
    std::fs::remove_file(&outside).unwrap();
}

#[test]
fn load_reads_only_host_inputs() {
    let mut opt = Options::default();
    opt.inputs.insert("m.step".into(), b"10 20 30".to_vec().into());
    let r = run_with("a=load(\"m.step\")\na.volume", &opt);
    assert_eq!(r.output[0].1, "a.volume = 6000");
    let r = run_with("a=load(\"/etc/passwd\")", &opt);
    assert_eq!(r.to_string(), "line 1: there is no input \"/etc/passwd\"\n  fix: available: m.step\n");
}

#[test]
fn report_lists_bodies_by_name() {
    let r = run("a=box(1,1,1)\nb=[a,a.at(5)]\nn=3");
    assert_eq!(r.bodies.iter().map(|(n, b)| (n.as_str(), b.len())).collect::<Vec<_>>(), [("a", 1), ("b", 2)]);
    assert_eq!(r.to_string(), "ok\n");
}

#[test]
fn filters_stand_among_other_selectors() {
    let same = [
        ("line and z=9", "line,z=9"),
        ("z=9 and line", "line,z=9"),
        ("not z=9 and line", "bottom or Z"),
        ("(z=0 or z=9) and X", "X"),
        ("line and len=[5,20] and x=10", "line,x=10,len=[5,20]"),
        ("top and n=4", "top"),
        ("X,z=2*4+1 and line", "X and z=9"),
    ];
    for (a, b) in same {
        let r = out(&format!("b=box(20,20,9)\nprint(b.edges({a}).count,b.edges({b}).count)"));
        let n: Vec<&str> = r[0].split(' ').collect();
        assert!(n[0] == n[1] && n[0] != "0", "{a} and {b} select {r:?}");
    }
    // Other names keep their meaning.
    assert_eq!(out("def f(z):\n return z\nprint(f(z=1<2 and 2<3))"), ["True"]);
}

/// The volume of `b`.
fn near(src: &str, want: f64) {
    let v: f64 = out(&format!("{src}\nprint(b.volume)"))[0].parse().unwrap();
    assert!((v - want).abs() < 1e-5 * want, "{v} instead of {want} for\n{src}");
}

#[test]
fn flat_shapes_are_rounded_cut_and_offset() {
    let pi = std::f64::consts::PI;
    let lost = |r: f64| (1.0 - pi / 4.0) * r * r;
    near("b=rect(20,10).fillet(2).extrude(1)", 200.0 - 4.0 * lost(2.0));
    // Corners are selected like the edges that they become.
    near("s=rect(20,10)\ns.fillet(2,near(10,5))\ns.chamfer(1,left,n=2)\nb=s.extrude(1)", 200.0 - lost(2.0) - 1.0);
    near("s=rect(20,10)+rect(8,20).at(-6,5)\ns.fillet(2,concave)\ns.chamfer(1,convex,n=5)\nb=s.extrude(1)", 280.0 + lost(2.0) - 2.5);
    near("s=rect(20,20)-rect(10,10)\ns.fillet(2,inner)\ns.fillet(3,outer,Z)\nb=s.extrude(1)", 300.0 + 4.0 * lost(2.0) - 4.0 * lost(3.0));
    near("b=rect(20,10).fillet(2,x=10,y=[0,9]).extrude(1)", 200.0 - lost(2.0));
    near("b=rect(20,10).on(XZ).at(0,0,50).fillet(2,top and right).extrude(1)", 200.0 - lost(2.0));
    near("b=rect(20,10).offset(2).extrude(1)", 336.0);
    near("b=(circle(5)-circle(2)).offset(-1).extrude(1)", pi * 7.0);
    // A wall that follows arcs is the same as drawing the inside with other radii.
    let link = "def link(l,r1,r2,r):\n a=r+r1;b=r+r2;x=(a*a-b*b+l*l)/(2*l);y=sqrt(a*a-x*x)\n p=[x*r1/a,y*r1/a];q=[l+(x-l)*r2/b,y*r2/b]\n return poly(p,arc([-r1,0],[p[0],-p[1]]),arc([q[0],-q[1]],r=-r),arc([l+r2,0],q),arc(p,r=-r))\n";
    assert_eq!(out(&format!("{link}a=link(150,36,24,300).offset(-5)\nb=link(150,31,19,305)\nprint(a.area==b.area,a.box==b.box)")), ["True True"]);
    // `r=` rounds every corner of an outline, also beside an arc: here a half disc of radius 10.
    let (x, tilt) = (80f64.sqrt(), (1.0 / 80f64.sqrt()).atan());
    near("b=poly([-10,0],[10,0],arc([0,10],[-10,0]),r=1).extrude(1)", 50.0 * (pi - 2.0 * tilt) + 0.5 * pi + tilt + x);
    assert_eq!(out("a=poly([-10,0],[10,0],arc([0,10],[-10,0]))\nb=a.fillet(1)\nc=poly([-10,0],[10,0],arc([0,10],[-10,0]),r=1)\nprint(b.area==c.area,rect(6,6,r=3).area==circle(3).area)"), ["True True"]);
    // What falls apart is a list, and a list is worked on as a whole.
    assert_eq!(out("s=rect(20,2)+rect(10,10).at([[-10,0],[10,0]])\ns.offset(-1.5)\nprint(len(s),s.extrude(2)[0].volume)"), ["2 98"]);
    near("s=rect(30,10)-rect(4,20)\ns.fillet(1,left)\ns.offset(1)\nb=union(s.extrude(1))", 360.0 - 2.0 * lost(2.0));
    // Bodies are as before.
    assert_eq!(out("b=box(9,9,9)\nb.edges(Z).fillet(1,name=\"a\")\nb.offset(1,name=\"b\")\nprint(b.faces(\"a\").count)"), ["4"]);
}

#[test]
fn flat_shapes_combine_like_bodies() {
    let pi = std::f64::consts::PI;
    near("b=(rect(10,40)+rect(40,10)).extrude(2)", 1400.0);
    near("b=(rect(40,20)&circle(10)).extrude(1)", pi * 100.0);
    near("b=(rect(40,20)-circle(4).at(20,10)).extrude(1)", 800.0 - pi * 4.0);
    near("s=circle(3)\ns&=rect(20,10).at(0,-3)\nb=s.extrude(1)", pi * 9.0 - 9.0 * (2f64 / 3.0).acos() + 2.0 * 5f64.sqrt());
    near("b=(rect(40,20)-circle(2).at(grid(3,2,10,10))).extrude(1)", 800.0 - pi * 24.0);
    near("b=union(union(rect(4,4),rect(4,4).at(2,0),[circle(1).at(9,0)]).extrude(1))", 24.0 + pi);
    near("b=sum([rect(4,4).at(4*i,0) for i in range(5)]).extrude(1)", 80.0);
    near("b=rect(9,9).cut(circle(1),circle(1).at(3,3)).union(rect(20,1)).extrude(1)", 81.0 - 2.0 * pi + 11.0 + 2.0 * (0.5 * 0.75f64.sqrt() + 0.5f64.asin()));
    near("b=(rect(9,9).on(XZ)-circle(1).on(XZ).at(4.5,0,0)).extrude(2)", 2.0 * (81.0 - pi / 2.0));
    // Between two corners, in any order, also with round corners.
    near("b=(circle(3)&rect([-5,-9],[5,2])).extrude(1)", pi * 9.0 - 9.0 * (2f64 / 3.0).acos() + 2.0 * 5f64.sqrt());
    assert_eq!(out("print(rect([5,8],[1,2],r=1).extrude(3).box)"), ["[[1,2,0],[5,8,3]]"]);
    // A slot is as long as its longer side, whichever comes first.
    near("b=slot(8,24).extrude(1)", 16.0 * 8.0 + pi * 16.0);
    assert_eq!(out("print(slot(8,24).extrude(1).size,slot(24,8).extrude(1).size)"), ["[8,24,1] [24,8,1]"]);
    // Questions about shapes, wherever they lie.
    assert_eq!(out("print(slot(8,24).size,(circle(5)-rect([-9,-9],[0,9])).box,rect(10,20).on(XZ).size)"), ["[8,24,0] [[0,-5,0],[5,5,0]] [10,0,20]"]);
    assert_eq!(out("s=ellipse(5,3).rotate(Z,90).rotate(X,60).at(1,2,3)\nprint(s.box,s.area)\nc=circle(4)-circle(1)\nc"), ["[[-2,-0.5,-1.33013],[4,4.5,7.33013]] 47.1239", "c = 2D shape, area 47.1239, box [-4,-4,0]..[4,4,0]"]);
    let drop = out("print(poly([0,0],[10,0],spline([5,8],[0,0])))");
    assert!(drop[0].starts_with("2D shape, area about 5"), "{drop:?}");
    // What falls apart is a list, and each shape in it gives a body.
    assert_eq!(out("s=rect(30,10)-rect(4,20)\nprint(len(s))\nb=s.extrude(2)\nprint(len(b),union(b).volume)"), ["2", "2 520"]);
}

#[test]
fn doubtful_results_are_warned_about() {
    let r = run("a=box(1,1,1)+box(1,1,1).at(5)\nb=box(9,9,9)-box(1,1,1).at(50)");
    assert!(r.ok());
    assert_eq!(r.warnings.iter().map(|d| d.to_string()).collect::<Vec<_>>(), [
        "line 1: union: the joined bodies do not all touch: the result is 2 separate solids",
        "line 2: cut: 1 of the cut bodies misses the part and cut nothing",
    ]);
}

#[test]
fn table_reads_rows_of_numbers() {
    let mut opt = Options::default();
    opt.inputs.insert("h.csv".into(), b"x;y\n1,5;2\n3;4".to_vec().into());
    opt.inputs.insert("words.txt".into(), b"no numbers here".to_vec().into());
    let r = run_with("t=table(\"h.csv\")\nprint(t,len(t),t[0][0]*2)\nb=box(20,20,5)\nb.hole(1,at=t)\nb.solids", &opt);
    assert!(r.ok(), "{r}");
    assert_eq!(r.output[0].1, "[[1.5,2],[3,4]] 2 3");
    let say = |src: &str| run_with(src, &opt).to_string();
    assert_eq!(say("t=table(\"no.csv\")"), "line 1: there is no input \"no.csv\"\n  fix: available: h.csv, words.txt\n");
    assert_eq!(say("t=table(\"words.txt\")"), "line 1: `words.txt` has no rows with numbers\n  fix: one row for each line, such as 12.5,40\n");
    assert_eq!(say("t=table(\"m.step\")"), "line 1: `m.step` is not a table\n  fix: table reads .csv, .tsv and .txt files\n");
    assert_eq!(say("b=load(\"h.csv\")"), "line 1: load reads bodies\n  fix: table(\"h.csv\") reads numbers\n");
    // The name is still free for a piece of furniture.
    assert!(run("table=box(9,9,1)\ntable.volume").ok());
}
