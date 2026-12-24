//! Outlines: checked for mistakes, then built as flat faces.
use crate::fail::{Explain, Res};
use crate::geom::{ax3, dir, pnt};
use kern_math::{Frame, Point2, Transform, Vec2, Vec3};
use kern_script::kernel::{KernelError, Profile, Seg2};
use occt_approx::GeomApiInterpolate;
use occt_brepbuilder::{MakeEdge, MakeVertex};
use occt_geom::{Circle, Curve as OCurve, Ellipse, HCurve, Line, Plane, Surface};
use occt_gp::{Ax1, Ax2};
use occt_topo::{Builder, Edge, Face, Vertex, Wire};
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

/// Closer than this counts as touching.
const TOUCH: f64 = 1e-6;

/// A straight or round stretch of an outline.
#[derive(Clone, Copy, Debug)]
enum Piece {
    Line { a: Vec2, b: Vec2 },
    /// From angle `t`, turning by `d`.
    Arc { c: Vec2, r: f64, t: f64, d: f64 },
}

fn on(c: Vec2, r: f64, t: f64) -> Vec2 { let (s, k) = t.sin_cos(); c + Vec2::new(k, s) * r }

impl Piece {
    fn ends(&self) -> (Vec2, Vec2) { match *self { Piece::Line { a, b } => (a, b), Piece::Arc { c, r, t, d } => (on(c, r, t), on(c, r, t + d)) } }

    fn bounds(&self) -> (Vec2, Vec2) {
        let (a, b) = self.ends();
        let (mut lo, mut hi) = (a.min(b), a.max(b));
        if let Piece::Arc { c, r, .. } = *self {
            for k in 0..4 { let t = k as f64 * FRAC_PI_2; if self.turns_through(t) { let p = on(c, r, t); lo = lo.min(p); hi = hi.max(p); } }
        }
        (lo, hi)
    }

    /// An arc passes the angle, ends included.
    fn turns_through(&self, a: f64) -> bool {
        let Piece::Arc { r, t, d, .. } = *self else { return false };
        let e = TOUCH / r.max(TOUCH);
        let from = if d < 0.0 { t + d } else { t };
        let x = (a - from).rem_euclid(TAU);
        x <= d.abs() + e || x >= TAU - e
    }

    fn holds(&self, p: Vec2) -> bool {
        match *self {
            Piece::Line { a, b } => { let (d, l) = (b - a, a.dist(b)); let t = (p - a).dot(d) / l; t >= -TOUCH && t <= l + TOUCH }
            Piece::Arc { c, .. } => { let v = p - c; self.turns_through(v.y.atan2(v.x)) }
        }
    }

    /// Points where the two meet or come closer than `TOUCH`.
    fn meet(&self, o: &Piece) -> Vec<Vec2> {
        let mut out = vec![];
        match (*self, *o) {
            (Piece::Line { a, b }, Piece::Line { a: c, b: d }) => {
                let (u, v) = (b - a, d - c);
                let x = u.cross(v);
                if x.abs() > 1e-9 * u.norm() * v.norm() { out.push(a + u * ((c - a).cross(v) / x)); }
                // Almost parallel, or crossing just beyond an end.
                for p in [a, b] { if v.cross(p - c).abs() <= TOUCH * v.norm() { out.push(p); } }
                for p in [c, d] { if u.cross(p - a).abs() <= TOUCH * u.norm() { out.push(p); } }
            }
            (Piece::Line { a, b }, Piece::Arc { c, r, .. }) | (Piece::Arc { c, r, .. }, Piece::Line { a, b }) => {
                let d = (b - a) / a.dist(b);
                let foot = a + d * (c - a).dot(d);
                let gap = foot.dist(c);
                if (gap - r).abs() <= TOUCH { out.push(foot); }
                if gap < r { let h = (r * r - gap * gap).sqrt(); out.extend([foot - d * h, foot + d * h]); }
            }
            (Piece::Arc { c, r, .. }, Piece::Arc { c: k, r: s, .. }) => {
                let d = c.dist(k);
                if d <= TOUCH && (r - s).abs() <= TOUCH {
                    for p in [self.ends(), o.ends()] { out.extend([p.0, p.1]); }
                } else if d > TOUCH {
                    let u = (k - c) / d;
                    let x = (d * d + r * r - s * s) / (2.0 * d);
                    let h = r * r - x * x;
                    if (d - r - s).abs() <= TOUCH || (d - (r - s).abs()).abs() <= TOUCH { out.push(c + u * x.clamp(-r, r)); }
                    if h > 0.0 { let h = h.sqrt(); out.extend([c + u * x + u.perp() * h, c + u * x - u.perp() * h]); }
                }
            }
        }
        out.retain(|p| p.is_finite() && self.holds(*p) && o.holds(*p));
        out
    }

