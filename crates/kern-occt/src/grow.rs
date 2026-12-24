//! Moves every face of a solid by its own distance while sharp edges stay sharp: `offset` and
//! `shell` are made of this. Faces may also have got other surfaces before, for a draft.
//!
//! A moved plane, cylinder, cone, sphere or torus is again one, so corners are exactly where the
//! moved surfaces meet, and edges are traced between them. Rounds and chamfers that the move uses
//! up become sharp edges; pins, ribs, pockets and holes that it uses up disappear. Where the part
//! is too thin for the move the error says so, with the place.
use crate::body::{Body, Index, Parts, Tags, all, children};
use crate::boolean::joined;
use crate::fail::{Explain, Res, note, short};
use crate::fit;
use crate::geom::{Axes, Curve, CurveKind, Surf, SurfKind, at, dir, pnt};
use crate::profile;
use kern_math::{Vec2, Vec3};
use kern_script::kernel::{Bend, Ctx, KernelError};
use occt_geom::geom2d::{BSplineCurve2d, Curve2d, GeomCurve2d, HCurve2d, Line2d};
use occt_geom::{BSplineCurve, BSplineSurface, ConicalSurface, Curve as OCurve, CylindricalSurface, HCurve, HSurface, Plane, SphericalSurface, Surface, ToroidalSurface};
use occt_gp::{Ax2, Ax3, Dir2d, Pnt2d};
use occt_topo::brep::tool as bt;
use occt_topo::{Builder, Edge, Face, IndexedMapOfShape, Location, Orientation, Shape, ShapeEnum, Vertex, top_exp};
use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::Arc;

const WHAT: &str = "the faces cannot be moved that far";
/// A radius or length below this is used up.
const TINY: f64 = 1e-6;
/// Faces that meet at a smaller angle go over smoothly.
const SMOOTH: f64 = 2e-3;
/// How close free-form curves and surfaces come to the right ones.
const CLOSE: f64 = 1e-8;

/// An edge and whether a loop runs against it.
type Turned = (usize, bool);

/// Where an edge lies on a curved face: `c` from `a` to `b` while the edge runs from its start to its end.
#[derive(Clone)]
struct Place { face: usize, turned: bool, c: HCurve2d, a: f64, b: f64 }

