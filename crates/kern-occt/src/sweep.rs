//! Outlines carried along a path, and skins through several outlines.
use crate::body::{Body, Parts, all, compound};
use crate::boolean::boolean;
use crate::fail::{Explain, Res, guard, note, short};
use crate::merge::merge;
use crate::geom::{Curve, at, ax1, gauss, of_vec, ovec, pnt};
use crate::profile::{self, Outline};
use kern_math::{Frame, Transform, Vec2, Vec3};
use kern_script::kernel::{BoolOp, Ctx, KernelError, Path, Profile, Seg3};
use occt_brepbuilder::MakeEdge;
use occt_brepfill::api::{MakePipeShell, ThruSections};
use occt_geom::{Curve as OCurve, CylindricalSurface, GeomCurve, HCurve, Surface};
use occt_geom::geom2d::Line2d;
use occt_gp::{Dir2d, Pnt2d};
use occt_prim::MakeRevol;
use occt_prim::prism::MakePrism;
use occt_topo::{Builder, Edge, Face, Orientation, Shape, ShapeEnum, Vertex, Wire, top_exp};
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

/// Joints that turn by less are smooth: rounded coordinates of an arc are off by this much.
const SMOOTH: f64 = 1e-3;
/// Sharper corners would need a very long mitre.
const SHARPEST: f64 = 170.0 / 180.0 * PI;

fn say(p: Vec3) -> String { format!("[{},{},{}]", short(p.x), short(p.y), short(p.z)) }

/// One curve of the path.
#[derive(Clone, Debug)]
enum Piece {
    Line { a: Vec3, b: Vec3 },
    /// From `a` about the axis `n` through `c`.
    Arc { a: Vec3, c: Vec3, n: Vec3, turn: f64 },
    Spline(HCurve),
    Helix { f: Frame, r: f64, pitch: f64, turns: f64 },
}

fn about(c: Vec3, n: Vec3, t: f64) -> Res<Transform> { Transform::rotation(c, n, t).because("the path has no direction") }

impl Piece {
    fn point(&self, end: bool) -> (Vec3, Vec3) {
        let unit = |v: Vec3| v.normalized().unwrap_or(v);
        match self {
            Piece::Line { a, b } => (if end { *b } else { *a }, unit(*b - *a)),
            Piece::Arc { a, c, n, turn } => {
                let p = if end { Transform::rotation(*c, *n, *turn).map_or(*a, |t| t.point(*a)) } else { *a };
                (p, unit(n.cross(p - *c)))
            }
            Piece::Spline(c) => { let t = if end { c.last_parameter() } else { c.first_parameter() }; c.d1(t).map_or((Vec3::ZERO, Vec3::Z), |r| (at(&r.p), unit(of_vec(&r.d1)))) }
            Piece::Helix { f, r, pitch, turns } => {
                let t = if end { TAU * turns } else { 0.0 };
                let (s, k) = t.sin_cos();
                (f.to_world(Vec3::new(r * k, r * s, pitch * t / TAU)), unit(f.dir_to_world(Vec3::new(-r * s, r * k, pitch / TAU))))
            }
        }
    }
    fn is_free(&self) -> bool { matches!(self, Piece::Spline(_) | Piece::Helix { .. }) }
    fn len(&self) -> f64 { if let Piece::Line { a, b } = self { a.dist(*b) } else { 0.0 } }
}

fn arc(a: Vec3, m: Vec3, b: Vec3) -> Res<Piece> {
    let (u, v) = (m - a, b - a);
    let n = u.cross(v);
    let k = n.normalized().because("an arc of the path is straight")?;
    let c = a + (n.cross(u) * v.norm2() + v.cross(n) * u.norm2()) / (2.0 * n.norm2());
    let (p, q) = (a - c, b - c);
    Ok(Piece::Arc { a, c, n: k, turn: k.dot(p.cross(q)).atan2(p.dot(q)).rem_euclid(TAU) })
}

/// Passes through all points; an end tangent holds where one is given.
fn spline(p: &[Vec3], from: Option<Vec3>, to: Option<Vec3>) -> Res<HCurve> {
    if from.is_none() && to.is_none() { return profile::spline(p); }
    let what = "the path cannot pass through these points";
    let mut i = occt_approx::GeomApiInterpolate::new(&p.iter().map(|p| pnt(*p)).collect::<Vec<_>>(), false, 1e-9).because(what)?;
    let mut t = vec![ovec(Vec3::X); p.len()];
    let mut on = vec![false; p.len()];
    if let Some(d) = from { t[0] = ovec(d); on[0] = true; }
    if let Some(d) = to { t[p.len() - 1] = ovec(d); on[p.len() - 1] = true; }
    i.load(&t, &on, true).because(what)?;
    i.perform().because(what)?;
    Ok(Arc::new(OCurve::BSpline(i.curve().because(what)?)))
}

