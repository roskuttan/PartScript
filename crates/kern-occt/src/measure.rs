//! Size, position and kind of a body and its faces and edges.
//!
//! Volume, area and centroid are integrals over the boundary of every face (Green's
//! theorem), so they cost one line integral per edge and are exact for elementary faces.
use crate::body::{Body, Side, all};
use crate::fail::{Explain, Res, note};
use crate::geom::{Curve, CurveKind, Surf, SurfKind, at, coord, gauss};
use crate::spline::{Base, Fast};
use kern_math::{Aabb3, Point2, Vec3};
use kern_script::kernel::{Bend, EdgeInfo, EdgeKind, FaceInfo, FaceKind, Mass, Origin};
use occt_geom::geom2d::{Curve2d, GeomCurve2d, HCurve2d};
use occt_gp::Pnt2d;
use occt_topo::brep::tool as bt;
use occt_topo::{Edge, Face, Orientation, ShapeEnum, State, Vertex};
use rayon::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

pub struct Info {
    pub faces: Vec<FaceInfo>,
    pub edges: Vec<EdgeInfo>,
    pub mass: Mass,
    pub bounds: Aabb3,
}

/// Coordinates that only rounding keeps from zero, next to a body of this size.
fn tidy(p: Vec3, size: f64) -> Vec3 { let f = |x: f64| if x.abs() < 1e-12 * (1.0 + size) { 0.0 } else { x }; Vec3::new(f(p.x), f(p.y), f(p.z)) }
fn tidy_box(b: Aabb3, size: f64) -> Aabb3 { if b.is_empty() { b } else { Aabb3 { min: tidy(b.min, size), max: tidy(b.max, size) } } }

/// Area, and position times normal integrated over a face: once, and times the position.
#[derive(Clone, Copy, Default)]
struct Sum { area: f64, flux: f64, moment: Vec3 }

impl Sum {
    fn add(&mut self, o: Sum, w: f64) { self.area += w * o.area; self.flux += w * o.flux; self.moment += o.moment * w; }
}

/// One pass of a boundary in the parameters of a face.
struct Pass { pc: HCurve2d, a: f64, b: f64, reversed: bool }

impl Pass {
    fn at(&self, t: f64) -> Point2 { self.pc.d0(t).map_or(Point2::new(f64::NAN, f64::NAN), |p| Point2::new(p.x(), p.y())) }
    fn line(&self) -> bool { let mut c: &Curve2d = &self.pc; while let Curve2d::Trimmed(t) = c { c = t.basis_curve(); } matches!(c, Curve2d::Line(_)) }
    fn breaks(&self) -> Vec<f64> {
        let mut c: &Curve2d = &self.pc;
        while let Curve2d::Trimmed(t) = c { c = t.basis_curve(); }
        let mut v = vec![self.a];
        match c {
            Curve2d::BSpline(s) => v.extend(s.knots().iter().copied().filter(|k| *k > self.a + 1e-12 && *k < self.b - 1e-12)),
            Curve2d::Line(_) | Curve2d::Bezier(_) => {}
            _ => { let n = ((self.b - self.a) / FRAC_PI_2).ceil().max(1.0) as usize; v.extend((1..n).map(|i| self.a + (self.b - self.a) * i as f64 / n as f64)); }
        }
        v.push(self.b);
        v
    }
}

/// A face with everything needed to measure it.
pub struct Skin { pub surf: Surf, pub turned: bool, face: Face, passes: Vec<Pass>, uv: [f64; 4], rect: bool }

