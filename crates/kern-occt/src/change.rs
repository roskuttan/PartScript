//! Changes to one body: moving, rounding, hollowing, growing and tilting.
use crate::body::{Body, all};
use crate::boolean::{History, trace};
use crate::fail::{Explain, Res, guard, note};
use crate::geom::ovec;
use crate::grow;
use crate::measure::onwards;
use crate::merge::merge;
use crate::tilt;
use kern_math::{Frame, Transform, Vec3};
use kern_script::kernel::{Bend, Chamfer, Ctx, EdgeInfo, EdgeKind, ErrorKind, FaceKind, KernelError};
use occt_fillet::{MakeChamfer, MakeFillet};
use occt_gp::Trsf;
use occt_offset::{JoinType, MakeOffsetShape, MakeThickSolid, OffsetMode};
use occt_topo::{Builder, Face, Shape, ShapeEnum};
use std::cell::Cell;
use std::collections::HashMap;
use std::f64::consts::SQRT_2;
use std::time::{Duration, Instant};

fn trsf(t: &Transform) -> Res<Trsf> {
    let (x, y, z, o) = (t.vector(Vec3::X), t.vector(Vec3::Y), t.vector(Vec3::Z), t.point(Vec3::ZERO));
    // A plain move stays exact.
    if (x, y, z) == (Vec3::X, Vec3::Y, Vec3::Z) { return Ok(Trsf::translation(&ovec(o))); }
    let mut r = Trsf::new();
    r.set_values(x.x, y.x, z.x, o.x, x.y, y.y, z.y, o.y, x.z, y.z, z.z, o.z).because("the move is not possible")?;
    Ok(r)
}

pub fn transform(b: &Body, t: &Transform, relabel: &[(u32, u32)]) -> Res<Body> {
    let what = "the body cannot be moved";
    let new = |t: &Vec<u32>| -> Res<Vec<u32>> {
        let mut v: Vec<u32> = vec![];
        for f in t {
            let i = relabel.binary_search_by_key(f, |r| r.0).ok().because("internal error: a feature has no new name")?;
            if !v.contains(&relabel[i].1) { v.push(relabel[i].1); }
        }
        Ok(v)
    };
    let (f, e) = (b.face_tags.iter().map(new).collect::<Res<Vec<_>>>()?, b.edge_tags.iter().map(new).collect::<Res<Vec<_>>>()?);
    let s = occt_brepbuilder2::modifier::Transform::new(&b.shape, &trsf(t)?, true).because(what)?.shape().because(what)?.clone();
    // The copy has its parts in the same order.
    let parts = crate::body::Parts::of(&s);
    if parts.faces.len() != f.len() || parts.edges.len() != e.len() { return Err(KernelError::failed(what)); }
    Ok(Body::new(s, parts, f, e))
}

macro_rules! history {
    ($($t:ty),*) => { $(impl History for $t {
        fn modified(&mut self, s: &Shape) -> Vec<Shape> { <$t>::modified(self, s).to_vec() }
        fn deleted(&mut self, s: &Shape) -> bool { self.is_deleted(s) }
    })* };
}
history!(MakeFillet, MakeChamfer);

/// For operations that do not say what became of the faces: everything is recognised by its place.
struct Unknown;
impl History for Unknown {
    fn modified(&mut self, _: &Shape) -> Vec<Shape> { vec![] }
    fn deleted(&mut self, _: &Shape) -> bool { false }
}

/// The one solid of a result.
fn one(s: &Shape, what: &str) -> Res<Shape> {
    let v = all(s, ShapeEnum::Solid);
    match &v[..] { [one] => Ok(one.clone()), _ => { note(what, &format!("{} solids", v.len())); Err(KernelError::failed(what)) } }
}

/// How the volume has to change.
#[derive(Clone, Copy, PartialEq)]
enum Grows { Yes, No, Unsure }

