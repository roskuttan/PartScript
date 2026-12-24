//! Makes one face of touching faces in one surface, and one edge of edges that continue each
//! other, so that a part has the faces and edges a person would count.
//!
//! The port has `UnifySameDomain` for this, but it loses the hole of a ring of flat faces and
//! guesses pcurves. Here pcurves are carried over exactly.
use crate::body::{Body, Parts, Tags, all, children, compound};
use crate::boolean::joined;
use crate::fail::{Explain, Res, guard, note};
use crate::geom::{Curve, CurveKind, Surf, SurfKind, dir, pnt};
use crate::profile;
use kern_math::{Aabb3, Frame, Vec2, Vec3};
use kern_script::kernel::KernelError;
use occt_brepbuilder2::modifier::Copy;
use occt_geom::geom2d::{Curve2d, GeomCurve2d, HCurve2d, Line2d};
use occt_geom::{ConicalSurface, CylindricalSurface, HSurface, SphericalSurface, Surface, ToroidalSurface};
use occt_gp::{Ax3, Dir2d, Pnt2d, Trsf2d};
use occt_topo::brep::tool as bt;
use occt_topo::{Builder, Edge, Face, IndexedMapOfShape, Location, Orientation, Shape, ShapeEnum, Vertex, top_exp};
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;
use std::sync::Arc;

const WHAT: &str = "faces cannot be merged";
fn give_up<T>(why: &str) -> Res<T> { Err(KernelError::failed(why)) }

/// An edge and whether it runs against its curve.
type Turned = (usize, bool);

struct E { edge: Edge, /// Not a seam and not a point.
    real: bool, tags: Tags }

struct F {
    face: Face,
    surf: Surf,
    /// Loops as they lie in the face turned forward.
    wires: Vec<Vec<Turned>>,
    turned: bool,
    shell: usize,
    tags: Tags,
    /// A surface of its own once it has been merged.
    fresh: Option<(HSurface, f64)>,
    dirty: bool,
}

struct Model { faces: Vec<Option<F>>, edges: Vec<E>, shells: usize, sheet: bool }

impl Model {
    fn new(b: &Body) -> Res<Self> {
        // Edges get new pcurves below, so work on a copy; curves and surfaces stay shared.
        let shape = Copy::new(&b.shape, false).because(WHAT)?.shape().because(WHAT)?.clone();
        let parts = Parts::of(&shape);
        if parts.faces.len() != b.parts.faces.len() || parts.edges.len() != b.parts.edges.len() { return give_up("the copy has other parts"); }
        let known = parts.edge_index();
        let mut map = IndexedMapOfShape::new();
        let mut edges: Vec<E> = vec![];
        let shells = all(&shape, ShapeEnum::Shell);
        let mut home = HashMap::new();
        for (i, s) in shells.iter().enumerate() { for f in all(s, ShapeEnum::Face) { home.insert(occt_bop::ShapeKey(f), i); } }
        let mut faces = vec![];
        for (i, f) in parts.faces.iter().enumerate() {
            let mut wires = vec![];
            for w in children(&f.oriented(Orientation::Forward).into_shape()) {
                let mut run = vec![];
                for e in children(&w) {
                    if e.shape_type() != ShapeEnum::Edge { return give_up("a wire holds something else than edges"); }
                    let turned = match e.orientation() { Orientation::Forward => false, Orientation::Reversed => true, _ => return give_up("an edge lies inside a face") };
                    let n = map.extent();
                    let k = map.add(&e) - 1;
                    if k == n {
                        let real = known.get(&e);
                        edges.push(E { edge: Edge::from_shape_unchecked(e).oriented(Orientation::Forward), real: real.is_some(), tags: real.map(|r| b.edge_tags[r].clone()).unwrap_or_default() });
                    }
                    run.push((k, turned));
                }
                wires.push(run);
            }
            let shell = home.get(&occt_bop::ShapeKey(f.as_shape().clone())).copied().unwrap_or(0);
            faces.push(Some(F { surf: Surf::of(f)?, face: f.oriented(Orientation::Forward), wires, turned: f.as_shape().orientation() == Orientation::Reversed, shell, tags: b.face_tags[i].clone(), fresh: None, dirty: false }));
        }
        Ok(Self { faces, edges, shells: shells.len(), sheet: b.sheet })
    }

    /// Faces and directions in which every edge is used.
    fn uses(&self) -> Vec<Vec<(usize, bool)>> {
        let mut u = vec![vec![]; self.edges.len()];
        for (i, f) in self.faces.iter().enumerate() { if let Some(f) = f { for (e, t) in f.wires.iter().flatten() { u[*e].push((i, *t)); } } }
        u
    }

    fn ends(&self, (e, t): Turned) -> (Vertex, Vertex) {
        let (a, b) = top_exp::vertices(&self.edges[e].edge, false);
        if t { (b, a) } else { (a, b) }
    }

    fn face(&self, i: usize) -> Res<&F> { self.faces[i].as_ref().because("internal error: the face is gone") }
}