impl Skin {
    pub fn of(face: &Face) -> Res<Self> {
        let surf = Surf::of(face)?;
        let turned = face.orientation() == Orientation::Reversed;
        let mut s = Self { surf, turned, face: face.oriented(Orientation::Forward), passes: vec![], uv: [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY], rect: true };
        if matches!(s.surf.kind, SurfKind::Plane) { return Ok(s); }
        let mut ex = occt_topo::Explorer::find(s.face.as_shape(), ShapeEnum::Edge);
        while ex.more() {
            let e = Edge::from_shape_unchecked(ex.current().clone());
            ex.next();
            let o = e.orientation();
            if !matches!(o, Orientation::Forward | Orientation::Reversed) { continue; }
            let (pc, a, b, _) = bt::curve_on_surface(&e, &s.face);
            let p = Pass { pc: pc.because("an edge does not lie on its face")?, a, b, reversed: o == Orientation::Reversed };
            let ts: Vec<f64> = if p.line() { vec![a, b] } else { p.breaks().windows(2).flat_map(|w| [w[0], w[0] + (w[1] - w[0]) / 4.0, 0.5 * (w[0] + w[1]), w[1] - (w[1] - w[0]) / 4.0]).chain([b]).collect() };
            for t in ts { let q = p.at(t); s.uv = [s.uv[0].min(q.x), s.uv[1].max(q.x), s.uv[2].min(q.y), s.uv[3].max(q.y)]; }
            s.passes.push(p);
        }
        // A face bounded by lines of its own grid needs no point tests.
        let [u0, u1, v0, v1] = s.uv;
        let (eu, ev) = (1e-9 * (u1 - u0).max(1e-9), 1e-9 * (v1 - v0).max(1e-9));
        s.rect = s.passes.iter().all(|p| p.line() && {
            let (q, r) = (p.at(p.a), p.at(p.b));
            (q.x - r.x).abs() <= eu && ((q.x - u0).abs() <= eu || (q.x - u1).abs() <= eu) || (q.y - r.y).abs() <= ev && ((q.y - v0).abs() <= ev || (q.y - v1).abs() <= ev)
        });
        Ok(s)
    }

    /// Outward normal.
    pub fn normal(&self, u: f64, v: f64) -> Option<Vec3> { let n = self.surf.normal(u, v)?; Some(if self.turned { -n } else { n }) }

    /// Parameters of a point given by its position on an edge.
    fn uv_at(&self, e: &Edge, reversed: bool, t: f64) -> Option<Point2> {
        if matches!(self.surf.kind, SurfKind::Plane) { return Some(Point2::new(0.0, 0.0)); }
        // `reversed` is as seen from outside, the port counts from the surface's own side.
        let e = e.oriented(if reversed != self.turned { Orientation::Reversed } else { Orientation::Forward });
        let p = bt::curve_on_surface(&e, &self.face).0?.d0(t).ok()?;
        Some(Point2::new(p.x(), p.y()))
    }

    /// Moves parameters by whole periods into the range that the face uses.
    fn shifted(&self, mut q: Point2) -> Point2 {
        let into = |x: f64, lo: f64, hi: f64| { let y = x + ((lo - x) / TAU).ceil() * TAU; if y > hi + 1e-9 && hi - (y - TAU) < y - hi { y - TAU } else { y } };
        if !matches!(self.surf.kind, SurfKind::Other) { q.x = into(q.x, self.uv[0] - 1e-9, self.uv[1]); }
        if matches!(self.surf.kind, SurfKind::Torus { .. }) { q.y = into(q.y, self.uv[2] - 1e-9, self.uv[3]); }
        q
    }

    /// Middle of the parameters of a curved face.
    pub fn middle(&self) -> Point2 { let [a, b, c, d] = self.uv; Point2::new(0.5 * (a + b), 0.5 * (c + d)) }

    /// Points all over a free-form face, a few in every piece.
    pub fn spots(&self) -> Vec<(Point2, Vec3)> {
        let [u0, u1, v0, v1] = self.uv;
        let cut = |k: Vec<f64>| -> Vec<f64> { let n = if k.len() > 12 { 2 } else { 6 }; let last = k[k.len() - 1]; k.windows(2).flat_map(|w| (0..n).map(move |i| w[0] + (w[1] - w[0]) * i as f64 / n as f64)).chain([last]).collect() };
        let (us, vs) = (cut(self.surf.u_breaks(u0, u1)), cut(self.surf.v_breaks(v0, v1)));
        let at = |u: f64, v: f64| (Point2::new(u, v), self.surf.d0(u, v));
        match self.surf.fast() {
            Some(f) => { let b: Vec<_> = vs.iter().map(|v| (*v, f.base(*v))).collect(); us.iter().flat_map(|u| { let r = f.row(*u); b.iter().map(move |(v, b)| (Point2::new(*u, *v), r.at(b).0)) }).collect() }
            None => us.iter().flat_map(|u| vs.iter().map(move |v| at(*u, *v))).filter(|p| p.1.is_finite()).collect(),
        }
    }