/// Closed, not inside out, inside the old box unless it may grow, and changed the right way.
fn sound(old: &Body, new: Body, grows: Grows, margin: f64) -> Result<Body, String> {
    let text = |e: KernelError| e.message;
    let (a, b) = (old.mass().map_err(text)?.volume, new.mass().map_err(text)?.volume);
    if new.parts.open_edges() > 0 { return Err(format!("{} open edges", new.parts.open_edges())); }
    if !(b > 0.0) { return Err(format!("volume {b}")); }
    let e = 1e-9 * a;
    if grows == Grows::Yes && b < a + e || grows == Grows::No && b > a - e { return Err(format!("volume {a} became {b}")); }
    let (x, y) = (old.bounds().map_err(text)?.inflate(margin), new.bounds().map_err(text)?);
    if !(x.contains(y.min) && x.contains(y.max)) { return Err(format!("box {x:?} became {y:?}")); }
    let (a, crossed) = crate::ask::analyzed(&new).map_err(text)?;
    if crossed || !a.is_valid_shape().map_err(|e| format!("{e:?}"))? { return Err(format!("the port's own check: {:?}", crate::ask::check(&new))); }
    Ok(merge(new))
}

fn place(e: &EdgeInfo) -> String {
    let r = |x: f64| crate::fail::short(x);
    let at = format!("[{},{},{}]", r(e.mid.x), r(e.mid.y), r(e.mid.z));
    match e.kind { EdgeKind::Line { .. } => format!("the line of length {} at {at}", r(e.len)), EdgeKind::Circle { r: q, .. } => format!("the circle of radius {} at {at}", r(q)), EdgeKind::Other => format!("the curve at {at}") }
}

/// Edges that have a corner to work on, and how the volume will change.
fn corners(b: &Body, edges: impl Iterator<Item = usize>, verb: &str) -> Res<(Vec<usize>, Grows)> {
    let info = b.edges()?;
    let v: Vec<usize> = edges.filter(|i| info.get(*i).is_some_and(|e| e.bend != Bend::Smooth)).collect();
    if v.is_empty() { return Err(KernelError::failed(format!("there is no corner to {verb}: the faces already meet smoothly")).hint("select edges with convex or concave")); }
    let (x, y) = (v.iter().any(|i| info[*i].bend == Bend::Convex), v.iter().any(|i| info[*i].bend == Bend::Concave));
    Ok((v, match (x, y) { (true, false) => Grows::No, (false, true) => Grows::Yes, _ => Grows::Unsure }))
}

/// The radius of the round beside each edge, if all of them have one and no corner.
fn along_rounds(b: &Body, edges: &[(usize, f64)]) -> Res<Option<Vec<f64>>> {
    let (info, faces) = (b.edges()?, b.faces()?);
    let radius = |f: &usize| match faces.get(*f)?.kind { FaceKind::Cylinder { r, .. } | FaceKind::Sphere { r } => Some(r), FaceKind::Torus { minor, .. } => Some(minor), _ => None };
    Ok(edges.iter().map(|(i, r)| {
        let e = info.get(*i).filter(|e| e.bend == Bend::Smooth)?;
        e.faces.iter().filter_map(radius).min_by(|a, b| (a - r).abs().total_cmp(&(b - r).abs()))
    }).collect())
}

/// Whether the edges are the two sides of chamfers of this size on right-angled corners. Nothing
/// more could be cut there.
fn along_chamfers(b: &Body, edges: &[(usize, Chamfer)]) -> Res<bool> {
    let info = b.edges()?;
    let mut at: HashMap<usize, Vec<&EdgeInfo>> = HashMap::new();
    for e in edges.iter().filter_map(|(i, _)| info.get(*i)) { for f in e.faces { at.entry(f).or_default().push(e); } }
    let line = |e: &EdgeInfo| matches!(e.kind, EdgeKind::Line { .. });
    Ok(edges.iter().all(|(i, c)| c.d1 == c.d2 && info.get(*i).is_some_and(|e| {
        line(e) && e.faces.iter().filter_map(|f| at.get(f)).flatten().any(|o| line(o) && ((e.mid - o.mid).norm() - c.d1 * SQRT_2).abs() < 1e-6)
    })))
}

/// The edges with what to do at each, and those that go on smoothly from them. `on` carries what
/// is done from one edge over to the next, given which face goes on as which.
fn followed<T: Copy>(b: &Body, v: &[usize], of: impl Fn(usize) -> Option<T>, on: impl Fn(T, [(usize, usize); 2]) -> T) -> Res<Vec<(usize, T)>> {
    let mut all: Vec<(usize, T)> = v.iter().filter_map(|i| Some((*i, of(*i)?))).collect();
    for (next, last, faces) in onwards(b, v)? {
        let Some(t) = all.iter().find(|e| e.0 == last).map(|e| e.1) else { continue };
        all.push((next, on(t, faces)));
    }
    Ok(all)
}