    /// Angle that the piece covers as seen from `p`, with its sign.
    fn angle_from(&self, p: Vec2) -> f64 {
        let seen = |a: Vec2, b: Vec2| { let (u, v) = (a - p, b - p); u.cross(v).atan2(u.dot(v)) };
        match *self {
            Piece::Line { a, b } => seen(a, b),
            Piece::Arc { c, r, t, d } => {
                let n = (d.abs() / FRAC_PI_2).ceil().max(1.0) as usize;
                (0..n).map(|i| {
                    let (a, b) = (on(c, r, t + d * i as f64 / n as f64), on(c, r, t + d * (i + 1) as f64 / n as f64));
                    // Between the arc and its chord the point has the arc on its other side.
                    let between = p.dist(c) < r && (b - a).cross(p - a) * d < 0.0;
                    seen(a, b) + if between { TAU * d.signum() } else { 0.0 }
                }).sum()
            }
        }
    }
}

/// A loop: how to build it and how to check it.
#[derive(Clone)]
struct Loop { segs: Vec<Seg2>, pieces: Vec<Piece> }

fn angle(v: Vec2) -> f64 { v.y.atan2(v.x) }

/// Turn from `a` to `b` in the given sense, in `(0, 2pi]`.
fn turn(a: Vec2, b: Vec2, c: Vec2, ccw: bool) -> f64 {
    let d = angle(b - c) - angle(a - c);
    let d = if ccw { d } else { -d }.rem_euclid(TAU);
    let d = if d < 1e-12 { TAU } else { d };
    if ccw { d } else { -d }
}

/// The centre moved so that both ends are equally far from it.
fn center(a: Vec2, b: Vec2, c: Vec2) -> Vec2 {
    let (m, n) = ((a + b) * 0.5, (b - a).perp());
    if n.norm2() == 0.0 { c } else { m + n * ((c - m).dot(n) / n.norm2()) }
}

/// Straight pieces in one line and arcs of one circle become one.
fn joined(segs: &[Seg2]) -> Vec<Seg2> {
    fn pair(p: &Seg2, q: &Seg2) -> Option<Seg2> {
        match (p, q) {
            (Seg2::Line { a, b }, Seg2::Line { a: _, b: c }) => {
                let (u, v) = (*b - *a, *c - *b);
                (u.dot(v) > 0.0 && u.cross(v).abs() <= 1e-12 * u.norm() * v.norm()).then_some(Seg2::Line { a: *a, b: *c })
            }
            (Seg2::Arc { a, b, center: c, ccw }, Seg2::Arc { a: _, b: e, center: k, ccw: w }) if ccw == w => {
                let r = a.dist(*c);
                let total = turn(*a, *b, *c, *ccw).abs() + turn(*b, *e, *k, *w).abs();
                (c.dist(*k) <= 1e-10 * (1.0 + r) && (r - b.dist(*k)).abs() <= 1e-10 * (1.0 + r) && total < TAU - 1e-9).then_some(Seg2::Arc { a: *a, b: *e, center: *c, ccw: *ccw })
            }
            _ => None,
        }
    }
    let mut out: Vec<Seg2> = vec![];
    for s in segs {
        match out.last().and_then(|l| pair(l, s)) { Some(m) => *out.last_mut().unwrap() = m, None => out.push(s.clone()) }
    }
    while out.len() > 2 {
        let Some(m) = pair(&out[out.len() - 1], &out[0]) else { break };
        out[0] = m;
        out.pop();
    }
    out
}

/// Curve through points, in space.
pub fn spline(p: &[Vec3]) -> Res<HCurve> {
    let what = "a spline cannot pass through its points";
    let mut i = GeomApiInterpolate::new(&p.iter().map(|p| pnt(*p)).collect::<Vec<_>>(), false, 1e-9).because(what)?;
    i.perform().because(what)?;
    Ok(Arc::new(OCurve::BSpline(i.curve().because(what)?)))
}