    /// A quick test for places well inside the face. Next to its border the answer is no.
    pub fn sieve(&self) -> impl Fn(Point2) -> bool {
        let [u0, u1, v0, v1] = self.uv;
        let (su, sv) = (1.0 / (u1 - u0).max(1e-300), 1.0 / (v1 - v0).max(1e-300));
        let unit = move |q: Point2| Point2::new((q.x - u0) * su, (q.y - v0) * sv);
        // The border in straight parts, each with how far the real one may be from it.
        let mut parts: Vec<(Point2, Point2, f64)> = vec![];
        for p in &self.passes {
            for w in p.breaks().windows(2) {
                let n = if p.line() { 1 } else { 8 };
                let at = |k: f64| unit(p.at(w[0] + (w[1] - w[0]) * k / n as f64));
                for k in 0..n { let (a, b) = (at(k as f64), at((k + 1) as f64)); parts.push((a, b, 1e-6 + if n > 1 { 2.0 * at(k as f64 + 0.5).dist(a.lerp(b, 0.5)) } else { 0.0 })); }
            }
        }
        move |q| {
            let q = unit(q);
            let mut odd = false;
            for (a, b, off) in &parts {
                let (d, e) = (*b - *a, q - *a);
                let t = (e.dot(d) / d.norm2().max(1e-300)).clamp(0.0, 1.0);
                if (e - d * t).norm() <= *off { return false; }
                if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x) { odd = !odd; }
            }
            odd
        }
    }

    /// Points spread over a curved face.
    pub fn grid(&self, n: usize) -> Vec<Vec3> {
        let [a, b, c, d] = self.uv;
        let t = |k: usize| (k as f64 + 0.5) / n as f64;
        (0..n * n).map(|k| Point2::new(a + (b - a) * t(k % n), c + (d - c) * t(k / n))).filter(|q| self.holds(*q)).map(|q| self.surf.d0(q.x, q.y)).collect()
    }

    pub fn holds(&self, q: Point2) -> bool {
        let q = self.shifted(q);
        let [u0, u1, v0, v1] = self.uv;
        if q.x < u0 - 1e-9 || q.x > u1 + 1e-9 || q.y < v0 - 1e-9 || q.y > v1 + 1e-9 { return false; }
        if self.rect { return true; }
        let mut c = occt_classify::brep_class::FaceClassifier::new();
        c.perform(&self.face, &Pnt2d::new(q.x, q.y), 1e-9, false, 0.1).is_ok() && matches!(c.state(), State::In | State::On)
    }

    /// Integral over the face, positions relative to `o`.
    fn sum(&self, o: Vec3) -> Sum {
        let f = |(p, a, b): (Vec3, Vec3, Vec3)| {
            let (p, n) = (p - o, a.cross(b));
            let h = p.dot(n);
            Sum { area: n.norm(), flux: h, moment: p * h }
        };
        let (nu, nv) = self.surf.points();
        let v0 = self.passes.iter().map(|p| (p.at(p.a), p.at(p.b))).find(|(a, b)| (a.y - b.y).abs() < 1e-12 && (a.x - b.x).abs() > 1e-9).map_or(self.uv[2], |p| p.0.y);
        // The points of whole pieces along v serve every u.
        let known: RefCell<HashMap<(u64, u64), Rc<Vec<(Base, f64)>>>> = RefCell::default();
        let bases = |fast: &Fast, a: f64, b: f64| -> Rc<Vec<(Base, f64)>> {
            let key = (a.to_bits(), b.to_bits());
            if let Some(k) = known.borrow().get(&key) { return k.clone(); }
            let made = Rc::new(gauss(nv).iter().map(|(x, g)| (fast.base(0.5 * (a + b) + 0.5 * (b - a) * x), g * 0.5 * (b - a))).collect::<Vec<_>>());
            if known.borrow().len() < 1024 { known.borrow_mut().insert(key, made.clone()); }
            made
        };
        // Integral along v from v0.
        let inner = |u: f64, v: f64| {
            let mut s = Sum::default();
            if (v - v0).abs() < 1e-15 { return s; }
            let k = self.surf.v_breaks(v0.min(v), v0.max(v));
            let sign = if v < v0 { -1.0 } else { 1.0 };
            if let Some(fast) = self.surf.fast() {
                let row = fast.row(u);
                for w in k.windows(2) { for (b, g) in bases(fast, w[0], w[1]).iter() { s.add(f(row.at(b)), g * sign); } }
                return s;
            }
            for w in k.windows(2) {
                let (m, h) = (0.5 * (w[0] + w[1]), 0.5 * (w[1] - w[0]));
                for (x, g) in gauss(nv) { s.add(f(self.surf.d1(u, m + h * x)), g * h * sign); }
            }
            s
        };
        let mut out = Sum::default();
        for p in &self.passes {
            let line = p.line();
            let sign = if p.reversed { 1.0 } else { -1.0 };
            let mut k = p.breaks();
            let (qa, qb) = (p.at(p.a), p.at(p.b));
            if line {
                if (qa.x - qb.x).abs() < 1e-14 || (qa.y - v0).abs() < 1e-14 && (qb.y - v0).abs() < 1e-14 { continue; }
                let (lo, hi) = (qa.x.min(qb.x), qa.x.max(qb.x));
                k = self.surf.u_breaks(lo, hi).into_iter().map(|u| p.a + (p.b - p.a) * (u - qa.x) / (qb.x - qa.x)).collect();
                k.sort_by(f64::total_cmp);
            } else {
                // Also where the curve crosses a grid line of the surface.
                let mut more = vec![];
                for w in k.windows(2) {
                    let n = 4;
                    let t: Vec<f64> = (0..=n).map(|i| w[0] + (w[1] - w[0]) * i as f64 / n as f64).collect();
                    for s in t.windows(2) {
                        let (a, b) = (p.at(s[0]).x, p.at(s[1]).x);
                        if (a - b).abs() < 1e-12 { continue; }
                        let grid = self.surf.u_breaks(a.min(b), a.max(b));
                        for u in &grid[1..grid.len() - 1] {
                            let (mut l, mut r) = (s[0], s[1]);
                            for _ in 0..50 { let m = 0.5 * (l + r); if (p.at(m).x < *u) == (a < b) { l = m } else { r = m } }
                            more.push(0.5 * (l + r));
                        }
                    }
                }
                k.extend(more);
                k.sort_by(f64::total_cmp);
            }
            let n = if line { nu } else { nu.max(10) };
            for w in k.windows(2) {
                let (m, h) = (0.5 * (w[0] + w[1]), 0.5 * (w[1] - w[0]));
                if h <= 0.0 { continue; }
                for (x, g) in gauss(n) {
                    let Ok(r) = p.pc.d1(m + h * x) else { continue };
                    if r.d1.x() == 0.0 { continue; }
                    out.add(inner(r.p.x(), r.p.y()), sign * g * h * r.d1.x());
                }
            }
        }
        if self.turned { out.flux = -out.flux; out.moment = -out.moment; }
        out.area = out.area.abs();
        out
    }

    /// Widens the box of the face's edges to that of the face.
    fn bounds(&self, mut b: Aabb3) -> Aabb3 {
        if matches!(self.surf.kind, SurfKind::Plane) { return b; }
        for v in all(self.face.as_shape(), ShapeEnum::Vertex) { b = b.include(at(&bt::pnt(&Vertex::from_shape_unchecked(v)))); }
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let wider = |b: &Aabb3, p: Vec3, i: usize, up: bool| if up { coord(p, i) > coord(b.max, i) + 1e-10 } else { coord(p, i) < coord(b.min, i) - 1e-10 };
        let f = &self.surf.at;
        match self.surf.kind {
            // Every extreme of a straight-sided surface is on its edges.
            SurfKind::Plane | SurfKind::Cylinder { .. } | SurfKind::Cone { .. } => {}
            SurfKind::Sphere { .. } | SurfKind::Torus { .. } => for (i, e) in axes.iter().enumerate() { for up in [false, true] {
                let d = if up { *e } else { -*e };
                let (h, side) = (d.dot(f.z), (d - f.z * d.dot(f.z)).norm());
                let u = d.dot(f.y).atan2(d.dot(f.x));
                let spots: Vec<Point2> = match self.surf.kind {
                    SurfKind::Torus { .. } if side < 1e-9 => (0..8).map(|k| Point2::new(self.uv[0] + (self.uv[1] - self.uv[0]) * (k as f64 + 0.5) / 8.0, h.atan2(0.0))).collect(),
                    SurfKind::Torus { .. } => vec![Point2::new(u, h.atan2(side)), Point2::new(u + TAU / 2.0, h.atan2(-side))],
                    _ => vec![Point2::new(u, h.atan2(side))],
                };
                for q in spots { let p = self.surf.d0(q.x, q.y); if wider(&b, p, i, up) && self.holds(q) { b = b.include(p); } }
            } },
            SurfKind::Other => {
                let [u0, u1, v0, v1] = self.uv;
                let pts = self.spots();
                let step = |a: f64, b: f64, k: Vec<f64>| (b - a) / (if k.len() > 12 { 2 } else { 6 } * k.len()) as f64;
                let (du, dv) = (step(u0, u1, self.surf.u_breaks(u0, u1)), step(v0, v1, self.surf.v_breaks(v0, v1)));
                for i in 0..3 { for up in [false, true] {
                    let key = |p: &Vec3| if up { coord(*p, i) } else { -coord(*p, i) };
                    let mut far: Vec<&(Point2, Vec3)> = pts.iter().filter(|(_, p)| wider(&b, *p, i, up)).collect();
                    far.sort_by(|a, b| key(&b.1).total_cmp(&key(&a.1)));
                    let Some((q, p)) = far.into_iter().take(64).find(|(q, _)| self.holds(*q)) else { continue };
                    b = b.include(*p);
                    // Climb from there; steps shrink when they stop helping.
                    let (mut q, mut best, mut hu, mut hv) = (*q, key(p), du, dv);
                    for _ in 0..60 {
                        let mut moved = false;
                        for (su, sv) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                            let r = Point2::new((q.x + su * hu).clamp(u0, u1), (q.y + sv * hv).clamp(v0, v1));
                            let p = self.surf.d0(r.x, r.y);
                            if key(&p) > best + 1e-13 && self.holds(r) { best = key(&p); q = r; b = b.include(p); moved = true; }
                        }
                        if !moved { hu *= 0.5; hv *= 0.5; if hu < 1e-7 * du { break; } }
                    }
                } }
            }
        }
        b
    }

    fn kind(&self) -> FaceKind {
        match self.surf.kind {
            SurfKind::Plane => self.normal(0.0, 0.0).map_or(FaceKind::Other, |normal| FaceKind::Flat { normal }),
            SurfKind::Cylinder { r } => FaceKind::Cylinder { axis: self.surf.at.z, r },
            SurfKind::Cone { sin, cos, .. } => FaceKind::Cone { axis: self.surf.at.z, half_angle: sin.atan2(cos).abs() },
            SurfKind::Sphere { r } => FaceKind::Sphere { r },
            SurfKind::Torus { major, minor } => FaceKind::Torus { major, minor },
            SurfKind::Other => self.surf.flat().map_or(FaceKind::Other, |n| FaceKind::Flat { normal: if self.turned { -n } else { n } }),
        }
    }

    /// Whether the material is on the inside of the curve.
    fn convex(&self) -> Option<bool> {
        let [u0, u1, v0, v1] = self.uv;
        let (u, v) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
        let f = &self.surf.at;
        let e = f.x * u.cos() + f.y * u.sin();
        match self.surf.kind {
            SurfKind::Plane => None,
            SurfKind::Cylinder { .. } => Some(self.normal(u, v)?.dot(e) > 0.0),
            SurfKind::Cone { r, sin, .. } => Some(self.normal(u, v)?.dot(e) * (r + v * sin).signum() > 0.0),
            SurfKind::Sphere { .. } | SurfKind::Torus { .. } => Some(self.normal(u, v)?.dot(e * v.cos() + f.z * v.sin()) > 0.0),
            SurfKind::Other => {
                let mut all: Option<bool> = None;
                for i in 0..3 { for j in 0..3 {
                    let q = |k: usize, a: f64, b: f64| a + (b - a) * (0.2 + 0.3 * k as f64);
                    let (u, v) = (q(i, u0, u1), q(j, v0, v1));
                    let h = self.bulge(u, v)?;
                    if h.abs() < 1e-9 { continue; }
                    if all.is_some_and(|a| a != (h > 0.0)) { return None; }
                    all = Some(h > 0.0);
                } }
                all
            }
        }
    }

    /// Mean curvature, positive where the surface bulges outwards.
    fn bulge(&self, u: f64, v: f64) -> Option<f64> {
        let n = self.normal(u, v)?;
        let (hu, hv) = (1e-4 * (self.uv[1] - self.uv[0]), 1e-4 * (self.uv[3] - self.uv[2]));
        let (p, a, b) = self.surf.d1(u, v);
        let second = |x: Vec3, y: Vec3, h: f64| (x + y - p * 2.0) / (h * h);
        let (uu, vv) = (second(self.surf.d0(u + hu, v), self.surf.d0(u - hu, v), hu), second(self.surf.d0(u, v + hv), self.surf.d0(u, v - hv), hv));
        let uv = (self.surf.d0(u + hu, v + hv) - self.surf.d0(u + hu, v - hv) - self.surf.d0(u - hu, v + hv) + self.surf.d0(u - hu, v - hv)) / (4.0 * hu * hv);
        let (e, f, g) = (a.norm2(), a.dot(b), b.norm2());
        let d = e * g - f * f;
        if d <= 0.0 { return None; }
        let h = -(uu.dot(n) * g - 2.0 * uv.dot(n) * f + vv.dot(n) * e) / (2.0 * d);
        h.is_finite().then_some(h)
    }
}