/// How long to look for what would have worked, after something did not.
const SEARCH: Duration = Duration::from_secs(2);

/// Time for attempts that only make a message better. None starts that would probably end too late.
struct Spare { end: Instant, each: Cell<Duration> }

impl Spare {
    /// Runs `f`. The time it takes tells how long further attempts will take.
    fn after<T>(f: impl FnOnce() -> T) -> (T, Self) {
        let start = Instant::now();
        let r = f();
        (r, Self { end: Instant::now() + SEARCH, each: Cell::new(start.elapsed()) })
    }

    /// `None` if there is no time left for it.
    fn attempt(&self, cx: &Ctx, f: impl FnOnce() -> bool) -> Res<Option<bool>> {
        if cx.cancel.is_cancelled() { return Err(KernelError::cancelled()); }
        let start = Instant::now();
        if start + self.each.get() > self.end { return Ok(None); }
        let ok = f();
        self.each.set(start.elapsed());
        Ok(Some(ok))
    }

    /// The largest scale in `0..1` at which `f` works, within a few percent; 0 if there is none.
    /// `None` if time ran out before one was found.
    fn largest(&self, cx: &Ctx, f: impl Fn(f64) -> bool) -> Res<Option<f64>> {
        let (mut lo, mut hi) = (0.0, 1.0);
        for k in 0..7 {
            // Look near the wanted size first, then halve.
            let m = if k == 0 { 0.9 } else { 0.5 * (lo + hi) };
            match self.attempt(cx, || f(m))? { Some(true) => lo = m, Some(false) => hi = m, None => return Ok((lo > 0.0).then_some(lo)) }
        }
        Ok(Some(lo))
    }
}

/// How to speak about rounding and about chamfering.
struct Words { size: &'static str, most: &'static str, verb: &'static str, done: &'static str, apart: &'static str, early: &'static str }
const ROUND: Words = Words { size: "a radius", most: "use r of at most", verb: "round", done: "rounded", apart: "round them in several steps, the largest radius first", early: "leave them out, or round before the cut or join that made them" };
const CHAMFER: Words = Words { size: "a chamfer", most: "use at most", verb: "chamfer", done: "cut", apart: "chamfer them in several steps", early: "leave them out, or chamfer before the cut or join that made them" };

/// Why the size `top` does not fit the edges `v`. `scaled` tries them at a part of it, and `alone`
/// one of them with a small size.
fn no_fit(cx: &Ctx, b: &Body, v: &[usize], top: f64, spare: &Spare, w: &Words, scaled: impl Fn(f64) -> bool, alone: impl Fn(usize) -> bool) -> Res<KernelError> {
    let (these, size) = (if v.len() == 1 { "this edge".into() } else { format!("these {} edges", v.len()) }, crate::fail::short(top));
    let found = spare.largest(cx, scaled)?;
    let most = found.map_or(0.0, |k| below(k * top));
    if most > 0.0 { return Ok(KernelError::failed(format!("{} of {size} does not fit {these}", w.size)).hint(format!("{} {}", w.most, crate::fail::short(most)))); }
    // Not even a small one: name the edges that are to blame. One takes less time than all.
    let (info, faces) = (b.edges()?, b.faces()?);
    let (mut bad, mut all) = (vec![], found.is_some());
    spare.each.set(Duration::ZERO);
    for i in v {
        match spare.attempt(cx, || alone(*i))? { Some(true) => {} Some(false) => bad.push(place(&info[*i])), None => { all = false; break; } }
        if bad.len() == 3 { break; }
    }
    let free = v.iter().any(|i| info[*i].faces.iter().any(|f| faces.get(*f).is_some_and(|f| f.kind == FaceKind::Other)));
    let hint = |other: &'static str| if free { "there are free-form faces beside them. If these come from rounded upright edges, round the corners of the 2D shape before .extrude instead: that is exact" } else { other };
    Ok(match (&bad[..], all) {
        ([], true) => KernelError::failed(format!("these edges cannot be {} together", w.done)).hint(w.apart),
        ([], false) => KernelError::failed(format!("{these} cannot be {} with {} of {size}", w.done, w.size)).hint(hint("use a smaller size, or fewer edges at a time")),
        _ => KernelError::failed(format!("cannot {} {}", w.verb, bad.join(", "))).hint(hint(w.early)),
    })
}