/// The curves of a path. Straight pieces in one line and arcs on one circle become one, and a
/// spline leaves and meets its neighbours smoothly.
fn pieces(path: &Path) -> Res<Vec<Piece>> {
    let mut v: Vec<Option<Piece>> = path.segs.iter().map(|s| Ok(match s {
        Seg3::Line { a, b } => Some(Piece::Line { a: *a, b: *b }),
        Seg3::Arc { a, mid, b } => Some(arc(*a, *mid, *b)?),
        Seg3::Spline(_) => None,
        Seg3::Helix { frame, r, pitch, turns } => Some(Piece::Helix { f: *frame, r: *r, pitch: *pitch, turns: *turns }),
    })).collect::<Res<_>>()?;
    for i in 0..v.len() {
        let Seg3::Spline(p) = &path.segs[i] else { continue };
        let from = i.checked_sub(1).and_then(|k| v[k].as_ref()).map(|p| p.point(true).1);
        let to = v.get(i + 1).and_then(|n| n.as_ref()).map(|n| n.point(false).1);
        v[i] = Some(Piece::Spline(spline(p, from, to)?));
    }
    let mut out: Vec<Piece> = vec![];
    for p in v.into_iter().flatten() {
        let one = match (out.last(), &p) {
            (Some(Piece::Line { a, b }), Piece::Line { a: c, b: d }) => {
                let (u, w) = (*b - *a, *d - *c);
                (u.dot(w) > 0.0 && u.cross(w).norm() <= 1e-12 * u.norm() * w.norm()).then_some(Piece::Line { a: *a, b: *d })
            }
            (Some(Piece::Arc { a, c, n, turn }), Piece::Arc { c: k, n: m, turn: t, .. }) => {
                (c.dist(*k) <= 1e-9 * (1.0 + a.dist(*c)) && n.dist(*m) <= 1e-9 && turn + t < TAU - 1e-6).then_some(Piece::Arc { a: *a, c: *c, n: *n, turn: turn + t })
            }
            _ => None,
        };
        match one { Some(m) => *out.last_mut().unwrap() = m, None => out.push(p) }
    }
    Ok(out)
}

/// A place where the path changes direction.
#[derive(Clone, Copy, Debug)]
struct Corner { p: Vec3, from: Vec3, to: Vec3, turn: f64 }

impl Corner {
    /// Square to the plane that halves the corner.
    fn normal(&self) -> Vec3 { (self.from + self.to).normalized().unwrap_or(self.from) }
    /// Towards the inside of the corner, square to the piece before or after it.
    fn inside(&self, after: bool) -> Vec3 {
        let k = self.from.dot(self.to);
        let v = if after { self.to * k - self.from } else { self.to - self.from * k };
        v.normalized().unwrap_or(Vec3::ZERO)
    }
    /// How much longer or shorter a line at one unit from the path is up to the mitre.
    fn slope(&self) -> f64 { (0.5 * self.turn).tan() }
}

/// A stretch without corners. `from` is where the outline has been carried to at its start.
struct Run { pieces: Vec<Piece>, from: Transform, before: Option<Corner>, after: Option<Corner> }

/// The outline as it stands at the start `p` of the path.
struct Tool { outline: Outline, p: Vec3, area: f64, center: Vec3, reach: f64 }

impl Tool {
    /// How far the outline reaches from the path along `d`, once carried by `t`.
    fn along(&self, t: &Transform, d: Vec3) -> f64 {
        let f = self.outline.frame();
        self.outline.reach(Vec2::new(d.dot(t.direction(f.x())), d.dot(t.direction(f.y())))) + t.vector(f.origin() - self.p).dot(d)
    }
    fn normal(&self, t: &Transform) -> Vec3 { t.direction(self.outline.frame().z()) }
    /// From the path to the centroid.
    fn middle(&self, t: &Transform) -> Vec3 { t.vector(self.center - self.p) }
    fn face(&self, t: &Transform) -> Res<Face> { self.outline.moved(t)?.face() }
}

/// Runs of edges with a face on one side only, each edge turned to run on from the last.
fn rims(faces: &[Shape]) -> Res<Vec<Vec<Edge>>> {
    let what = "the open ends cannot be closed";
    let p = Parts::of(&compound(faces.iter().cloned())?);
    let mut open: Vec<Edge> = p.edges.iter().filter(|e| e.sides.len() == 1).map(|e| e.edge.clone()).collect();
    let ends = |e: &Edge| top_exp::vertices(e, true);
    let mut out = vec![];
    while let Some(e) = open.pop() {
        let (start, mut end) = ends(&e);
        let mut run = vec![e];
        while !end.as_shape().is_same(start.as_shape()) {
            let i = open.iter().position(|e| { let (a, b) = ends(e); a.as_shape().is_same(end.as_shape()) || b.as_shape().is_same(end.as_shape()) }).because(what)?;
            let e = open.swap_remove(i);
            let e = if ends(&e).0.as_shape().is_same(end.as_shape()) { e } else { e.oriented(if e.as_shape().orientation() == Orientation::Forward { Orientation::Reversed } else { Orientation::Forward }) };
            end = ends(&e).1;
            run.push(e);
        }
        out.push(run);
    }
    Ok(out)
}