/// Outward normal of a plane, or 1 for a bulging and -1 for a hollow surface.
fn outward(f: &F) -> (Option<Vec3>, f64) {
    let s = if f.turned { -1.0 } else { 1.0 };
    let hand = if f.surf.at.x.cross(f.surf.at.y).dot(f.surf.at.z) < 0.0 { -1.0 } else { 1.0 };
    match f.surf.kind { SurfKind::Plane => (Some(f.surf.at.x.cross(f.surf.at.y) * s), 0.0), _ => (None, hand * s) }
}

/// Both lie in one surface and face the same way.
fn one_surface(a: &F, b: &F) -> bool {
    if !a.surf.same(&b.surf) { return false; }
    match (outward(a), outward(b)) { ((Some(n), _), (Some(m), _)) => n.dot(m) > 0.0, ((None, s), (None, t)) => s == t, _ => false }
}

/// A boundary edge as it runs around the merged face.
#[derive(Clone)]
struct Half { e: usize, turned: bool, from: Vertex, to: Vertex, /// Directions at its start and end.
    leaves: Vec2, arrives: Vec2, trail: Vec<Vec2>, curve: Option<(HCurve2d, f64, f64)> }

fn cycle<T: Clone>(v: &[T], k: usize) -> Vec<T> { v[k..].iter().chain(&v[..k]).cloned().collect() }

fn shifted(t: &[Vec2], d: Vec2) -> Vec<Vec2> { t.iter().map(|p| *p + d).collect() }

fn area(p: &[Vec2]) -> f64 { (0..p.len()).map(|i| p[i].cross(p[(i + 1) % p.len()])).sum::<f64>() * 0.5 }

fn encloses(p: &[Vec2], q: Vec2) -> bool {
    (0..p.len()).filter(|i| { let (a, b) = (p[*i], p[(i + 1) % p.len()]); (a.y > q.y) != (b.y > q.y) && q.x < a.x + (b.x - a.x) * (q.y - a.y) / (b.y - a.y) }).count() % 2 == 1
}

/// Splits boundary edges into loops. Where loops touch in a point they stay apart.
fn loops(mut left: Vec<Half>) -> Res<Vec<Vec<Half>>> {
    let mut out = vec![];
    while let Some(h) = left.pop() {
        let start = h.from.clone();
        let mut run = vec![h];
        loop {
            let last = run.last().unwrap();
            if last.to.as_shape().is_same(start.as_shape()) { break; }
            let back = -last.arrives;
            let turn = |v: Vec2| { let t = back.cross(v).atan2(back.dot(v)); if t <= 1e-6 { t + TAU } else { t } };
            let mut next: Vec<(f64, usize)> = left.iter().enumerate().filter(|(_, h)| h.from.as_shape().is_same(last.to.as_shape())).map(|(i, h)| (turn(h.leaves), i)).collect();
            next.sort_by(|a, b| a.0.total_cmp(&b.0));
            if next.len() > 1 && next[1].0 - next[0].0 < 1e-6 { return give_up("two ways leave a corner in one direction"); }
            let (_, i) = *next.first().because("the boundary is not closed")?;
            run.push(left.swap_remove(i));
        }
        out.push(run);
    }
    Ok(out)
}

/// A move of the parameters from one form of a surface to another one: `u' = s u + a`, `v' = t v + b`.
#[derive(Clone, Copy)]
struct Shift { s: f64, a: f64, t: f64, b: f64 }

impl Shift {
    fn put(&self, p: Vec2) -> Vec2 { Vec2::new(self.s * p.x + self.a, self.t * p.y + self.b) }
    fn curve(&self, c: &HCurve2d) -> Res<HCurve2d> {
        let mut t = Trsf2d::new();
        t.set_values(self.s, 0.0, self.a, 0.0, self.t, self.b).because(WHAT)?;
        let mut c = (**c).clone();
        c.transform(&t).because(WHAT)?;
        Ok(Arc::new(c))
    }
}

fn at2(p: &Pnt2d) -> Vec2 { Vec2::new(p.x(), p.y()) }

/// The common surface of a group of faces, in world coordinates and right-handed.
struct Common { o: Vec3, x: Vec3, y: Vec3, z: Vec3, kind: SurfKind }