#[allow(clippy::too_many_arguments)]
fn flat_pass(c: &Curve, s: &Side, o: Vec3, ex: Vec3, ey: Vec3, a: &mut f64, mx: &mut f64, my: &mut f64) {
    let n = match c.kind { CurveKind::Line { .. } => 2, CurveKind::Other => 12, _ => 10 };
    let sign = if s.reversed { -1.0 } else { 1.0 };
    for w in c.breaks().windows(2) {
        let (m, h) = (0.5 * (w[0] + w[1]), 0.5 * (w[1] - w[0]));
        for (x, g) in gauss(n) {
            let (p, d) = c.d1(m + h * x);
            let (x, y, dx, dy) = ((p - o).dot(ex), (p - o).dot(ey), d.dot(ex), d.dot(ey));
            let k = sign * g * h;
            *a += k * 0.5 * (x * dy - y * dx);
            *mx += k * 0.5 * x * x * dy;
            *my -= k * 0.5 * y * y * dx;
        }
    }
}

pub fn measure(body: &Body) -> Res<Info> {
    let parts = &body.parts;
    let many = parts.faces.len() > 48;
    let curve = |e: &crate::body::RealEdge| Curve::of(&e.edge);
    let curves: Vec<Option<Curve>> = if many { parts.edges.par_iter().map(curve).collect() } else { parts.edges.iter().map(curve).collect() };
    if curves.iter().any(Option::is_none) { note("measure", &"an edge has no curve"); }
    let edge_box: Vec<Aabb3> = curves.iter().map(|c| c.as_ref().map_or(Aabb3::EMPTY, Curve::bounds)).collect();
    let skins: Vec<Skin> = if many { parts.faces.par_iter().map(Skin::of).collect::<Res<_>>()? } else { parts.faces.iter().map(Skin::of).collect::<Res<_>>()? };

    // Edges of every face, so that a face does not search the whole list.
    let mut of_face: Vec<Vec<(usize, usize)>> = vec![vec![]; parts.faces.len()];
    for (i, e) in parts.edges.iter().enumerate() { for (k, s) in e.sides.iter().enumerate() { of_face[s.face].push((i, k)); } }

    let boxed = |i: usize| skins[i].bounds(of_face[i].iter().fold(Aabb3::EMPTY, |b, (e, _)| b.union(edge_box[*e])));
    let face_box: Vec<Aabb3> = if many { (0..skins.len()).into_par_iter().map(boxed).collect() } else { (0..skins.len()).map(boxed).collect() };
    let bounds = face_box.iter().fold(Aabb3::EMPTY, |a, b| a.union(*b));
    let o = if bounds.is_empty() { Vec3::ZERO } else { bounds.center() };
    let size = if bounds.is_empty() { 0.0 } else { bounds.size().norm() };
    let bounds = tidy_box(bounds, size);

    // For a flat face also which of its loops are holes.
    let summed = |i: usize| -> (Sum, Vec<usize>) {
        let s = &skins[i];
        let (SurfKind::Plane, Some(n)) = (s.surf.kind, s.normal(0.0, 0.0)) else { return (s.sum(o), vec![]) };
        let (ex, base) = (s.surf.at.x, of_face[i].first().and_then(|(e, _)| curves[*e].as_ref()).map_or(s.surf.at.o, |c| c.d0(c.a)));
        let ey = n.cross(ex);
        let mut wires: Vec<(usize, f64, f64, f64)> = vec![];
        for (e, k) in &of_face[i] {
            let side = &parts.edges[*e].sides[*k];
            let w = match wires.iter().position(|w| w.0 == side.wire) { Some(p) => p, None => { wires.push((side.wire, 0.0, 0.0, 0.0)); wires.len() - 1 } };
            let w = &mut wires[w];
            if let Some(c) = &curves[*e] { flat_pass(c, side, base, ex, ey, &mut w.1, &mut w.2, &mut w.3); }
        }
        let (a, mx, my) = wires.iter().fold((0.0, 0.0, 0.0), |s, w| (s.0 + w.1, s.1 + w.2, s.2 + w.3));
        let h = (base - o).dot(n);
        // Position relative to `o`, integrated over the face.
        let first = (base - o) * a + ex * mx + ey * my;
        let sum = if body.sheet { Sum { area: a, flux: 0.0, moment: first } } else { Sum { area: a, flux: h * a, moment: first * h } };
        (sum, wires.iter().filter(|w| w.1 < 0.0).map(|w| w.0).collect())
    };
    let sums: Vec<(Sum, Vec<usize>)> = if many { (0..skins.len()).into_par_iter().map(summed).collect() } else { (0..skins.len()).map(summed).collect() };

    let mut total = Sum::default();
    sums.iter().for_each(|s| total.add(s.0, 1.0));
    let volume = if body.sheet { 0.0 } else { total.flux / 3.0 };
    let center = if body.sheet { o + total.moment / total.area } else { o + total.moment / (4.0 * volume) };
    let mass = Mass { volume, area: total.area, center: if center.is_finite() { tidy(center, size) } else { o } };

    let origin = |t: &[u32]| (Origin { feature: t[0], role: 0 }, t[1..].to_vec());
    let faces = skins.iter().enumerate().map(|(i, s)| {
        let (kind, b) = (s.kind(), face_box[i]);
        let mut mid = b.center();
        if let FaceKind::Flat { normal } = kind {
            let on = of_face[i].first().and_then(|(e, _)| curves[*e].as_ref()).map_or(mid, |c| c.d0(c.a));
            mid = mid - normal * (mid - on).dot(normal);
        }
        let (origin, also) = origin(&body.face_tags[i]);
        FaceInfo { kind, bounds: tidy_box(b, size), mid: tidy(mid, size), area: sums[i].0.area, convex: if matches!(kind, FaceKind::Flat { .. }) { None } else { s.convex() }, origin, also }
    }).collect();

    let edge = |i: usize| -> EdgeInfo {
        let e = &parts.edges[i];
        let (origin, also) = origin(&body.edge_tags[i]);
        let sides = [e.sides.first().map_or(0, |s| s.face), e.sides.get(1).or(e.sides.first()).map_or(0, |s| s.face)];
        let inner = e.sides.iter().any(|s| sums[s.face].1.contains(&s.wire));
        let Some(c) = &curves[i] else { return EdgeInfo { kind: EdgeKind::Other, bounds: edge_box[i], len: 0.0, mid: edge_box[i].center(), bend: Bend::Smooth, inner, faces: sides, origin, also } };
        let kind = match c.kind {
            CurveKind::Line { d, .. } => EdgeKind::Line { dir: d },
            CurveKind::Circle { at, r } => EdgeKind::Circle { center: at.o, axis: at.z, r },
            _ => EdgeKind::Other,
        };
        let mid = match c.kind { CurveKind::Circle { at, .. } if c.is_full() => at.o, _ => c.d0(c.half()) };
        EdgeInfo { kind, bounds: tidy_box(edge_box[i], size), len: c.length(), mid: tidy(mid, size), bend: bend(e, c, &skins), inner, faces: sides, origin, also }
    };
    let edges = if many { (0..parts.edges.len()).into_par_iter().map(edge).collect() } else { (0..parts.edges.len()).map(edge).collect() };
    Ok(Info { faces, edges, mass, bounds })
}