/// Points along a run of edges.
fn trail(run: &[Edge]) -> Vec<Vec3> {
    let mut out = vec![];
    for e in run {
        let Some(c) = Curve::of(e) else { continue };
        let mut p: Vec<Vec3> = c.breaks().windows(2).flat_map(|w| { let (a, b) = (w[0], w[1]); (0..16).map(move |i| a + (b - a) * i as f64 / 16.0) }).chain([c.b]).map(|t| c.d0(t)).collect();
        if e.as_shape().orientation() == Orientation::Reversed { p.reverse(); }
        p.pop();
        out.extend(p);
    }
    out
}

fn area(p: &[Vec3], n: Vec3) -> f64 { let o = p[0]; (1..p.len().max(1) - 1).map(|i| (p[i] - o).cross(p[i + 1] - o)).fold(Vec3::ZERO, |a, b| a + b).dot(n) * 0.5 }

/// A flat face with the largest run as its outline and the others as holes.
fn fill(n: Vec3, mut runs: Vec<Vec<Edge>>) -> Res<Shape> {
    let what = "the open ends cannot be closed";
    let mut areas: Vec<f64> = runs.iter().map(|r| area(&trail(r), n)).collect();
    let big = (0..runs.len()).max_by(|a, b| areas[*a].abs().total_cmp(&areas[*b].abs())).because(what)?;
    runs.swap(0, big);
    areas.swap(0, big);
    let mut wires = vec![];
    for (i, (r, a)) in runs.iter().zip(&areas).enumerate() {
        let r: Vec<Edge> = if (*a > 0.0) == (i == 0) { r.clone() } else {
            r.iter().rev().map(|e| e.oriented(if e.as_shape().orientation() == Orientation::Forward { Orientation::Reversed } else { Orientation::Forward })).collect()
        };
        wires.push(profile::close(&r)?);
    }
    let o = trail(&runs[0])[0];
    Ok(profile::face(&Frame::from_z(o, n).because(what)?, &wires)?.into_shape())
}

/// The solid enclosed by faces that share their edges, whichever way each of them faces.
pub fn glue(faces: &[Shape], what: &str) -> Res<Shape> {
    let c = compound(faces.iter().map(|f| f.oriented(Orientation::Forward)))?;
    let p = Parts::of(&c);
    let open = p.edges.iter().filter(|e| e.sides.len() != 2).count();
    if open > 0 { note(what, &format!("{open} open edges between {} faces", faces.len())); return Err(KernelError::failed(what)); }
    let n = p.faces.len();
    let mut next: Vec<Vec<(usize, bool)>> = vec![vec![]; n];
    for e in &p.edges {
        let (x, y) = (&e.sides[0], &e.sides[1]);
        let flip = x.reversed == y.reversed;
        next[x.face].push((y.face, flip));
        next[y.face].push((x.face, flip));
    }
    let mut turned: Vec<Option<bool>> = vec![None; n];
    turned[0] = Some(false);
    let mut todo = vec![0];
    while let Some(k) = todo.pop() {
        for (m, flip) in &next[k] {
            let want = turned[k] == Some(!*flip);
            match turned[*m] {
                None => { turned[*m] = Some(want); todo.push(*m); }
                Some(t) if t != want => { note(what, &"the faces form a one-sided surface"); return Err(KernelError::failed(what)); }
                _ => {}
            }
        }
    }
    if turned.contains(&None) { note(what, &"the faces are not connected"); return Err(KernelError::failed(what)); }
    let build = |all: bool| -> Res<Shape> {
        let shell = Builder.make_shell();
        for (f, t) in p.faces.iter().zip(&turned) { Builder.add(shell.as_shape(), &f.as_shape().oriented(if (*t == Some(true)) != all { Orientation::Reversed } else { Orientation::Forward })).because(what)?; }
        shell.as_shape().set_closed(true);
        let solid = Builder.make_solid();
        Builder.add(solid.as_shape(), shell.as_shape()).because(what)?;
        Ok(solid.into_shape())
    };
    let s = build(false)?;
    let s = if Body::made(s.clone(), 0).mass()?.volume < 0.0 { build(true)? } else { s };
    // Tells later roundings where faces continue each other.
    occt_brepbuilder2::brep_lib::encode_regularity(&s, 1e-6).because(what)?;
    Ok(s)
}

/// Lines and arcs: each piece starts from the very face where the last one ended.
fn exact(start: Face, pieces: &[Piece]) -> Res<Vec<Shape>> {
    let what = "the sweep failed";
    let mut at = start.into_shape();
    let mut out = vec![];
    for p in pieces {
        let (solid, end) = match p {
            Piece::Line { a, b } => { let mut m = MakePrism::new(&at, &ovec(*b - *a), false, true).because(what)?; (m.shape.clone(), m.last_shape().because(what)?) }
            Piece::Arc { c, n, turn, .. } => { let m = MakeRevol::new(&at, &ax1(*c, *n)?, *turn, false).because(what)?; (m.shape().clone(), m.last_shape().because(what)?.clone()) }
            _ => return Err(KernelError::failed(what)),
        };
        out.push(solid);
        at = end;
    }
    Ok(out)
}