/// Two digits, rounded down.
fn below(x: f64) -> f64 { if x <= 0.0 { return 0.0; } let p = 10f64.powf(x.log10().floor() - 1.0); let y = ((x / p).floor() * p * 1e9).round() / 1e9; y.min(x) }

fn try_fillet(cx: &Ctx, b: &Body, edges: &[usize], r: impl Fn(usize) -> f64, grows: Grows) -> Result<Body, String> {
    guard("fillet", || {
        let mut m = MakeFillet::new(b.shape.clone());
        // One call per run of smoothly joined edges.
        for i in edges { let e = b.edge(*i)?; if m.contour(e) == 0 { m.add_radius(r(*i), e); } }
        m.build();
        if !m.is_done() { note("fillet", &m.last_error()); return Err(KernelError::failed("not done")); }
        let s = one(m.shape().because("no shape")?, "fillet")?;
        sound(b, trace(s, &[b], &mut m, cx.feature), grows, 1e-6).map_err(KernelError::failed)
    }).map_err(|e| { note("fillet", &e.message); e.message })
}

pub fn fillet(cx: &Ctx, b: &Body, edges: &[(usize, f64)]) -> Res<Body> {
    if let Some(found) = along_rounds(b, edges)? {
        // An earlier step has gone on around them, as around a block whose upright edges are round.
        if found.iter().zip(edges).all(|(a, (_, r))| (a - r).abs() < 1e-9 * (1.0 + r)) {
            cx.remark("these edges are rounded already, because rounds go on along smooth edges", "leave this step out");
            return Ok(b.clone());
        }
        let r = found.iter().fold(0.0, |a: f64, b| a.max(*b));
        return Err(KernelError::failed(format!("there is no corner left: a round of radius {} already runs along these edges", crate::fail::short(r))).hint("leave this step out, or select edges with convex or concave"));
    }
    let (v, grows) = corners(b, edges.iter().map(|e| e.0), "round")?;
    let edges = followed(b, &v, |i| edges.iter().find(|e| e.0 == i).map(|e| e.1), |r, _| r)?;
    let r = |i: usize| edges.iter().find(|e| e.0 == i).map_or(0.0, |e| e.1);
    let run: Vec<usize> = edges.iter().map(|e| e.0).collect();
    let (first, mut spare) = Spare::after(|| try_fillet(cx, b, &run, r, grows));
    if let Ok(b) = first { return Ok(b); }
    if run.len() > v.len() {
        // Where the edges that go on from them cannot be rounded, the chosen ones alone.
        let (second, s) = Spare::after(|| try_fillet(cx, b, &v, r, grows));
        if let Ok(b) = second { return Ok(b); }
        spare = s;
    }
    let top = v.iter().map(|i| r(*i)).fold(0.0, f64::max);
    Err(no_fit(cx, b, &v, top, &spare, &ROUND, |k| try_fillet(cx, b, &v, |i| r(i) * k, grows).is_ok(), |i| try_fillet(cx, b, &[i], |i| 0.1 * r(i), Grows::Unsure).is_ok())?)
}

fn try_chamfer(cx: &Ctx, b: &Body, edges: &[(usize, Chamfer)], k: f64, grows: Grows) -> Result<Body, String> {
    guard("chamfer", || {
        let mut m = MakeChamfer::new(b.shape.clone());
        for (i, c) in edges {
            let e = b.edge(*i)?;
            if m.contour(e) != 0 { continue; }
            match c.face { Some(f) if c.d1 != c.d2 => m.add_two_dist(c.d1 * k, c.d2 * k, e, b.face(f)?), _ => m.add_sym(c.d1 * k, e) }
        }
        m.build();
        if !m.is_done() { note("chamfer", &m.last_error()); return Err(KernelError::failed("not done")); }
        let s = one(m.shape().because("no shape")?, "chamfer")?;
        sound(b, trace(s, &[b], &mut m, cx.feature), grows, 1e-6).map_err(KernelError::failed)
    }).map_err(|e| { note("chamfer", &e.message); e.message })
}