impl Loop {
    fn new(segs: &[Seg2], f: &Frame) -> Res<Self> {
        let segs = joined(segs);
        let mut pieces = vec![];
        let chain = |p: Vec<Vec2>, pieces: &mut Vec<Piece>| pieces.extend(p.windows(2).filter(|w| w[0] != w[1]).map(|w| Piece::Line { a: w[0], b: w[1] }));
        for s in &segs {
            match s {
                Seg2::Line { a, b } => pieces.push(Piece::Line { a: *a, b: *b }),
                Seg2::Arc { a, b, center: c, ccw } => { let c = center(*a, *b, *c); pieces.push(Piece::Arc { c, r: a.dist(c), t: angle(*a - c), d: turn(*a, *b, c, *ccw) }); }
                Seg2::Circle { center, r, ccw } => pieces.push(Piece::Arc { c: *center, r: *r, t: 0.0, d: if *ccw { TAU } else { -TAU } }),
                Seg2::Ellipse { center, a, b } => chain((0..=256).map(|i| { let (s, c) = (TAU * (i % 256) as f64 / 256.0).sin_cos(); *center + *a * c + *b * s }).collect(), &mut pieces),
                Seg2::Spline(p) => {
                    let c = spline(&p.iter().map(|p| f.to_world(Vec3::new(p.x, p.y, 0.0))).collect::<Vec<_>>())?;
                    let n = 16 * p.len();
                    let (a, b) = { use occt_geom::GeomCurve; (c.first_parameter(), c.last_parameter()) };
                    let mut q: Vec<Vec2> = (0..=n).filter_map(|i| { use occt_geom::GeomCurve; c.d0(a + (b - a) * i as f64 / n as f64).ok() }).map(|p| { let l = f.to_local(crate::geom::at(&p)); Vec2::new(l.x, l.y) }).collect();
                    q[0] = p[0];
                    *q.last_mut().unwrap() = p[p.len() - 1];
                    chain(q, &mut pieces);
                }
            }
        }
        Ok(Self { segs, pieces })
    }

    fn around(&self, p: Vec2) -> bool { self.pieces.iter().map(|s| s.angle_from(p)).sum::<f64>().abs() > PI }

    /// Extent across a line through `o` along `d`: how far it reaches to either side.
    fn across(&self, o: Vec2, d: Vec2) -> (f64, f64) {
        let side = |p: Vec2| d.cross(p - o);
        self.pieces.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |s, p| {
            let (a, b) = p.ends();
            let (mut lo, mut hi) = (side(a).min(side(b)), side(a).max(side(b)));
            if let Piece::Arc { c, r, .. } = p {
                let n = d.perp();
                if p.turns_through(angle(n)) { hi = hi.max(side(*c) + r); }
                if p.turns_through(angle(-n)) { lo = lo.min(side(*c) - r); }
            }
            (s.0.min(lo), s.1.max(hi))
        })
    }
}

fn say(p: Vec2) -> String { let r = |x: f64| { let x = (x * 1e4).round() / 1e4; format!("{}", if x == 0.0 { 0.0 } else { x }) }; format!("[{},{}]", r(p.x), r(p.y)) }

/// All contacts between pieces, those of one loop with itself included.
fn contact(loops: &[Loop]) -> Option<(usize, usize, Vec2)> {
    let mut all: Vec<(usize, usize, (Vec2, Vec2))> = loops.iter().enumerate().flat_map(|(l, x)| x.pieces.iter().enumerate().map(move |(i, p)| (l, i, p.bounds()))).collect();
    all.sort_by(|a, b| a.2.0.x.total_cmp(&b.2.0.x).then((a.0, a.1).cmp(&(b.0, b.1))));
    for (k, (l, i, b)) in all.iter().enumerate() {
        for (m, j, c) in &all[k + 1..] {
            if c.0.x > b.1.x + TOUCH { break; }
            if c.0.y > b.1.y + TOUCH || c.1.y < b.0.y - TOUCH { continue; }
            let (p, q) = (&loops[*l].pieces[*i], &loops[*m].pieces[*j]);
            let n = loops[*l].pieces.len();
            // Neighbours share an end; nearly tangent ones stay close to each other there.
            let shared: Vec<Vec2> = if l != m { vec![] } else {
                let mut v = vec![];
                if (i + 1) % n == *j { v.push(p.ends().1); }
                if (j + 1) % n == *i { v.push(q.ends().1); }
                v
            };
            let size = [p, q].iter().map(|p| { let b = p.bounds(); b.0.dist(b.1) }).fold(0.0, f64::max);
            let near = if shared.is_empty() { 0.0 } else { (1e-4 * size).clamp(2.0 * TOUCH, 1e-3) };
            if let Some(x) = p.meet(q).into_iter().find(|x| shared.iter().all(|s| s.dist(*x) > near)) { return Some((*l, *m, x)); }
            // A line that turns back on itself touches only at the shared end by the test above.
            if let (Piece::Line { a, b }, Piece::Line { a: c, b: d }) = (p, q) && !shared.is_empty() {
                let (u, v) = (*b - *a, *d - *c);
                if u.dot(v) < 0.0 && u.cross(v).abs() <= 1e-9 * u.norm() * v.norm() { return Some((*l, *m, shared[0])); }
            }
        }
    }
    None
}