fn shared(p: Vec3) -> Vertex { profile::vertex(p) }

/// The path as edges with shared ends.
fn spine(pieces: &[Piece]) -> Res<Wire> {
    let what = "the path cannot be built";
    let mut v = shared(pieces[0].point(false).0);
    let mut edges = vec![];
    for p in pieces {
        if let Piece::Helix { f, r, pitch, turns } = p {
            // A straight line on the unrolled cylinder.
            let s: Arc<Surface> = Arc::new(Surface::Cylinder(CylindricalSurface::new(crate::geom::ax3(f)?, *r).because(what)?));
            let l: Arc<occt_geom::geom2d::Curve2d> = Arc::new(occt_geom::geom2d::Curve2d::Line(Line2d::from_pnt_dir(Pnt2d::new(0.0, 0.0), Dir2d::new(TAU, *pitch).because(what)?)));
            let m = MakeEdge::pcurve_params(&l, &s, 0.0, turns * TAU.hypot(*pitch)).because(what)?;
            let e = m.edge().because(what)?.clone();
            occt_brepbuilder2::brep_lib::build_curve3d(&e, 1e-9, occt_geom::Shape::C1, 14, if *turns > 10.0 { (turns.ceil() * 10.0) as i32 } else { 0 }).because(what)?;
            edges.push(e);
            continue;
        }
        let w = shared(p.point(true).0);
        edges.push(match p {
            Piece::Line { a, b } => profile::edge(profile::line(*a, *b)?, &v, &w, 0.0, a.dist(*b))?,
            Piece::Arc { a, c, n, turn } => profile::edge(profile::circle(*c, *n, *a - *c, a.dist(*c))?, &v, &w, 0.0, *turn)?,
            Piece::Spline(c) => { let (a, b) = (c.first_parameter(), c.last_parameter()); profile::hedge(c, &v, &w, a, b)? }
            Piece::Helix { .. } => unreachable!(),
        });
        v = w;
    }
    let w = profile::close(&edges)?;
    w.as_shape().set_closed(false);
    Ok(w)
}

/// Curves without a simple swept surface: the port approximates one.
fn free(t: &Tool, from: &Transform, pieces: &[Piece]) -> Res<Shape> {
    let what = "the sweep failed";
    let path = spine(pieces)?;
    let mut sides = vec![];
    for w in t.outline.moved(from)?.wires()? {
        let mut m = MakePipeShell::new(&path);
        m.set_tolerance(1e-6, 1e-6, 1e-4);
        if pieces.iter().any(|p| matches!(p, Piece::Helix { .. })) { m.set_mode_frenet(true).because(what)?; }
        m.add(w.as_shape(), false, false).because(what)?;
        m.build().because(what)?;
        if !m.is_done() { note(what, &m.get_status()); return Err(KernelError::failed(what)); }
        note("sweep error", &m.error_on_surface());
        sides.extend(all(m.shape(), ShapeEnum::Face));
    }
    let (a, b) = (pieces[0].point(false), pieces[pieces.len() - 1].point(true));
    capped(sides, a, b, what)
}

/// Closes both ends of a tube, or of several inside each other.
fn capped(mut sides: Vec<Shape>, a: (Vec3, Vec3), b: (Vec3, Vec3), what: &str) -> Res<Shape> {
    let (mut first, mut last) = (vec![], vec![]);
    for r in rims(&sides)? {
        let p = trail(&r);
        let off = |(o, n): (Vec3, Vec3)| p.iter().map(|p| (*p - o).dot(n).abs()).fold(0.0, f64::max);
        if off(a) < off(b) { first.push(r) } else { last.push(r) }
    }
    if first.is_empty() || first.len() != last.len() { note(what, &(first.len(), last.len())); return Err(KernelError::failed(what)); }
    sides.push(fill(a.1, first)?);
    sides.push(fill(b.1, last)?);
    glue(&sides, what)
}

/// The path of a spline as closely spaced places with a frame that does not twist about it.
struct Walk { bends: Vec<(Vec3, Vec3, Transform)>, end: Transform, volume: f64 }

fn walk(t: &Tool, c: &HCurve, from: Transform) -> Res<Walk> {
    let what = "the path cannot be followed";
    let e = Curve::whole(c);
    let k = e.breaks();
    let step = 48;
    let (mut now, mut bends, mut volume) = (from, vec![], 0.0);
    let look = |s: f64| { let (p, d) = e.d1(s); (p, d) };
    let bend = |s: f64| -> Res<Vec3> {
        let r = c.d2(s).because(what)?;
        let (d, dd) = (of_vec(&r.d1), of_vec(&r.d2));
        Ok((dd * d.norm2() - d * d.dot(dd)) / (d.norm2() * d.norm2()))
    };
    for w in k.windows(2) {
        for i in 0..step {
            let (a, b) = (w[0] + (w[1] - w[0]) * i as f64 / step as f64, w[0] + (w[1] - w[0]) * (i + 1) as f64 / step as f64);
            let (p, d) = look(a);
            bends.push((p, bend(a)?, now));
            // Volume of the slice by Gauss points; the frame hardly turns within it.
            for (x, g) in gauss(4) {
                let s = 0.5 * (a + b) + 0.5 * (b - a) * x;
                let (q, dq) = look(s);
                let here = now.then(&carry(p, d, q, dq)?);
                volume += 0.5 * (b - a) * g * dq.norm() * t.area * (1.0 - bend(s)?.dot(t.middle(&here)));
            }
            let (q, dq) = look(b);
            now = now.then(&carry(p, d, q, dq)?);
        }
    }
    Ok(Walk { bends, end: now, volume })
}