pub fn chamfer(cx: &Ctx, b: &Body, edges: &[(usize, Chamfer)]) -> Res<Body> {
    if along_chamfers(b, edges)? {
        cx.remark("these edges are cut already, because chamfers go on along smooth edges", "leave this step out");
        return Ok(b.clone());
    }
    let (v, grows) = corners(b, edges.iter().map(|e| e.0), "cut")?;
    let mut edges: Vec<(usize, Chamfer)> = followed(b, &v, |i| edges.iter().find(|e| e.0 == i).map(|e| e.1), |c, faces| Chamfer { face: c.face.map(|f| faces.iter().find(|x| x.0 == f).map_or(f, |x| x.1)), ..c })?;
    let (first, mut spare) = Spare::after(|| try_chamfer(cx, b, &edges, 1.0, grows));
    if let Ok(b) = first { return Ok(b); }
    if edges.len() > v.len() {
        edges.retain(|e| v.contains(&e.0));
        let (second, s) = Spare::after(|| try_chamfer(cx, b, &edges, 1.0, grows));
        if let Ok(b) = second { return Ok(b); }
        spare = s;
    }
    let top = edges.iter().map(|e| e.1.d1.max(e.1.d2)).fold(0.0, f64::max);
    let alone = |i: usize| edges.iter().find(|e| e.0 == i).is_some_and(|e| try_chamfer(cx, b, &[*e], 0.1, Grows::Unsure).is_ok());
    Err(no_fit(cx, b, &v, top, &spare, &CHAMFER, |k| try_chamfer(cx, b, &edges, k, grows).is_ok(), alone)?)
}

/// All faces moved by `d`, outwards if positive.
fn grown(b: &Body, d: f64) -> Res<Shape> {
    let what = "the faces cannot be moved that far";
    guard(what, || {
        let mut m = MakeOffsetShape::new();
        m.perform_by_join(&b.shape, d, 1e-5, OffsetMode::Skin, false, false, JoinType::Intersection, false);
        if !m.is_done() { note("offset", &m.make_offset().error()); return Err(KernelError::failed(what)); }
        let s = m.shape().clone();
        if s.shape_type() == ShapeEnum::Solid || !all(&s, ShapeEnum::Solid).is_empty() { return one(&s, what); }
        // The port may return the bare shell.
        let v = all(&s, ShapeEnum::Shell);
        let [shell] = &v[..] else { return Err(KernelError::failed(what)) };
        let solid = Builder.make_solid();
        Builder.add(solid.as_shape(), shell).because(what)?;
        Ok(solid.into_shape())
    })
}

/// Tries the own way first. Only what it does not know is left to the port.
fn moved(b: &Body, own: impl FnOnce() -> Res<Body>, port: impl FnOnce() -> Res<Body>, grows: Grows, margin: f64) -> Res<Body> {
    let what = "the faces cannot be moved that far";
    let fits = |n: Body| sound(b, n, grows, margin).map_err(|e| { note("moved", &e); KernelError::failed(what) });
    match guard(what, own).and_then(fits) {
        Err(e) if e.kind == ErrorKind::Unsupported => guard(what, port).and_then(fits).map_err(|_| e),
        r => r,
    }
}

pub fn offset(cx: &Ctx, b: &Body, d: f64) -> Res<Body> {
    let (grows, margin) = if d > 0.0 { (Grows::Yes, 1e3 * d) } else { (Grows::No, 1e-6) };
    let one = |d: f64| moved(b, || grow::offset(b, d), || grown(b, d).map(|s| Body::made(s, cx.feature)), grows, margin);
    let (first, spare) = Spare::after(|| one(d));
    first.or_else(|e| {
        let most = below(d.abs() * spare.largest(cx, |k| one(k * d).is_ok())?.unwrap_or(0.0));
        let e = KernelError { message: format!("an offset of {} does not fit this body: {}", crate::fail::short(d), e.message), ..e };
        Err(if most > 0.0 { e.hint(format!("use {} at most", crate::fail::short(most.copysign(d)))) } else if e.hint.is_none() { e.hint("offset before adding rounds and details") } else { e })
    })
}