fn bend(e: &crate::body::RealEdge, c: &Curve, skins: &[Skin]) -> Bend {
    let [s, r] = &e.sides[..] else { return Bend::Convex };
    // A free-form neighbour meets the other face only to within its own accuracy.
    let loose = [s, r].iter().any(|s| matches!(skins[s.face].surf.kind, SurfKind::Other));
    let limit = if loose { 1e-2 } else { 1e-3 };
    let mut most = 0.0f64;
    for k in [0.5, 0.15, 0.85] {
        let t = c.a + (c.b - c.a) * k;
        let normal = |s: &Side| { let q = skins[s.face].uv_at(&e.edge, s.reversed, t)?; skins[s.face].normal(q.x, q.y) };
        let (Some(n1), Some(n2), Some(d)) = (normal(s), normal(r), c.d1(t).1.normalized()) else { continue };
        // Into the first face, square to the edge.
        let into = n1.cross(if s.reversed { -d } else { d });
        let x = into.dot(n2);
        // Two faces back to back: a knife edge.
        let x = if x.abs() < limit && n1.dot(n2) < 0.0 { -1.0 } else { x };
        if x.abs() > most.abs() { most = x; }
    }
    if most.abs() < limit { Bend::Smooth } else if most < 0.0 { Bend::Convex } else { Bend::Concave }
}