impl Common {
    fn of(s: &Surf, turn: f64) -> Self {
        let y = s.at.z.cross(s.at.x);
        let (sin, cos) = turn.sin_cos();
        Self { o: s.at.o, x: s.at.x * cos + y * sin, y: y * cos - s.at.x * sin, z: s.at.z, kind: s.kind }
    }
    fn surface(&self) -> Res<HSurface> {
        let a = Ax3::new(pnt(self.o), dir(self.z)?, dir(self.x)?).because(WHAT)?;
        Ok(Arc::new(match self.kind {
            SurfKind::Cylinder { r } => Surface::Cylinder(CylindricalSurface::new(a, r).because(WHAT)?),
            SurfKind::Cone { r, sin, cos } => Surface::Cone(ConicalSurface::new(a, sin.atan2(cos), r).because(WHAT)?),
            SurfKind::Sphere { r } => Surface::Sphere(SphericalSurface::new(a, r).because(WHAT)?),
            SurfKind::Torus { major, minor } => Surface::Torus(ToroidalSurface::new(a, major, minor).because(WHAT)?),
            _ => return give_up("the surface has no simple form"),
        }))
    }
    fn from(&self, s: &Surf) -> Res<Shift> {
        let (a, k) = (&s.at, s.at.z.dot(self.z));
        if (k.abs() - 1.0).abs() > 1e-12 { return give_up("the axes differ"); }
        let up = (a.o - self.o).dot(self.z);
        let b = match self.kind { SurfKind::Cylinder { .. } => up, SurfKind::Cone { cos, .. } => up / cos, _ => 0.0 };
        Ok(Shift { s: a.x.cross(a.y).dot(self.z).signum(), a: a.x.dot(self.y).atan2(a.x.dot(self.x)), t: k.signum(), b })
    }
    /// Lengths of one unit of u at height v.
    fn scale(&self, v: f64) -> f64 {
        match self.kind {
            SurfKind::Cylinder { r } => r,
            SurfKind::Cone { r, sin, .. } => (r + v * sin).abs().max(1e-6),
            SurfKind::Sphere { r } => (r * v.cos()).abs().max(1e-6),
            SurfKind::Torus { major, minor } => major + minor * v.cos(),
            _ => 1.0,
        }
    }
    fn scale_v(&self) -> f64 { match self.kind { SurfKind::Sphere { r } => r, SurfKind::Torus { minor, .. } => minor, _ => 1.0 } }
}

impl Model {
    /// Groups of faces in one surface that touch along an edge.
    fn groups(&self) -> Vec<Vec<usize>> {
        let mut root: Vec<usize> = (0..self.faces.len()).collect();
        fn top(r: &mut [usize], mut i: usize) -> usize { while r[i] != i { r[i] = r[r[i]]; i = r[i]; } i }
        for u in self.uses() {
            let [(a, _), (b, _)] = u[..] else { continue };
            let (Some(f), Some(g)) = (&self.faces[a], &self.faces[b]) else { continue };
            if a != b && one_surface(f, g) { let (x, y) = (top(&mut root, a), top(&mut root, b)); root[x.max(y)] = x.min(y); }
        }
        let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for i in 0..self.faces.len() { let r = top(&mut root, i); out.entry(r).or_default().push(i); }
        out.into_values().filter(|g| g.len() > 1).collect()
    }

    /// Edges around a group, with the material on the left as seen along `-outward`.
    fn boundary(&self, g: &[usize], uses: &[Vec<(usize, bool)>]) -> Vec<(usize, bool, usize)> {
        let mut out = vec![];
        for i in g {
            let Some(f) = &self.faces[*i] else { continue };
            for (e, t) in f.wires.iter().flatten() { if uses[*e].iter().filter(|(k, _)| g.contains(k)).count() == 1 { out.push((*e, *t != f.turned, *i)); } }
        }
        out
    }

    fn merge_flat(&mut self, g: &[usize], uses: &[Vec<(usize, bool)>]) -> Res<()> {
        let first = self.face(g[0])?;
        let n = outward(first).0.because("internal error: not flat")?;
        let frame = Frame::new(first.surf.at.o, n, first.surf.at.x).because("a plane has no direction")?;
        let to = |p: Vec3| { let l = frame.to_local(p); Vec2::new(l.x, l.y) };
        let mut half = vec![];
        for (e, turned, _) in self.boundary(g, uses) {
            let c = Curve::of(&self.edges[e].edge).because("an edge has no curve")?;
            let mut t: Vec<f64> = c.breaks().windows(2).flat_map(|w| { let (a, b) = (w[0], w[1]); (0..16).map(move |i| a + (b - a) * i as f64 / 16.0) }).chain([c.b]).collect();
            if turned { t.reverse(); }
            let s = if turned { -1.0 } else { 1.0 };
            let slope = |t: f64| { let d = frame.dir_to_local(c.d1(t).1) * s; Vec2::new(d.x, d.y) };
            let (from, to_) = self.ends((e, turned));
            half.push(Half { e, turned, from, to: to_, leaves: slope(t[0]), arrives: slope(t[t.len() - 1]), trail: t[..t.len() - 1].iter().map(|t| to(c.d0(*t))).collect(), curve: None });
        }
        let mut l = loops(half)?;
        let size: Vec<f64> = l.iter().map(|l| area(&l.iter().flat_map(|h| h.trail.clone()).collect::<Vec<_>>())).collect();
        if size.iter().filter(|a| **a > 0.0).count() != 1 { return give_up("a flat region has no single outline"); }
        let k = size.iter().position(|a| *a > 0.0).unwrap_or(0);
        l.swap(0, k);
        let s: HSurface = Arc::new(Surface::Plane(occt_geom::Plane::new(crate::geom::ax3(&frame)?)));
        self.replace(g, l.into_iter().map(|l| l.into_iter().map(|h| (h.e, h.turned)).collect()).collect(), s, false)
    }