/// The move from one place on a curve to a near one without twist: two reflections.
fn carry(p: Vec3, d: Vec3, q: Vec3, e: Vec3) -> Res<Transform> {
    let what = "the path stands still";
    let Some(m) = Transform::mirror(p.lerp(q, 0.5), q - p) else { return Ok(Transform::IDENTITY) };
    let (t, u) = (m.direction(d.normalized().because(what)?), e.normalized().because(what)?);
    // The first reflection turned the direction back; the second one sets it right.
    match Transform::mirror(q, u - t) { Some(n) if (u - t).norm() > 1e-14 => Ok(m.then(&n)), _ => Err(KernelError::failed(what)) }
}

pub fn sweep(cx: &Ctx, p: &Profile, path: &Path) -> Res<Body> {
    let what = "the sweep failed";
    let outline = Outline::new(p)?;
    let list = pieces(path)?;
    let (start, d) = list[0].point(false);
    let mut f = *outline.frame();
    let square = f.z().dot(d).abs();
    // A spline leaves its first point in a direction that only the kernel knows.
    if square < if list[0].is_free() { 0.5 } else { 1.0 - 1e-9 } { return Err(KernelError::failed("the shape is not square to the start of the path").hint("draw it flat and unmoved; sweep turns it to face the path")); }
    if (f.origin() - start).dot(f.z()).abs() > 1e-6 { return Err(KernelError::failed(format!("the shape is not at the start of the path at {}", say(start))).hint("draw it flat and unmoved; sweep puts it there")); }
    let d = if f.z().dot(d) < 0.0 { -d } else { d };
    if let Some(axis) = f.z().cross(d).normalized() && f.z().angle(d) > 1e-12 {
        let t = about(start, axis, f.z().angle(d))?;
        f = Frame::new(t.point(f.origin()), d, t.direction(f.x())).because(what)?;
    }
    let outline = outline.put(f);
    let sheet = Body::made(outline.face()?.into_shape(), cx.feature).mass()?;
    let tool = Tool { reach: outline.reach_from(start), outline, p: start, area: sheet.area, center: sheet.center };

    if let [Piece::Helix { f, r, pitch, turns }] = &list[..] { return helix(cx, &tool, &list, f, *r, *pitch, *turns); }

    let end = list[list.len() - 1].point(true);
    let closed = list.len() > 1 && end.0.dist(start) < 1e-6;
    let joint = |a: &Piece, b: &Piece| -> Res<Option<Corner>> {
        let ((p, from), (_, to)) = (a.point(true), b.point(false));
        let turn = from.angle(to);
        if turn > SHARPEST { return Err(KernelError::failed(format!("the path turns back on itself at {}", say(p))).hint("move the point, or give path() an r= for round corners")); }
        Ok((turn > SMOOTH).then_some(Corner { p, from, to, turn }))
    };
    let first = if closed { joint(&list[list.len() - 1], &list[0])? } else { None };

    // Carry the outline along, with everything that can go wrong on the way.
    let mut runs = vec![Run { pieces: vec![], from: Transform::IDENTITY, before: first, after: None }];
    let (mut now, mut volume, mut sure) = (Transform::IDENTITY, 0.0, true);
    for (i, p) in list.iter().enumerate() {
        let tight = |at: Vec3, r: f64, need: f64| KernelError::failed(format!("the path bends at {} with radius {}, tighter than the shape allows", say(at), short(r))).hint(format!("make that radius larger than {}, or the shape smaller", short(need)));
        let before = if i == 0 { first } else { runs.last().and_then(|r| if r.pieces.is_empty() { r.before } else { None }) };
        let after = if i + 1 < list.len() { joint(p, &list[i + 1])? } else { first };
        let begin = now;
        match p {
            Piece::Line { a, b } => {
                now = now.then(&Transform::translation(*b - *a));
                let g = before.map_or(Vec3::ZERO, |c| c.inside(true) * c.slope()) + after.map_or(Vec3::ZERO, |c| c.inside(false) * c.slope());
                if tool.along(&begin, g) > p.len() - 1e-6 { return Err(KernelError::failed(format!("the piece of the path from {} to {} is too short for its corners", say(*a), say(*b))).hint(format!("make it longer than {}, or the shape smaller", short(tool.along(&begin, g))))); }
                volume += tool.area * tool.normal(&begin).dot(p.point(false).1).abs() * (p.len() - tool.middle(&begin).dot(g));
            }
            Piece::Arc { a, c, n, turn } => {
                now = now.then(&about(*c, *n, *turn)?);
                let (r, inward) = (a.dist(*c), (*c - *a) / a.dist(*c));
                let need = tool.along(&begin, inward);
                if need > r - 1e-6 { return Err(tight(*a, r, need)); }
                volume += tool.area * turn * (r - tool.middle(&begin).dot(inward));
                sure &= before.is_none() && after.is_none();
            }
            Piece::Spline(c) => {
                let w = walk(&tool, c, begin)?;
                for (at, k, t) in &w.bends { let need = tool.along(t, *k); if need > 1.0 - 1e-6 { return Err(tight(*at, 1.0 / k.norm(), need / k.norm())); } }
                now = w.end;
                volume += w.volume;
                sure &= before.is_none() && after.is_none();
            }
            Piece::Helix { .. } => return Err(KernelError::unsupported("a helix cannot be joined to other pieces of a path").hint("sweep each part and join the bodies")),
        }
        let run = runs.last_mut().unwrap();
        run.pieces.push(p.clone());
        if i + 1 == list.len() { run.after = after; break; }
        if let Some(c) = after {
            run.after = Some(c);
            now = now.then(&about(c.p, c.from.cross(c.to), c.turn)?);
            runs.push(Run { pieces: vec![], from: now, before: Some(c), after: None });
        }
    }
    if closed {
        if let Some(c) = first { now = now.then(&about(c.p, c.from.cross(c.to), c.turn)?); }
        // Out of plane, a closed path brings the outline back turned about the path.
        let f = tool.outline.frame();
        let off = (now.point(f.origin()) - f.origin()).norm() + (now.direction(f.x()) - f.x()).norm() * tool.reach;
        if off > 1e-5 { return Err(KernelError::unsupported("the shape comes back turned to the start of this closed path").hint("keep a closed path in one plane")); }
        // Without a corner the ring is made of two halves.
        if runs.len() == 1 && first.is_none() {
            let r = runs.pop().unwrap();
            let k = r.pieces.len() / 2;
            let mut t = Transform::IDENTITY;
            for p in &r.pieces[..k] { t = t.then(&match p { Piece::Line { a, b } => Transform::translation(*b - *a), Piece::Arc { c, n, turn, .. } => about(*c, *n, *turn)?, Piece::Spline(c) => { let w = walk(&tool, c, t)?; t = w.end; continue }, _ => Transform::IDENTITY }); }
            let (a, b) = r.pieces.split_at(k);
            runs = vec![Run { pieces: a.to_vec(), from: Transform::IDENTITY, before: None, after: None }, Run { pieces: b.to_vec(), from: t, before: None, after: None }];
        }
    }

    let mut parts: Vec<Body> = vec![];
    for r in &runs { parts.extend(run(cx, &tool, r)?); }
    let single = parts.len() == 1;
    let b = if single { parts.remove(0) } else {
        let mut v = boolean(cx, BoolOp::Union, &parts.iter().collect::<Vec<_>>(), &[]).map_err(|_| KernelError::failed("the pieces of the sweep cannot be joined").hint("round the corners of the path with r="))?;
        if v.len() != 1 { note(what, &format!("{} separate pieces", v.len())); return Err(KernelError::failed("the pieces of the sweep cannot be joined").hint("round the corners of the path with r=")); }
        v.remove(0)
    };
    let v = b.mass()?.volume;
    let slack = if list.iter().any(|p| p.is_free()) { 1e-4 } else { 1e-6 };
    note("sweep volume", &(v, volume, sure));
    if b.parts.open_edges() > 0 || v > volume * (1.0 + slack) && sure || v <= 0.0 { return Err(KernelError::failed(what)); }
    // Where the path crosses itself the union is smaller than the sum.
    if v < volume * (1.0 - slack) && sure && (single || !crowded(&parts)?) { return Err(KernelError::failed(what)); }
    Ok(merge(b))
}

