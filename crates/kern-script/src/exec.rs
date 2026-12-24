//! Runs one operation of the graph on a kernel.
use crate::diag::{num, point};
use crate::graph::{Field, HolePoint, HoleSpec, Op};
use crate::kernel::*;
use crate::select::{Ids, Sel, SelError, Topo, What, axis, list, pick};
use crate::shape::face_frame;
use kern_math::{Aabb3, Frame, Transform, Vec3, tol};
use rayon::prelude::*;
use std::sync::Arc;

pub enum Val<B> {
    Body(Arc<Vec<B>>),
    Topo(Arc<Topo>),
    Mass(Mass),
    Bounds(Aabb3),
    Num(f64),
    Bool(bool),
    Vec(Vec3),
    Text(String),
}

impl<B> Clone for Val<B> {
    fn clone(&self) -> Self {
        match self {
            Val::Body(b) => Val::Body(b.clone()),
            Val::Topo(t) => Val::Topo(t.clone()),
            Val::Mass(m) => Val::Mass(*m),
            Val::Bounds(b) => Val::Bounds(*b),
            Val::Num(x) => Val::Num(*x),
            Val::Bool(x) => Val::Bool(*x),
            Val::Vec(v) => Val::Vec(*v),
            Val::Text(s) => Val::Text(s.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    /// `step` counts into the combined operations; `{sel}` in `msg` is the selector text.
    Op { step: usize, msg: String, fix: Option<String> },
    /// Something it is made from failed; that is reported there.
    Input,
    Cancelled,
}

impl Fail {
    fn op(msg: impl Into<String>, fix: impl Into<String>) -> Self { Fail::Op { step: 0, msg: msg.into(), fix: Some(fix.into()) } }
}

impl From<KernelError> for Fail {
    fn from(e: KernelError) -> Self {
        match e.kind {
            ErrorKind::Cancelled => Fail::Cancelled,
            ErrorKind::Unsupported => Fail::Op { step: 0, msg: format!("not supported: {}", e.message), fix: e.hint },
            ErrorKind::Failed => Fail::Op { step: 0, msg: e.message, fix: e.hint },
        }
    }
}
impl From<SelError> for Fail {
    fn from(e: SelError) -> Self { Fail::op(e.message, e.fix) }
}

type Res<T> = Result<T, Fail>;

/// One operation, or several booleans or moves in a row that run as one.
pub struct Job<'a, B> {
    pub ops: Vec<&'a Op>,
    /// Feature id of each operation.
    pub features: Vec<u32>,
    /// Composed over all moves; empty for other operations.
    pub relabel: Vec<(u32, u32)>,
    /// The first operation's inputs, then the further inputs of the others.
    pub inputs: Vec<Val<B>>,
    /// Number of tools each combined boolean brings.
    pub tools: Vec<usize>,
}

pub struct Outcome<B> {
    pub val: Res<Val<B>>,
    pub warnings: Vec<Warn>,
}

/// Something that is allowed but may not be meant.
pub struct Warn {
    /// Counts into the combined operations.
    pub step: usize,
    pub text: String,
    pub fix: Option<String>,
    /// About pieces that do not touch, which a later step may still join.
    pub loose: bool,
}

/// What the kernel had to say about a step.
fn remarks(cx: &Ctx, step: usize) -> impl Iterator<Item = Warn> { cx.remarks().into_iter().map(move |(text, fix)| Warn { step, text, fix: Some(fix), loose: false }) }

fn bodies<B>(v: &Val<B>) -> Res<&Arc<Vec<B>>> { if let Val::Body(b) = v { Ok(b) } else { Err(internal()) } }
fn topology<B>(v: &Val<B>) -> Res<&Arc<Topo>> { if let Val::Topo(t) = v { Ok(t) } else { Err(internal()) } }
fn internal() -> Fail { Fail::op("internal error: an operation got the wrong kind of input", "report this script as a bug") }
fn one<B>(b: B) -> Val<B> { Val::Body(Arc::new(vec![b])) }

pub fn run<K: Kernel>(k: &K, job: &Job<'_, K::Body>, cancel: &Cancel) -> Outcome<K::Body> {
    let mut warnings = vec![];
    let step = job.ops.len() - 1;
    let cx = Ctx::new(job.features[step], cancel.clone());
    let val = if cancel.is_cancelled() { Err(Fail::Cancelled) } else { dispatch(k, job, &cx, &mut warnings) };
    warnings.extend(remarks(&cx, step));
    // A result produced while the run was being stopped may be incomplete.
    let val = if cancel.is_cancelled() { Err(Fail::Cancelled) } else { val };
    Outcome { val, warnings }
}

fn dispatch<K: Kernel>(k: &K, job: &Job<'_, K::Body>, cx: &Ctx, warnings: &mut Vec<Warn>) -> Res<Val<K::Body>> {
    let last = job.ops.len() - 1;
    let input = &job.inputs;
    let body = || bodies(&input[0]);
    Ok(match job.ops[last] {
        Op::Cuboid { frame, size } => one(k.cuboid(cx, frame, *size)?),
        Op::Cylinder { frame, r, h } => one(k.cylinder(cx, frame, *r, *h)?),
        Op::Cone { frame, r1, r2, h } => one(k.cone(cx, frame, *r1, *r2, *h)?),
        Op::Sphere { frame, r } => one(k.sphere(cx, frame, *r)?),
        Op::Torus { frame, major, minor } => one(k.torus(cx, frame, *major, *minor)?),
        Op::Extrude { profile, dir } => one(k.extrude(cx, profile, *dir)?),
        Op::Revolve { profile, origin, axis, angle } => one(k.revolve(cx, profile, *origin, *axis, *angle)?),
        Op::Sweep { profile, path } => one(k.sweep(cx, profile, path)?),
        Op::Loft { profiles, ruled } => one(k.loft(cx, &profiles.iter().map(|p| (**p).clone()).collect::<Vec<_>>(), *ruled)?),
        Op::Load { bytes, digest: _ } => {
            let b = k.read(cx, bytes)?;
            if b.is_empty() { return Err(Fail::op("the file holds no solids", "load a file with solid bodies")); }
            Val::Body(Arc::new(b))
        }
        Op::Bool(op) => boolean(k, *op, job, cx, warnings)?,
        Op::Move(_) => {
            let t = job.ops.iter().fold(Transform::IDENTITY, |t, op| if let Op::Move(m) = op { t.then(m) } else { t });
            transform(k, cx, body()?, &t, &job.relabel)?
        }
        Op::Place(sel) => {
            let topo = topology(&input[1])?;
            let (center, normal) = one_plane(topo, sel, true)?;
            let f = face_frame(center, normal).ok_or_else(internal)?;
            transform(k, cx, body()?, &Transform::from_frame(&f), &job.relabel)?
        }
        Op::Offset(d) => each(body()?, |_, b| Ok(k.offset(cx, b, *d)?))?,
        Op::Section(plane) => {
            let v: Vec<Vec<K::Body>> = body()?.par_iter().map(|b| k.section(cx, b, plane)).collect::<KResult<_>>()?;
            let v: Vec<K::Body> = v.into_iter().flatten().collect();
            if v.is_empty() { return Err(Fail::op("the plane does not meet the body", "move the plane; see the body's box")); }
            Val::Body(Arc::new(v))
        }
        Op::Fillet { sel, r } => {
            let topo = topology(&input[1])?;
            let hit = pick(sel, topo, What::Edges)?;
            let parts = split(topo, &hit, What::Edges);
            each(body()?, |i, b| if parts[i].is_empty() { Ok(b.clone()) } else { Ok(k.fillet(cx, b, &parts[i].iter().map(|e| (*e, *r)).collect::<Vec<_>>())?) })?
        }
        Op::Chamfer { sel, d1, d2, on } => {
            let topo = topology(&input[1])?;
            let hit = pick(sel, topo, What::Edges)?;
            let faces = on.as_ref().map(|s| pick(s, topo, What::Faces).map_err(|e| SelError { message: e.message.replace("{sel}", "on="), ..e })).transpose()?;
            let mut size = vec![];
            for e in &hit {
                let face = match &faces {
                    None => None,
                    Some(f) => {
                        let beside: Vec<usize> = topo.edges[*e].faces.into_iter().filter(|x| f.binary_search(x).is_ok()).collect();
                        let [one] = beside[..] else { return Err(Fail::op(format!("{} of the faces in on= touch one of the edges; it must be exactly 1", beside.len()), "choose on= so that d is measured on one side of every edge")) };
                        let part = topo.parts.partition_point(|p| p.0 <= one) - 1;
                        Some(one - topo.parts[part].0)
                    }
                };
                size.push(Chamfer { d1: *d1, d2: *d2, face });
            }
            let parts = split(topo, &hit, What::Edges);
            let mut from = 0;
            let sized: Vec<Vec<(usize, Chamfer)>> = parts.iter().map(|p| { let v = p.iter().zip(&size[from..]).map(|(e, c)| (*e, *c)).collect(); from += p.len(); v }).collect();
            each(body()?, |i, b| if sized[i].is_empty() { Ok(b.clone()) } else { Ok(k.chamfer(cx, b, &sized[i])?) })?
        }
        Op::Shell { open, t } => {
            let topo = topology(&input[1])?;
            let hit = open.as_ref().map(|s| pick(s, topo, What::Faces)).transpose()?.unwrap_or_default();
            let parts = split(topo, &hit, What::Faces);
            each(body()?, |i, b| Ok(k.shell(cx, b, &parts[i], *t)?))?
        }
        Op::Draft { sel, neutral, angle } => {
            let topo = topology(&input[1])?;
            let hit = match sel { Some(s) => pick(s, topo, What::Faces)?, None => upright(topo, neutral.z()) };
            if hit.is_empty() { return Err(Fail::op("no flat or round face stands along the pull direction", "name the faces, or give pull= another direction")); }
            let parts = split(topo, &hit, What::Faces);
            each(body()?, |i, b| if parts[i].is_empty() { Ok(b.clone()) } else { Ok(k.draft(cx, b, &parts[i], neutral, *angle)?) })?
        }
        Op::Hole(spec) => hole(k, cx, body()?, topology(&input[1])?, spec)?,

        Op::Topo => {
            let parts: Vec<(Vec<FaceInfo>, Vec<EdgeInfo>)> = body()?.par_iter().map(|b| Ok((k.faces(b)?, k.edges(b)?))).collect::<KResult<_>>()?;
            let mut t = Topo::default();
            for (faces, edges) in parts {
                let (nf, ne) = (t.faces.len(), t.edges.len());
                t.parts.push((nf, ne));
                t.faces.extend(faces);
                t.edges.extend(edges.into_iter().map(|e| EdgeInfo { faces: e.faces.map(|f| f + nf), ..e }));
            }
            Val::Topo(Arc::new(t))
        }
        Op::Mass => {
            let m: Vec<Mass> = body()?.par_iter().map(|b| k.mass(b)).collect::<KResult<_>>()?;
            let (volume, area) = (m.iter().map(|m| m.volume).sum::<f64>(), m.iter().map(|m| m.area).sum::<f64>());
            let weight = |m: &Mass| if volume > 0.0 { m.volume / volume } else { m.area / area };
            Val::Mass(Mass { volume, area, center: if let [m] = m[..] { m.center } else { m.iter().fold(Vec3::ZERO, |c, m| c + m.center * weight(m)) } })
        }
        Op::Bounds => Val::Bounds(bounds(k, body()?)?),
        Op::Check => {
            let v: Vec<Vec<String>> = body()?.par_iter().map(|b| k.check(b)).collect::<KResult<_>>()?;
            Val::Text(v.into_iter().flatten().take(3).collect::<Vec<_>>().join("; "))
        }
        Op::Solids => Val::Num(body()?.len() as f64),
        Op::Inside(p) => { for b in body()?.iter() { if k.contains(b, *p)? { return Ok(Val::Bool(true)); } } Val::Bool(false) }
        Op::Distance | Op::Overlap => {
            let (a, b) = (body()?, bodies(&input[1])?);
            let pairs: Vec<(&K::Body, &K::Body)> = a.iter().flat_map(|x| b.iter().map(move |y| (x, y))).collect();
            if matches!(job.ops[last], Op::Distance) {
                let d: Vec<f64> = pairs.par_iter().map(|(x, y)| k.distance(cx, x, y)).collect::<KResult<_>>()?;
                Val::Num(d.into_iter().fold(f64::INFINITY, f64::min))
            } else {
                let v: Vec<f64> = pairs.par_iter().map(|(x, y)| {
                    let common = k.boolean(cx, BoolOp::Intersection, &[x], &[y])?;
                    common.iter().map(|c| Ok(k.mass(c)?.volume)).sum::<KResult<f64>>()
                }).collect::<KResult<_>>()?;
                Val::Num(v.into_iter().sum())
            }
        }
        Op::Get(f) => match (f, &input[0]) {
            (Field::Volume, Val::Mass(m)) => Val::Num(m.volume),
            (Field::Area, Val::Mass(m)) => Val::Num(m.area),
            (Field::Center, Val::Mass(m)) => Val::Vec(m.center),
            (Field::Size, Val::Bounds(b)) => Val::Vec(b.size()),
            (Field::Valid, Val::Text(t)) => Val::Bool(t.is_empty()),
            _ => return Err(internal()),
        },
        Op::Count(what, sel) => match pick(sel, topology(&input[0])?, *what) {
            Ok(v) => Val::Num(v.len() as f64),
            // Counting is how a script asks whether something exists.
            Err(e) if e.message.starts_with("no ") => Val::Num(0.0),
            Err(e) => return Err(e.into()),
        },
        Op::Describe(what, sel) => {
            let topo = topology(&input[0])?;
            let v = pick(sel, topo, *what)?;
            Val::Text(format!("{} {}: {}", v.len(), what.word(v.len()), list(topo, *what, &v)))
        }
        Op::Info => {
            let (Val::Mass(m), Val::Bounds(b), Val::Topo(t), Val::Text(bad)) = (&input[0], &input[1], &input[2], &input[3]) else { return Err(internal()) };
            let solids = if t.parts.len() == 1 { String::new() } else { format!("{} solids, ", t.parts.len()) };
            let state = if bad.is_empty() { "valid".to_string() } else { format!("INVALID: {bad}") };
            Val::Text(format!("{solids}volume {}, area {}, box {}..{}, {} {}, {} {}, {state}", num(m.volume), num(m.area), point(b.min), point(b.max), t.faces.len(), What::Faces.word(t.faces.len()), t.edges.len(), What::Edges.word(t.edges.len())))
        }
    })
}

fn each<B: Send + Sync>(b: &[B], f: impl Fn(usize, &B) -> Res<B> + Sync) -> Res<Val<B>> {
    Ok(Val::Body(Arc::new(b.par_iter().enumerate().map(|(i, b)| f(i, b)).collect::<Res<_>>()?)))
}

fn transform<K: Kernel>(k: &K, cx: &Ctx, b: &[K::Body], t: &Transform, relabel: &[(u32, u32)]) -> Res<Val<K::Body>> {
    each(b, |_, b| Ok(k.transform(cx, b, t, relabel)?))
}

fn bounds<K: Kernel>(k: &K, b: &[K::Body]) -> Res<Aabb3> {
    b.iter().try_fold(Aabb3::EMPTY, |a, b| Ok(a.union(k.bounds(b)?)))
}

/// Flat and round faces that stand along a direction.
fn upright(topo: &Topo, z: Vec3) -> Vec<usize> {
    let stands = |f: &FaceInfo| match f.kind {
        FaceKind::Flat { normal } => normal.dot(z).abs() < 1e-9,
        FaceKind::Cylinder { axis, .. } => axis.cross(z).norm() < 1e-9,
        FaceKind::Cone { .. } | FaceKind::Sphere { .. } | FaceKind::Torus { .. } | FaceKind::Other => false,
    };
    topo.faces.iter().enumerate().filter(|(_, f)| stands(f)).map(|(i, _)| i).collect()
}

/// Indices local to each solid.
fn split(topo: &Topo, hit: &[usize], what: What) -> Vec<Vec<usize>> {
    let start = |p: &(usize, usize)| if what == What::Faces { p.0 } else { p.1 };
    let mut out = vec![vec![]; topo.parts.len()];
    for i in hit {
        let part = topo.parts.partition_point(|p| start(p) <= *i) - 1;
        out[part].push(i - start(&topo.parts[part]));
    }
    out
}

fn boolean<K: Kernel>(k: &K, op: BoolOp, job: &Job<'_, K::Body>, cx: &Ctx, warnings: &mut Vec<Warn>) -> Res<Val<K::Body>> {
    let targets = bodies(&job.inputs[0])?;
    let tools: Vec<&Arc<Vec<K::Body>>> = job.inputs[1..].iter().map(bodies).collect::<Res<_>>()?;
    let last = job.ops.len() - 1;
    let flat: Vec<&K::Body> = tools.iter().flat_map(|t| t.iter()).collect();
    let mut out = match k.boolean(cx, op, &targets.iter().collect::<Vec<_>>(), &flat) {
        Ok(v) => v,
        Err(e) if e.kind == ErrorKind::Cancelled || last == 0 => return Err(e.into()),
        Err(_) => {
            // One by one, to name the line that fails. If none does, the result is as good.
            let mut now: Vec<K::Body> = targets.to_vec();
            let mut from = 0;
            for (step, n) in job.tools.iter().enumerate() {
                let cx = Ctx::new(job.features[step], cx.cancel.clone());
                let these: Vec<&K::Body> = tools[from..from + n].iter().flat_map(|t| t.iter()).collect();
                from += n;
                now = k.boolean(&cx, op, &now.iter().collect::<Vec<_>>(), &these).map_err(|e| match Fail::from(e) { Fail::Op { msg, fix, .. } => Fail::Op { step, msg, fix }, f => f })?;
                warnings.extend(remarks(&cx, step));
            }
            now
        }
    };
    if out.is_empty() {
        return Err(match op {
            BoolOp::Difference => Fail::op("the cut removes the whole body", "check the size and position of what is cut"),
            BoolOp::Intersection => Fail::op("the bodies do not overlap, so nothing is left", "move them, or test with overlap(a, b)"),
            BoolOp::Union => internal(),
        });
    }
    out.shrink_to_fit();
    if out.len() > targets.len() && op != BoolOp::Intersection {
        let what = if op == BoolOp::Union { "the joined bodies do not all touch" } else { "the cut splits the body" };
        warnings.push(Warn { step: last, text: format!("{what}: the result is {} separate solids", out.len()), fix: None, loose: true });
    }
    if op == BoolOp::Difference {
        let boxes: Vec<Aabb3> = targets.iter().map(|b| k.bounds(b)).collect::<KResult<_>>()?;
        let mut from = 0;
        for (step, n) in job.tools.iter().enumerate() {
            let mut missed = 0;
            for t in tools[from..from + n].iter().flat_map(|t| t.iter()) {
                let b = k.bounds(t)?;
                if !boxes.iter().any(|a| a.intersects(&b)) { missed += 1; }
            }
            from += n;
            if missed > 0 { warnings.push(Warn { step, text: format!("{missed} of the cut bodies {} the part and cut nothing", if missed == 1 { "misses" } else { "miss" }), fix: None, loose: false }); }
        }
        let of = job.tools.iter().enumerate().flat_map(|(step, n)| std::iter::repeat_n(step, *n)).zip(&tools).flat_map(|(step, t)| std::iter::repeat_n(step, t.len()));
        let of: Vec<usize> = of.collect();
        warnings.extend(skin(k, &out, &flat).map(|(tool, text, fix)| Warn { step: of.get(tool).copied().unwrap_or(last), text, fix: Some(fix), loose: false }));
    }
    Ok(Val::Body(Arc::new(out)))
}

/// Which tool left a skin, and what to say about it.
fn skin<K: Kernel>(k: &K, out: &[K::Body], tools: &[&K::Body]) -> Option<(usize, String, String)> {
    k.skin(out, tools).map(|(tool, d)| (tool, format!("a skin only {d} thick is left"), "let the tool reach out of the body, for example by 1 mm".into()))
}

/// Middle and outward normal of the plane that the selected faces share. A `single` middle is that of
/// one face, or of several around the same point.
pub fn one_plane(topo: &Topo, sel: &Sel<Ids>, single: bool) -> Res<(Vec3, Vec3)> {
    let hit = pick(sel, topo, What::Faces)?;
    let mut plane: Option<(Vec3, Vec3)> = None;
    for i in &hit {
        let f = &topo.faces[*i];
        let FaceKind::Flat { normal } = f.kind else { return Err(Fail::op("{sel} is a curved face; this needs a flat one", format!("add flat; the match is {}", list(topo, What::Faces, &[*i])))) };
        match plane {
            Some((p, n)) if n.cross(normal).norm() > 1e-9 || n.dot(normal) < 0.0 || (f.mid - p).dot(n).abs() > 1e-6 => {
                return Err(Fail::op(format!("{{sel}} is ambiguous: it matches {} faces in different planes", hit.len()), format!("add a selector; they are {}", list(topo, What::Faces, &hit))));
            }
            Some(_) => {}
            None => plane = Some((f.mid, normal)),
        }
    }
    let (p, n) = plane.ok_or_else(internal)?;
    if single && hit.iter().any(|i| (topo.faces[*i].mid - p).norm() > 1e-6) { return Err(Fail::op(format!("{{sel}} is ambiguous: it matches {} faces", hit.len()), "add near(x,y,z) or the name of a body, or give at=".to_string())); }
    Ok((p, n))
}

/// Where each hole starts and which way is out.
fn starts<K: Kernel>(k: &K, body: &[K::Body], topo: &Topo, spec: &HoleSpec, all: &Aabb3) -> Res<(Vec<Vec3>, Vec3)> {
    if let (Sel::Side(side, high), Some(at)) = (&spec.on, &spec.at) { return from_side(k, body, topo, spec, all, (*side, *high), at); }
    let (p0, n) = one_plane(topo, &spec.on, spec.at.is_none())?;
    let main = (0..3).find(|i| axis(n, *i).abs() > 1.0 - 1e-12);
    let points: Vec<Vec3> = match &spec.at {
        None => vec![p0],
        Some(v) => v.iter().map(|p| match p {
            HolePoint::Space(p) => Ok(*p - n * (*p - p0).dot(n)),
            HolePoint::Flat(q) => match main {
                Some(0) => Ok(Vec3::new(p0.x, q.x, q.y)),
                Some(1) => Ok(Vec3::new(q.x, p0.y, q.y)),
                Some(_) => Ok(Vec3::new(q.x, q.y, p0.z)),
                None => Err(Fail::op("the face is tilted, so a hole there needs 3 coordinates", "write at=[x,y,z]")),
            },
        }).collect::<Res<_>>()?,
    };
    let hit = pick(&spec.on, topo, What::Faces)?;
    let area = hit.iter().fold(Aabb3::EMPTY, |b, i| b.union(topo.faces[*i].bounds));
    for p in &points {
        if !area.inflate(1e-6).contains(*p) {
            let r = |lo: f64, hi: f64| format!("{}..{}", num(lo), num(hi));
            let span: Vec<String> = [("x", area.min.x, area.max.x), ("y", area.min.y, area.max.y), ("z", area.min.z, area.max.z)].iter().filter(|s| s.2 - s.1 > 1e-6).map(|s| format!("{} {}", s.0, r(s.1, s.2))).collect();
            return Err(Fail::op(format!("the hole at {} is off the face {{sel}}", point(*p)), format!("at= takes model coordinates; the face spans {}", span.join(", "))));
        }
    }
    Ok((points, n))
}

/// A drill that comes from one side starts at the first flat face it meets: in the disc of a
/// flange that lies lower than its hub, or on the floor of a pocket.
fn from_side<K: Kernel>(k: &K, body: &[K::Body], topo: &Topo, spec: &HoleSpec, all: &Aabb3, (side, high): (usize, bool), at: &[HolePoint]) -> Res<(Vec<Vec3>, Vec3)> {
    let n = [Vec3::X, Vec3::Y, Vec3::Z][side] * if high { 1.0 } else { -1.0 };
    let outside = if high { axis(all.max, side) } else { axis(all.min, side) };
    let mut flat: Vec<(f64, &Aabb3)> = topo.faces.iter().filter_map(|f| match f.kind { FaceKind::Flat { normal } if normal.dot(n) > 1.0 - 1e-12 => Some((f.mid.dot(n), &f.bounds)), _ => None }).collect();
    flat.sort_by(|a, b| b.0.total_cmp(&a.0));
    let near = |b: &Aabb3, p: Vec3| (0..3).all(|i| i == side || (axis(p, i) >= axis(b.min, i) - 1e-6 && axis(p, i) <= axis(b.max, i) + 1e-6));
    let points = at.par_iter().map(|p| {
        let mut p = match p {
            HolePoint::Space(p) => *p,
            HolePoint::Flat(q) => match side { 0 => Vec3::new(0.0, q.x, q.y), 1 => Vec3::new(q.x, 0.0, q.y), _ => Vec3::new(q.x, q.y, 0.0) },
        };
        p += n * (outside * if high { 1.0 } else { -1.0 } - p.dot(n));
        let place = || { let c: Vec<String> = (0..3).filter(|i| *i != side).map(|i| num(axis(p, i))).collect(); c.join(",") };
        if !near(all, p) {
            let span: Vec<String> = (0..3).filter(|i| *i != side).map(|i| format!("{} {}..{}", ["x", "y", "z"][i], num(axis(all.min, i)), num(axis(all.max, i)))).collect();
            return Err(Fail::op(format!("the hole at [{}] misses the body", place()), format!("at= takes model coordinates; the body spans {}", span.join(", "))));
        }
        let mut below = flat.iter().filter(|f| near(f.1, p)).map(|f| p + n * (f.0 - p.dot(n)));
        let step = n * (1e-6 * (1.0 + all.size().norm()));
        let filled = |q: Vec3| -> Res<bool> { for b in body { if k.contains(b, q)? { return Ok(true); } } Ok(false) };
        for q in below.clone() { if filled(q - step)? && !filled(q + step)? { return Ok(q); } }
        // Over an opening: at the level of the face around it.
        if let Some(q) = below.next() { return Ok(q); }
        // A curved face, as across a shaft: from outside.
        if spec.depth.is_none() && spec.cbore.is_none() && spec.csink.is_none() { return Ok(p + n); }
        Err(Fail::op(format!("the hole at [{}] meets no flat face from that side, so its depth has no start", place()), "leave out depth, cbore and csink, or cut a cylinder"))
    }).collect::<Res<_>>()?;
    Ok((points, n))
}

fn hole<K: Kernel>(k: &K, cx: &Ctx, body: &[K::Body], topo: &Topo, spec: &HoleSpec) -> Res<Val<K::Body>> {
    let b = bounds(k, body)?;
    let (points, n) = starts(k, body, topo, spec, &b)?;
    let corners: Vec<Vec3> = (0..8).map(|i| Vec3::new(if i & 1 == 0 { b.min.x } else { b.max.x }, if i & 2 == 0 { b.min.y } else { b.max.y }, if i & 4 == 0 { b.min.z } else { b.max.z })).collect();
    let tools: Vec<Vec<K::Body>> = points.par_iter().map(|p| {
        // A through hole ends 1 mm outside, so that no face of the tool lies on the body.
        let depth = spec.depth.unwrap_or_else(|| corners.iter().map(|c| (*p - *c).dot(n)).fold(0.0, f64::max) + 1.0);
        let f = Frame::from_z(*p, -n).ok_or_else(internal)?;
        let mut v = vec![k.cylinder(cx, &f, spec.d / 2.0, depth)?];
        if let Some((d, deep)) = spec.cbore { v.push(k.cylinder(cx, &f, d / 2.0, deep)?); }
        if let Some((d, angle)) = spec.csink { v.push(k.cone(cx, &f, d / 2.0, spec.d / 2.0, (d - spec.d) / 2.0 / (angle / 2.0).tan())?); }
        Ok(v)
    }).collect::<Res<_>>()?;
    let tools: Vec<&K::Body> = tools.iter().flatten().collect();
    let out = k.boolean(cx, BoolOp::Difference, &body.iter().collect::<Vec<_>>(), &tools)?;
    if let Some((_, text, _)) = skin(k, &out, &tools) { cx.remark(text, "leave out depth= to drill right through"); }
    if out.is_empty() { return Err(Fail::op("the hole removes the whole body", "make it smaller")); }
    let volume = |v: &[K::Body]| v.iter().map(|b| k.mass(b).map(|m| m.volume)).sum::<Result<f64, _>>();
    let before = volume(body)?;
    if before - volume(&out)? <= 1e-9 * before { return Err(Fail::op("the hole cuts nothing", "check at= and depth=; there is no material")); }
    Ok(Val::Body(Arc::new(out)))
}

/// Used where a length must be a real one before the kernel is asked.
pub fn is_length(x: f64) -> bool { x > tol::LINEAR && x <= tol::MAX_COORD }