    /// Puts one face in the place of a group.
    fn replace(&mut self, g: &[usize], wires: Vec<Vec<Turned>>, s: HSurface, turned: bool) -> Res<()> {
        let tags = joined(g.iter().filter_map(|i| self.faces[*i].as_ref()).map(|f| &f.tags));
        let tol = g.iter().filter_map(|i| self.faces[*i].as_ref()).map(|f| bt::tolerance_face(&f.face)).fold(1e-7, f64::max);
        let shell = self.face(g[0])?.shell;
        let face = Builder.make_face_loc(Some(s.clone()), &Location::default(), tol);
        let f = F { surf: Surf::of(&face)?, face, wires, turned, shell, tags, fresh: Some((s, tol)), dirty: true };
        for i in &g[1..] { self.faces[*i] = None; }
        self.faces[g[0]] = Some(f);
        Ok(())
    }

    fn merge_round(&mut self, g: &[usize], uses: &[Vec<(usize, bool)>]) -> Res<()> {
        for i in g { for (e, _) in self.face(*i)?.wires.iter().flatten() { if bt::degenerated(&self.edges[*e].edge) { return give_up("a tip or pole is involved"); } } }
        let first = self.face(g[0])?;
        let turned = outward(first).1 < 0.0;
        let common = Common::of(&first.surf, 0.0);
        let shifts: HashMap<usize, Shift> = g.iter().map(|i| Ok((*i, common.from(&self.face(*i)?.surf)?))).collect::<Res<_>>()?;
        let mut half = vec![];
        for (e, t, i) in self.boundary(g, uses) {
            // Seen from outside the material is on the left; a hollow face is seen from behind.
            let t = t != turned;
            let f = self.face(i)?;
            let (c, a, b, _) = bt::curve_on_surface(&self.edges[e].edge, &f.face);
            let c = shifts[&i].curve(&c.because("an edge has no place on its face")?)?;
            let n = match &*c { Curve2d::Line(_) => 1, _ => 32 };
            let mut q: Vec<f64> = (0..=n).map(|k| a + (b - a) * k as f64 / n as f64).collect();
            if t { q.reverse(); }
            let s = if t { -1.0 } else { 1.0 };
            let slope = |t: f64| -> Res<Vec2> { let d = c.d1(t).because(WHAT)?; Ok(Vec2::new(d.d1.x() * common.scale(d.p.y()), d.d1.y() * common.scale_v()) * s) };
            let (from, to) = self.ends((e, t));
            let trail = q.iter().map(|t| c.d0(*t).map(|p| at2(&p)).because(WHAT)).collect::<Res<Vec<_>>>()?;
            half.push(Half { e, turned: t, from, to, leaves: slope(q[0])?, arrives: slope(q[q.len() - 1])?, trail, curve: Some((c, a, b)) });
        }
        // Each edge may be a full turn away from the one before it.
        let mut around: Vec<Vec<Half>> = vec![];
        let mut flat: Vec<Vec<Half>> = vec![];
        for mut l in loops(half)? {
            let mut end: Option<Vec2> = None;
            for h in &mut l {
                if let Some(p) = end { let d = p - h.trail[0]; self.slide(h, Vec2::new((d.x / TAU).round() * TAU, if common.wraps() { (d.y / TAU).round() * TAU } else { 0.0 })); }
                end = h.trail.last().copied();
            }
            let d = end.unwrap_or(Vec2::ZERO) - l[0].trail[0];
            if d.norm() < 1e-6 { flat.push(l) } else if (d.x.abs() - TAU).abs() < 1e-6 && d.y.abs() < 1e-6 { around.push(l) } else { return give_up("the boundary does not close on the surface"); }
        }
        let whole = |l: &[Half]| -> Vec<Vec2> { l.iter().flat_map(|h| h.trail[..h.trail.len() - 1].to_vec()).collect() };
        let up = |l: &[Half]| l[l.len() - 1].trail.last().unwrap().x > l[0].trail[0].x;
        let (start, mut order, outline, seam) = match around.len() {
            0 => {
                if flat.iter().filter(|l| area(&whole(l)) > 0.0).count() != 1 { return give_up("a round region has no single outline"); }
                let k = flat.iter().position(|l| area(&whole(l)) > 0.0).unwrap_or(0);
                let l = flat.swap_remove(k);
                let p = whole(&l);
                (p.iter().map(|p| p.x).fold(f64::INFINITY, f64::min), l, p, None)
            }
            2 if up(&around[0]) != up(&around[1]) => {
                let (hi, lo) = { let (a, b) = (around.pop().unwrap(), around.pop().unwrap()); if up(&a) { (b, a) } else { (a, b) } };
                self.ring(g, uses, &shifts, lo, hi)?
            }
            _ => return give_up("the region goes around the surface in an unusual way"),
        };
        // Holes belong into the same turn as the outline.
        let mut wires = vec![];
        for mut l in flat {
            let p = whole(&l);
            let k = (-2..=2).map(|k| k as f64 * TAU).find(|k| encloses(&outline, p[0] + Vec2::new(*k, 0.0))).because("a hole is outside its outline")?;
            for h in &mut l { self.slide(h, Vec2::new(k, 0.0)); }
            wires.push(l);
        }
        wires.insert(0, std::mem::take(&mut order));
        // The parameters start at the outline's first point, or at the seam.
        let own = Common::of(&first_surf(self, g)?, start);
        let s = own.surface()?;
        let zero = Location::default();
        let shift = Shift { s: 1.0, a: -start, t: 1.0, b: 0.0 };
        for h in wires.iter().flatten() {
            let Some((c, a, b)) = &h.curve else { continue };
            let e = &self.edges[h.e].edge;
            Builder.update_edge_pcurve(e, Some(shift.curve(c)?), Some(&s), &zero, bt::tolerance_edge(e)).because(WHAT)?;
            Builder.range_on_surface(e, Some(&s), &zero, *a, *b).because(WHAT)?;
        }
        if let Some((e, v0, v1)) = seam {
            let d = (v1 - v0).signum();
            let side = |u: f64| -> Res<HCurve2d> { Ok(Arc::new(Curve2d::Line(Line2d::from_pnt_dir(Pnt2d::new(u, v0), Dir2d::new(0.0, d).because(WHAT)?)))) };
            let e = &self.edges[e].edge;
            Builder.update_edge_pcurves(e, Some(side(TAU)?), Some(side(0.0)?), Some(&s), &zero, 1e-7).because(WHAT)?;
            Builder.range_on_surface(e, Some(&s), &zero, 0.0, (v1 - v0).abs()).because(WHAT)?;
        }
        self.replace(g, wires.into_iter().map(|l| l.into_iter().map(|h| (h.e, h.turned)).collect()).collect(), s, turned)
    }

