//! Curves and surfaces of the port as this crate measures them: in space, with the location
//! of their edge or face applied, and with closed forms for the elementary kinds.
use crate::fail::{Explain, Res};
use crate::spline::{Base, Fast};
use kern_math::{Aabb3, Frame, Vec2, Vec3};
use occt_geom::{Curve as OCurve, GeomCurve, GeomSurface, HCurve, HSurface, Surface as OSurface};
use occt_gp::{Ax1, Ax2, Ax3, Dir, Pnt, Trsf};
use occt_topo::brep::tool as bt;
use occt_topo::{Edge, Face, Location};
use rayon::prelude::*;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::sync::{Arc, OnceLock};

pub type OVec = occt_gp::Vec3;

pub fn pnt(p: Vec3) -> Pnt { Pnt::new(p.x, p.y, p.z) }
pub fn ovec(v: Vec3) -> OVec { OVec::new(v.x, v.y, v.z) }
pub fn dir(v: Vec3) -> Res<Dir> { Dir::new(v.x, v.y, v.z).because("a direction has no length") }
pub fn at(p: &Pnt) -> Vec3 { Vec3::new(p.x(), p.y(), p.z()) }
pub fn of_vec(v: &OVec) -> Vec3 { Vec3::new(v.x(), v.y(), v.z()) }
pub fn ax1(o: Vec3, d: Vec3) -> Res<Ax1> { Ok(Ax1::new(pnt(o), dir(d)?)) }
pub fn ax2(f: &Frame) -> Res<Ax2> { Ax2::new(pnt(f.origin()), dir(f.z())?, dir(f.x())?).because("a plane has no direction") }
pub fn ax3(f: &Frame) -> Res<Ax3> { Ok(Ax3::from_ax2(&ax2(f)?)) }

pub fn coord(v: Vec3, i: usize) -> f64 { [v.x, v.y, v.z][i] }

/// Gauss-Legendre nodes and weights on `[-1, 1]`.
pub fn gauss(n: usize) -> &'static [(f64, f64)] {
    static T: OnceLock<Vec<Vec<(f64, f64)>>> = OnceLock::new();
    &T.get_or_init(|| (0..=24).map(rule).collect())[n]
}

fn rule(n: usize) -> Vec<(f64, f64)> {
    (0..n).map(|i| {
        // Newton on the Legendre polynomial from the usual first guess.
        let mut x = (PI * (i as f64 + 0.75) / (n as f64 + 0.5)).cos();
        let mut dp = 1.0;
        for _ in 0..64 {
            let (mut p0, mut p1) = (1.0, x);
            for k in 2..=n { (p0, p1) = (p1, ((2 * k - 1) as f64 * x * p1 - (k - 1) as f64 * p0) / k as f64); }
            dp = if n == 1 { 1.0 } else { n as f64 * (x * p1 - p0) / (x * x - 1.0) };
            let step = p1 / dp;
            x -= step;
            if step.abs() < 1e-16 { break; }
        }
        (x, 2.0 / ((1.0 - x * x) * dp * dp))
    }).collect()
}

/// `n` equal parts so that none is longer than `step`.
fn cuts(a: f64, b: f64, step: f64, out: &mut Vec<f64>) {
    let n = ((b - a) / step - 1e-9).ceil().max(1.0) as usize;
    out.extend((0..=n).map(|i| a + (b - a) * i as f64 / n as f64));
}

/// `a`, `b` and the knots between them.
fn knots(a: f64, b: f64, all: &[f64], out: &mut Vec<f64>) {
    let e = 1e-9 * (b - a);
    out.push(a);
    out.extend(all.iter().copied().filter(|k| *k > a + e && *k < b - e));
    out.push(b);
}

/// A coordinate system that a mirrored copy may have turned left-handed.
#[derive(Clone, Copy, Debug)]
pub struct Axes { pub o: Vec3, pub x: Vec3, pub y: Vec3, pub z: Vec3 }