/// Edges that go on smoothly from the chosen ones, between the same faces or faces that go over
/// into those smoothly. Gives each new edge, the one it goes on from, and which face goes on as which.
pub fn onwards(body: &Body, chosen: &[usize]) -> Res<Vec<(usize, usize, [(usize, usize); 2])>> {
    const SAME: f64 = 5e-3;
    let (info, parts) = (body.edges()?, &body.parts);
    let mut corners = occt_topo::IndexedMapOfShape::new();
    let mut at: Vec<Vec<(usize, bool)>> = vec![];
    let ends: Vec<[usize; 2]> = parts.edges.iter().enumerate().map(|(i, e)| {
        let (a, b) = occt_topo::top_exp::vertices(&e.edge.oriented(Orientation::Forward), false);
        [(a, false), (b, true)].map(|(v, end)| {
            let k = corners.add(v.as_shape()) - 1;
            if k >= at.len() { at.resize(k + 1, vec![]); }
            at[k].push((i, end));
            k
        })
    }).collect();
    // The way into an edge from one of its ends, and the normals of its two faces there.
    let look = |i: usize, end: bool| -> Option<(Vec3, [(usize, Vec3); 2])> {
        let e = &parts.edges[i];
        let (c, [s, r]) = (Curve::of(&e.edge)?, &e.sides[..]) else { return None };
        let t = if end { c.b } else { c.a };
        let normal = |s: &Side| { let k = Skin::of(&parts.faces[s.face]).ok()?; let q = k.uv_at(&e.edge, s.reversed, t)?; Some((s.face, k.normal(q.x, q.y)?)) };
        Some((c.d1(t).1.normalized()? * if end { -1.0 } else { 1.0 }, [normal(s)?, normal(r)?]))
    };
    let mut done: std::collections::HashSet<usize> = chosen.iter().copied().collect();
    let (mut out, mut todo) = (vec![], chosen.to_vec());
    while let Some(i) = todo.pop() {
        if ends[i][0] == ends[i][1] { continue; }
        for end in [false, true] {
            let near: Vec<(usize, bool)> = at[ends[i][end as usize]].iter().copied().filter(|(j, _)| *j != i && info[*j].bend == info[i].bend && ends[*j][0] != ends[*j][1]).collect();
            if near.is_empty() { continue; }
            let Some((d, n)) = look(i, end) else { continue };
            let next: Vec<(usize, [(usize, usize); 2])> = near.iter().filter_map(|(j, end)| {
                let (e, m) = look(*j, *end)?;
                let like = |a: Vec3, b: Vec3| a.dist(b) < SAME;
                if !like(d, -e) { return None; }
                [[0, 1], [1, 0]].iter().find(|o| (0..2).all(|k| like(n[k].1, m[o[k]].1))).map(|o| (*j, [0, 1].map(|k| (n[k].0, m[o[k]].0))))
            }).collect();
            let [(j, faces)] = next[..] else { continue };
            if done.insert(j) { out.push((j, i, faces)); todo.push(j); }
        }
    }
    Ok(out)
}

/// True if the port sees the surface as one of its elementary kinds.
pub fn elementary(f: &Face) -> bool { Surf::of(f).is_ok_and(|s| !matches!(s.kind, SurfKind::Other)) }