    fn slide(&self, h: &mut Half, d: Vec2) {
        if d == Vec2::ZERO { return; }
        h.trail = shifted(&h.trail, d);
        if let Some((c, _, _)) = &mut h.curve && let Ok(m) = (Shift { s: 1.0, a: d.x, t: 1.0, b: d.y }).curve(c) { *c = m; }
    }

    /// A region that goes all the way around: opens it along an old straight edge or seam.
    #[allow(clippy::type_complexity)]
    fn ring(&mut self, g: &[usize], uses: &[Vec<(usize, bool)>], shifts: &HashMap<usize, Shift>, lo: Vec<Half>, hi: Vec<Half>) -> Res<(f64, Vec<Half>, Vec<Vec2>, Option<(usize, f64, f64)>)> {
        // Straight lines up the surface that vanish inside the region.
        let mut lines: Vec<(Vertex, Vertex, f64)> = vec![];
        for i in g {
            let f = self.face(*i)?;
            for (e, _) in f.wires.iter().flatten() {
                if uses[*e].iter().filter(|(k, _)| g.contains(k)).count() != 2 { continue; }
                let (c, a, b, _) = bt::curve_on_surface(&self.edges[*e].edge, &f.face);
                let Some(c) = c else { continue };
                let (p, q) = (shifts[i].put(at2(&c.d0(a).because(WHAT)?)), shifts[i].put(at2(&c.d0(b).because(WHAT)?)));
                if matches!(*c, Curve2d::Line(_)) && (p.x - q.x).abs() < 1e-9 { let (v, w) = self.ends((*e, false)); lines.push((v, w, p.x)); }
            }
        }
        let same = |a: &Vertex, b: &Vertex| a.as_shape().is_same(b.as_shape());
        let level = |u: f64, w: f64| { let d = (u - w).rem_euclid(TAU); d.min(TAU - d) < 1e-7 };
        for (i, h) in lo.iter().enumerate() {
            let u = h.trail[0].x;
            let (mut at, mut left) = (h.from.clone(), lines.clone());
            loop {
                if let Some(j) = hi.iter().position(|h| same(&h.from, &at)) {
                    let (lo, mut hi) = (cycle(&lo, i), cycle(&hi, j));
                    // One turn on from where the lower loop starts. Sliding within a loop keeps it together.
                    let mut low = lo;
                    settle(self, &mut low, u);
                    settle(self, &mut hi, u + TAU);
                    let (v0, v1) = (low[0].trail[0].y, hi[0].trail[0].y);
                    let (a, b) = (low[0].from.clone(), hi[0].from.clone());
                    let (p, q) = (crate::geom::at(&bt::pnt(&a)), crate::geom::at(&bt::pnt(&b)));
                    if (p.dist(q) - (v1 - v0).abs()).abs() > 1e-7 { return give_up("the seam is not straight"); }
                    let e = self.edges.len();
                    self.edges.push(E { edge: profile::edge(profile::line(p, q)?, &a, &b, 0.0, p.dist(q))?, real: false, tags: vec![] });
                    let half = |turned: bool| { let (from, to) = if turned { (b.clone(), a.clone()) } else { (a.clone(), b.clone()) }; Half { e, turned, from, to, leaves: Vec2::ZERO, arrives: Vec2::ZERO, trail: if turned { vec![Vec2::new(u, v1), Vec2::new(u, v0)] } else { vec![Vec2::new(u + TAU, v0), Vec2::new(u + TAU, v1)] }, curve: None } };
                    let mut order = low;
                    order.push(half(false));
                    order.extend(hi);
                    order.push(half(true));
                    let outline = order.iter().flat_map(|h| h.trail[..h.trail.len() - 1].to_vec()).collect();
                    return Ok((u, order, outline, Some((e, v0, v1))));
                }
                let Some(k) = left.iter().position(|(a, b, w)| level(*w, u) && (same(a, &at) || same(b, &at))) else { break };
                let (a, b, _) = left.swap_remove(k);
                at = if same(&a, &at) { b } else { a };
            }
        }
        give_up("the region goes around and has no line to open it along")
    }
}

