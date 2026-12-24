//! 2D shapes that are rounded, cut and offset, against other ways to the same body.
use crate::common::*;
use kern_script::kernel::Kernel;

/// The values of `a` and `b` agree. Both ways use different code.
fn same(src: &str) {
    let [a, b] = ["a", "b"].map(|name| mass(&format!("{src}\n{}", if name == "a" { "b=a" } else { "" })));
    near(a.volume, b.volume, 1e-9, src);
    near(a.area, b.area, 1e-9, src);
    assert!(a.center.dist(b.center) < 1e-7, "{src}\n{:?} {:?}", a.center, b.center);
}

#[test]
fn flat_work_agrees_with_work_on_bodies() {
    let shapes = ["rect(20,10)+rect(8,20).at(-6,5)", "circle(10)-rect([-20,-20],[20,0])", "rect(20,10)+circle(7).at(10,0)", "rect(30,20)-rect(10,8)-circle(4).at(12,8)", "ngon(5,r=9)+circle(6)", "rect(30,20,r=4)-slot(12,6).rotate(Z,30)"];
    let mut cases: Vec<String> = vec![];
    for s in shapes {
        for r in [0.4, 1.0] { if !s.contains("slot") { cases.push(format!("s={s}\na=s.fillet({r}).extrude(5)\nb=s.extrude(5).fillet({r},Z)")); } }
        cases.push(format!("s={s}\na=s.offset(-1).extrude(3)\nb=s.extrude(5).at(z=-1).offset(-1).at(z=0)"));
        cases.push(format!("s={s}\na=s.offset(0.4).extrude(5.8).at(z=-0.4)\nb=s.extrude(5).offset(0.4)"));
        // Between straight sides both mean the same by the size of a chamfer.
        if !s.contains("circle") && !s.contains("slot") { cases.push(format!("s={s}\na=s.chamfer(1).extrude(5)\nb=s.extrude(5).chamfer(1,Z)")); }
        // There and back again, where no side is used up.
        cases.push(format!("s={s}\na=s.offset(0.4).offset(-0.4).extrude(2)\nb=s.extrude(2)"));
    }
    all(&cases, |c| same(c));
}

/// A link with ribs, a larger part. Driving the kernel directly gives the same volumes and areas;
/// the original in C++ makes 99 faces too.
#[test]
fn a_link_with_ribs() {
    let part = "thick=20
wall=5
def link(l,r1,r2,r):
 a=r+r1;b=r+r2;x=(a*a-b*b+l*l)/(2*l);y=sqrt(a*a-x*x)
 p=[x*r1/a,y*r1/a];q=[l+(x-l)*r2/b,y*r2/b]
 return poly(p,arc([-r1,0],[p[0],-p[1]]),arc([q[0],-q[1]],r=-r),arc([l+r2,0],q),arc(p,r=-r))
def web(o,l,r1,r2,r,w,rib,c,h):
 k=o.offset(-w)-circle(r1+2)-circle(r2+2).at(l)
 a=r+r1;b=r+r2;x=(a*a-b*b+l*l)/(2*l);y=sqrt(a*a-x*x)-r-w
 d=l-r1-r2-4
 for s,e in [[.37,.22],[.63,.78]]:
  k-=rect(rib,99).rotate(Z,atan2(d*(s-e),2*y+1)).at(r1+2+d*(s+e)/2,.5)
 return k.fillet(c).extrude(h)
o=link(reach,72/2,48/2,300)
b=o.extrude(thick)
c=web(o,reach,72/2,48/2,300,wall,rib=5,c=5,h=16)
b-=c.at(z=thick-16)
b.hole(30,at=[0,0],cbore=[35,10],name=\"shoulder\")
b.hole(18,at=[reach,0],cbore=[22,7],name=\"elbow\")
b.hole(4.5,at=ring(6,54/2),cbore=[8,4.4],name=\"bolts\")
b.fillet(3,c,bottom)
b.fillet(2,outer,top,bottom)
b.chamfer(0.6,\"shoulder\",\"elbow\",top,bottom)
b.chamfer(0.6,\"bolts\",top)";
    all(&[(120, 131489.133, 34218.915), (150, 139306.075, 37754.803), (180, 145900.512, 40373.847)], |(reach, volume, area)| {
        let src = format!("reach={reach}\n{part}");
        let m = mass(&src);
        assert!((m.volume - volume).abs() < 6e-4 && (m.area - area).abs() < 6e-4, "{reach}: {} {}", m.volume, m.area);
        let b = bodies(&src, "b");
        assert_eq!((b.len(), kern_occt::Occt.faces(&b[0]).unwrap().len()), (1, 99), "{reach}");
    });
}