impl Axes {
    fn of(p: &Pnt, x: &Dir, y: &Dir, z: &Dir, t: Option<&Trsf>) -> Self {
        let (mut o, mut v) = (*p, [*x, *y, *z].map(|d| OVec::from_dir(&d)));
        if let Some(t) = t { o.transform(t); v.iter_mut().for_each(|v| v.transform(t)); }
        let [x, y, z] = v.map(|v| { let v = of_vec(&v); v.normalized().unwrap_or(v) });
        Self { o: at(&o), x, y, z }
    }
}

fn placed(l: &Location) -> Option<Trsf> { (!l.is_identity()).then(|| *l.transformation()) }
fn put(p: &Pnt, t: &Option<Trsf>) -> Vec3 { at(&t.as_ref().map_or(*p, |t| p.transformed(t))) }
fn turn(v: &OVec, t: &Option<Trsf>) -> Vec3 { of_vec(&t.as_ref().map_or(*v, |t| v.transformed(t))) }

#[derive(Clone, Copy, Debug)]
pub enum CurveKind {
    Line { o: Vec3, d: Vec3 },
    Circle { at: Axes, r: f64 },
    /// `o + cos t p + sin t q`.
    Ellipse { o: Vec3, p: Vec3, q: Vec3 },
    Other,
}

/// The curve of an edge between two parameters.
#[derive(Clone, Debug)]
pub struct Curve { pub kind: CurveKind, raw: HCurve, trsf: Option<Trsf>, pub a: f64, pub b: f64 }

fn basis_curve(c: &OCurve) -> &OCurve { if let OCurve::Trimmed(t) = c { basis_curve(t.basis_curve()) } else { c } }

fn curve_breaks(c: &OCurve, a: f64, b: f64, out: &mut Vec<f64>) {
    match c {
        OCurve::Line(_) => out.extend([a, b]),
        OCurve::Circle(_) | OCurve::Ellipse(_) => cuts(a, b, FRAC_PI_2, out),
        OCurve::BSpline(s) => {
            let k = s.knots();
            // A periodic curve may be used beyond its first period.
            if s.is_periodic() && (a < k[0] - 1e-12 || b > k[k.len() - 1] + 1e-12) {
                let period = k[k.len() - 1] - k[0];
                let from = ((a - k[0]) / period).floor() as i64;
                let to = ((b - k[0]) / period).ceil() as i64;
                let all: Vec<f64> = (from..=to).flat_map(|i| k[1..].iter().map(move |k| k + i as f64 * period)).collect();
                knots(a, b, &all, out);
            } else { knots(a, b, k, out) }
        }
        OCurve::Bezier(_) => out.extend([a, b]),
        OCurve::Trimmed(t) => curve_breaks(t.basis_curve(), a, b, out),
        OCurve::Offset(o) => curve_breaks(o.basis_curve(), a, b, out),
        OCurve::Hyperbola(_) | OCurve::Parabola(_) => cuts(a, b, (b - a) / 8.0, out),
    }
}

impl Curve {
    /// `None` for an edge without a curve in space.
    pub fn of(e: &Edge) -> Option<Self> {
        let (c, l, a, b) = bt::curve(e);
        Some(Self::new(c?, placed(&l), a, b))
    }

    pub fn whole(c: &HCurve) -> Self { Self::new(c.clone(), None, c.first_parameter(), c.last_parameter()) }

    fn new(raw: HCurve, trsf: Option<Trsf>, a: f64, b: f64) -> Self {
        let t = trsf.as_ref();
        let scale = t.map_or(1.0, |t| t.scale_factor().abs());
        let kind = match basis_curve(&raw) {
            OCurve::Line(l) => { let v = turn(&OVec::from_dir(l.lin().direction()), &trsf); CurveKind::Line { o: put(l.lin().location(), &trsf), d: v } }
            OCurve::Circle(c) => { let p = c.position(); CurveKind::Circle { at: Axes::of(p.location(), p.x_direction(), p.y_direction(), p.direction(), t), r: c.radius() * scale } }
            OCurve::Ellipse(c) => {
                let p = c.position();
                let f = Axes::of(p.location(), p.x_direction(), p.y_direction(), p.direction(), t);
                CurveKind::Ellipse { o: f.o, p: f.x * (c.major_radius() * scale), q: f.y * (c.minor_radius() * scale) }
            }
            _ => CurveKind::Other,
        };
        Self { kind, raw, trsf, a, b }
    }