/// Whether bodies that do not follow each other come close.
fn crowded(v: &[Body]) -> Res<bool> {
    for i in 0..v.len() { for j in i + 2..v.len() { if v[i].bounds()?.intersects(&v[j].bounds()?) { return Ok(true); } } }
    Ok(false)
}

/// The bodies of one run, cut to the mitres at its ends.
fn run(cx: &Ctx, t: &Tool, r: &Run) -> Res<Vec<Body>> {
    let what = "the sweep failed";
    let over = |c: &Option<Corner>| c.map_or(0.0, |c| t.reach * (c.slope() * 1.05 + 0.1));
    let (lead, tail) = (over(&r.before), over(&r.after));
    let mut list = r.pieces.clone();
    let mut from = r.from;
    if lead > 0.0 {
        let (p, d) = list[0].point(false);
        if let Piece::Line { a, .. } = &mut list[0] { *a = *a - d * lead; } else { list.insert(0, Piece::Line { a: p - d * lead, b: p }); }
        from = from.then(&Transform::translation(d * -lead));
    }
    if tail > 0.0 {
        let (p, d) = list[list.len() - 1].point(true);
        if let Some(Piece::Line { b, .. }) = list.last_mut() { *b = *b + d * tail; } else { list.push(Piece::Line { a: p, b: p + d * tail }); }
    }
    let mut parts = if list.iter().any(|p| p.is_free()) { vec![Body::made(guard(what, || free(t, &from, &list))?, cx.feature)] } else {
        guard(what, || {
            let start = t.face(&from)?;
            let solids = exact(start, &list)?;
            let v: Vec<Body> = solids.iter().map(|s| Body::made(s.clone(), cx.feature)).collect();
            if v.len() == 1 { return Ok(v); }
            // Pieces that may run into each other need a real union.
            if crowded(&v)? { return Ok(v); }
            let mut count = occt_topo::IndexedMapOfShape::new();
            let mut twice = vec![];
            for s in &solids { for f in all(s, ShapeEnum::Face) { if count.contains(&f) { twice.push(f); } else { count.add(&f); } } }
            let faces: Vec<Shape> = solids.iter().flat_map(|s| all(s, ShapeEnum::Face)).filter(|f| !twice.iter().any(|t| t.is_same(f))).collect();
            Ok(vec![Body::made(glue(&faces, what)?, cx.feature)])
        })?
    };
    for (c, sign) in [(&r.before, -1.0), (&r.after, 1.0)] {
        let Some(c) = c else { continue };
        // A block beyond the mitre takes away what is too long.
        let n = c.normal() * sign;
        let size = 4.0 * (t.reach + lead.max(tail)) / (0.5 * c.turn).cos();
        let f = Frame::from_z(c.p, n).because(what)?;
        let block = crate::make::cuboid(cx, &f.with_origin(f.to_world(Vec3::new(-size, -size, 0.0))), Vec3::new(2.0 * size, 2.0 * size, size))?;
        let k = if sign < 0.0 { 0 } else { parts.len() - 1 };
        let mut v = boolean(cx, BoolOp::Difference, &[&parts[k]], &[&block])?;
        if v.len() != 1 { note(what, &format!("a mitre left {} pieces", v.len())); return Err(KernelError::failed(format!("the path is too short next to its corner at {}", say(c.p))).hint("use longer pieces or a smaller shape")); }
        parts[k] = v.remove(0);
    }
    Ok(parts)
}