impl Place {
    fn at(&self, s: f64) -> Vec2 {
        let s = if matches!(*self.c, Curve2d::Line(_)) { s } else { s.clamp(0.0, 1.0) };
        self.c.d0(self.a + (self.b - self.a) * s).map_or(Vec2::new(f64::NAN, f64::NAN), |p| Vec2::new(p.x(), p.y()))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Sort { Real, Seam, /// The tip of a cone or pole of a sphere.
    Tip }

#[derive(Clone)]
struct E { a: usize, b: usize, curve: Option<Curve>, sort: Sort, smooth: bool, on: Vec<Place>, old: Option<usize>, tags: Tags }

#[derive(Clone)]
struct Loop { id: usize, outer: bool, run: Vec<Turned> }

#[derive(Clone)]
pub struct F {
    pub surf: Surf,
    /// Outward normal of a plane.
    pub out: Vec3,
    /// 1 where the outside is away from the axis or centre, or along the normal of a free-form surface.
    pub side: f64,
    d: f64,
    open: bool,
    pub turned: bool,
    loops: Vec<Loop>,
    gone: bool,
    /// It has got another surface. Then nothing may vanish.
    pub tilted: bool,
}

/// Corners as position and parent (joined ones share an ancestor), edges and faces.
#[derive(Clone)]
pub struct Net { v: Vec<(Vec3, usize)>, e: Vec<E>, pub f: Vec<F> }

/// Why a move is not possible, and where.
pub struct Stop { faces: Vec<usize>, at: Vec3, why: &'static str }

impl From<KernelError> for Stop {
    fn from(e: KernelError) -> Self { note("grow", &e.message); Self { faces: vec![], at: Vec3::ZERO, why: "" } }
}

fn near_turn(x: f64, near: f64) -> f64 { x + ((near - x) / TAU).round() * TAU }

/// Parameters of the foot of `p` on a surface, in the turn nearest to `near`.
fn place(s: &Surf, p: Vec3, near: Vec2) -> Vec2 {
    let a = &s.at;
    let q = p - a.o;
    let (x, y, h) = (q.dot(a.x), q.dot(a.y), q.dot(a.z));
    let rho = x.hypot(y);
    let u = if rho > 1e-12 { near_turn(y.atan2(x), near.x) } else { near.x };
    match s.kind {
        SurfKind::Plane => Vec2::new(x, y),
        SurfKind::Cylinder { .. } => Vec2::new(u, h),
        SurfKind::Cone { r, sin, cos } => Vec2::new(u, (rho - r) * sin + h * cos),
        SurfKind::Sphere { .. } => Vec2::new(u, h.atan2(rho)),
        SurfKind::Torus { major, .. } => Vec2::new(u, near_turn(h.atan2(rho - major), near.y)),
        SurfKind::Other => {
            let mut w = near;
            for _ in 0..100 {
                let [o, a, b, uu, uv, vv] = s.bent(w.x, w.y);
                let r = p - o;
                let (mut aa, mut ab, mut bb) = (a.dot(a), a.dot(b), b.dot(b));
                let flat = aa * bb - ab * ab;
                if !(flat > 1e-20 * aa * bb) { break; }
                // Newton close to the nearest point; further off as if the surface were flat.
                let (x, y, z) = (aa - r.dot(uu), ab - r.dot(uv), bb - r.dot(vv));
                let mut det = x * z - y * y;
                if x > 0.0 && det > 1e-3 * flat { (aa, ab, bb) = (x, y, z); } else { det = flat; }
                let (ra, rb) = (r.dot(a), r.dot(b));
                let step = Vec2::new((ra * bb - rb * ab) / det, (rb * aa - ra * ab) / det);
                w += step;
                if (a * step.x).norm() + (b * step.y).norm() < 1e-13 * (1.0 + p.norm()) { break; }
            }
            w
        }
    }
}

/// `m x = r` for a symmetric matrix given by its rows.
fn solve(m: [Vec3; 3], r: Vec3) -> Option<Vec3> {
    let [a, b, c] = m;
    let (bc, ca, ab) = (b.cross(c), c.cross(a), a.cross(b));
    let det = a.dot(bc);
    let size = a.x + b.y + c.z;
    if !(det.abs() > 1e-17 * size * size * size) { return None; }
    Some((bc * r.x + ca * r.y + ab * r.z) / det)
}

fn mean(p: impl Iterator<Item = Vec3>) -> Vec3 { let (s, n) = p.fold((Vec3::ZERO, 0.0), |(s, n), p| (s + p, n + 1.0)); s / f64::max(n, 1.0) }

fn area(p: &[Vec2]) -> f64 { (0..p.len()).map(|i| (p[i] - p[0]).cross(p[(i + 1) % p.len()] - p[0])).sum::<f64>() * 0.5 }

fn encloses(p: &[Vec2], q: Vec2) -> bool {
    (0..p.len()).filter(|i| { let (a, b) = (p[*i], p[(i + 1) % p.len()]); (a.y > q.y) != (b.y > q.y) && q.x < a.x + (b.x - a.x) * (q.y - a.y) / (b.y - a.y) }).count() % 2 == 1
}

impl Net {
    pub fn of(b: &Body, d: &[f64], open: &[usize]) -> Res<Self> {
        let info = b.edges()?;
        let known = b.parts.edge_index();
        let (mut vs, mut es) = (IndexedMapOfShape::new(), IndexedMapOfShape::new());
        let mut n = Net { v: vec![], e: vec![], f: vec![] };
        let mut id = 0;
        for (i, f) in b.parts.faces.iter().enumerate() {
            let face = f.oriented(Orientation::Forward);
            let turned = f.as_shape().orientation() == Orientation::Reversed;
            let surf = Surf::of(f)?;
            let plane = matches!(surf.kind, SurfKind::Plane);
            let mut loops = vec![];
            for w in children(face.as_shape()) {
                let mut run = vec![];
                for c in children(&w) {
                    let back = match c.orientation() { Orientation::Forward => false, Orientation::Reversed => true, _ => return Err(KernelError::failed("an edge lies inside a face")) };
                    let e = Edge::from_shape_unchecked(c);
                    let k = es.add(e.as_shape()) - 1;
                    if k == n.e.len() {
                        let e = e.oriented(Orientation::Forward);
                        let (p, q) = top_exp::vertices(&e, false);
                        let mut ends = [0; 2];
                        for (v, x) in [p, q].iter().zip(&mut ends) {
                            if v.is_null() { return Err(KernelError::failed("an edge has no end")); }
                            *x = vs.add(v.as_shape()) - 1;
                            if *x == n.v.len() { n.v.push((at(&bt::pnt(v)), *x)); }
                        }
                        let (tip, old) = (bt::degenerated(&e), known.get(e.as_shape()));
                        n.e.push(E {
                            a: ends[0], b: ends[1], curve: if tip { None } else { Some(Curve::of(&e).because("an edge has no curve")?) },
                            sort: if tip { Sort::Tip } else { Sort::Real }, smooth: old.is_some_and(|i| info[i].bend == Bend::Smooth),
                            on: vec![], old, tags: old.map(|i| b.edge_tags[i].clone()).unwrap_or_default(),
                        });
                    }
                    if plane {
                        if run.iter().any(|r: &Turned| r.0 == k) { return Err(KernelError::failed("a flat face has a seam")); }
                    } else {
                        let (c, a, b, _) = bt::curve_on_surface(&e, &face);
                        if n.e[k].sort == Sort::Real && n.e[k].on.iter().any(|p| p.face == i) { n.e[k].sort = Sort::Seam; }
                        n.e[k].on.push(Place { face: i, turned: back, c: c.because("an edge has no place on its face")?, a, b });
                    }
                    run.push((k, back));
                }
                loops.push(Loop { id, outer: true, run: n.chained(i, run)? });
                id += 1;
            }
            let t = if turned { -1.0 } else { 1.0 };
            let hand = if surf.at.x.cross(surf.at.y).dot(surf.at.z) < 0.0 { -1.0 } else { 1.0 };
            let side = if matches!(surf.kind, SurfKind::Other) { t } else { hand * t };
            n.f.push(F { out: surf.at.x.cross(surf.at.y) * t, side, surf, d: d[i], open: open.contains(&i), turned, loops, gone: false, tilted: false });
        }
        for i in 0..n.f.len() {
            if n.f[i].loops.len() < 2 { continue; }
            let outer: Vec<bool> = n.f[i].loops.iter().map(|l| area(&n.flat_trail(i, &l.run)) > 0.0).collect();
            if outer.iter().filter(|o| **o).count() != 1 { return Err(KernelError::failed("a face has no single outline")); }
            for (l, o) in n.f[i].loops.iter_mut().zip(outer) { l.outer = o; }
        }
        Ok(n)
    }

    /// The edges of a loop one after another; the port keeps them in any order.
    fn chained(&self, f: usize, mut rest: Vec<Turned>) -> Res<Vec<Turned>> {
        let ends = |r: &Turned| { let e = &self.e[r.0]; if r.1 { (e.b, e.a) } else { (e.a, e.b) } };
        let on = |r: &Turned, s: f64| self.e[r.0].on.iter().find(|p| p.face == f && p.turned == r.1).map_or(Vec2::ZERO, |p| p.at(if r.1 { 1.0 - s } else { s }));
        let mut run = vec![rest.remove(0)];
        while !rest.is_empty() {
            let last = run[run.len() - 1];
            // Both ends of a seam are in one place, but not in the parameters.
            let next = (0..rest.len()).filter(|i| ends(&rest[*i]).0 == ends(&last).1).min_by(|i, j| { let d = |i: usize| on(&rest[i], 0.0).dist(on(&last, 1.0)); d(*i).total_cmp(&d(*j)) });
            run.push(rest.remove(next.because("the outline of a face is not closed")?));
        }
        Ok(run)
    }

    /// Points along a loop in the parameters of the face.
    fn flat_trail(&self, f: usize, run: &[Turned]) -> Vec<Vec2> {
        let s = &self.f[f].surf;
        run.iter().flat_map(|(e, t)| {
            let e = &self.e[*e];
            let on = e.on.iter().find(|p| p.face == f && p.turned == *t).or_else(|| e.on.iter().find(|p| p.face == f));
            let mut p: Vec<Vec2> = match (on, &e.curve) {
                (Some(p), _) => (0..=24).map(|k| p.at(k as f64 / 24.0)).collect(),
                (None, Some(c)) => { let n = if matches!(c.kind, CurveKind::Line { .. }) { 1 } else { 48 }; (0..=n).map(|k| place(s, c.d0(c.a + (c.b - c.a) * k as f64 / n as f64), Vec2::ZERO)).collect() }
                _ => vec![],
            };
            if *t { p.reverse(); }
            p.pop();
            p
        }).collect()
    }

    fn root(&self, mut v: usize) -> usize { while self.v[v].1 != v { v = self.v[v].1; } v }
    fn unite(&mut self, a: usize, b: usize) { let (a, b) = (self.root(a), self.root(b)); self.v[a.max(b)].1 = a.min(b); }
    fn ends(&self, e: usize) -> (usize, usize) { (self.root(self.e[e].a), self.root(self.e[e].b)) }

    /// Faces and loops along every edge.
    fn uses(&self) -> Vec<Vec<(usize, usize)>> {
        let mut u = vec![vec![]; self.e.len()];
        for (i, f) in self.f.iter().enumerate() { if !f.gone { for (l, x) in f.loops.iter().enumerate() { for (e, _) in &x.run { u[*e].push((i, l)); } } } }
        u
    }

    /// Distance of `p` from the old surface of a face, positive outside, and the way out there.
    fn height(&self, f: usize, p: Vec3, near: Vec2) -> (f64, Vec3) {
        let f = &self.f[f];
        let a = &f.surf.at;
        let q = p - a.o;
        let (x, y, h) = (q.dot(a.x), q.dot(a.y), q.dot(a.z));
        let rho = x.hypot(y);
        let e = if rho > 1e-12 { (a.x * x + a.y * y) / rho } else { a.x * near.x.cos() + a.y * near.x.sin() };
        let (d, n) = match f.surf.kind {
            SurfKind::Plane => return (q.dot(f.out), f.out),
            SurfKind::Cylinder { r } => (rho - r, e),
            SurfKind::Cone { r, sin, cos } => ((rho - r) * cos - h * sin, e * cos - a.z * sin),
            SurfKind::Sphere { r } => { let l = q.norm(); (l - r, if l > 1e-12 { q / l } else { a.z }) }
            SurfKind::Torus { major, minor } => { let l = (rho - major).hypot(h); (l - minor, if l > 1e-12 { (e * (rho - major) + a.z * h) / l } else { e }) }
            SurfKind::Other => { let w = place(&f.surf, p, near); let (o, n) = f.surf.spot(w.x, w.y).unwrap_or((p, Vec3::ZERO)); ((p - o).dot(n), n) }
        };
        (d * f.side, n * f.side)
    }

    /// The point near `x` on the moved surfaces of all `faces` and in all `planes`. Where they go over
    /// smoothly for a moment it is not drawn away sideways.
    fn meet(&self, faces: &[(usize, Vec2)], planes: &[(Vec3, Vec3)], mut x: Vec3) -> Option<Vec3> {
        const PULL: f64 = 1e-12;
        let mut last = f64::INFINITY;
        let from = x;
        for _ in 0..60 {
            let (mut m, mut r) = ([Vec3::X * PULL, Vec3::Y * PULL, Vec3::Z * PULL], (x - from) * PULL);
            let mut add = |n: Vec3, h: f64| { m[0] += n * n.x; m[1] += n * n.y; m[2] += n * n.z; r += n * h; };
            for (f, uv) in faces { let (h, n) = self.height(*f, x, *uv); add(n, h - self.f[*f].d); }
            for (p, n) in planes { add(*n, (x - *p).dot(*n)); }
            let step = solve(m, r)?;
            x = x - step;
            last = step.norm();
            if !last.is_finite() { return None; }
            if last <= 1e-14 * (1.0 + x.norm()) { break; }
        }
        (last < 1e-9).then_some(x)
    }

    /// The way out of face `f` at the fraction `s` of an edge, where the edge is at `p`.
    fn way_out(&self, f: usize, e: usize, s: f64, p: Vec3) -> Vec3 {
        self.height(f, p, self.e[e].on.iter().find(|q| q.face == f).map_or(Vec2::ZERO, |q| q.at(s))).1
    }

    /// Point of a smooth edge after the move, also a little beyond its ends.
    fn rail(&self, e: usize, uses: &[Vec<(usize, usize)>], t: f64) -> Option<Vec3> {
        let c = self.e[e].curve.as_ref()?;
        let f = uses[e].iter().map(|u| u.0).find(|f| !self.f[*f].open).or(uses[e].first().map(|u| u.0))?;
        let p = c.beyond(t);
        let near = self.e[e].on.iter().find(|q| q.face == f).map_or(Vec2::ZERO, |q| q.at((t - c.a) / (c.b - c.a)));
        let (h, n) = self.height(f, p, near);
        Some(p + n * (self.f[f].d - h))
    }

    /// Parameter on the old curve of an edge next to the new place of one of its ends.
    fn along(&self, e: usize, end: bool, q: Vec3) -> f64 {
        let Some(c) = &self.e[e].curve else { return 0.0 };
        let t = if end { c.b } else { c.a };
        match c.kind {
            CurveKind::Line { o, d } => (q - o).dot(d) / d.norm2(),
            CurveKind::Circle { at, .. } => near_turn((q - at.o).dot(at.y).atan2((q - at.o).dot(at.x)), t),
            _ => { let (p, d) = c.d1(t); t + (q - p).dot(d) / d.norm2() }
        }
    }

    fn free(&self, f: usize) -> bool { matches!(self.f[f].surf.kind, SurfKind::Other) }

    /// New place of a corner. `here`: its faces, where it was on them; `edges`: those that end in it.
    fn corner(&self, here: &[(usize, Vec3, Vec2)], edges: &[(usize, bool)], uses: &[Vec<(usize, usize)>]) -> Result<Vec3, &'static str> {
        // Where an open face goes over smoothly into a wall, the wall alone holds the corner.
        let lifted = |f: usize| self.f[f].open && edges.iter().any(|(e, _)| self.e[*e].smooth && uses[*e].iter().any(|u| u.0 == f) && uses[*e].iter().any(|u| !self.f[u.0].open));
        let here: Vec<&(usize, Vec3, Vec2)> = here.iter().filter(|h| !lifted(h.0)).collect();
        let start = mean(here.iter().map(|h| h.1));
        if let [(f, ..)] = here[..] && let SurfKind::Cone { r, sin, cos } = self.f[*f].surf.kind && edges.iter().any(|(e, _)| self.e[*e].sort == Sort::Tip) {
            let f = &self.f[*f];
            return Ok(f.surf.at.o - f.surf.at.z * ((r + f.side * f.d / cos) * cos / sin));
        }
        let mut kinds: Vec<(Vec3, Vec<usize>)> = vec![];
        for (f, p, uv) in &here {
            let n = self.height(*f, *p, *uv).1;
            match kinds.iter_mut().find(|k| k.0.dot(n) > 0.0 && k.0.cross(n).norm() < SMOOTH) { Some(k) => k.1.push(*f), None => kinds.push((n, vec![*f])) }
        }
        let most = here.iter().map(|h| self.f[h.0].d.abs()).fold(0.0, f64::max);
        let slack = if here.iter().any(|h| self.free(h.0)) { 1e-6 + 1e-2 * most } else { 1e-7 };
        let fits = |q: Vec3| here.iter().all(|(f, _, uv)| (self.height(*f, q, *uv).0 - self.f[*f].d).abs() < slack);
        if let [(n, fs)] = &kinds[..] {
            if fs.iter().any(|f| (self.f[*f].d - self.f[fs[0]].d).abs() > 1e-12) { return Err("faces that go over smoothly would move differently"); }
            let near = here.iter().find(|h| h.0 == fs[0]).map_or(Vec2::ZERO, |h| h.2);
            return Ok(start + *n * (self.f[fs[0]].d - self.height(fs[0], start, near).0));
        }
        // Along a smooth edge to where it meets another face.
        for (e, end) in edges {
            let x = &self.e[*e];
            if !x.smooth || x.sort != Sort::Real { continue; }
            let own = uses[*e].iter().map(|u| u.0).find(|f| !self.f[*f].open).unwrap_or(uses[*e][0].0);
            let Some(k) = kinds.iter().find(|k| k.1.contains(&own)) else { continue };
            let Some((g, _, uv)) = here.iter().filter(|h| !k.1.contains(&h.0)).max_by(|a, b| { let c = |h: &(usize, Vec3, Vec2)| k.0.cross(self.height(h.0, h.1, h.2).1).norm(); c(a).total_cmp(&c(b)) }) else { continue };
            let c = x.curve.as_ref().ok_or("an edge has no curve")?;
            let f = |t: f64| self.rail(*e, uses, t).map(|p| self.height(*g, p, *uv).0 - self.f[*g].d);
            let step = 1e-4 * (c.b - c.a);
            let mut t = if *end { c.b } else { c.a };
            let mut found = None;
            for _ in 0..50 {
                let (Some(y), Some(y0), Some(y1)) = (f(t), f(t - step), f(t + step)) else { break };
                let d = y * 2.0 * step / (y1 - y0);
                if !d.is_finite() { break; }
                t -= d;
                if d.abs() < 1e-14 * (1.0 + t.abs()) || y.abs() < 1e-13 { found = self.rail(*e, uses, t); break; }
            }
            if let Some(q) = found && fits(q) { return Ok(q); }
        }
        let mut planes = vec![];
        if kinds.len() == 2 {
            // Only one curve comes through here: stay where the old corner was along it.
            let apart = |e: usize| { let k = |f: usize| kinds[0].1.contains(&f); uses[e].iter().any(|u| k(u.0)) && uses[e].iter().any(|u| !k(u.0)) };
            let real = || edges.iter().filter(|(e, _)| self.e[*e].sort == Sort::Real);
            let (e, end) = real().find(|(e, _)| apart(*e)).or_else(|| real().next()).ok_or("a corner has no edge")?;
            let c = self.e[*e].curve.as_ref().ok_or("an edge has no curve")?;
            planes.push((start, c.d1(if *end { c.b } else { c.a }).1.normalized().ok_or("an edge has no direction")?));
        }
        let faces: Vec<(usize, Vec2)> = here.iter().map(|h| (h.0, h.2)).collect();
        match self.meet(&faces, &planes, start) { Some(q) if fits(q) => Ok(q), _ => Err("a corner of several faces would split up") }
    }

    /// New places of all corners, by their root.
    fn corners(&self, uses: &[Vec<(usize, usize)>]) -> Result<Vec<Vec3>, Stop> {
        let mut here: Vec<Vec<(usize, Vec3, Vec2)>> = vec![vec![]; self.v.len()];
        let mut edges: Vec<Vec<(usize, bool)>> = vec![vec![]; self.v.len()];
        for (i, e) in self.e.iter().enumerate() {
            if uses[i].is_empty() { continue; }
            for (v, s) in [(e.a, false), (e.b, true)] {
                let r = self.root(v);
                edges[r].push((i, s));
                for (f, _) in &uses[i] {
                    if here[r].iter().any(|h| h.0 == *f) { continue; }
                    here[r].push((*f, self.v[v].0, e.on.iter().find(|p| p.face == *f).map_or(Vec2::ZERO, |p| p.at(if s { 1.0 } else { 0.0 }))));
                }
            }
        }
        (0..self.v.len()).map(|v| if here[v].is_empty() { Ok(self.v[v].0) } else { self.corner(&here[v], &edges[v], uses).map_err(|why| Stop { faces: here[v].iter().map(|h| h.0).collect(), at: self.v[v].0, why }) }).collect()
    }

    /// Parameters of the old curve between which a smooth edge runs after the move.
    fn span(&self, i: usize, uses: &[Vec<(usize, usize)>], q: &[Vec3]) -> Option<(f64, f64)> {
        let e = &self.e[i];
        let c = e.curve.as_ref()?;
        let (a, b) = self.ends(i);
        if !e.smooth || a == b { return Some((c.a, c.b)); }
        let to = |end: bool, q: Vec3| {
            let mut t = self.along(i, end, q);
            if !matches!(c.kind, CurveKind::Other) { return Some(t); }
            let h = 1e-5 * (c.b - c.a);
            for _ in 0..20 {
                let (p, d) = (self.rail(i, uses, t)?, (self.rail(i, uses, t + h)? - self.rail(i, uses, t - h)?) / (2.0 * h));
                let step = (q - p).dot(d) / d.norm2();
                t += step;
                if step.abs() < 1e-13 * (c.b - c.a) { break; }
            }
            Some(t)
        };
        Some((to(false, q[a])?, to(true, q[b])?))
    }

    /// `n + 1` points along a moved edge.
    fn trace(&self, i: usize, uses: &[Vec<(usize, usize)>], q: &[Vec3], n: usize) -> Option<Vec<Vec3>> {
        let span = self.span(i, uses, q)?;
        (0..=n).map(|k| self.trace_at(i, uses, q, span, k as f64 / n as f64)).collect()
    }

    /// Fractions of a moved edge at which it may be less smooth.
    fn breaks(&self, i: usize, uses: &[Vec<(usize, usize)>], q: &[Vec3]) -> Vec<f64> {
        let e = &self.e[i];
        let Some(c) = &e.curve else { return vec![0.0, 1.0] };
        let (t0, t1) = self.span(i, uses, q).unwrap_or((c.a, c.b));
        let inner = c.breaks().into_iter().map(|t| (t - t0) / (t1 - t0)).filter(|s| *s > 1e-6 && *s < 1.0 - 1e-6);
        std::iter::once(0.0).chain(inner).chain([1.0]).collect()
    }

    /// Point at the fraction `s` of a moved edge; `span` as above.
    fn trace_at(&self, i: usize, uses: &[Vec<(usize, usize)>], q: &[Vec3], span: (f64, f64), s: f64) -> Option<Vec3> {
        let e = &self.e[i];
        let c = e.curve.as_ref()?;
        let (a, b) = self.ends(i);
        let (first, last) = (q[a], q[b]);
        if s == 0.0 { return Some(first); }
        if s == 1.0 { return Some(last); }
        if e.sort == Sort::Seam {
            let on = e.on.first()?;
            let f = &self.f[on.face];
            if matches!(f.surf.kind, SurfKind::Cylinder { .. } | SurfKind::Cone { .. }) { return Some(first + (last - first) * s); }
            let (u, w) = (place(&f.surf, first, on.at(0.0)), place(&f.surf, last, on.at(1.0)));
            // The new corners lie off the old surface, their feet on it may be beyond its edges.
            let x = u + (w - u) * s;
            let (p, n) = f.surf.spot(x.x, x.y)?;
            return Some(p + n * (if f.turned { -f.d } else { f.d }));
        }
        if e.smooth { return self.rail(i, uses, span.0 + (span.1 - span.0) * s); }
        let [(f, _), (g, _)] = uses[i][..] else { return None };
        let on = |f: usize, s: f64| e.on.iter().find(|p| p.face == f).map_or(Vec2::ZERO, |p| p.at(s));
        // How far both ends slide along the edge.
        let slide = |p: f64, q: Vec3| { let (p, d) = c.d1(p); Some((q - p).dot(d.normalized()?)) };
        let (s0, s1) = if a == b { (0.0, 0.0) } else { (slide(c.a, first)?, slide(c.b, last)?) };
        let (p, d) = c.d1(c.a + (c.b - c.a) * s);
        let d = d.normalized()?;
        let p = p + d * (s0 + (s1 - s0) * s);
        self.meet(&[(f, on(f, s)), (g, on(g, s))], &[(p, d)], p)
    }

    /// Turns the direction of an edge round.
    fn flip(&mut self, e: usize) {
        let x = &mut self.e[e];
        (x.a, x.b) = (x.b, x.a);
        for p in &mut x.on { (p.a, p.b, p.turned) = (p.b, p.a, !p.turned); }
        x.curve = None;
        for r in self.f.iter_mut().flat_map(|f| &mut f.loops).flat_map(|l| &mut l.run) { if r.0 == e { r.1 = !r.1; } }
    }

    /// The radius of a round face.
    fn radius(&self, f: usize) -> Option<f64> { match self.f[f].surf.kind { SurfKind::Cylinder { r } | SurfKind::Sphere { r } => Some(r), SurfKind::Torus { minor, .. } => Some(minor), _ => None } }

    fn used_up(&self, f: usize) -> bool { self.radius(f).is_some_and(|r| r + self.f[f].side * self.f[f].d < TINY) }

    /// Takes out a face of which all edges have shrunk to one corner.
    fn collapse(&mut self, f: usize) -> bool {
        let e: Vec<usize> = self.f[f].loops.iter().flat_map(|l| &l.run).map(|r| r.0).collect();
        if e.is_empty() || e.iter().any(|e| self.e[*e].sort != Sort::Real || self.e[*e].a == self.e[*e].b || self.ends(*e).0 != self.ends(*e).1) { return false; }
        self.f[f].gone = true;
        e.iter().all(|e| self.drop_edge(*e))
    }

    fn drop_edge(&mut self, e: usize) -> bool {
        for f in &mut self.f {
            if f.gone { continue; }
            for l in &mut f.loops { l.run.retain(|r| r.0 != e); }
            if f.loops.iter().any(|l| l.outer && l.run.is_empty()) { if f.loops.len() > 1 { return false; } f.gone = true; }
            f.loops.retain(|l| !l.run.is_empty());
        }
        true
    }

    /// Joins the neighbours of a strip that has been used up. `rails`: its long sides, if known.
    fn close_up(&mut self, f: usize, rails: Option<[usize; 2]>) -> bool {
        let uses = self.uses();
        let [Loop { run, .. }] = &self.f[f].loops[..] else { return false };
        let real: Vec<usize> = run.iter().map(|r| r.0).filter(|e| self.e[*e].sort == Sort::Real).collect();
        let ring = run.iter().any(|r| self.e[r.0].sort == Sort::Seam);
        if run.iter().any(|r| self.e[r.0].sort == Sort::Tip) { return false; }
        let long = |e: &usize| {
            if ring { return true; }
            let Some(p) = self.e[*e].on.iter().find(|p| p.face == f) else { return false };
            let d = p.at(1.0) - p.at(0.0);
            match self.f[f].surf.kind { SurfKind::Cylinder { .. } => d.x.abs() < 1e-7 && d.y.abs() > TINY, SurfKind::Torus { .. } | SurfKind::Cone { .. } => d.y.abs() < 1e-7 && d.x.abs() > 1e-7, _ => false }
        };
        let rails = rails.map_or_else(|| real.iter().copied().filter(long).collect(), |r| r.to_vec());
        let [r1, r2] = rails[..] else { return false };
        if !real.contains(&r1) || !real.contains(&r2) { return false; }
        let other = |e: usize| match uses[e][..] { [(a, _), (b, _)] if a != b => Some(if a == f { b } else { a }), _ => None };
        let (Some(a), Some(b)) = (other(r1), other(r2)) else { return false };
        if a == b || ring && (self.ends(r1).0 != self.ends(r1).1 || self.ends(r2).0 != self.ends(r2).1) { return false; }
        // Both must meet at an angle, or there is no edge between them.
        let (Some(c1), Some(c2)) = (self.e[r1].curve.clone(), self.e[r2].curve.clone()) else { return false };
        let s = if ring { 0.0 } else { 0.5 };
        let mid = |c: &Curve| c.d1(c.a + (c.b - c.a) * s);
        let (n, m) = (self.way_out(a, r1, s, mid(&c1).0), self.way_out(b, r2, s, mid(&c2).0));
        if n.cross(m).norm() < 1e-2 { return false; }
        let same = mid(&c1).1.dot(mid(&c2).1) > 0.0;
        // The short sides shrink to corners.
        let ends: Vec<usize> = real.iter().copied().filter(|e| *e != r1 && *e != r2).collect();
        let seams: Vec<usize> = run.iter().map(|r| r.0).filter(|e| self.e[*e].sort == Sort::Seam).collect();
        for e in ends.iter().chain(&seams) { let (p, q) = (self.e[*e].a, self.e[*e].b); self.unite(p, q); }
        let ((p, q), (v, w)) = (self.ends(r1), if same { self.ends(r2) } else { let (v, w) = self.ends(r2); (w, v) });
        if p != v || q != w { return false; }
        let mut on: Vec<Place> = self.e[r1].on.iter().filter(|p| p.face == a).cloned().collect();
        on.extend(self.e[r2].on.iter().filter(|p| p.face == b).cloned().map(|p| if same { p } else { Place { a: p.b, b: p.a, turned: !p.turned, ..p } }));
        let tags = joined([&self.e[r1].tags, &self.e[r2].tags]);
        let new = self.e.len();
        self.e.push(E { a: self.e[r1].a, b: self.e[r1].b, curve: Some(c1), sort: Sort::Real, smooth: false, on, old: None, tags });
        for l in &mut self.f[a].loops { for r in &mut l.run { if r.0 == r1 { r.0 = new; } } }
        for l in &mut self.f[b].loops { for r in &mut l.run { if r.0 == r2 { *r = (new, if same { r.1 } else { !r.1 }); } } }
        self.f[f].gone = true;
        ends.iter().all(|e| self.drop_edge(*e))
    }

    /// Takes away the pin, rib, pocket or hole that a face belongs to: everything behind the inner
    /// outlines of the faces it stands on.
    fn take_away(&mut self, bad: usize) -> bool {
        let uses = self.uses();
        let mut own = vec![bad];
        let mut cuts: Vec<(usize, usize)> = vec![];
        let mut i = 0;
        while i < own.len() {
            let f = own[i];
            i += 1;
            for (e, _) in self.f[f].loops.iter().flat_map(|l| &l.run) {
                if self.e[*e].sort != Sort::Real { continue; }
                for (g, l) in &uses[*e] {
                    if *g == f { continue; }
                    if !self.f[*g].loops[*l].outer { if !cuts.contains(&(*g, *l)) { cuts.push((*g, *l)); } } else if !own.contains(g) { own.push(*g); }
                }
            }
        }
        cuts.retain(|c| !own.contains(&c.0));
        if cuts.is_empty() || own.iter().any(|f| self.f[*f].open) { return false; }
        // It must be behind these faces, seen the way they move: then nothing of it is closer than wanted.
        for (g, l) in &cuts {
            if self.f[*g].loops[*l].run.iter().any(|r| uses[r.0].iter().any(|u| u.0 != *g && !own.contains(&u.0))) { return false; }
            let d = self.f[*g].d;
            let near = self.f[*g].loops[*l].run.first().and_then(|r| self.e[r.0].on.iter().find(|p| p.face == *g)).map_or(Vec2::ZERO, |p| p.at(0.0));
            let behind = own.iter().flat_map(|f| &self.f[*f].loops).flat_map(|l| &l.run).flat_map(|r| [self.e[r.0].a, self.e[r.0].b]).all(|v| { let h = self.height(*g, self.v[v].0, near).0; if d < 0.0 { h > -TINY } else { h < TINY } });
            if d == 0.0 || !behind { return false; }
        }
        for f in own { self.f[f].gone = true; }
        let ids: Vec<(usize, usize)> = cuts.iter().map(|(g, l)| (*g, self.f[*g].loops[*l].id)).collect();
        for (g, id) in ids { self.f[g].loops.retain(|l| l.id != id); }
        true
    }

    /// Closes and removes what the move uses up, until all corners have a place.
    fn settle(&mut self) -> Result<Vec<Vec3>, Stop> {
        let spot = |n: &Net, f: usize| n.f[f].loops.iter().flat_map(|l| &l.run).next().map_or(Vec3::ZERO, |r| n.e[r.0].curve.as_ref().map_or(n.v[n.e[r.0].a].0, |c| c.d0(0.5 * (c.a + c.b))));
        let tilted = self.f.iter().any(|f| f.tilted);
        for _ in 0..4 * self.f.len() + 4 {
            let mut gone: Vec<usize> = (0..self.f.len()).filter(|f| !self.f[*f].gone && self.used_up(*f)).collect();
            if !gone.is_empty() {
                // In the order in which they vanish on the way.
                gone.sort_by(|a, b| self.radius(*a).unwrap_or(0.0).total_cmp(&self.radius(*b).unwrap_or(0.0)));
                if gone.iter().filter(|f| self.attempt(|n| !n.f[**f].gone && (n.close_up(**f, None) || n.collapse(**f)))).count() > 0 { continue; }
                if gone.iter().filter(|f| self.attempt(|n| !n.f[**f].gone && n.take_away(**f))).count() > 0 { continue; }
                return Err(Stop { at: spot(self, gone[0]), faces: gone, why: "a round or pin is used up" });
            }
            let uses = self.uses();
            let q = match self.corners(&uses) {
                Ok(q) => q,
                Err(s) => { if !tilted && s.faces.iter().any(|f| self.attempt(|n| n.take_away(*f))) { continue; } return Err(s); }
            };
            // Edges that would run backwards belong to faces that are used up.
            let back: Vec<bool> = (0..self.e.len()).map(|i| !uses[i].is_empty() && self.e[i].sort != Sort::Tip && self.runs_back(i, &q)).collect();
            let mut bad: Vec<(usize, usize)> = (0..self.f.len()).filter(|f| !self.f[*f].gone).map(|f| (self.f[f].loops.iter().flat_map(|l| &l.run).filter(|r| back[r.0]).count(), f)).filter(|b| b.0 > 0).collect();
            bad.extend((0..self.f.len()).filter(|f| !self.f[*f].gone && self.tangled(*f, &uses, &q)).map(|f| (1, f)));
            if bad.is_empty() { return Ok(q); }
            bad.sort_by(|a, b| b.cmp(a));
            if tilted { return Err(Stop { at: spot(self, bad[0].1), faces: vec![bad[0].1], why: "a face is used up" }); }
            let turned_round = |e: usize| back.get(e).copied().unwrap_or(false);
            // Strips whose short sides have turned round, by their long ones. Neighbours share short sides.
            let strips: Vec<(usize, [usize; 2])> = bad.iter().filter_map(|b| {
                let [l] = &self.f[b.1].loops[..] else { return None };
                let keep: Vec<usize> = l.run.iter().map(|r| r.0).filter(|e| self.e[*e].sort == Sort::Real && !turned_round(*e)).collect();
                let [a, c] = keep[..] else { return None };
                l.run.iter().any(|r| turned_round(r.0)).then_some((b.1, [a, c]))
            }).collect();
            // All of them before looking again: in between, corners would not fit.
            let closed = strips.iter().filter(|s| self.attempt(|n| !n.f[s.0].gone && n.close_up(s.0, Some(s.1)))).count();
            if closed > 0 || bad.iter().any(|b| self.attempt(|n| n.take_away(b.1))) { continue; }
            return Err(Stop { at: spot(self, bad[0].1), faces: bad.iter().map(|b| b.1).collect(), why: "a face is used up" });
        }
        Err(Stop { faces: vec![], at: Vec3::ZERO, why: "too many faces are used up" })
    }

    /// Keeps a change only if it works out.
    fn attempt(&mut self, f: impl FnOnce(&mut Net) -> bool) -> bool {
        let old = self.clone();
        let ok = f(self);
        if !ok { *self = old; }
        ok
    }

    fn runs_back(&self, i: usize, q: &[Vec3]) -> bool {
        let Some(c) = &self.e[i].curve else { return false };
        let (a, b) = self.ends(i);
        if a == b {
            let CurveKind::Circle { at, .. } = c.kind else { return false };
            let flat = |p: Vec3| p - at.o - at.z * (p - at.o).dot(at.z);
            return flat(q[a]).dot(flat(c.d0(c.a))) < TINY * TINY;
        }
        let (t0, t1) = (self.along(i, false, q[a]), self.along(i, true, q[b]));
        (t1 - t0) * c.d1(c.a).1.norm() < TINY
    }

    /// The outlines of a flat face have come through each other.
    fn tangled(&self, f: usize, uses: &[Vec<(usize, usize)>], q: &[Vec3]) -> bool {
        let x = &self.f[f];
        if !matches!(x.surf.kind, SurfKind::Plane) || x.loops.len() < 2 { return false; }
        let trail: Vec<Option<Vec<Vec2>>> = x.loops.iter().map(|l| l.run.iter().map(|(e, t)| { let mut p = self.trace(*e, uses, q, 32)?; if *t { p.reverse(); } p.pop(); Some(p) }).collect::<Option<Vec<_>>>().map(|v| v.into_iter().flatten().map(|p| place(&x.surf, p, Vec2::ZERO)).collect())).collect();
        let Some(trail) = trail.into_iter().collect::<Option<Vec<Vec<Vec2>>>>() else { return true };
        let Some(o) = x.loops.iter().position(|l| l.outer) else { return true };
        area(&trail[o]) <= 0.0 || trail.iter().enumerate().any(|(i, t)| i != o && (area(t) >= 0.0 || t.iter().any(|p| !encloses(&trail[o], *p)) || trail.iter().enumerate().any(|(j, u)| j != i && j != o && encloses(u, t[0]))))
    }
}

/// A finished edge: its curve, and the edge it was before.
#[derive(Clone)]
struct Made { edge: Edge, c: Curve }

/// All new faces, edges and corners.
pub struct Moved { old: Net, pub net: Net, q: Vec<Vec3>, edges: Vec<Option<Made>>, pub faces: Vec<Option<Face>>, corners: Vec<Option<Vertex>> }

fn axes3(a: &Axes) -> Res<Ax3> {
    let mut x = Ax3::new(pnt(a.o), dir(a.z)?, dir(a.x)?).because(WHAT)?;
    if a.x.cross(a.y).dot(a.z) < 0.0 { x.y_reverse(); }
    Ok(x)
}

/// A plane, cylinder, cone, sphere or torus for the port.
pub fn elementary(kind: SurfKind, at: &Axes) -> Res<HSurface> {
    let a = axes3(at)?;
    Ok(Arc::new(match kind {
        SurfKind::Plane => Surface::Plane(Plane::new(a)),
        SurfKind::Cylinder { r } => Surface::Cylinder(CylindricalSurface::new(a, r).because(WHAT)?),
        SurfKind::Cone { r, sin, cos } => Surface::Cone(ConicalSurface::new(a, sin.atan2(cos), r).because(WHAT)?),
        SurfKind::Sphere { r } => Surface::Sphere(SphericalSurface::new(a, r).because(WHAT)?),
        SurfKind::Torus { major, minor } => Surface::Torus(ToroidalSurface::new(a, major, minor).because(WHAT)?),
        SurfKind::Other => return Err(KernelError::failed("internal error: a free-form face")),
    }))
}

impl F {
    /// The moved surface of an elementary face.
    fn moved(&self) -> Res<HSurface> {
        let (a, x) = (self.surf.at, self.side * self.d);
        let (kind, o) = match self.surf.kind {
            SurfKind::Plane => (SurfKind::Plane, a.o + self.out * self.d),
            SurfKind::Cylinder { r } => (SurfKind::Cylinder { r: r + x }, a.o),
            SurfKind::Cone { r, sin, cos } if r + x / cos >= 0.0 => (SurfKind::Cone { r: r + x / cos, sin, cos }, a.o),
            // The port wants no negative radius: go along the axis to where it is the old one.
            SurfKind::Cone { r, sin, cos } => (SurfKind::Cone { r, sin, cos }, a.o - a.z * (x / sin)),
            SurfKind::Sphere { r } => (SurfKind::Sphere { r: r + x }, a.o),
            SurfKind::Torus { major, minor } => (SurfKind::Torus { major, minor: minor + x }, a.o),
            SurfKind::Other => (SurfKind::Other, a.o),
        };
        elementary(kind, &Axes { o, ..a })
    }

    /// A free-form surface at the wanted distance, through points close together.
    fn fitted(&self, lo: Vec2, hi: Vec2) -> Res<HSurface> {
        let d = if self.turned { -self.d } else { self.d };
        let point = |us: &[f64], vs: &[f64]| -> Option<Vec<Vec3>> { Some(self.surf.spots(us, vs)?.into_iter().map(|(p, n)| p + n * d).collect()) };
        let (bu, bv) = self.surf.reach_breaks(lo, hi);
        let s = fit::surface(&bu, &bv, CLOSE, point).because("a face has no direction")?;
        let n = fit::DEGREE as i32;
        let made = BSplineSurface::new(&s.poles.iter().map(|p| pnt(*p)).collect::<Vec<_>>(), s.across, &s.u.at, &s.v.at, &s.u.times, &s.v.times, n, n, false, false).because(WHAT)?;
        let made: HSurface = Arc::new(Surface::BSpline(made));
        // Once more between the points that it was made from.
        let t = Surf::of(&Builder.make_face(Some(made.clone()), 1e-7))?;
        let between = |k: &[f64]| -> Vec<f64> { k.windows(2).flat_map(|w| [0.07, 0.37, 0.81].map(|x| w[0] + (w[1] - w[0]) * x)).collect() };
        let (u, v) = (between(&s.u.at), between(&s.v.at));
        let worst = point(&u, &v).zip(t.spots(&u, &v)).map_or(f64::INFINITY, |(p, q)| p.iter().zip(&q).map(|(p, q)| p.dist(q.0)).fold(0.0, f64::max));
        note("fitted", &(worst, s.u.at.len(), s.v.at.len()));
        if worst > 1e-4 { return Err(KernelError::failed("a free-form face is too wavy to move")); }
        Ok(made)
    }
}

fn sum_of_steps(p: &[Vec3]) -> Vec<f64> { let mut t = vec![0.0]; for w in p.windows(2) { t.push(t[t.len() - 1] + w[0].dist(w[1])); } t }

impl Moved {
    fn new(b: &Body, d: &[f64], open: &[usize]) -> Result<Self, Stop> { Self::of(b, Net::of(b, d, open)?) }

    /// `old` is the net of `b`, in which faces may have got other surfaces.
    pub fn of(b: &Body, old: Net) -> Result<Self, Stop> {
        let mut net = old.clone();
        let q = net.settle()?;
        let uses = net.uses();
        let mut m = Self { corners: vec![None; net.v.len()], edges: vec![None; net.e.len()], faces: vec![None; net.f.len()], q, net, old };
        for i in 0..m.net.e.len() { if !uses[i].is_empty() { let (a, b) = m.net.ends(i); for v in [a, b] { if m.corners[v].is_none() { m.corners[v] = Some(profile::vertex(m.q[v])); } } } }
        // An open face whose edges stay where they are keeps them.
        for f in 0..m.net.f.len() { if m.net.f[f].open { m.keep(b, f, &uses); } }
        for i in 0..m.net.e.len() {
            if uses[i].is_empty() || m.net.e[i].sort == Sort::Tip || m.edges[i].is_some() { continue; }
            let at = m.q[m.net.ends(i).0];
            m.edges[i] = Some(m.edge(i, &uses).map_err(|e| { note("moved edge", &(e.message, at)); Stop { faces: uses[i].iter().map(|u| u.0).collect(), at, why: "an edge has no new place" } })?);
        }
        m.skins(b)?;
        Ok(m)
    }

    /// One solid of all of it. What was tilted belongs to the feature `by` too, with its edges.
    pub fn body(&self, b: &Body, by: Option<u32>) -> Res<Body> {
        let with = |t: &Tags, tilted: bool| { let mut t = t.clone(); if let Some(x) = by && tilted && !t.contains(&x) { t.push(x); } t };
        let (f, uses) = (&self.net.f, self.net.uses());
        let faces = self.faces.iter().enumerate().filter_map(|(i, x)| Some((x.as_ref()?.oriented(if f[i].turned { Orientation::Reversed } else { Orientation::Forward }).into_shape(), with(&b.face_tags[i], f[i].tilted)))).collect();
        let edges = self.edges.iter().zip(&self.net.e).zip(&uses).filter_map(|((x, e), u)| Some((x.as_ref()?.edge.clone(), with(&e.tags, u.iter().any(|u| f[u.0].tilted))))).collect();
        solid(faces, edges)
    }

    /// Where the new outline of an opening is the old one, its edges are used again.
    fn keep(&mut self, b: &Body, f: usize, uses: &[Vec<(usize, usize)>]) {
        let old: Vec<(&Edge, Curve)> = b.parts.edges.iter().filter(|e| e.sides.iter().any(|s| s.face == f)).filter_map(|e| Some((&e.edge, Curve::of(&e.edge)?))).collect();
        for l in self.net.f[f].loops.clone() {
            // Its edges with the old ones in their place, and whether those run the other way.
            let found: Option<Vec<(usize, usize, bool)>> = l.run.iter().map(|(e, _)| {
                let p = self.net.trace(*e, uses, &self.q, 8)?;
                old.iter().enumerate().find_map(|(k, (_, c))| {
                    let at = |i: usize| c.d0(c.a + (c.b - c.a) * i as f64 / 8.0);
                    let fits = |back: bool| (0..=8).all(|i| p[i].dist(at(if back { 8 - i } else { i })) < TINY);
                    if fits(false) { Some((*e, k, false)) } else if fits(true) { Some((*e, k, true)) } else { None }
                })
            }).collect();
            for (e, k, back) in found.unwrap_or_default() {
                if back { self.net.flip(e); }
                let (p, q) = top_exp::vertices(old[k].0, false);
                let (v, w) = self.net.ends(e);
                self.corners[v] = Some(p);
                self.corners[w] = Some(q);
                self.edges[e] = Some(Made { edge: old[k].0.clone(), c: old[k].1.clone() });
            }
        }
    }

    fn edge(&self, i: usize, uses: &[Vec<(usize, usize)>]) -> Res<Made> {
        let lost = "an edge has no new place";
        let (a, b) = self.net.ends(i);
        let (v, w) = (self.corners[a].as_ref().because(lost)?, self.corners[b].as_ref().because(lost)?);
        let closed = a == b;
        let p = self.net.trace(i, uses, &self.q, 16).because(lost)?;
        let len = sum_of_steps(&p)[16];
        // Not relative to a radius, which may be huge.
        let close = 1e-9 * (1.0 + len);
        let built = |c: OCurve, t0: f64, t1: f64| -> Res<Made> { let e = profile::edge(c, v, w, t0, t1)?; let c = Curve::of(&e).because(lost)?; Ok(Made { edge: e, c }) };
        let kinds: Vec<&Surf> = uses[i].iter().map(|u| &self.net.f[u.0].surf).collect();
        if !closed {
            let d = (p[16] - p[0]).normalized().because(lost)?;
            if p.iter().all(|x| (*x - p[0]).cross(d).norm() < close) { return built(profile::line(p[0], p[16])?, 0.0, p[0].dist(p[16])); }
        }
        let (x, y, z) = if closed { (p[0], p[5], p[11]) } else { (p[0], p[8], p[16]) };
        let (s, t) = (y - x, z - x);
        let k = s.cross(t);
        if let Some(n) = k.normalized() && p.iter().all(|q| (*q - x).dot(n).abs() < close) {
            let mut c = x + (k.cross(s) * t.norm2() + t.cross(k) * s.norm2()) / (2.0 * k.norm2());
            // On the very axis that both surfaces turn about.
            for k in &kinds { if matches!(k.kind, SurfKind::Cylinder { .. } | SurfKind::Cone { .. } | SurfKind::Torus { .. }) && k.at.z.cross(n).norm() < 1e-9 { let o = k.at.o + k.at.z * (c - k.at.o).dot(k.at.z); if o.dist(c) < 1e-8 { c = o; break; } } }
            let r = x.dist(c);
            if r < 1e4 * len && p.iter().all(|q| (q.dist(c) - r).abs() < close) {
                let (e, g) = (x - c, p[16] - c);
                let turn = if closed { TAU } else { n.dot(e.cross(g)).atan2(e.dot(g)).rem_euclid(TAU) };
                return built(profile::circle(c, n, e, r)?, 0.0, turn);
            }
            // A slanted cut through a cylinder.
            for f in uses[i].iter().map(|u| &self.net.f[u.0]) {
                let SurfKind::Cylinder { r } = f.surf.kind else { continue };
                let (o, z, r) = (f.surf.at.o, f.surf.at.z, r + f.side * f.d);
                let slope = z.dot(n);
                if slope.abs() < 1e-6 { continue; }
                let c = o + z * ((x - o).dot(n) / slope);
                let Some(minor) = z.cross(n).normalized() else { continue };
                let major = minor.cross(n);
                let long = r / slope.abs();
                let angle = |q: Vec3| ((q - c).dot(n.cross(major)) / r).atan2((q - c).dot(major) / long);
                let on = |t: f64| c + major * (long * t.cos()) + n.cross(major) * (r * t.sin());
                if p.iter().any(|q| on(angle(*q)).dist(*q) > close) { continue; }
                let axes = Ax2::new(pnt(c), dir(n)?, dir(major)?).because(lost)?;
                let t0 = angle(p[0]);
                let turn = if closed { TAU } else { (angle(p[16]) - t0).rem_euclid(TAU) };
                return built(OCurve::Ellipse(occt_geom::Ellipse::new(axes, long, r).because(lost)?), t0, t0 + turn);
            }
        }
        // Parameters are lengths, or nearly so.
        let known = RefCell::new(HashMap::new());
        let span = self.net.span(i, uses, &self.q).because(lost)?;
        let p = |t: f64| *known.borrow_mut().entry(t.to_bits()).or_insert_with(|| self.net.trace_at(i, uses, &self.q, span, t / len));
        let breaks: Vec<f64> = self.net.breaks(i, uses, &self.q).iter().map(|s| s * len).collect();
        let s = fit::curve(&breaks, CLOSE, p, |t, x| p(t).map_or(f64::INFINITY, |p| p.dist(x))).because(lost)?;
        let c: HCurve = Arc::new(OCurve::BSpline(BSplineCurve::new(s.poles.iter().map(|p| pnt(*p)).collect(), s.knots.at, s.knots.times, fit::DEGREE as i32, false).because(lost)?));
        let whole = Curve::whole(&c);
        let worst = known.borrow().iter().filter_map(|(t, p)| Some(whole.d0(f64::from_bits(*t)).dist((*p)?))).fold(0.0, f64::max);
        let e = profile::hedge(&c, v, w, 0.0, len)?;
        Builder.update_edge_tol(&e, (1.5 * worst).max(1e-7)).because(lost)?;
        Ok(Made { c: Curve::of(&e).because(lost)?, edge: e })
    }

    /// The place of a finished edge on a moved surface, and how far it is off.
    fn lay(&self, made: &Made, on: &Place, to: &Surf) -> Res<(HCurve2d, f64)> {
        let (old, c) = (&self.net.f[on.face].surf, &made.c);
        // A free-form surface keeps its parameters when it moves.
        let base = if matches!(old.kind, SurfKind::Other) { old } else { to };
        let find = |s: f64| place(base, c.d0(c.a + (c.b - c.a) * s), on.at(s));
        let off = |p: Vec2, s: f64| to.d0(p.x, p.y).dist(c.d0(c.a + (c.b - c.a) * s));
        let (p, q) = (find(0.0), find(1.0));
        let v = (q - p) / (c.b - c.a);
        if (v.norm() - 1.0).abs() < 1e-9 && (1..16).all(|k| { let s = k as f64 / 16.0; find(s).dist(p + (q - p) * s) < 1e-8 * (1.0 + (q - p).norm()) }) {
            let v = if v.x.abs() < 1e-9 { Vec2::new(0.0, v.y.signum()) } else if v.y.abs() < 1e-9 { Vec2::new(v.x.signum(), 0.0) } else { v };
            let o = p - v * c.a;
            let worst = (0..=16).map(|k| { let s = k as f64 / 16.0; off(p + (q - p) * s, s) }).fold(0.0, f64::max);
            return Ok((Arc::new(Curve2d::Line(Line2d::from_pnt_dir(Pnt2d::new(o.x, o.y), Dir2d::new(v.x, v.y).because(WHAT)?))), worst));
        }
        let known = RefCell::new(HashMap::new());
        let foot = |t: f64| { let p: Vec2 = *known.borrow_mut().entry(t.to_bits()).or_insert_with(|| find((t - c.a) / (c.b - c.a))); Vec3::new(p.x, p.y, 0.0) };
        // The edge itself is a little off both faces: only what this curve adds counts.
        let s = fit::curve(&c.breaks(), CLOSE, |t| Some(foot(t)), |t, x| { let p = foot(t); to.d0(p.x, p.y).dist(to.d0(x.x, x.y)) }).because(WHAT)?;
        let c2 = Curve2d::BSpline(BSplineCurve2d::new(s.poles.iter().map(|p| Pnt2d::new(p.x, p.y)).collect(), s.knots.at, s.knots.times, fit::DEGREE as i32, false).because(WHAT)?);
        let worst = known.borrow().keys().map(|t| { let t = f64::from_bits(*t); c2.d0(t).map_or(f64::INFINITY, |p| off(Vec2::new(p.x(), p.y()), (t - c.a) / (c.b - c.a))) }).fold(0.0, f64::max);
        Ok((Arc::new(c2), worst))
    }

    /// Builds all faces, with the places of their edges.
    fn skins(&mut self, b: &Body) -> Res<()> {
        for i in 0..self.net.f.len() {
            let f = &self.net.f[i];
            // Openings get rims instead.
            if f.gone || f.open && matches!(f.surf.kind, SurfKind::Plane) { continue; }
            // A face that stays keeps its surface.
            let (s, l) = if f.d == 0.0 && !f.tilted { let (s, l) = bt::surface(&b.parts.faces[i]); (s.because(WHAT)?, l) } else if self.net.free(i) {
                let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
                for (e, t) in f.loops.iter().flat_map(|l| &l.run) {
                    let on = self.net.e[*e].on.iter().find(|p| p.face == i && p.turned == *t).because(WHAT)?;
                    for k in 0..=32 { let s = k as f64 / 32.0; let w = match &self.edges[*e] { Some(m) => place(&f.surf, m.c.d0(m.c.a + (m.c.b - m.c.a) * s), on.at(s)), None => on.at(s) }; lo = lo.min(w); hi = hi.max(w); }
                }
                (f.fitted(lo, hi)?, Location::default())
            } else { (f.moved()?, Location::default()) };
            let flat = matches!(f.surf.kind, SurfKind::Plane);
            let face = Builder.make_face_loc(Some(s.clone()), &l, 1e-7);
            let to = Surf::of(&face)?;
            let mut done: Vec<usize> = vec![];
            for (e, _) in f.loops.iter().flat_map(|l| &l.run) {
                if flat || done.contains(e) { continue; }
                done.push(*e);
                let x = &self.net.e[*e];
                let on: Vec<&Place> = x.on.iter().filter(|p| p.face == i).collect();
                if x.sort == Sort::Tip {
                    let [on] = on[..] else { return Err(KernelError::failed("a tip has no place")) };
                    let v = self.corners[self.net.ends(*e).0].clone().because(WHAT)?;
                    let (p, q) = (on.at(0.0), on.at(1.0));
                    let h = match to.kind { SurfKind::Cone { r, sin, .. } => -r / sin, _ => p.y };
                    let edge = Builder.make_edge_empty();
                    let c: HCurve2d = Arc::new(Curve2d::Line(Line2d::from_pnt_dir(Pnt2d::new(p.x, h), Dir2d::new((q.x - p.x).signum(), 0.0).because(WHAT)?)));
                    Builder.update_edge_pcurve(&edge, Some(c), Some(&s), &l, 1e-7).because(WHAT)?;
                    Builder.range_on_surface(&edge, Some(&s), &l, 0.0, (q.x - p.x).abs()).because(WHAT)?;
                    Builder.degenerated(&edge, true).because(WHAT)?;
                    Builder.add(edge.as_shape(), v.oriented(Orientation::Forward).as_shape()).because(WHAT)?;
                    Builder.add(edge.as_shape(), v.oriented(Orientation::Reversed).as_shape()).because(WHAT)?;
                    self.edges[*e] = Some(Made { edge, c: Curve::whole(&(Arc::new(profile::line(Vec3::ZERO, Vec3::X)?) as HCurve)) });
                    continue;
                }
                let m = self.edges[*e].as_ref().because(WHAT)?;
                let mut tol = bt::tolerance_edge(&m.edge);
                if x.sort == Sort::Seam {
                    let (Some(a), Some(b)) = (on.iter().find(|p| !p.turned), on.iter().find(|p| p.turned)) else { return Err(KernelError::failed("a seam has one side")) };
                    let ((c1, x), (c2, y)) = (self.lay(m, a, &to)?, self.lay(m, b, &to)?);
                    tol = tol.max(1.5 * x.max(y));
                    Builder.update_edge_pcurves(&m.edge, Some(c1), Some(c2), Some(&s), &l, tol).because(WHAT)?;
                } else {
                    let [on] = on[..] else { return Err(KernelError::failed("an edge has no place on its face")) };
                    let (c, x) = self.lay(m, on, &to)?;
                    tol = tol.max(1.5 * x);
                    Builder.update_edge_pcurve(&m.edge, Some(c), Some(&s), &l, tol).because(WHAT)?;
                }
                if tol > 1e-3 { return Err(KernelError::failed("an edge is too far off its face")); }
                Builder.range_on_surface(&m.edge, Some(&s), &l, m.c.a, m.c.b).because(WHAT)?;
                let (v, w) = top_exp::vertices(&m.edge, false);
                for v in [v, w] { if bt::tolerance_vertex(&v) < tol { Builder.update_vertex_tol(&v, tol).because(WHAT)?; } }
            }
            let mut loops: Vec<&Loop> = f.loops.iter().collect();
            loops.sort_by_key(|l| !l.outer);
            for l in loops {
                let e: Vec<Edge> = l.run.iter().map(|(e, t)| self.edges[*e].as_ref().map(|m| turned(&m.edge, *t)).because(WHAT)).collect::<Res<_>>()?;
                Builder.add(face.as_shape(), profile::close(&e)?.as_shape()).because(WHAT)?;
            }
            self.faces[i] = Some(face);
        }
        Ok(())
    }

    /// Points of a moved ball or ring that are farthest out in the direction of a flat face.
    fn outermost(&self) -> Vec<Vec3> {
        let mut way: Vec<Vec3> = vec![];
        for f in &self.old.f { if matches!(f.surf.kind, SurfKind::Plane) && !way.iter().any(|w| w.cross(f.out).norm() < 1e-9) { way.push(f.out); } }
        let mut out = vec![];
        for x in self.faces.iter().flatten() {
            let Ok(k) = crate::measure::Skin::of(x) else { continue };
            let a = k.surf.at;
            for w in way.iter().flat_map(|w| [*w, -*w]) {
                let (x, y, h) = (w.dot(a.x), w.dot(a.y), w.dot(a.z));
                let rho = x.hypot(y);
                let u = y.atan2(x);
                let at = match k.surf.kind { SurfKind::Sphere { .. } => vec![Vec2::new(u, h.atan2(rho))], SurfKind::Torus { .. } => vec![Vec2::new(u, h.atan2(rho)), Vec2::new(u + 0.5 * TAU, h.atan2(-rho))], _ => vec![] };
                out.extend(at.into_iter().filter(|q| k.holds(*q)).map(|q| k.surf.d0(q.x, q.y)));
            }
        }
        out
    }

    /// A place where a moved face comes closer to an old one than it should.
    fn crowded(&self, b: &Body) -> Res<Option<Vec3>> {
        let mut pts: Vec<Vec3> = self.corners.iter().zip(&self.q).filter(|(c, _)| c.is_some()).map(|(_, q)| *q).collect();
        for (e, m) in self.net.e.iter().zip(&self.edges) { if let Some(m) = m && e.sort != Sort::Tip { let n = if matches!(m.c.kind, CurveKind::Line { .. }) { 2 } else { 24 }; pts.extend((1..n).map(|k| m.c.d0(m.c.a + (m.c.b - m.c.a) * k as f64 / n as f64))); } }
        // Points inside of round faces too: they bulge away from their edges.
        for (f, x) in self.net.f.iter().zip(&self.faces) {
            let Some(x) = x else { continue };
            if matches!(f.surf.kind, SurfKind::Plane) || f.open { continue; }
            let k = crate::measure::Skin::of(x)?;
            if matches!(f.surf.kind, SurfKind::Other) { let inside = k.sieve(); pts.extend(k.spots().into_iter().filter(|s| inside(s.0)).map(|s| s.1)); } else { pts.extend(k.grid(7)); }
        }
        pts.extend(self.outermost());
        let info = b.faces()?;
        let whole = &self.old;
        let uses = whole.uses();
        for (i, f) in whole.f.iter().enumerate() {
            let d = f.d.abs();
            // A round that goes over into an opening and is used up ends in a sharp rim.
            let lip = || self.net.f[i].gone && whole.e.iter().zip(&uses).any(|(e, u)| e.smooth && u.iter().any(|x| x.0 == i) && u.iter().any(|x| whole.f[x.0].open));
            if d == 0.0 || lip() { continue; }
            let x = info[i].bounds.inflate(d);
            let near: Vec<Vec3> = pts.iter().copied().filter(|p| x.contains(*p)).collect();
            if near.is_empty() { continue; }
            let limit = d - 1e-6 - if whole.free(i) { 1e-3 } else { 1e-6 } * d;
            let flat = matches!(f.surf.kind, SurfKind::Plane).then(|| f.loops.iter().map(|l| whole.flat_trail(i, &l.run)).collect::<Vec<_>>());
            let skin = if flat.is_none() { Some(crate::measure::Skin::of(&b.parts.faces[i])?) } else { None };
            if let Some(s) = &skin && whole.free(i) {
                let spots = s.spots();
                for p in near {
                    // From the nearest known point to the nearest one.
                    let Some(w) = spots.iter().map(|s| (s.1 - p).norm2()).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| spots[x.0].0) else { continue };
                    let w = place(&f.surf, p, w);
                    if f.surf.reach(w.x, w.y).0.dist(p) < limit && s.holds(w) { return Ok(Some(p)); }
                }
                continue;
            }
            for p in near {
                let w = match &skin { Some(s) => s.middle(), None => Vec2::ZERO };
                if whole.height(i, p, w).0.abs() >= limit { continue; }
                let w = place(&f.surf, p, w);
                let inside = match (&flat, &skin) { (Some(l), _) => l.iter().filter(|l| encloses(l, w)).count() % 2 == 1, (_, Some(s)) => s.holds(w), _ => false };
                if inside { return Ok(Some(p)); }
            }
        }
        Ok(None)
    }
}

fn turned(e: &Edge, t: bool) -> Edge { e.oriented(if t { Orientation::Reversed } else { Orientation::Forward }) }

pub fn say(p: Vec3) -> String { format!("[{},{},{}]", short(p.x), short(p.y), short(p.z)) }

pub fn stopped(s: Stop) -> KernelError {
    note("grow", &(s.why, s.at, &s.faces));
    if s.why.is_empty() { KernelError::failed(WHAT) } else { KernelError::failed(format!("{} near {}", s.why, say(s.at))) }
}

/// One solid of faces that share their edges. Voids inside are allowed, loose pieces are not.
fn solid(faces: Vec<(Shape, Tags)>, edges: Vec<(Edge, Tags)>) -> Res<Body> {
    let mut root: Vec<usize> = (0..faces.len()).collect();
    fn top(r: &mut [usize], mut i: usize) -> usize { while r[i] != i { r[i] = r[r[i]]; i = r[i]; } i }
    let mut map = IndexedMapOfShape::new();
    let mut first: Vec<usize> = vec![];
    for (i, f) in faces.iter().enumerate() {
        for e in all(&f.0, ShapeEnum::Edge) {
            let k = map.add(&e) - 1;
            if k == first.len() { first.push(i); } else { let (a, b) = (top(&mut root, first[k]), top(&mut root, i)); root[a.max(b)] = a.min(b); }
        }
    }
    let mut shells: Vec<(usize, Shape)> = vec![];
    for (i, f) in faces.iter().enumerate() {
        let r = top(&mut root, i);
        let k = match shells.iter().position(|s| s.0 == r) { Some(k) => k, None => { shells.push((r, Builder.make_shell().into_shape())); shells.len() - 1 } };
        Builder.add(&shells[k].1, &f.0).because(WHAT)?;
    }
    let whole = |s: &[Shape]| -> Res<Shape> { let x = Builder.make_solid(); for s in s { s.set_closed(true); Builder.add(x.as_shape(), s).because(WHAT)?; } Ok(x.into_shape()) };
    let mut order: Vec<Shape> = shells.into_iter().map(|s| s.1).collect();
    if order.len() > 1 {
        let v: Vec<f64> = order.iter().map(|s| Ok(Body::made(whole(std::slice::from_ref(s))?, 0).mass()?.volume)).collect::<Res<_>>()?;
        if v.iter().filter(|v| **v > 0.0).count() != 1 { return Err(KernelError::failed("the part falls into pieces").hint("keep a face closed that joins them")); }
        let k = v.iter().position(|v| *v > 0.0).unwrap_or(0);
        order.swap(0, k);
    }
    let shape = whole(&order)?;
    occt_brepbuilder2::brep_lib::encode_regularity(&shape, 1e-6).because(WHAT)?;
    let parts = Parts::of(&shape);
    let (fi, ei) = (Index::new(faces.iter().map(|f| &f.0)), Index::new(edges.iter().map(|e| e.0.as_shape())));
    let f = parts.faces.iter().map(|f| fi.get(f.as_shape()).map(|i| faces[i].1.clone()).because("internal error: an unknown face")).collect::<Res<_>>()?;
    let e = parts.edges.iter().map(|e| ei.get(e.edge.as_shape()).map(|i| edges[i].1.clone()).because("internal error: an unknown edge")).collect::<Res<_>>()?;
    Ok(Body::new(shape, parts, f, e))
}

/// All faces moved outwards by `d`, or inwards if it is negative. They keep their features.
pub fn offset(b: &Body, d: f64) -> Res<Body> {
    let m = Moved::new(b, &vec![d; b.parts.faces.len()], &[]).map_err(stopped)?;
    if let Some(p) = m.crowded(b)? { return Err(KernelError::failed(format!("faces would run into each other near {}", say(p)))); }
    m.body(b, None)
}

/// Walls of thickness `t` inwards from all faces but the `open` ones.
pub fn shell(cx: &Ctx, b: &Body, open: &[usize], t: f64) -> Res<Body> {
    // Old edges may get a place on new faces: work on a copy.
    let copy = occt_brepbuilder2::modifier::Copy::new(&b.shape, false).because(WHAT)?.shape().because(WHAT)?.clone();
    let parts = Parts::of(&copy);
    if parts.faces.len() != b.parts.faces.len() || parts.edges.len() != b.parts.edges.len() { return Err(KernelError::failed(WHAT)); }
    let b = &Body::new(copy, parts, b.face_tags.clone(), b.edge_tags.clone());
    let d: Vec<f64> = (0..b.parts.faces.len()).map(|i| if open.contains(&i) { 0.0 } else { -t }).collect();
    let m = Moved::new(b, &d, open).map_err(stopped)?;
    if let Some(p) = m.crowded(b)? { return Err(KernelError::failed(format!("the walls would meet near {}", say(p)))); }
    let own = vec![cx.feature];
    let mut faces: Vec<(Shape, Tags)> = vec![];
    for (i, f) in b.parts.faces.iter().enumerate() { if !open.contains(&i) { faces.push((f.as_shape().clone(), b.face_tags[i].clone())); } }
    for (i, f) in m.faces.iter().enumerate() { if let Some(f) = f && !open.contains(&i) { faces.push((f.oriented(if m.net.f[i].turned { Orientation::Forward } else { Orientation::Reversed }).into_shape(), own.clone())); } }
    let mut edges: Vec<(Edge, Tags)> = b.parts.edges.iter().zip(&b.edge_tags).map(|(e, t)| (e.edge.clone(), t.clone())).collect();
    let known = b.parts.edge_index();
    edges.extend(m.edges.iter().flatten().filter(|x| known.get(x.edge.as_shape()).is_none()).map(|x| (x.edge.clone(), own.clone())));
    let mut r = Rims { m: &m, b, old: &m.old, ties: HashMap::new(), faces: vec![] };
    for f in open { r.around(*f)?; }
    faces.extend(r.faces.into_iter().map(|f| (f, own.clone())));
    edges.extend(r.ties.into_values().map(|e| (e, own.clone())));
    solid(faces, edges)
}

/// The faces that close the wall around an opening.
struct Rims<'a> { m: &'a Moved, b: &'a Body, old: &'a Net, /// Edges from old to new corners, by old and new corner.
    ties: HashMap<(usize, usize), Edge>, faces: Vec<Shape> }