/// Slides a loop so that it starts at `u`, each edge after the one before it.
fn settle(m: &Model, l: &mut [Half], u: f64) {
    let mut end = Vec2::new(u, l[0].trail[0].y);
    for h in l { let d = end.x - h.trail[0].x; m.slide(h, Vec2::new((d / TAU).round() * TAU, 0.0)); end = *h.trail.last().unwrap(); }
}

fn first_surf(m: &Model, g: &[usize]) -> Res<Surf> { Ok(m.face(g[0])?.surf.clone()) }

impl Common { fn wraps(&self) -> bool { matches!(self.kind, SurfKind::Torus { .. }) } }

impl Model {
    /// Joins edges between the same two faces where one goes on as the other.
    fn merge_edges(&mut self) -> Res<bool> {
        let uses = self.uses();
        let kinds: Vec<Option<Curve>> = self.edges.iter().zip(&uses).map(|(e, u)| if e.real && !u.is_empty() { Curve::of(&e.edge) } else { None }).collect();
        // Edge ends at every corner.
        let mut corner = IndexedMapOfShape::new();
        let mut at: Vec<Vec<Turned>> = vec![];
        for (i, u) in uses.iter().enumerate() {
            if u.is_empty() { continue; }
            for t in [false, true] {
                let v = self.ends((i, t)).0;
                if v.is_null() { continue; }
                let k = corner.add(v.as_shape());
                if k > at.len() { at.push(vec![]); }
                at[k - 1].push((i, t));
            }
        }
        let sides = |i: usize| { let mut f: Vec<usize> = uses[i].iter().map(|u| u.0).collect(); f.sort(); f };
        let goes_on = |i: usize, j: usize| match (&kinds[i], &kinds[j]) {
            (Some(a), Some(b)) => match (a.kind, b.kind) {
                (CurveKind::Line { d, .. }, CurveKind::Line { d: e, .. }) => d.cross(e).norm() < 1e-9,
                (CurveKind::Circle { at: p, r }, CurveKind::Circle { at: q, r: s }) => (r - s).abs() < 1e-7 && p.o.dist(q.o) < 1e-7 && p.z.cross(q.z).norm() < 1e-9,
                _ => false,
            },
            _ => false,
        };
        // The edge that takes over at a corner: `(next, turned)` for each edge end.
        let mut next: HashMap<Turned, Turned> = HashMap::new();
        for v in &at {
            let [a, b] = v[..] else { continue };
            if a.0 == b.0 || !self.edges[a.0].real || !self.edges[b.0].real { continue; }
            let s = sides(a.0);
            let two = if self.sheet { s.len() <= 2 } else { s.len() == 2 && s[0] != s[1] };
            if !two || s != sides(b.0) || !goes_on(a.0, b.0) { continue; }
            // Two lines may also turn back on each other.
            if let (Some(c), Some(d)) = (&kinds[a.0], &kinds[b.0]) && let (CurveKind::Line { d: u, .. }, CurveKind::Line { d: w, .. }) = (c.kind, d.kind) {
                let (u, w) = (if a.1 { -u } else { u }, if b.1 { -w } else { w });
                if u.dot(w) > 0.0 { continue; }
            }
            // Leaving along `a` backwards leads into `b`.
            next.insert((a.0, !a.1), b);
            next.insert((b.0, !b.1), a);
        }
        let mut done = vec![false; self.edges.len()];
        let mut changed = false;
        for i in 0..uses.len() {
            if done[i] || !(next.contains_key(&(i, false)) || next.contains_key(&(i, true))) { continue; }
            // Back to the first edge of the run, then forward.
            let mut first = (i, true);
            while let Some(n) = next.get(&first) { if n.0 == i { break; } first = *n; }
            let mut run = vec![(first.0, !first.1)];
            while let Some(n) = next.get(run.last().unwrap()) { if n.0 == run[0].0 { break; } run.push(*n); }
            for r in &run { done[r.0] = true; }
            match self.join(&run, &uses, &kinds) { Ok(()) => changed = true, Err(e) => note("edges stay apart", &e.message) }
        }
        Ok(changed)
    }