/// A profile without mistakes, ready to become a face.
pub struct Outline { frame: Frame, loops: Vec<Loop> }

impl Outline {
    pub fn new(p: &Profile) -> Res<Self> {
        let loops: Vec<Loop> = std::iter::once(&p.outer).chain(&p.holes).map(|l| Loop::new(l, &p.frame)).collect::<Res<_>>()?;
        if let Some((a, b, x)) = contact(&loops) {
            let (what, hint) = match (a, b) {
                (a, b) if a == b => (if a == 0 { "the outline crosses or touches itself" } else { "a hole's outline crosses or touches itself" }, "list the points in order around the shape"),
                (a, b) if a.min(b) == 0 => ("a hole touches or crosses the outline", "keep the hole inside, or extrude both and cut the bodies"),
                _ => ("two holes touch or cross", "move them apart, or extrude and cut the bodies"),
            };
            return Err(KernelError::failed(format!("{what} at {} of the drawing", say(x))).hint(hint));
        }
        for (i, h) in loops.iter().enumerate().skip(1) {
            let at = h.pieces[0].ends().0;
            if !loops[0].around(at) { return Err(KernelError::failed(format!("a hole at {} is outside the outline", say(at))).hint("move it inside the shape")); }
            if loops.iter().enumerate().skip(1).any(|(j, o)| i != j && o.around(at)) { return Err(KernelError::failed(format!("a hole at {} is inside another hole", say(at))).hint("remove the inner one")); }
        }
        Ok(Self { frame: p.frame, loops })
    }

    /// Reach to both sides of a line in the plane of the profile.
    pub fn across(&self, o: Vec3, d: Vec3) -> (f64, f64) {
        let (o, d) = (self.frame.to_local(o), self.frame.dir_to_local(d));
        self.loops[0].across(Vec2::new(o.x, o.y), Vec2::new(d.x, d.y))
    }

    pub fn wire(&self, l: usize) -> Res<Wire> { wire(&self.loops[l].segs, &self.frame) }
    pub fn wires(&self) -> Res<Vec<Wire>> { (0..self.loops.len()).map(|l| self.wire(l)).collect() }
    pub fn holes(&self) -> usize { self.loops.len() - 1 }
    pub fn frame(&self) -> &Frame { &self.frame }
    pub fn put(self, frame: Frame) -> Self { Self { frame, ..self } }
    pub fn moved(&self, t: &Transform) -> Res<Self> {
        let f = &self.frame;
        let frame = Frame::new(t.point(f.origin()), t.direction(f.z()), t.direction(f.x())).because("internal error: a move without direction")?;
        Ok(Self { frame, loops: self.loops.clone() })
    }

    /// How far the outline reaches from the origin of its frame along `d`, times the length of `d`.
    pub fn reach(&self, d: Vec2) -> f64 { d.normalized().map_or(0.0, |u| self.loops[0].across(Vec2::ZERO, Vec2::new(u.y, -u.x)).1 * d.norm()) }

    /// Distance of its furthest point from `p`, or a little more.
    pub fn reach_from(&self, p: Vec3) -> f64 {
        let q = self.frame.to_local(p);
        let q = Vec2::new(q.x, q.y);
        self.loops[0].pieces.iter().map(|p| match p { Piece::Line { a, b } => a.dist(q).max(b.dist(q)), Piece::Arc { c, r, .. } => c.dist(q) + r }).fold(0.0, f64::max)
    }

    /// Points around every loop, close enough together to stand for it.
    pub fn trails(&self) -> Vec<Vec<Vec3>> {
        self.loops.iter().map(|l| l.pieces.iter().flat_map(|p| match *p {
            Piece::Line { a, .. } => vec![a],
            Piece::Arc { c, r, t, d } => { let n = (d.abs() / 0.05).ceil().max(1.0) as usize; (0..n).map(|i| on(c, r, t + d * i as f64 / n as f64)).collect() }
        }).map(|p| self.frame.to_world(Vec3::new(p.x, p.y, 0.0))).collect()).collect()
    }

    pub fn face(&self) -> Res<Face> { face(&self.frame, &self.wires()?) }

    /// One loop with straight sides only, as its corners.
    pub fn corners(&self, l: usize) -> Option<Vec<Vec3>> {
        self.loops[l].segs.iter().map(|s| if let Seg2::Line { a, .. } = s { Some(self.frame.to_world(Vec3::new(a.x, a.y, 0.0))) } else { None }).collect()
    }
}