impl<'a> Rims<'a> {
    fn old_edge(&self, e: usize) -> Res<&'a Edge> { Ok(&self.b.parts.edges[self.old.e[e].old.because("an opening has a seam")?].edge) }

    fn old_corner(&self, v: usize) -> Res<Vertex> {
        for (i, e) in self.old.e.iter().enumerate() { if e.old.is_some() && (e.a == v || e.b == v) { let (a, b) = top_exp::vertices(self.old_edge(i)?, false); return Ok(if e.a == v { a } else { b }); } }
        Err(KernelError::failed("an opening has a loose corner"))
    }

    /// The edge from an old corner to its new place.
    fn tie(&mut self, v: usize) -> Res<Edge> {
        let r = self.m.net.root(v);
        if let Some(e) = self.ties.get(&(v, r)) { return Ok(e.clone()); }
        let (a, b) = (self.old_corner(v)?, self.m.corners[r].clone().because("an opening has lost a corner")?);
        let (p, q) = (self.old.v[v].0, self.m.q[r]);
        let e = profile::edge(profile::line(p, q)?, &a, &b, 0.0, p.dist(q))?;
        self.ties.insert((v, r), e.clone());
        Ok(e)
    }

    fn around(&mut self, f: usize) -> Res<()> {
        let uses = self.old.uses();
        let loops = self.old.f[f].loops.clone();
        if loops.len() != self.m.net.f[f].loops.len() { return Err(KernelError::failed("something that stands in an opening would come loose")); }
        for l in loops {
            let new = self.m.net.f[f].loops.iter().find(|n| n.id == l.id).because("an opening has lost an outline")?.run.clone();
            let kept = new.iter().all(|(e, _)| self.m.edges[*e].as_ref().is_some_and(|m| self.b.parts.edges.iter().any(|x| x.edge.as_shape().is_same(m.edge.as_shape()))));
            if kept { continue; }
            let wide: Vec<bool> = l.run.iter().map(|(e, _)| uses[*e].iter().any(|u| u.0 != f && self.old.f[u.0].open)).collect();
            // A round at the opening that is thicker than the wall.
            let soft: Vec<bool> = l.run.iter().map(|(e, _)| self.old.e[*e].smooth && new.iter().any(|n| n.0 == *e)).collect();
            if soft.iter().all(|s| *s) { if wide.contains(&true) { return Err(KernelError::failed("two openings go over into each other")); } self.straight(f, &l.run)?; continue; }
            if soft.contains(&true) { return Err(KernelError::unsupported("an opening has both rounded and sharp edges").hint("round all edges of the opening or none")); }
            let (made, was): (&Moved, &Net) = (self.m, self.old);
            let kept_edges = &self.b.parts.edges;
            let old = |r: &Turned| -> Res<Edge> { Ok(turned(&kept_edges[was.e[r.0].old.because("an opening has a seam")?].edge, r.1)) };
            let fresh = |r: &Turned| -> Res<Edge> { Ok(turned(&made.edges[r.0].as_ref().because("an opening has lost an edge")?.edge, !r.1)) };
            if !wide.contains(&true) {
                let (a, b) = (profile::close(&l.run.iter().map(old).collect::<Res<Vec<_>>>()?)?, profile::close(&new.iter().rev().map(fresh).collect::<Res<Vec<_>>>()?)?);
                self.flat(f, if l.outer { vec![a, b] } else { vec![b, a] })?;
                continue;
            }
            if !matches!(self.old.f[f].surf.kind, SurfKind::Plane) { return Err(KernelError::unsupported("openings side by side must be flat").hint("open them one after the other")); }
            // Between two neighbouring openings the wall ends in a band along the remaining edges.
            let n = l.run.len();
            for i in (0..n).filter(|i| !wide[*i] && wide[(i + n - 1) % n]) {
                let len = (0..n).take_while(|k| !wide[(i + k) % n]).count();
                let part: Vec<Turned> = (0..len).map(|k| l.run[(i + k) % n]).collect();
                let (before, after) = (l.run[(i + n - 1) % n].0, l.run[(i + len) % n].0);
                let (Some(x), Some(_)) = (new.iter().position(|r| r.0 == before), new.iter().position(|r| r.0 == after)) else { return Err(KernelError::failed("the edge between two openings is used up")) };
                let inner: Vec<Turned> = (1..new.len()).map(|k| new[(x + k) % new.len()]).take_while(|r| r.0 != after).collect();
                let end = |r: &Turned, last: bool| { let e = &self.old.e[r.0]; if r.1 != last { e.b } else { e.a } };
                let (v, w) = (end(&part[0], false), end(&part[len - 1], true));
                let mut e: Vec<Edge> = part.iter().map(old).collect::<Res<_>>()?;
                let back: Vec<Edge> = inner.iter().rev().map(fresh).collect::<Res<_>>()?;
                e.push(self.tie(w)?);
                e.extend(back);
                e.push(turned(&self.tie(v)?, true));
                self.flat(f, vec![profile::close(&e)?])?;
            }
        }
        Ok(())
    }