fn helix(cx: &Ctx, t: &Tool, list: &[Piece], f: &Frame, r: f64, pitch: f64, turns: f64) -> Res<Body> {
    let what = "the helical sweep failed";
    let z = f.z();
    // The outline as it appears in the half plane through the axis.
    let flat: Vec<Vec<Vec2>> = t.outline.trails().iter().map(|l| l.iter().map(|p| {
        let q = f.to_local(*p);
        Vec2::new(q.x.hypot(q.y), q.z - pitch * q.y.atan2(q.x) / TAU)
    }).collect()).collect();
    let o = &flat[0];
    let inner = t.outline.trails()[0].iter().map(|p| { let q = f.to_local(*p); r - q.x }).fold(0.0, f64::max);
    if inner > r - 1e-6 {
        let away = (f.to_local(t.center) - Vec3::new(r, 0.0, 0.0)).norm() > 0.5 * r;
        return Err(KernelError::failed("the shape reaches the axis of the helix").hint(if away { "draw it around the origin, without .at and .rotate; it is then put where the helix starts".into() } else { format!("use a helix radius larger than {}", short(inner)) }));
    }
    if turns > 1.0 - 1e-9 {
        // Two neighbouring turns are the same outline, one pitch apart.
        let high = apart(o);
        if pitch.abs() < high + 1e-6 { return Err(KernelError::failed(format!("neighbouring turns run into each other: the shape is {} high and the pitch is {}", short(high), short(pitch.abs()))).hint(format!("use a pitch larger than {}", short(high)))); }
    }
    let s = guard(what, || free(t, &Transform::IDENTITY, list))?;
    let b = Body::made(s, cx.feature);
    let n = t.outline.frame().z();
    let volume = turns * t.area * (TAU * z.cross(t.center - f.origin()).dot(n) + pitch * z.dot(n)).abs();
    let v = b.mass()?.volume;
    note(what, &(v, volume));
    if b.parts.open_edges() > 0 || (v - volume).abs() > 1e-4 * volume { return Err(KernelError::failed(what)); }
    Ok(b)
}

/// The largest height of a flat outline along y: copies further apart than this do not touch.
fn apart(o: &[Vec2]) -> f64 {
    let n = o.len();
    let mut most: f64 = 0.0;
    // The height is largest above a corner.
    for p in o {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for i in 0..n {
            let (a, b) = (o[i], o[(i + 1) % n]);
            if (a.x - p.x) * (b.x - p.x) > 0.0 { continue; }
            for y in if a.x == b.x { [a.y, b.y] } else { [a.y + (b.y - a.y) * (p.x - a.x) / (b.x - a.x); 2] } { lo = lo.min(y); hi = hi.max(y); }
        }
        if hi > lo { most = most.max(hi - lo); }
    }
    most
}