    fn join(&mut self, run: &[Turned], uses: &[Vec<(usize, bool)>], kinds: &[Option<Curve>]) -> Res<()> {
        let first = kinds[run[0].0].as_ref().because("internal error: no curve")?;
        let (a, b) = (self.ends(run[0]).0, self.ends(run[run.len() - 1]).1);
        let p = crate::geom::at(&bt::pnt(&a));
        let total: f64 = run.iter().map(|r| kinds[r.0].as_ref().map_or(0.0, |c| c.b - c.a)).sum();
        let curve = match first.kind {
            CurveKind::Line { .. } => profile::line(p, crate::geom::at(&bt::pnt(&b)))?,
            CurveKind::Circle { at, r } => {
                if total > TAU + 1e-7 { return give_up("an arc is longer than its circle"); }
                // The circle's own axis, turned so that the run goes along it.
                let z = if at.x.cross(at.y).dot(at.z) < 0.0 { -at.z } else { at.z };
                profile::circle(at.o, if run[0].1 { -z } else { z }, p - at.o, r)?
            }
            _ => return give_up("internal error: not a line or circle"),
        };
        let total = if (total - TAU).abs() < 1e-7 && matches!(first.kind, CurveKind::Circle { .. }) { TAU } else { total };
        // Straight and even on every curved face.
        let mut on: Vec<(usize, HCurve2d)> = vec![];
        for f in uses[run[0].0].iter().map(|u| u.0) {
            let face = self.face(f)?;
            if matches!(face.surf.kind, SurfKind::Plane) { continue; }
            let (mut start, mut sum) = (None, Vec2::ZERO);
            for (e, t) in run {
                let (c, x, y, _) = match &face.fresh { Some((s, _)) => bt::curve_on_surface_sl(&self.edges[*e].edge, Some(s), &Location::default()), None => bt::curve_on_surface(&self.edges[*e].edge, &face.face) };
                let c = c.because("an edge has no place on its face")?;
                let (p, q) = (at2(&c.d0(x).because(WHAT)?), at2(&c.d0(y).because(WHAT)?));
                if !matches!(*c, Curve2d::Line(_)) { return give_up("an edge is not straight on its face"); }
                start.get_or_insert(if *t { q } else { p });
                sum += if *t { p - q } else { q - p };
            }
            let start = start.unwrap_or(Vec2::ZERO);
            if (sum.norm() - total).abs() > 1e-7 * (1.0 + total) || sum.x.abs().min(sum.y.abs()) > 1e-7 { return give_up("an edge does not run evenly on its face"); }
            let d = if sum.x.abs() > sum.y.abs() { Dir2d::new(sum.x.signum(), 0.0) } else { Dir2d::new(0.0, sum.y.signum()) }.because(WHAT)?;
            on.push((f, Arc::new(Curve2d::Line(Line2d::from_pnt_dir(Pnt2d::new(start.x, start.y), d)))));
        }
        let edge = profile::edge(curve, &a, &b, 0.0, total)?;
        let tol = run.iter().map(|r| bt::tolerance_edge(&self.edges[r.0].edge)).fold(1e-7, f64::max);
        Builder.update_edge_tol(&edge, tol).because(WHAT)?;
        for (f, c) in on {
            let face = self.face(f)?;
            let (s, l) = match &face.fresh { Some((s, _)) => (Some(s.clone()), Location::default()), None => bt::surface(&face.face) };
            Builder.update_edge_pcurve(&edge, Some(c), s.as_ref(), &l, tol).because(WHAT)?;
            Builder.range_on_surface(&edge, s.as_ref(), &l, 0.0, total).because(WHAT)?;
        }
        let k = self.edges.len();
        let tags = joined(run.iter().map(|r| &self.edges[r.0].tags));
        self.edges.push(E { edge, real: true, tags });
        let along: HashMap<usize, bool> = run.iter().copied().collect();
        for f in uses[run[0].0].iter().map(|u| u.0) {
            let Some(f) = &mut self.faces[f] else { continue };
            for w in &mut f.wires {
                let mut put = false;
                let old = std::mem::take(w);
                for (e, t) in old {
                    match along.get(&e) { None => w.push((e, t)), Some(r) if !put => { put = true; w.push((k, t != *r)); } _ => {} }
                }
            }
            f.dirty = true;
        }
        Ok(())
    }