pub fn shell(cx: &Ctx, b: &Body, open: &[usize], t: f64) -> Res<Body> {
    let one = |t: f64| moved(b, || grow::shell(cx, b, open, t), || thick(cx, b, open, t), Grows::No, 1e-6);
    let (first, spare) = Spare::after(|| one(t));
    first.or_else(|e| {
        let most = below(t * spare.largest(cx, |k| one(k * t).is_ok())?.unwrap_or(0.0));
        let e = KernelError { message: format!("a wall of {} does not fit this body: {}", crate::fail::short(t), e.message), ..e };
        Err(if most > 0.0 { e.hint(format!("use a wall of at most {}", crate::fail::short(most))) } else if e.hint.is_none() { e.hint("shell before adding small details") } else { e })
    })
}

/// The port's way to hollow a body.
fn thick(cx: &Ctx, b: &Body, open: &[usize], t: f64) -> Res<Body> {
    let what = "the walls cannot be built";
    if open.is_empty() {
        // The outside, and the shrunk body as a void in it.
        let inner = Body::made(grown(b, -t)?, cx.feature);
        let s = Builder.make_solid();
        for (body, turned) in [(b, false), (&inner, true)] {
            for sh in all(&body.shape, ShapeEnum::Shell) { Builder.add(s.as_shape(), &if turned { sh.reversed() } else { sh }).because(what)?; }
        }
        return Ok(trace(s.into_shape(), &[b], &mut Unknown, cx.feature));
    }
    let faces: Vec<Face> = open.iter().map(|i| b.face(*i).cloned()).collect::<Res<_>>()?;
    let mut m = MakeThickSolid::new();
    m.make_thick_solid_by_join(&b.shape, &faces, -t, 1e-5, OffsetMode::Skin, false, false, JoinType::Intersection, false);
    if !m.is_done() { note("shell", &m.make_offset().error()); return Err(KernelError::failed(what)); }
    Ok(trace(one(m.shape(), what)?, &[b], &mut Unknown, cx.feature))
}

/// Tilts faces towards the axis of `neutral`, in whose plane they keep their size.
pub fn draft(cx: &Ctx, b: &Body, faces: &[usize], neutral: &Frame, angle: f64) -> Res<Body> {
    let what = "these faces cannot be tilted";
    let size = b.bounds()?.size().norm();
    let one = |k: f64| guard(what, || tilt::draft(cx, b, faces, neutral, k * angle)).and_then(|n| sound(b, n, Grows::Unsure, size).map_err(|e| { note("draft", &e); KernelError::failed(what) }));
    let (first, spare) = Spare::after(|| one(1.0));
    first.or_else(|e| {
        // Then no other angle would do.
        if e.hint.is_some() { return Err(e); }
        let deg = angle.to_degrees();
        let found = spare.largest(cx, |k| one(k).is_ok())?;
        let most = below(deg.abs() * found.unwrap_or(0.0));
        let e = KernelError { message: format!("{} degrees do not fit this body: {}", crate::fail::short(deg), e.message), ..e };
        Err(e.hint(match found {
            _ if most > 0.0 => format!("use {} at most", crate::fail::short(most.copysign(deg))),
            None => "use a smaller angle".into(),
            Some(_) => "draft before adding rounds and small details".into(),
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_script::kernel::Cancel;

    #[test]
    fn a_search_ends_in_time() {
        let cx = Ctx::new(0, Cancel::new());
        let spare = |ms, each| Spare { end: Instant::now() + Duration::from_millis(ms), each: Cell::new(Duration::from_millis(each)) };
        // Enough time: seven steps come within a few percent.
        let k = spare(60_000, 0).largest(&cx, |k| k < 0.7).unwrap().unwrap();
        assert!(k < 0.7 && k > 0.68, "{k}");
        assert_eq!(spare(60_000, 0).largest(&cx, |_| false).unwrap(), Some(0.0));
        // An attempt that took too long before is not started again.
        assert_eq!(spare(100, 200).largest(&cx, |_| panic!("no time for this")).unwrap(), None);
        // What was found before time ran out still counts.
        let slow = |k: f64| { std::thread::sleep(Duration::from_millis(60)); k < 0.95 };
        assert_eq!(spare(100, 0).largest(&cx, slow).unwrap(), Some(0.9));
        cx.cancel.cancel();
        assert_eq!(spare(100, 0).largest(&cx, |_| true).unwrap_err().kind, ErrorKind::Cancelled);
    }
}