pub fn loft(cx: &Ctx, p: &[Profile], ruled: bool) -> Res<Body> {
    let what = "the loft failed";
    let o: Vec<Outline> = p.iter().map(Outline::new).collect::<Res<_>>()?;
    let holes = o[0].holes();
    if let Some(i) = o.iter().position(|x| x.holes() != holes) { return Err(KernelError::failed(format!("shape 1 has {holes} hole{} and shape {} has {}", if holes == 1 { "" } else { "s" }, i + 1, o[i].holes())).hint("give every shape the same number of holes, or cut the holes afterwards")); }
    let mid: Vec<Vec3> = o.iter().map(|o| Ok(Body::made(o.face()?.into_shape(), cx.feature).mass()?.center)).collect::<Res<_>>()?;
    for i in 1..o.len() {
        let (a, b) = (o[i - 1].frame(), o[i].frame());
        if a.z().cross(b.z()).norm() < 1e-9 && (b.origin() - a.origin()).dot(a.z()).abs() < 1e-6 { return Err(KernelError::failed(format!("shapes {} and {} lie in the same plane", i, i + 1)).hint("move one of them, for example .at(0,0,20)")); }
    }
    // Every outline runs the same way as seen along the loft.
    let mut turned = vec![];
    for i in 0..o.len() {
        let way = mid[(i + 1).min(o.len() - 1)] - mid[i.saturating_sub(1)];
        let k = o[i].frame().z().dot(way) / way.norm();
        if k.abs() < 1e-3 || !k.is_finite() { return Err(KernelError::failed(format!("shape {} is seen edge-on from its neighbours", i + 1)).hint("turn it to face them, with .rotate()")); }
        turned.push(k < 0.0);
    }
    let straight = ruled || o.len() == 2;
    let s = guard(what, || {
        let mut sides = vec![];
        for l in 0..=holes {
            let mut m = ThruSections::new(false, straight, 1e-6);
            let same = aligned(&o, l, &turned)?;
            m.check_compatibility(same.is_none());
            let wires = match same { Some(w) => w, None => o.iter().zip(&turned).map(|(o, t)| { let w = o.wire(l)?; Ok(if *t { w.oriented(Orientation::Reversed) } else { w }) }).collect::<Res<_>>()? };
            for w in &wires { m.add_wire(w); }
            m.build().because(what)?;
            if !m.is_done() { note(what, &m.get_status()); return Err(KernelError::failed(what)); }
            sides.extend(all(m.shape(), ShapeEnum::Face));
        }
        let end = |i: usize| (o[i].frame().origin(), o[i].frame().z());
        let s = capped(sides, end(0), end(o.len() - 1), what)?;
        // The port leaves the curves of a smooth skin on scales of their own.
        if !straight { occt_brepbuilder2::brep_lib::same_parameter_shape(&s, 1e-6, false).because(what)?; }
        Ok(s)
    }).map_err(|e| e.hint("use shapes with the same number of corners, or ruled=True"))?;
    let b = Body::made(s, cx.feature);
    let v = b.mass()?.volume;
    note("loft volume", &v);
    if b.parts.open_edges() > 0 || v <= 0.0 { return Err(KernelError::failed(what)); }
    Ok(merge(b))
}

/// Outlines with equally many straight sides are matched corner by corner, with the least twist.
fn aligned(o: &[Outline], l: usize, turned: &[bool]) -> Res<Option<Vec<Wire>>> {
    let Some(mut c) = o.iter().map(|o| o.corners(l)).collect::<Option<Vec<_>>>() else { return Ok(None) };
    if c.iter().any(|x| x.len() != c[0].len()) { return Ok(None); }
    for (c, t) in c.iter_mut().zip(turned) { if *t { c.reverse(); } }
    let n = c[0].len();
    for i in 1..c.len() {
        let (a, b) = (c[i - 1].clone(), &c[i]);
        let cost = |k: usize| (0..n).map(|j| a[j].dist(b[(j + k) % n]).powi(2)).sum::<f64>();
        let least = (0..n).map(cost).fold(f64::INFINITY, f64::min);
        // Of equally good ways take the first, whatever the last digits say.
        let k = (0..n).find(|k| cost(*k) <= least * (1.0 + 1e-9) + 1e-12).unwrap_or(0);
        c[i].rotate_left(k);
    }
    c.iter().map(|c| {
        let v: Vec<Vertex> = c.iter().map(|p| profile::vertex(*p)).collect();
        let e: Vec<Edge> = (0..n).map(|i| { let j = (i + 1) % n; profile::edge(profile::line(c[i], c[j])?, &v[i], &v[j], 0.0, c[i].dist(c[j])) }).collect::<Res<_>>()?;
        profile::close(&e)
    }).collect::<Res<Vec<_>>>().map(Some)
}