    pub fn d0(&self, t: f64) -> Vec3 {
        match self.kind {
            CurveKind::Line { o, d } => o + d * t,
            CurveKind::Circle { at, r } => { let (s, c) = t.sin_cos(); at.o + at.x * (r * c) + at.y * (r * s) }
            CurveKind::Ellipse { o, p, q } => { let (s, c) = t.sin_cos(); o + p * c + q * s }
            CurveKind::Other => self.raw.d0(t).map_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN), |p| put(&p, &self.trsf)),
        }
    }

    pub fn d1(&self, t: f64) -> (Vec3, Vec3) {
        match self.kind {
            CurveKind::Line { o, d } => (o + d * t, d),
            CurveKind::Circle { at, r } => { let (s, c) = t.sin_cos(); (at.o + at.x * (r * c) + at.y * (r * s), at.y * (r * c) - at.x * (r * s)) }
            CurveKind::Ellipse { o, p, q } => { let (s, c) = t.sin_cos(); (o + p * c + q * s, q * c - p * s) }
            CurveKind::Other => self.raw.d1(t).map_or((Vec3::new(f64::NAN, f64::NAN, f64::NAN), Vec3::ZERO), |r| (put(&r.p, &self.trsf), turn(&r.d1, &self.trsf))),
        }
    }

    fn d2(&self, t: f64) -> Option<(Vec3, Vec3, Vec3)> {
        let r = self.raw.d2(t).ok()?;
        Some((put(&r.p, &self.trsf), turn(&r.d1, &self.trsf), turn(&r.d2, &self.trsf)))
    }

    /// Like `d0`, but far beyond the ends of a free-form curve it goes straight on.
    pub fn beyond(&self, t: f64) -> Vec3 {
        if !matches!(self.kind, CurveKind::Other) || t >= self.a && t <= self.b { return self.d0(t); }
        let k = self.breaks();
        let c = t.clamp(self.a - 0.5 * (k[1] - k[0]), self.b + 0.5 * (k[k.len() - 1] - k[k.len() - 2]));
        let (p, d) = self.d1(c);
        p + d * (t - c)
    }

    /// Both lie on one line or circle.
    pub fn same(&self, o: &Self) -> bool {
        match (self.kind, o.kind) {
            (CurveKind::Line { o: p, d }, CurveKind::Line { o: q, d: e }) => d.cross(e).norm() < 1e-9 && (q - p).cross(d).norm() < 1e-6,
            (CurveKind::Circle { at: a, r }, CurveKind::Circle { at: b, r: s }) => (r - s).abs() < 1e-6 && a.o.dist(b.o) < 1e-6 && a.z.cross(b.z).norm() < 1e-9,
            _ => false,
        }
    }

    /// Between two of them the curve is smooth and turns by at most a right angle.
    pub fn breaks(&self) -> Vec<f64> {
        let mut v = vec![];
        curve_breaks(&self.raw, self.a, self.b, &mut v);
        v
    }

    pub fn is_full(&self) -> bool { matches!(self.kind, CurveKind::Circle { .. } | CurveKind::Ellipse { .. }) && self.b - self.a > TAU - 1e-9 }

    pub fn length(&self) -> f64 {
        match self.kind {
            CurveKind::Line { d, .. } => (self.b - self.a) * d.norm(),
            CurveKind::Circle { r, .. } => (self.b - self.a) * r,
            _ => self.breaks().windows(2).map(|w| self.piece(w[0], w[1])).sum(),
        }
    }

    fn piece(&self, a: f64, b: f64) -> f64 {
        let (m, h) = (0.5 * (a + b), 0.5 * (b - a));
        gauss(12).iter().map(|(x, w)| w * h * self.d1(m + h * x).1.norm()).sum()
    }

    /// Parameter at half the length.
    pub fn half(&self) -> f64 {
        if !matches!(self.kind, CurveKind::Ellipse { .. } | CurveKind::Other) { return 0.5 * (self.a + self.b); }
        let (k, mut left) = (self.breaks(), 0.5 * self.length());
        for w in k.windows(2) {
            let l = self.piece(w[0], w[1]);
            if l < left { left -= l; continue; }
            let (mut lo, mut hi) = (w[0], w[1]);
            for _ in 0..40 { let m = 0.5 * (lo + hi); if self.piece(w[0], m) < left { lo = m } else { hi = m } }
            return 0.5 * (lo + hi);
        }
        self.b
    }

    pub fn bounds(&self) -> Aabb3 {
        let mut b = Aabb3::from_points([self.d0(self.a), self.d0(self.b)]);
        match self.kind {
            CurveKind::Line { .. } => {}
            CurveKind::Circle { at, r } => self.conic(at.x * r, at.y * r, &mut b),
            CurveKind::Ellipse { p, q, .. } => self.conic(p, q, &mut b),
            CurveKind::Other => {
                const N: usize = 8;
                let k = self.breaks();
                let t: Vec<f64> = k.windows(2).flat_map(|w| (0..N).map(move |i| w[0] + (w[1] - w[0]) * i as f64 / N as f64)).chain([self.b]).collect();
                let p: Vec<Vec3> = t.iter().map(|t| self.d0(*t)).collect();
                b = p.iter().fold(b, |b, p| b.include(*p));
                for i in 0..3 {
                    for (j, w) in p.windows(3).enumerate() {
                        let (l, m, r) = (coord(w[0], i), coord(w[1], i), coord(w[2], i));
                        if (m - l) * (r - m) > 0.0 || (m - l == 0.0 && r - m == 0.0) { continue; }
                        // Only extremes that could still widen the box.
                        let reach = (m - l).abs().max((r - m).abs());
                        if m - reach > coord(b.min, i) && m + reach < coord(b.max, i) { continue; }
                        b = b.include(self.extreme(i, t[j], t[j + 1], t[j + 2]));
                    }
                }
            }
        }
        b
    }

    /// Newton for a zero of one coordinate's derivative.
    fn extreme(&self, i: usize, lo: f64, mut t: f64, hi: f64) -> Vec3 {
        for _ in 0..20 {
            let Some((_, d, dd)) = self.d2(t) else { break };
            let step = coord(d, i) / coord(dd, i);
            if !step.is_finite() { break; }
            let next = (t - step).clamp(lo, hi);
            if (next - t).abs() <= 1e-14 * (hi - lo) { break; }
            t = next;
        }
        self.d0(t)
    }

    fn conic(&self, p: Vec3, q: Vec3, b: &mut Aabb3) {
        for i in 0..3 {
            let t = coord(q, i).atan2(coord(p, i));
            for t in [t, t + PI] {
                let t = t + ((self.a - t) / TAU).ceil() * TAU;
                if t <= self.b { *b = b.include(self.d0(t)); }
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SurfKind {
    Plane,
    Cylinder { r: f64 },
    /// Radius `r` at height 0, growing with `sin` along the side.
    Cone { r: f64, sin: f64, cos: f64 },
    Sphere { r: f64 },
    Torus { major: f64, minor: f64 },
    Other,
}

/// The surface of a face. `at` means nothing for `Other`.
#[derive(Clone, Debug)]
pub struct Surf { pub kind: SurfKind, pub at: Axes, raw: HSurface, trsf: Option<Trsf>, wide: OnceLock<[f64; 4]>, fast: OnceLock<Option<Arc<Fast>>> }

pub fn basis_surface(s: &OSurface) -> &OSurface { if let OSurface::RectangularTrimmed(t) = s { basis_surface(t.basis_surface()) } else { s } }

fn surface_breaks(s: &OSurface, along_u: bool, a: f64, b: f64, out: &mut Vec<f64>) {
    let knots_of = |k: &[f64], periodic: bool, out: &mut Vec<f64>| {
        if periodic {
            let (n, period) = (k.len(), k[k.len() - 1] - k[0]);
            let (from, to) = (((a - k[0]) / period).floor() as i64, ((b - k[0]) / period).ceil() as i64);
            let all: Vec<f64> = (from..=to).flat_map(|i| k[1..n].iter().map(move |k| k + i as f64 * period)).collect();
            knots(a, b, &all, out)
        } else { knots(a, b, k, out) }
    };
    match (s, along_u) {
        (OSurface::Plane(_), _) | (OSurface::Bezier(_), _) | (OSurface::Cylinder(_) | OSurface::Cone(_) | OSurface::LinearExtrusion(_), false) => out.extend([a, b]),
        (OSurface::Cylinder(_) | OSurface::Cone(_) | OSurface::Sphere(_) | OSurface::Torus(_), _) | (OSurface::Revolution(_), true) => cuts(a, b, FRAC_PI_2, out),
        // Beyond its ends a spline goes on as the last piece does.
        (OSurface::BSpline(s), true) if !s.is_u_periodic() => knots(a, b, &s.u_knots()[1..s.u_knots().len() - 1], out),
        (OSurface::BSpline(s), false) if !s.is_v_periodic() => knots(a, b, &s.v_knots()[1..s.v_knots().len() - 1], out),
        (OSurface::BSpline(s), true) => knots_of(s.u_knots(), s.is_u_periodic(), out),
        (OSurface::BSpline(s), false) => knots_of(s.v_knots(), s.is_v_periodic(), out),
        (OSurface::RectangularTrimmed(t), _) => surface_breaks(t.basis_surface(), along_u, a, b, out),
        (OSurface::Offset(o), _) => surface_breaks(o.basis_surface(), along_u, a, b, out),
        (OSurface::LinearExtrusion(e), true) => curve_breaks(e.basis_curve(), a, b, out),
        (OSurface::Revolution(r), false) => curve_breaks(r.basis_curve(), a, b, out),
    }
}

impl Surf {
    pub fn of(f: &Face) -> Res<Self> {
        let (s, l) = bt::surface(f);
        let raw = s.because("a face has no surface")?;
        let trsf = placed(&l);
        let t = trsf.as_ref();
        let scale = t.map_or(1.0, |t| t.scale_factor().abs());
        let axes = |p: &Ax3| Axes::of(p.location(), p.x_direction(), p.y_direction(), p.direction(), t);
        let (kind, at) = match basis_surface(&raw) {
            OSurface::Plane(p) => (SurfKind::Plane, axes(p.position())),
            OSurface::Cylinder(c) => (SurfKind::Cylinder { r: c.radius() * scale }, axes(c.position())),
            OSurface::Cone(c) => { let (sin, cos) = c.semi_angle().sin_cos(); (SurfKind::Cone { r: c.ref_radius() * scale, sin, cos }, axes(c.position())) }
            OSurface::Sphere(c) => (SurfKind::Sphere { r: c.radius() * scale }, axes(c.position())),
            OSurface::Torus(c) => (SurfKind::Torus { major: c.major_radius() * scale, minor: c.minor_radius() * scale }, axes(c.position())),
            _ => (SurfKind::Other, Axes { o: Vec3::ZERO, x: Vec3::X, y: Vec3::Y, z: Vec3::Z }),
        };
        Ok(Self { kind, at, raw, trsf, wide: OnceLock::new(), fast: OnceLock::new() })
    }

    /// A spline surface ready for many points.
    pub fn fast(&self) -> Option<&Fast> { self.fast.get_or_init(|| Fast::of(basis_surface(&self.raw), |p| put(p, &self.trsf)).map(Arc::new)).as_deref() }

    /// Point and both derivatives.
    pub fn d1(&self, u: f64, v: f64) -> (Vec3, Vec3, Vec3) {
        // Distance from the axis, height along it, and their derivatives.
        let (rho, z, rho1, z1) = match self.kind {
            SurfKind::Plane => return (self.at.o + self.at.x * u + self.at.y * v, self.at.x, self.at.y),
            SurfKind::Other => return match self.fast() {
                Some(f) => f.d1(u, v),
                None => self.raw.d1(u, v).map_or((Vec3::new(f64::NAN, f64::NAN, f64::NAN), Vec3::ZERO, Vec3::ZERO), |r| (put(&r.p, &self.trsf), turn(&r.d1u, &self.trsf), turn(&r.d1v, &self.trsf))),
            },
            SurfKind::Cylinder { r } => (r, v, 0.0, 1.0),
            SurfKind::Cone { r, sin, cos } => (r + v * sin, v * cos, sin, cos),
            SurfKind::Sphere { r } => { let (s, c) = v.sin_cos(); (r * c, r * s, -r * s, r * c) }
            SurfKind::Torus { major, minor } => { let (s, c) = v.sin_cos(); (major + minor * c, minor * s, -minor * s, minor * c) }
        };
        let (s, c) = u.sin_cos();
        let (e, e1) = (self.at.x * c + self.at.y * s, self.at.y * c - self.at.x * s);
        (self.at.o + e * rho + self.at.z * z, e1 * rho, e * rho1 + self.at.z * z1)
    }

    pub fn d0(&self, u: f64, v: f64) -> Vec3 {
        if matches!(self.kind, SurfKind::Other) && self.fast().is_none() { return self.raw.d0(u, v).map_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN), |p| put(&p, &self.trsf)); }
        self.d1(u, v).0
    }

    /// How far a free-form surface can be followed: half a piece beyond its bounds.
    fn limits(&self) -> [f64; 4] {
        *self.wide.get_or_init(|| {
            let (u0, u1, v0, v1) = self.raw.bounds();
            let s = basis_surface(&self.raw);
            let wider = |a: f64, b: f64, periodic: bool, k: &dyn Fn() -> Vec<f64>| {
                if periodic || !a.is_finite() || !b.is_finite() { return [f64::NEG_INFINITY, f64::INFINITY]; }
                let k = k();
                [a - 0.5 * (k[1] - k[0]), b + 0.5 * (k[k.len() - 1] - k[k.len() - 2])]
            };
            let ([a, b], [c, d]) = (wider(u0, u1, s.is_u_periodic(), &|| self.u_breaks(u0, u1)), wider(v0, v1, s.is_v_periodic(), &|| self.v_breaks(v0, v1)));
            [a, b, c, d]
        })
    }

    fn inside(&self, u: f64, v: f64) -> (f64, f64) { let [a, b, c, d] = self.limits(); (u.clamp(a, b), v.clamp(c, d)) }

    /// The breaks between two parameters that may lie beyond the bounds, with the places from where
    /// on `reach` goes straight.
    pub fn reach_breaks(&self, lo: Vec2, hi: Vec2) -> (Vec<f64>, Vec<f64>) {
        let [a, b, c, d] = self.limits();
        let with = |mut k: Vec<f64>, x: [f64; 2]| { let (lo, hi) = (k[0], k[k.len() - 1]); k.extend(x.into_iter().filter(|x| *x > lo && *x < hi)); k.sort_by(f64::total_cmp); k };
        (with(self.u_breaks(lo.x, hi.x), [a, b]), with(self.v_breaks(lo.y, hi.y), [c, d]))
    }

    /// Like `d1`, but far beyond the bounds of a free-form surface it goes straight on.
    pub fn reach(&self, u: f64, v: f64) -> (Vec3, Vec3, Vec3) {
        if !matches!(self.kind, SurfKind::Other) { return self.d1(u, v); }
        let (x, y) = self.inside(u, v);
        let (p, a, b) = self.d1(x, y);
        (p + a * (u - x) + b * (v - y), a, b)
    }

    /// Point and normal for `reach`.
    pub fn spot(&self, u: f64, v: f64) -> Option<(Vec3, Vec3)> {
        if !matches!(self.kind, SurfKind::Other) { return Some((self.d0(u, v), self.normal(u, v)?)); }
        let (x, y) = self.inside(u, v);
        self.on_from(self.d1(x, y), (x, y), (u, v))
    }

    /// From the place `(x, y)` inside the limits on to `(u, v)`.
    fn on_from(&self, (p, a, b): (Vec3, Vec3, Vec3), (x, y): (f64, f64), (u, v): (f64, f64)) -> Option<(Vec3, Vec3)> {
        let n = if a.norm() > 1e-9 && b.norm() > 1e-9 { a.cross(b).normalized() } else { None };
        Some((p + a * (u - x) + b * (v - y), n.or_else(|| self.normal(x, y))?))
    }

    /// `spot` for all pairs, `u` by `u`.
    pub fn spots(&self, us: &[f64], vs: &[f64]) -> Option<Vec<(Vec3, Vec3)>> {
        let fast = if matches!(self.kind, SurfKind::Other) { self.fast() } else { None };
        let Some(fast) = fast else { return us.par_iter().map(|u| vs.iter().map(|v| self.spot(*u, *v)).collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>().map(|v| v.concat()) };
        let at: Vec<(f64, f64, Base)> = vs.iter().map(|v| { let y = self.inside(0.0, *v).1; (*v, y, fast.base(y)) }).collect();
        us.par_iter().with_min_len(16).map(|u| {
            let x = self.inside(*u, 0.0).0;
            let row = fast.row(x);
            at.iter().map(|(v, y, b)| self.on_from(row.at(b), (x, *y), (*u, *v))).collect::<Option<Vec<_>>>()
        }).collect::<Option<Vec<_>>>().map(|v| v.concat())
    }

    /// Point, first and second derivatives (by `u`, both, `v`) for `reach`. Where that goes
    /// straight on, the second ones are zero.
    pub fn bent(&self, u: f64, v: f64) -> [Vec3; 6] {
        let (x, y) = self.inside(u, v);
        if (x, y) != (u, v) { let (p, a, b) = self.reach(u, v); return [p, a, b, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO]; }
        if let Some(f) = self.fast() { return f.d2(u, v); }
        self.raw.d2(u, v).map_or([Vec3::new(f64::NAN, f64::NAN, f64::NAN); 6], |r| { let t = |v: &OVec| turn(v, &self.trsf); [put(&r.p, &self.trsf), t(&r.d1u), t(&r.d1v), t(&r.d2u), t(&r.d2uv), t(&r.d2v)] })
    }

    /// Direction of `du x dv`, also where one of them vanishes (the tip of a cone, the pole of a sphere).
    pub fn normal(&self, u: f64, v: f64) -> Option<Vec3> {
        let hand = if self.at.x.cross(self.at.y).dot(self.at.z) < 0.0 { -1.0 } else { 1.0 };
        let e = |u: f64| { let (s, c) = u.sin_cos(); self.at.x * c + self.at.y * s };
        match self.kind {
            SurfKind::Plane => Some(self.at.x.cross(self.at.y)),
            SurfKind::Cylinder { .. } => Some(e(u) * hand),
            // Beyond the tip the radius is negative and the normal turns over.
            SurfKind::Cone { r, sin, cos } => Some((e(u) * cos - self.at.z * sin) * if r + v * sin < 0.0 { -hand } else { hand }),
            SurfKind::Sphere { .. } | SurfKind::Torus { .. } => { let (s, c) = v.sin_cos(); Some((e(u) * c + self.at.z * s) * hand) }
            SurfKind::Other => {
                let n = |u, v| { let (_, a, b) = self.d1(u, v); a.cross(b).normalized().filter(|_| a.norm() > 1e-9 && b.norm() > 1e-9) };
                n(u, v).or_else(|| { let (u0, u1, v0, v1) = self.raw.bounds(); let c = |a: f64, b: f64, x: f64| if a.is_finite() && b.is_finite() { x + (0.5 * (a + b) - x) * 1e-4 } else { x }; n(c(u0, u1, u), c(v0, v1, v)) })
            }
        }
    }

    pub fn u_breaks(&self, a: f64, b: f64) -> Vec<f64> { let mut v = vec![]; surface_breaks(&self.raw, true, a, b, &mut v); v }
    pub fn v_breaks(&self, a: f64, b: f64) -> Vec<f64> { let mut v = vec![]; surface_breaks(&self.raw, false, a, b, &mut v); v }

    /// Gauss points per span that integrate position times normal exactly, or nearly so.
    pub fn points(&self) -> (usize, usize) {
        match basis_surface(&self.raw) {
            OSurface::Plane(_) => (2, 2),
            OSurface::Cylinder(_) | OSurface::Cone(_) => (8, 3),
            OSurface::Sphere(_) | OSurface::Torus(_) => (8, 8),
            OSurface::BSpline(s) => ((2 * s.u_degree() as usize + 1).clamp(4, 16), (2 * s.v_degree() as usize + 1).clamp(4, 16)),
            OSurface::Bezier(s) => ((2 * s.u_degree() as usize + 1).clamp(4, 20), (2 * s.v_degree() as usize + 1).clamp(4, 20)),
            OSurface::LinearExtrusion(_) => (10, 3),
            _ => (10, 10),
        }
    }


    /// The normal if a free-form surface is really flat.
    pub fn flat(&self) -> Option<Vec3> {
        let poles = match basis_surface(&self.raw) {
            OSurface::Plane(_) => return self.normal(0.0, 0.0),
            OSurface::BSpline(s) => s.poles(),
            OSurface::Bezier(s) => s.poles(),
            _ => return None,
        };
        let p: Vec<Vec3> = poles.iter().map(|p| put(p, &self.trsf)).collect();
        // The largest triangle that starts at the first point.
        let o = p[0];
        let far = p.iter().map(|q| *q - o).max_by(|a, b| a.norm2().total_cmp(&b.norm2()))?;
        let n = p.iter().map(|q| far.cross(*q - o)).max_by(|a, b| a.norm2().total_cmp(&b.norm2()))?.normalized()?;
        if p.iter().any(|q| (*q - o).dot(n).abs() > 1e-7) { return None; }
        let (u0, u1, v0, v1) = self.raw.bounds();
        let m = self.normal(0.5 * (u0 + u1), 0.5 * (v0 + v1))?;
        Some(if m.dot(n) < 0.0 { -n } else { n })
    }

    /// For two forms of one surface: their faces look the same way. `turned` if one face is used
    /// against its surface and the other is not.
    pub fn faces_like(&self, o: &Self, turned: bool) -> bool {
        let hand = |a: &Axes| a.x.cross(a.y).dot(a.z) < 0.0;
        let along = match self.kind { SurfKind::Plane => self.at.x.cross(self.at.y).dot(o.at.x.cross(o.at.y)) > 0.0, _ => hand(&self.at) == hand(&o.at) };
        along != turned
    }

    /// Both lie in one plane, cylinder, cone, sphere or torus, whichever way they face.
    pub fn same(&self, o: &Self) -> bool {
        let (a, b) = (&self.at, &o.at);
        let near = |x: f64, y: f64| (x - y).abs() <= 1e-7;
        let parallel = a.z.cross(b.z).norm() <= 1e-9;
        let d = b.o - a.o;
        match (self.kind, o.kind) {
            (SurfKind::Plane, SurfKind::Plane) => parallel && near(d.dot(a.z), 0.0),
            (SurfKind::Cylinder { r }, SurfKind::Cylinder { r: s }) => parallel && near(r, s) && d.cross(a.z).norm() <= 1e-7,
            (SurfKind::Sphere { r }, SurfKind::Sphere { r: s }) => near(r, s) && d.norm() <= 1e-7,
            (SurfKind::Torus { major, minor }, SurfKind::Torus { major: m, minor: n }) => parallel && near(major, m) && near(minor, n) && d.norm() <= 1e-7,
            (SurfKind::Cone { r, sin, cos }, SurfKind::Cone { r: s, sin: t, cos: c }) => {
                parallel && near(cos, c) && {
                    let (p, q) = (a.o - a.z * (r / sin * cos), b.o - b.z * (s / t * c));
                    // Two cones back to back share tip and axis; the sign tells them apart.
                    p.dist(q) <= 1e-7 && sin * t * a.z.dot(b.z) > 0.0
                }
            }
            _ => false,
        }
    }
}
