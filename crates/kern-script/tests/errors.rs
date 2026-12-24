mod common;
use common::*;
use kern_script::check;

/// Script, then the expected errors.
const CASES: &[(&str, &[&str])] = &[
    // Several independent mistakes in one run.
    ("b=bxo(1,2,3)\nc=box(1,2)\nb.filet(1)\nd=1+", &["1: there is no function `bxo` | did you mean `box`?", "2: box needs `h` | usage: box(w, d, h=, center=)", "3: there is no method `.filet` | did you mean .fillet?", "4: expected a value, found the end of the line | complete the expression"]),
    // Later uses of a broken line are not reported again.
    ("b=box(1,2,3\nb.fillet(1)\nc=b.volume+zz", &["1: `(` is never closed | add `)`", "3: `zz` is not defined | assign it first: zz = ..."]),
    ("for i in range(3)\nprint(i)", &["1: expected `:` after `for`, found the end of the line | add `:`"]),
    ("b=box(1,1,1)\nb.faces(X)", &["2: X selects edges, not faces | write facing(X), right or left"]),
    ("b=box(1,1,1)\nb.shell(0.1,-Z)", &["2: Z selects edges, not faces | write facing(Z), top or bottom"]),
    ("b=box(1,1,1)\nc=box(1,1,1).on(b,[1,1,0])", &["2: a direction selects edges, not faces | write facing([x,y,z])"]),
    ("b=box(1,1,1)\nif b: b.fillet(0.1)", &["2: a body is neither true nor false | compare something, such as b.volume > 0 or b is not None"]),
    ("if x=1:\n pass", &["1: expected `:` after `if`, found `=` | compare with =="]),
    ("def f(a):\nreturn a", &["1: `def f` has no body | indent the lines that belong to it", "2: `return` outside a function | remove it"]),
    ("  a=1", &["1: this line is indented but opens no block | remove the indentation"]),
    ("a=1\n  b=2\nc=b", &["2: this line is indented but opens no block | remove the indentation"]),
    ("else:\n pass", &["1: `else` has no matching `if` | align it with its `if`"]),
    ("a=5x", &["1: `5x` is not a number | write 5*x, or use mm, cm, in or deg"]),
    ("a=\u{201c}x\u{201d}", &["1: `\u{201c}` is not part of the language | use straight quotes", "1: `\u{201d}` is not part of the language | use straight quotes"]),
    ("import cadquery as cq", &["1: there are no imports | remove the line; sin, sqrt, pi and all shapes are built in (angles in degrees)"]),
    ("a={1:2}", &["1: `{` is not part of the language | blocks use `:` and indentation; lists use [ ]", "1: `}` is not part of the language | blocks use `:` and indentation; lists use [ ]"]),
    ("a=(1]", &["1: `]` does not close `(` from line 1 | use `)`"]),
    ("a='x", &["1: text has no closing quote | add the quote"]),
    ("box 1 2 3", &["1: missing brackets or operator after `box` | write box(...)"]),
    ("1=a", &["1: only a name or `list[i]` can be assigned | write `name = value`"]),
    ("break", &["1: `break` outside a loop | remove it"]),
    ("in=3", &["1: expected a value, found `in` | complete the expression"]),
    // Words from other CAD languages.
    ("translate([1,2,3])", &["1: there is no function `translate` | write body.at(x,y,z)"]),
    ("a=box(1,1,1).at([1,2],3)", &["1: a list and a single coordinate are mixed | give the height by name: .at([x,y],z=5)"]),
    ("a=box(1,1,1).at([[1,2],[3,4]],5)", &["1: a list and a single coordinate are mixed | give the height by name: .at([x,y],z=5)"]),
    ("a=cube([1,2,3])", &["1: there is no function `cube` | write box(w,d,h): centred in x and y, bottom at z=0"]),
    ("b=box(1,1,1)\nb.faces(top).workplane()", &["2: a set of faces or edges has no `.workplane` | use .hole(d, on=top), or shape.on(b, top)"]),
    ("b=box(1,1,1)\nb.edges(\"|Z\").fillet(0.1)", &["2: no feature is named \"|Z\" | write Z without quotes"]),
    ("a=math.sin(3)", &["1: there is no `math` module | write sin without `math.` (angles in degrees)"]),
    ("a=box(1,2,3).fillet(radius=0.1,angel=3)", &["1: fillet has no argument `angel=` | usage: fillet(r, sel..., r=, len=, z=, ...)"]),
    // Results that go nowhere.
    ("box(1,1,1)\nx=1", &["1: the result of this line is not kept | write `name = ...`"]),
    ("box(1,1,1).fillet(0.1)\nx=1", &["1: the result of this line is not kept | write `name = ...`"]),
    ("def f():\n box(1,1,1)\nf()", &["2: the result of this line is not kept | write `name = ...`"]),
    ("if 1<2:\n box(1,1,1)+box(1,1,1)", &["2: the result of this line is not kept | write `name = ...`"]),
    ("b=box(1,1,1)\ndef f():\n b.fillet(0.1)\nf()", &["3: `b` is defined outside this function, so it cannot be changed here | pass b in as a parameter and return the result"]),
    // Values.
    ("a=cylinder(d=10,20)", &["1: cylinder needs `h` | usage: cylinder(r=, h, d=, center=, axis=)"]),
    ("a=box(1,2,h=3,4)", &["1: box takes at most 3 arguments | usage: box(w, d, h=, center=)"]),
    ("a=cone(1,2,3,4)", &["1: cone takes at most 3 arguments | usage: cone(r1, r2, h, center=, axis=)"]),
    ("a=cylinder(3)", &["1: cylinder needs `h` | usage: cylinder(r=, h, d=, center=, axis=)"]),
    ("a=cylinder(h=3)", &["1: cylinder needs `r` or `d` | usage: cylinder(r=, h, d=, center=, axis=)"]),
    ("a=cylinder(1,2,axis=[0,0,0])", &["1: axis has no direction | use X, Y, Z or [x,y,z]"]),
    ("a=cylinder(1,2,axis=top)", &["1: `axis=` of cylinder must be X, Y, Z or [x,y,z], not a selector | usage: cylinder(r=, h, d=, center=, axis=)"]),
    ("a=box(1,1,1)\na.rotate(90,Z)", &["2: `axis` of rotate must be X, Y, Z or [x,y,z], not a number | usage: rotate(axis, deg, at=)"]),
    ("a=box(1,-2,3)", &["1: d is -2, but must be positive | give a positive d"]),
    ("a=1/0", &["1: division by zero | check the divisor"]),
    ("a=[1,2][5]", &["1: index 5 is outside a list of 2 | use 0 to 1"]),
    ("a=rect(10,3,r=2)", &["1: r=2 is too large for the 3 long side | use r of at most 1.5"]),
    ("a=poly([0,0],[10,0],spline([5,8],[0,0])).area\na", &["1: the area of a shape with a spline is not known exactly | extrude it first and ask the body"]),
    ("g=poly([[(50+3*(i%2))*cos(i*0.004),(50+3*(i%2))*sin(i*0.004)] for i in range(90000)])\na=g+g.at(60,0)", &["2: too many sides lie close to each other | draw them with fewer points"]),
    ("a=rect([1,2],[1,5])", &["1: the two corners enclose no area | they must differ in x and y"]),
    ("a=poly([0,0],[5,0],[5,5,1])", &["1: point [5,5,1] of poly is not in the xy plane | draw with [x,y], then place the shape with .at(z=) or .on()"]),
    ("a=poly([0,0],[5,0],arc([6,2,3],[5,5]))", &["1: point [6,2,3] of poly is not in the xy plane | draw with [x,y], then place the shape with .at(z=) or .on()"]),
    ("a=rect([1,2,3],[4,5,3])", &["1: a corner of rect is not in the xy plane | give [x,y], then place it with .at(z=) or .on()"]),
    // Arcs that go on smoothly.
    ("a=poly([0,0],arc([5,5]),[0,5])", &["1: arc([end]) goes on smoothly from the piece before, and there is none | give the arc a middle point too: arc([middle],[end])"]),
    ("a=poly([0,0],[5,0],arc([9,0]),[0,5])", &["1: the arc from [5,0] to [9,0] is straight: its end lies straight ahead | write only the point"]),
    ("a=poly([0,0],[5,0],spline([8,1],[9,4]),arc([0,5]))", &["1: after a spline the direction is not known exactly | give the arc a middle point too: arc([middle],[end])"]),
    ("a=path([0,0,0],[0,0,9],arc([9,0,18],r=5))", &["1: an arc of radius 5 does not go on smoothly from [0,0,9] to [9,0,18]; that takes r=9 | leave out r=, or give the arc a middle point too: arc([middle],[end])"]),
    ("a=path([0,0,0],arc([9,0,9],r=9))", &["1: arc([end],r=) has more than one meaning here | give the arc a middle point too: arc([middle],[end]), or draw the corner instead and round it with path(...,r=)"]),
    ("a=poly([0,0],[5,0],arc([5,1],[5,5],r=2))", &["1: arc got both a middle point and a radius, or r=0 | arc([middle],[end]), arc([end],r=5), or arc([end]) to go on smoothly"]),
    // Hulls.
    ("a=hull(box(1,1,1))", &["1: hull takes flat shapes, not bodies | extrude the hull instead: hull(circle(r).at(x,y),circle(r).at(x,y)).extrude(h)"]),
    ("a=hull([box(1,1,1)])", &["1: hull works on 2D shapes, not on a body | extrude afterwards: hull(circle(10),circle(5).at(40,0)).extrude(8)"]),
    ("a=hull([0,0],[5,5])", &["1: the hull encloses no area | give shapes, or at least 3 points that are not on one line"]),
    ("a=hull(circle(3),[9,0,5])", &["1: point [9,0,5] of hull is not in the plane of the shape | draw with [x,y], then place the result with .at(z=) or .on()"]),
    ("a=hull(circle(3),circle(2).at(z=4))", &["1: the two shapes are in different planes | place both the same way, or extrude first and combine the bodies"]),
    ("a=hull(circle(3),ellipse(2,1))", &["1: hull works only on shapes with straight and round sides | put a few points of the curve into the hull instead"]),
    ("a=rect([10,3])", &["1: rect needs `h` | usage: rect(w, h, r=)"]),
    ("a=rect([10,3],5)", &["1: rect takes separate numbers | write rect(w,h), or rect([x,y],[x,y]) between two corners"]),
    ("a=2*(3<4)", &["1: `*` does not work on a number and True or False | choose a number: x if test else y"]),
    ("a=rect(9,9)*circle(3)", &["1: `*` does not work on 2D shapes | write a & b for the common part, or a.scale(k)"]),
    ("a=rect(9,9)/circle(3)", &["1: `/` does not work on 2D shapes | use +, - or &"]),
    ("a=rect(9,9)-circle(9)", &["1: nothing is left of the 2D shape | check the positions"]),
    ("a=rect(9,9)-circle(1).at(9,0)", &["1: 1 of the cut shapes misses the outline and cut nothing | check the positions"]),
    ("a=rect(9,9)-circle(1).at([[0,0],[9,0],[0,9]])", &["1: 2 of the cut shapes miss the outline and cut nothing | check the positions"]),
    ("a=rect(9,9)&circle(1).at(9,0)", &["1: the 2D shapes have no common part | check the positions"]),
    ("a=rect(9,9)-circle(1).at(0,0,2)", &["1: the two shapes are in different planes | place both the same way, or extrude first and combine the bodies"]),
    ("a=rect(9,9)-ellipse(9,3)", &["1: free-form sides cannot be split where the shapes meet | extrude first and combine the bodies"]),
    ("a=rect(9,9)+box(1,2,3)", &["1: the left side is a 2D shape, not a body | extrude it first: shape.extrude(h)"]),
    ("a=rect(9,9)+3", &["1: the right side is a number, not a 2D shape | combine 2D shapes with 2D shapes"]),
    ("a=rect(9,9)-ring(3,2)", &["1: the right side is a list of points, not a 2D shape | put a shape there: circle(r).at(...)"]),
    ("a=box(9,9,9)\na-=ring(20,42)", &["2: the right side is a list of points, not a body | put a body there: cylinder(r,h).at(...)"]),
    ("a=box(9,9,9)-[1,2,3]", &["1: the right side is a point, not a body | put a body there: cylinder(r,h).at(...)"]),
    ("a=box(9,9,9)|box(1,1,1)", &["1: `|` is not an operator | join bodies with +"]),
    ("a=[1,2].extrude(3)", &["1: .extrude needs a 2D shape | start from rect, circle, poly"]),
    ("a=rect(9,9)\na.hole(1)", &["2: a 2D shape has no `.hole` | extrude or revolve the shape first"]),
    ("a=rect(9,9)\na.shell(1)", &["2: a 2D shape has no `.shell` | for a wall of 2 write s-s.offset(-2)"]),
    ("a=rect(9,9)\na.fillet(5)", &["2: r=5 is too large for the 9 long side | use r of at most 4.5"]),
    ("a=rect(9,9)\na.chamfer(5,left)", &["2: d=5 is too large for the 9 long side | use d of at most 4.5"]),
    ("a=rect(9,9)-circle(1).at(3,3)\na.fillet(4)", &["2: r=4 at the corner [4.5,4.5] runs into another side | use r of at most 2.7"]),
    ("a=rect(9,9)\na.fillet(-1)", &["2: r is -1, but must be positive | give a positive r"]),
    ("a=circle(9)\na.fillet(1)", &["2: fillet: the 2D shape has no corners | its sides already meet smoothly"]),
    ("a=rect(9,9)\na.fillet(1,concave)", &["2: fillet: no corners match `concave` | choose from: the shape has 4 convex corner"]),
    ("a=rect(9,9)\na.fillet(1,left,n=1)", &["2: fillet: `left,n=1` matches 2 corners, not 1 | narrow it, or change n; matched convex corner at [-4.5,-4.5,0], convex corner at [-4.5,4.5,0]"]),
    ("a=rect(9,9)\na.fillet(1,top)", &["2: fillet: a 2D shape is flat, so `top` does not tell its corners apart | use near(x,y), convex, concave, outer, inner, left, right, front, back, x= or y="]),
    ("a=rect(9,9)\na.fillet(1,circle)", &["2: `circle, curve, flat, round, smooth, ...` does not apply to corners | use near(x,y), convex, concave, outer, inner, left, right, front, back, x= or y="]),
    ("a=rect(9,9)\nb=a.extrude(2)\na.fillet(1,b)", &["3: names and bodies do not select the corners of a 2D shape | use near(x,y), convex, concave, outer, inner, left, right, front, back, x= or y="]),
    ("a=rect(9,9)\na.fillet(1,name=\"x\")", &["2: a 2D shape takes no name= | name the body instead: .extrude(h,name=\"...\")"]),
    ("a=rect(9,9)\na.chamfer(1,d2=2)", &["2: a 2D shape takes one chamfer size | for two sizes extrude it first and work on the edges of the body"]),
    ("a=rect(9,9)\na.offset(-5)", &["2: nothing is left of the 2D shape: it is nowhere wider than 10 | pull it in by less"]),
    ("a=rect(9,9)\na.offset(0)", &["2: the offset is zero or too large | give a distance in mm; negative shrinks"]),
    ("a=ellipse(9,3)\na.offset(1)", &["2: a free-form side has no exact offset | draw it with arcs, or extrude the shape and use .offset on the body"]),
    ("a=poly([0,0],[9,0],spline([5,8],[0,0]))\na.fillet(1)", &["2: the corner at [0,0] has a free-form side, which cannot be cut to length | extrude first and work on that edge of the body, or select only the other corners"]),
    ("a=[box(9,9,9),box(9,9,9).at(20)]\na.fillet(1)", &["2: a list of bodies has no `.fillet` | join the bodies first: union(list)"]),
    ("a=[]\na.offset(1)", &["2: `.offset` was called on an empty list | fill it with 2D shapes first"]),
    ("a=[1,2]\na.offset(1)", &["2: `.offset` needs a body or 2D shapes, not a list with a number | start from box, cylinder, rect, circle, ..."]),
    ("a=box(1,1,1)*2", &["1: `*` does not work on bodies | write a & b for the common part, or b.scale(k)"]),
    ("a=\"x\"+1", &["1: text and other values cannot be added | write f\"text {value}\", or print(\"text\", value)"]),
    ("assert box(2,2,2).volume<5,\"too big\"", &["1: assert failed: box(2,2,2).volume<5; box(2,2,2).volume = 8"]),
    ("def f(n):\n return f(n+1)\nx=f(1)", &["2: stopped: functions call each other too deep | check that the recursion ends"]),
    ("def f(r):\n b=box(9,9,9)\n b.fillet(r)\n return b\na=f(1)\nc=f(8)", &["3: fillet: radius 8 is too large for an edge 9 long (called from line 6) | use r of at most 4.5"]),
    // Modelling errors of independent bodies, all at once; what depends on them stays quiet.
    ("a=box(9,9,9)\na.fillet(8)\na.chamfer(1,top)\na.volume\nb=box(5,5,5)&box(1,1,1).at(50)", &["2: fillet: radius 8 is too large for an edge 9 long | use r of at most 4.5", "5: intersection: the bodies do not overlap, so nothing is left | move them, or test with overlap(a, b)"]),
    ("b=box(1,1,1)-box(5,5,5).at(z=-1)", &["1: cut: the cut removes the whole body | check the size and position of what is cut"]),
    ("b=box(9,9,9)\nb.hole(3,at=[9,0])", &["2: hole: the hole at [9,0] misses the body | at= takes model coordinates; the body spans x -4.5..4.5, y -4.5..4.5"]),
    ("b=box(9,9,9)\nb.hole(3,at=[0,20],on=right)", &["2: hole: the hole at [0,20] misses the body | at= takes model coordinates; the body spans y -4.5..4.5, z 0..9"]),
    ("b=box(9,9,9)\nb.hole(3,at=[9,0],on=flat and z=9)", &["2: hole: the hole at [9,0,9] is off the face `flat and z=9` | at= takes model coordinates; the face spans x -4.5..4.5, y -4.5..4.5"]),
    // Filters among other selectors.
    ("b=box(9,9,9)\nb.fillet(1,line and z=5)", &["2: fillet: no edges match `line and z=5` | choose from: the body has 4 line X len 9, 4 line Y len 9, 4 line Z len 9"]),
    ("b=box(9,9,9)\nb.fillet(1,z=\"a\" and line)", &["2: z= takes one number or a range | write z=5 or z=[2,8]"]),
    ("x=3\nif x=3 and x<5: print(x)", &["2: expected `:` after `if`, found `=` | compare with =="]),
    ("b=cylinder(9,9)\nb.hole(3,on=round)", &["2: hole: `round` is a curved face; this needs a flat one | add flat; the match is 1 round r 9"]),
    ("b=box(9,9,9)\nb.chamfer(1,top,d2=2)", &["2: a chamfer with two sizes needs on= | on= names the face where d is measured, such as on=top"]),
    ("b=box(9,9,9)\nb.section(Z,20)", &["2: section: the plane does not meet the body | move the plane; see the body's box"]),
    ("a=circle(3).extrude(5,6)", &["1: extrude takes at most 1 argument | usage: extrude(h, center=)"]),
    ("a=1=2", &["1: only one `=` per line | assign on two lines"]),
    ("a=b,c=1,2", &["1: only one `=` per line | assign on two lines"]),
    ("a=box([0,0,0],[1,1,1],center=True)", &["1: box got two corners and `center` | write box([x,y,z],[x,y,z]) or box(w,d,h,center=True)"]),
    ("a=circle(9).sweep(circle(1))", &["1: sweep got two shapes and no path | shape.sweep(path([0,0,0],[0,0,50]))"]),
    ("a=helix(9,4,2).sweep(path([0,0,0],[0,0,9]))", &["1: .sweep needs a 2D shape | start from rect, circle, poly"]),
    // In a loop, a failing line is reported once.
    ("for i in range(5):\n b=box(1,1,1)\n b.fillet(3)", &["3: fillet: radius 3 is too large for an edge 1 long | use r of at most 0.5"]),
];

#[test]
fn messages() {
    let mut wrong = vec![];
    for (src, want) in CASES {
        let got = errors(src);
        if got != *want { wrong.push(format!("{src}\n  got  {got:#?}\n  want {want:#?}")); }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

#[test]
fn good_scripts_pass_the_checker() { for s in SCRIPTS { assert_eq!(check(s), [], "{s}"); } }

#[test]
fn messages_are_short() {
    for (src, _) in CASES {
        for d in run(src).errors {
            assert!(d.msg.len() < 200 && d.fix.as_ref().is_none_or(|f| f.len() < 220) && !d.to_string().contains("{sel}"), "{d}");
            assert_eq!(d.to_string().lines().count(), 1 + usize::from(d.fix.is_some()), "{d}");
        }
    }
}