/// The first wire runs counter-clockwise, the others clockwise.
pub fn face(f: &Frame, wires: &[Wire]) -> Res<Face> {
    let what = "the outline cannot be filled";
    let face = Builder.make_face(Some(Arc::new(Surface::Plane(Plane::new(ax3(f)?)))), 1e-7);
    for w in wires { Builder.add(face.as_shape(), w.as_shape()).because(what)?; }
    Ok(face)
}

/// A closed run of edges with shared ends.
pub fn close(edges: &[Edge]) -> Res<Wire> {
    let w = Builder.make_wire();
    for e in edges { Builder.add(w.as_shape(), e.as_shape()).because("the outline cannot be closed")?; }
    w.as_shape().set_closed(true);
    Ok(w)
}

pub fn vertex(p: Vec3) -> Vertex { MakeVertex::new(&pnt(p)) }

pub fn edge(c: OCurve, v: &Vertex, w: &Vertex, a: f64, b: f64) -> Res<Edge> { hedge(&Arc::new(c), v, w, a, b) }

pub fn hedge(c: &HCurve, v: &Vertex, w: &Vertex, a: f64, b: f64) -> Res<Edge> {
    let what = "a piece of the outline cannot be built";
    Ok(MakeEdge::curve_vertices_params(c, v, w, a, b).because(what)?.edge().because(what)?.clone())
}

pub fn line(a: Vec3, b: Vec3) -> Res<OCurve> { Ok(OCurve::Line(Line::new(Ax1::new(pnt(a), dir(b - a)?)))) }

/// Circle about `z` that starts in the direction `x`.
pub fn circle(c: Vec3, z: Vec3, x: Vec3, r: f64) -> Res<OCurve> {
    let what = "an arc cannot be built";
    Ok(OCurve::Circle(Circle::new(Ax2::new(pnt(c), dir(z)?, dir(x)?).because(what)?, r).because(what)?))
}

fn wire(segs: &[Seg2], f: &Frame) -> Res<Wire> {
    let to = |p: Point2| f.to_world(Vec3::new(p.x, p.y, 0.0));
    let start = |s: &Seg2| match s {
        Seg2::Line { a, .. } | Seg2::Arc { a, .. } => *a,
        Seg2::Spline(p) => p[0],
        Seg2::Circle { center, r, .. } => *center + Vec2::new(*r, 0.0),
        Seg2::Ellipse { center, a, b } => *center + if a.norm2() >= b.norm2() { *a } else { *b },
    };
    let v: Vec<Vertex> = segs.iter().map(|s| vertex(to(start(s)))).collect();
    let z = f.z();
    let mut edges = vec![];
    for (i, s) in segs.iter().enumerate() {
        let (p, q) = (&v[i], &v[(i + 1) % v.len()]);
        edges.push(match s {
            Seg2::Line { a, b } => edge(line(to(*a), to(*b))?, p, q, 0.0, a.dist(*b))?,
            Seg2::Arc { a, b, center: c, ccw } => {
                let c = center(*a, *b, *c);
                edge(circle(to(c), if *ccw { z } else { -z }, to(*a) - to(c), a.dist(c))?, p, q, 0.0, turn(*a, *b, c, *ccw).abs())?
            }
            Seg2::Spline(pts) => {
                let c = spline(&pts.iter().map(|p| to(*p)).collect::<Vec<_>>())?;
                use occt_geom::GeomCurve;
                let (a, b) = (c.first_parameter(), c.last_parameter());
                hedge(&c, p, q, a, b)?
            }
            Seg2::Circle { center, r, ccw } => edge(circle(to(*center), if *ccw { z } else { -z }, f.x(), *r)?, p, q, 0.0, TAU)?,
            Seg2::Ellipse { center, a, b } => {
                let what = "an ellipse cannot be built";
                let (major, minor) = if a.norm2() >= b.norm2() { (*a, *b) } else { (*b, -*a) };
                let axes = Ax2::new(pnt(to(*center)), dir(if a.cross(*b) > 0.0 { z } else { -z })?, dir(f.dir_to_world(Vec3::new(major.x, major.y, 0.0)))?).because(what)?;
                if major.norm() - minor.norm() < 1e-9 * major.norm() { edge(OCurve::Circle(Circle::new(axes, major.norm()).because(what)?), p, q, 0.0, TAU)? }
                else { edge(OCurve::Ellipse(Ellipse::new(axes, major.norm(), minor.norm()).because(what)?), p, q, 0.0, TAU)? }
            }
        });
    }
    close(&edges)
}