    /// A rim in the surface of the opening.
    fn flat(&mut self, f: usize, wires: Vec<occt_topo::Wire>) -> Res<()> {
        let (s, l) = bt::surface(&self.b.parts.faces[f]);
        let face = Builder.make_face_loc(s, &l, 1e-7);
        for w in wires { Builder.add(face.as_shape(), w.as_shape()).because(WHAT)?; }
        self.faces.push(face.oriented(if self.old.f[f].turned { Orientation::Reversed } else { Orientation::Forward }).into_shape());
        Ok(())
    }

    /// Where a round goes over into the opening the wall is cut straight through.
    fn straight(&mut self, f: usize, run: &[Turned]) -> Res<()> {
        let old = self.old;
        let x = &old.f[f];
        if !matches!(x.surf.kind, SurfKind::Plane) { return Err(KernelError::unsupported("an opening with rounded edges must be flat")); }
        let (up, back) = (x.out, x.turned);
        for (e, t) in run {
            let edge = self.old_edge(*e)?.clone();
            let made = self.m.edges[*e].clone().because("an opening has lost an edge")?;
            let c = self.old.e[*e].curve.clone().because(WHAT)?;
            let (a, b) = (self.old.e[*e].a, self.old.e[*e].b);
            let (ta, tb) = (self.tie(a)?, self.tie(b)?);
            // As walked with the opening on the left.
            let against = *t != back;
            let (p, d) = c.d1(c.a);
            let d = if against { -d } else { d };
            let deep = self.old.v[a].0.dist(self.m.q[self.m.net.root(a)]);
            let walk = |first: &Edge, other: &Edge, start: &Edge, end: &Edge| vec![turned(first, against), turned(end, false), turned(other, !against), turned(start, true)];
            let (start, end) = if against { (&tb, &ta) } else { (&ta, &tb) };
            let mut wire = walk(&edge, &made.edge, start, end);
            match c.kind {
                CurveKind::Line { .. } => {
                    let n = up.cross(d).normalized().because(WHAT)?;
                    let s: HSurface = Arc::new(Surface::Plane(Plane::new(Ax3::new(pnt(p), dir(n)?, dir(d)?).because(WHAT)?)));
                    let face = Builder.make_face(Some(s), 1e-7);
                    Builder.add(face.as_shape(), profile::close(&wire)?.as_shape()).because(WHAT)?;
                    self.faces.push(face.into_shape());
                }
                CurveKind::Circle { at, r } => {
                    // Height 0 at the opening, growing into the part.
                    let z = -up;
                    let s: HSurface = Arc::new(Surface::Cylinder(CylindricalSurface::new(Ax3::new(pnt(at.o), dir(z)?, dir(p - at.o)?).because(WHAT)?, r).because(WHAT)?));
                    let face = Builder.make_face(Some(s.clone()), 1e-7);
                    let zero = Location::default();
                    let sign = if at.x.cross(at.y).dot(z) > 0.0 { 1.0 } else { -1.0 };
                    let line = |u: f64, v: f64, x: f64, y: f64| -> Res<HCurve2d> { Ok(Arc::new(Curve2d::Line(Line2d::from_pnt_dir(Pnt2d::new(u, v), Dir2d::new(x, y).because(WHAT)?)))) };
                    for (e, c0, v) in [(&edge, c.a, 0.0), (&made.edge, made.c.a, deep)] {
                        let len = c.b - c.a;
                        Builder.update_edge_pcurve(e, Some(line(-sign * c0, v, sign, 0.0)?), Some(&s), &zero, 1e-7).because(WHAT)?;
                        Builder.range_on_surface(e, Some(&s), &zero, c0, c0 + len).because(WHAT)?;
                    }
                    let u = sign * (c.b - c.a);
                    let outside = up.cross(d).dot(p - at.o) > 0.0;
                    if a == b {
                        // Which side of the seam comes first follows from the way the edge runs.
                        let low = u.min(0.0);
                        let (hi, lo) = (line(low + TAU, 0.0, 0.0, 1.0)?, line(low, 0.0, 0.0, 1.0)?);
                        Builder.update_edge_pcurves(&ta, Some(hi), Some(lo), Some(&s), &zero, 1e-7).because(WHAT)?;
                    } else {
                        for (e, u) in [(&ta, 0.0), (&tb, u)] { Builder.update_edge_pcurve(e, Some(line(u, 0.0, 0.0, 1.0)?), Some(&s), &zero, 1e-7).because(WHAT)?; }
                    }
                    for e in [&ta, &tb] { Builder.range_on_surface(e, Some(&s), &zero, 0.0, deep).because(WHAT)?; }
                    // In a face turned forward the loop runs the other way if the outside is at the axis.
                    if !outside { wire = wire.iter().rev().map(|e| turned(e, e.as_shape().orientation() != Orientation::Reversed)).collect(); }
                    Builder.add(face.as_shape(), profile::close(&wire)?.as_shape()).because(WHAT)?;
                    self.faces.push(face.oriented(if outside { Orientation::Forward } else { Orientation::Reversed }).into_shape());
                }
                _ => return Err(KernelError::unsupported("a rounded opening with free-form edges").hint("round the opening after making the shell")),
            }
        }
        Ok(())
    }
}