    /// The finished body.
    fn build(&self) -> Res<Body> {
        let mut made: Vec<(Shape, &F)> = vec![];
        for f in self.faces.iter().flatten() {
            let face = if !f.dirty { f.face.clone() } else {
                let (s, l, tol) = match &f.fresh { Some((s, t)) => (Some(s.clone()), Location::default(), *t), None => { let (s, l) = bt::surface(&f.face); (s, l, bt::tolerance_face(&f.face)) } };
                let face = Builder.make_face_loc(s, &l, tol);
                for w in &f.wires {
                    let e: Vec<Edge> = w.iter().map(|(e, t)| self.edges[*e].edge.oriented(if *t { Orientation::Reversed } else { Orientation::Forward })).collect();
                    Builder.add(face.as_shape(), profile::close(&e)?.as_shape()).because(WHAT)?;
                }
                face
            };
            made.push((face.oriented(if f.turned { Orientation::Reversed } else { Orientation::Forward }).into_shape(), f));
        }
        let shape = if self.sheet { if let [(one, _)] = &made[..] { one.clone() } else { compound(made.iter().map(|m| m.0.clone()))? } } else {
            let solid = Builder.make_solid();
            for i in 0..self.shells {
                let shell = Builder.make_shell();
                for (s, f) in &made { if f.shell == i { Builder.add(shell.as_shape(), s).because(WHAT)?; } }
                shell.as_shape().set_closed(true);
                Builder.add(solid.as_shape(), shell.as_shape()).because(WHAT)?;
            }
            occt_brepbuilder2::brep_lib::encode_regularity(solid.as_shape(), 1e-6).because(WHAT)?;
            solid.into_shape()
        };
        let parts = Parts::of(&shape);
        let faces = crate::body::Index::new(made.iter().map(|m| &m.0));
        let edges = crate::body::Index::new(self.edges.iter().map(|e| e.edge.as_shape()));
        let f = parts.faces.iter().map(|f| faces.get(f.as_shape()).map(|i| made[i].1.tags.clone()).because("internal error: an unknown face")).collect::<Res<_>>()?;
        let e = parts.edges.iter().map(|e| edges.get(e.edge.as_shape()).map(|i| self.edges[i].tags.clone()).because("internal error: an unknown edge")).collect::<Res<_>>()?;
        Ok(Body::new(shape, parts, f, e))
    }
}

/// Whether touching faces lie in one surface, or two edges continue each other.
fn wanted(b: &Body) -> bool {
    let Ok(surf) = b.parts.faces.iter().map(Surf::of).collect::<Res<Vec<_>>>() else { return false };
    if b.parts.edges.iter().any(|e| matches!(&e.sides[..], [x, y] if x.face != y.face && surf[x.face].same(&surf[y.face]))) { return true; }
    let mut corner = IndexedMapOfShape::new();
    let mut at: Vec<Vec<usize>> = vec![];
    for (i, e) in b.parts.edges.iter().enumerate() {
        let (v, w) = top_exp::vertices(&e.edge, false);
        for v in [v, w] { if !v.is_null() { let k = corner.add(v.as_shape()); if k > at.len() { at.push(vec![]); } at[k - 1].push(i); } }
    }
    at.iter().any(|v| matches!(v[..], [i, j] if i != j && {
        let faces = |k: usize| { let mut f: Vec<usize> = b.parts.edges[k].sides.iter().map(|s| s.face).collect(); f.sort(); f };
        let kind = |k: usize| Curve::of(&b.parts.edges[k].edge).map(|c| c.kind);
        faces(i) == faces(j) && matches!((kind(i), kind(j)), (Some(CurveKind::Line { .. }), Some(CurveKind::Line { .. })) | (Some(CurveKind::Circle { .. }), Some(CurveKind::Circle { .. })))
    }))
}

/// Keeps the body as it is where merging is not possible or would change its shape.
pub fn merge(b: Body) -> Body {
    if !wanted(&b) { return b; }
    let done = guard(WHAT, || {
        let mut m = Model::new(&b)?;
        let mut changed = false;
        let uses = m.uses();
        for g in m.groups() {
            let flat = matches!(m.face(g[0])?.surf.kind, SurfKind::Plane);
            match if flat { m.merge_flat(&g, &uses) } else { m.merge_round(&g, &uses) } { Ok(()) => changed = true, Err(e) => note("faces stay apart", &e.message) }
        }
        changed |= m.merge_edges()?;
        if !changed { return Ok(None); }
        let n = m.build()?;
        let (x, y) = (b.mass()?, n.mass()?);
        let size = b.bounds()?.union(Aabb3::EMPTY).size().norm();
        if n.parts.open_edges() > if b.sheet { usize::MAX - 1 } else { b.parts.open_edges() } || (x.volume - y.volume).abs() > 1e-9 * x.area * size || (x.area - y.area).abs() > 1e-9 * x.area { note(WHAT, &(x, y, n.parts.open_edges())); return give_up("merging changed the shape"); }
        Ok(Some(n))
    });
    match done { Ok(Some(n)) => n, Ok(None) => b, Err(e) => { note("merge", &e.message); b } }
}
