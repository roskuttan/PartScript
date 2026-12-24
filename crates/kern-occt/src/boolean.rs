//! Joining, cutting and intersecting, with the origin of every face and edge.
use crate::body::{Body, Parts, Tags, all, compound};
use crate::fail::{Explain, Res, guard, note, short};
use crate::geom::{Curve, Surf, ax3};
use crate::merge::merge;
use crate::miss::{HINT, miss, slip};
use kern_math::{Aabb3, Frame, Vec3};
use kern_script::kernel::{BoolOp, Ctx, ErrorKind, KernelError};
use occt_bop::bopalgo::Operation;
use occt_bop::{BooleanOperation, ShapeKey};
use occt_topo::{Edge, Face, Orientation, Shape, ShapeEnum};
use rayon::prelude::*;
use std::collections::HashMap;

/// For faces or edges of a result: the operands they came from and their features.
#[derive(Default)]
struct From<'a> { map: HashMap<ShapeKey, Vec<(usize, &'a Tags)>> }

impl<'a> From<'a> {
    fn add(&mut self, s: &Shape, who: usize, tags: &'a Tags) { self.map.entry(ShapeKey(s.clone())).or_default().push((who, tags)); }
    fn get(&self, s: &Shape) -> Option<&Vec<(usize, &'a Tags)>> { self.map.get(&ShapeKey(s.clone())) }
}

pub fn joined<'a>(v: impl IntoIterator<Item = &'a Tags>) -> Tags {
    let mut out: Tags = vec![];
    for t in v { for f in t { if !out.contains(f) { out.push(*f); } } }
    out
}

/// Faces and edges that the history does not mention, but that lie where an old one was.
fn recognise<'a>(parts: &Parts, from: &[&'a Body], faces: &mut From<'a>, edges: &mut From<'a>) {
    let lost: Vec<&Face> = parts.faces.iter().filter(|f| faces.get(f.as_shape()).is_none()).collect();
    if !lost.is_empty() {
        let turned = |f: &Face| f.as_shape().orientation() == Orientation::Reversed;
        let old: Vec<(usize, &'a Tags, Surf, bool, Aabb3)> = from.iter().enumerate().flat_map(|(who, b)| {
            let b: &'a Body = b;
            b.parts.faces.iter().zip(&b.face_tags).filter_map(move |(f, t)| { let s = Surf::of(f).ok()?; let x = around(f.as_shape()); Some((who, t, s, turned(f), x)) })
        }).collect();
        for f in lost {
            let (Ok(s), x) = (Surf::of(f), around(f.as_shape())) else { continue };
            let best = old.iter().filter(|o| o.2.same(&s) && s.faces_like(&o.2, turned(f) != o.3)).map(|o| (shared(&x, &o.4), o)).filter(|b| b.0 >= 0.0).max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, o)) = best { faces.add(f.as_shape(), o.0, o.1); }
        }
    }
    let lost: Vec<&Edge> = parts.edges.iter().map(|e| &e.edge).filter(|e| edges.get(e.as_shape()).is_none()).collect();
    if lost.is_empty() { return; }
    let old: Vec<(usize, &'a Tags, Curve, Aabb3)> = from.iter().enumerate().flat_map(|(who, b)| {
        let b: &'a Body = b;
        b.parts.edges.iter().zip(&b.edge_tags).filter_map(move |(e, t)| { let c = Curve::of(&e.edge)?; let x = c.bounds(); Some((who, t, c, x)) })
    }).collect();
    for e in lost {
        let Some(c) = Curve::of(e) else { continue };
        let x = c.bounds();
        let best = old.iter().filter(|o| x.intersects(&o.3.inflate(1e-6)) && c.same(&o.2)).max_by(|a, b| shared(&x, &a.3).total_cmp(&shared(&x, &b.3)));
        if let Some(o) = best && shared(&x, &o.3) > 1e-6 { edges.add(e.as_shape(), o.0, o.1); }
    }
}

/// Box around the edges of a face.
fn around(f: &Shape) -> Aabb3 { all(f, ShapeEnum::Edge).into_iter().filter_map(|e| Curve::of(&Edge::from_shape_unchecked(e))).fold(Aabb3::EMPTY, |b, c| b.union(c.bounds())) }

/// Longest diagonal that two boxes have in common, or -1.
fn shared(a: &Aabb3, b: &Aabb3) -> f64 {
    let b = b.inflate(1e-6);
    if !a.intersects(&b) { return -1.0; }
    (a.max.min(b.max) - a.min.max(b.min)).norm()
}

/// What an operation says about the fate of its inputs.
pub trait History {
    /// Empty if it is unchanged or gone.
    fn modified(&mut self, s: &Shape) -> Vec<Shape>;
    fn deleted(&mut self, s: &Shape) -> bool;
}

impl History for BooleanOperation {
    fn modified(&mut self, s: &Shape) -> Vec<Shape> { BooleanOperation::modified(self, s).to_vec() }
    fn deleted(&mut self, s: &Shape) -> bool { self.is_deleted(s) }
}

/// Names the parts of `shape`, a result made from `from`. New parts belong to `feature`, and
/// so do edges where faces of different operands meet.
pub fn trace(shape: Shape, from: &[&Body], h: &mut dyn History, feature: u32) -> Body {
    let (mut faces, mut edges) = (From::default(), From::default());
    for (who, b) in from.iter().enumerate() {
        let list = b.parts.faces.iter().map(|f| f.as_shape()).zip(&b.face_tags).map(|x| (true, x)).chain(b.parts.edges.iter().map(|e| e.edge.as_shape()).zip(&b.edge_tags).map(|x| (false, x)));
        for (is_face, (s, tags)) in list {
            let m = h.modified(s);
            let to = if is_face { &mut faces } else { &mut edges };
            if !m.is_empty() { m.iter().for_each(|m| to.add(m, who, tags)); } else if !h.deleted(s) { to.add(s, who, tags); }
        }
    }
    let parts = Parts::of(&shape);
    recognise(&parts, from, &mut faces, &mut edges);
    let own = vec![feature];
    let who: Vec<Vec<usize>> = parts.faces.iter().map(|f| faces.get(f.as_shape()).map(|v| v.iter().map(|x| x.0).collect()).unwrap_or_default()).collect();
    let face_tags = parts.faces.iter().map(|f| faces.get(f.as_shape()).map_or_else(|| own.clone(), |v| joined(v.iter().map(|x| x.1)))).collect();
    let edge_tags = parts.edges.iter().map(|e| {
        let apart = matches!(&e.sides[..], [a, b] if !who[a.face].is_empty() && !who[b.face].is_empty() && who[a.face].iter().all(|w| !who[b.face].contains(w)));
        match edges.get(e.edge.as_shape()) { Some(v) if !apart => joined(v.iter().map(|x| x.1)), _ => own.clone() }
    }).collect();
    Body::new(shape, parts, face_tags, edge_tags)
}

fn run(cx: &Ctx, op: Operation, a: &[&Body], b: &[&Body]) -> Res<Vec<Body>> {
    if cx.cancel.is_cancelled() { return Err(KernelError::cancelled()); }
    let (name, what) = match op { Operation::Fuse => ("join", "the bodies cannot be joined"), Operation::Cut => ("cut", "the cut failed"), _ => ("intersection", "the intersection failed") };
    let shapes = |v: &[&Body]| v.iter().map(|b| b.shape.clone()).collect::<Vec<_>>();
    let from: Vec<&Body> = a.iter().chain(b).copied().collect();
    guard(what, || {
        let mut o = BooleanOperation::with_multi(shapes(a), shapes(b), op);
        o.set_non_destructive(true);
        o.build();
        if !o.is_done() || o.has_errors() { note(name, o.report()); return Err(KernelError::failed(what)); }
        let result = o.shape().clone();
        let sheet = a.iter().any(|b| b.sheet);
        let mut out = vec![];
        for s in if sheet { sheets(all(&result, ShapeEnum::Face))? } else { all(&result, ShapeEnum::Solid) } {
            let r = trace(s, &from, &mut o, cx.feature);
            if !sheet && r.parts.open_edges() > 0 { note(name, &"the result has open edges"); return Err(KernelError::failed(what)); }
            out.push(merge(r));
        }
        // Where faces nearly coincide the port joins them all the same, and gives the edges
        // between them the tolerance this takes, which is far more than the gap. Such a body is
        // sound, but its volume is off by a thin layer.
        let gap = out.iter().map(coarse).fold(0.0, f64::max);
        let new = gap > 1e-6 && gap > 1.5 * from.iter().map(|b| coarse(b)).fold(0.0, f64::max);
        let exact = possible(op, a, b, &out, 0.0);
        if let Err(e) = &exact {
            note(name, &(e, gap));
            if !new || possible(op, a, b, &out, gap).is_err() || !out.iter().all(|b| crate::ask::check(b).is_ok_and(|v| v.is_empty())) { return Err(KernelError::failed(what)); }
        }
        match if new { miss(&from) } else { None } {
            Some(d) => cx.remark(format!("faces miss each other by {d}, so the result is slightly off"), HINT),
            None if exact.is_err() => cx.remark(format!("faces nearly touch, so the edges between them are off by up to {} mm", short(gap.max(1e-4))), HINT),
            None => {}
        }
        Ok(out)
    }).map_err(|e| match miss_of(&e, &from) { Some(d) => KernelError::failed(format!("{}: faces miss each other by {d}", e.message)).hint(HINT), None => e })
}

/// Faces that miss each other by a hair are the likely reason for a failure without another one.
fn miss_of(e: &KernelError, from: &[&Body]) -> Option<String> { if e.kind == ErrorKind::Failed && e.hint.is_none() { miss(from) } else { None } }

/// How far the faces of a body may lie from its edges.
fn coarse(b: &Body) -> f64 { b.parts.edges.iter().map(|e| occt_topo::brep::tool::tolerance_edge(&e.edge)).fold(0.0, f64::max) }

/// Faces that share an edge belong to one sheet: a cut through the level of a step gives several.
fn sheets(faces: Vec<Shape>) -> Res<Vec<Shape>> {
    let mut groups: Vec<(Vec<Shape>, Vec<Shape>)> = vec![];
    for f in faces {
        let (mut faces, mut edges) = (vec![f.clone()], all(&f, ShapeEnum::Edge));
        while let Some(i) = groups.iter().position(|g| g.1.iter().any(|e| edges.iter().any(|x| x.is_same(e)))) {
            let g = groups.remove(i);
            faces = g.0.into_iter().chain(faces).collect();
            edges.extend(g.1);
        }
        groups.push((faces, edges));
    }
    groups.into_iter().map(|(mut f, _)| if f.len() == 1 { Ok(f.remove(0)) } else { compound(f) }).collect()
}

/// The volume of a result has limits that follow from its operands. A gap between faces that
/// were joined adds a layer of that thickness to what is allowed.
fn possible(op: Operation, a: &[&Body], b: &[&Body], out: &[Body], gap: f64) -> Result<(), String> {
    let sum = |v: &mut dyn Iterator<Item = &Body>| v.map(|b| b.mass().map(|m| if b.sheet { m.area } else { m.volume })).sum::<Res<f64>>().map_err(|e| e.message);
    let one = |b: &Body| b.mass().map(|m| m.volume).map_err(|e| e.message);
    for r in out { if !r.sheet && one(r)? <= 0.0 { return Err("a solid is inside out".into()); } }
    if out.iter().any(|b| b.sheet) { return Ok(()); }
    let (va, vb, v) = (sum(&mut a.iter().copied())?, sum(&mut b.iter().copied())?, sum(&mut out.iter())?);
    let skin = if gap > 0.0 { a.iter().chain(b).map(|b| b.mass().map(|m| m.area)).sum::<Res<f64>>().map_err(|e| e.message)? } else { 0.0 };
    let e = 1e-6 * (va + vb) + gap * skin;
    let (lo, hi) = match op {
        Operation::Fuse => (a.iter().chain(b).map(|b| one(b)).collect::<Result<Vec<_>, _>>()?.into_iter().fold(0.0, f64::max), va + vb),
        Operation::Cut => (va - vb, va),
        _ => (0.0, va.min(vb)),
    };
    if v < lo - e || v > hi + e { return Err(format!("volume {v} is not in {lo}..{hi}")); }
    Ok(())
}

/// Free-form faces are boxed by sampling, so leave room.
fn reach(b: &Body) -> Res<Aabb3> { let x = b.bounds()?; Ok(x.inflate(1e-6 + 1e-3 * if b.parts.faces.iter().all(crate::measure::elementary) { 0.0 } else { x.size().norm() })) }

/// Groups of bodies whose boxes touch, in order of their first member.
fn groups(all: &[&Body]) -> Res<Vec<Vec<usize>>> {
    let boxes: Vec<Aabb3> = all.iter().map(|b| reach(b)).collect::<Res<_>>()?;
    let mut root: Vec<usize> = (0..all.len()).collect();
    fn top(r: &mut [usize], mut i: usize) -> usize { while r[i] != i { r[i] = r[r[i]]; i = r[i]; } i }
    // Sorted along x, so that far apart bodies are never compared.
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|a, b| boxes[*a].min.x.total_cmp(&boxes[*b].min.x));
    for (k, i) in order.iter().enumerate() {
        for j in &order[k + 1..] {
            if boxes[*j].min.x > boxes[*i].max.x { break; }
            if boxes[*i].intersects(&boxes[*j]) { let (a, b) = (top(&mut root, *i), top(&mut root, *j)); root[a.max(b)] = a.min(b); }
        }
    }
    let mut out: Vec<Vec<usize>> = vec![];
    let mut place: HashMap<usize, usize> = HashMap::new();
    for i in 0..all.len() {
        let r = top(&mut root, i);
        let p = *place.entry(r).or_insert_with(|| { out.push(vec![]); out.len() - 1 });
        out[p].push(i);
    }
    Ok(out)
}

fn unite(cx: &Ctx, all: &[&Body]) -> Res<Vec<Body>> {
    if all.iter().any(|b| b.sheet) { return Err(KernelError::unsupported("flat sections cannot be joined").hint("join the bodies before taking the section")); }
    let parts: Vec<Vec<Body>> = groups(all)?.into_par_iter().map(|g| {
        let v: Vec<&Body> = g.iter().map(|i| all[*i]).collect();
        if v.len() == 1 { return Ok(vec![v[0].clone()]); }
        run(cx, Operation::Fuse, &v[..1], &v[1..])
    }).collect::<Res<_>>()?;
    let out: Vec<Body> = parts.into_iter().flatten().collect();
    // What stayed apart by no more than a hair was surely meant to touch.
    if let Some(d) = slip(&out.iter().collect::<Vec<_>>()) { cx.remark(format!("faces miss each other by {d}, so the bodies do not touch"), HINT); }
    Ok(out)
}

pub fn boolean(cx: &Ctx, op: BoolOp, targets: &[&Body], tools: &[&Body]) -> Res<Vec<Body>> {
    if tools.iter().any(|b| b.sheet) { return Err(KernelError::unsupported("a flat section cannot cut or be joined").hint("use a solid body")); }
    let near = |t: &Body| -> Res<Vec<&Body>> {
        let b = reach(t)?;
        tools.iter().filter_map(|x| match reach(x) { Ok(y) => y.intersects(&b).then_some(Ok(*x)), Err(e) => Some(Err(e)) }).collect()
    };
    match op {
        BoolOp::Union => unite(cx, &targets.iter().chain(tools).copied().collect::<Vec<_>>()),
        BoolOp::Difference => {
            let v: Vec<Vec<Body>> = targets.par_iter().map(|t| { let k = near(t)?; if k.is_empty() { Ok(vec![(*t).clone()]) } else { run(cx, Operation::Cut, &[t], &k) } }).collect::<Res<_>>()?;
            Ok(v.into_iter().flatten().collect())
        }
        BoolOp::Intersection => {
            // The common part with several tools is the common part with their union.
            let one = if tools.len() > 1 { unite(cx, tools)? } else { tools.iter().map(|b| (*b).clone()).collect() };
            let pairs: Vec<(&Body, &Body)> = targets.iter().flat_map(|t| one.iter().map(move |o| (*t, o))).collect();
            let v: Vec<Vec<Body>> = pairs.par_iter().map(|(t, o)| if reach(t)?.intersects(&reach(o)?) { run(cx, Operation::Common, &[t], &[o]) } else { Ok(vec![]) }).collect::<Res<_>>()?;
            Ok(v.into_iter().flatten().collect())
        }
    }
}

/// Flat faces where the body meets a plane.
pub fn section(cx: &Ctx, body: &Body, plane: &Frame) -> Res<Vec<Body>> {
    if body.sheet { return Err(KernelError::unsupported("a flat section has no section of its own")); }
    let b = body.bounds()?;
    let corners = (0..8).map(|i| plane.to_local(Vec3::new(if i & 1 == 0 { b.min.x } else { b.max.x }, if i & 2 == 0 { b.min.y } else { b.max.y }, if i & 4 == 0 { b.min.z } else { b.max.z })));
    let l = Aabb3::from_points(corners);
    if l.min.z > 1e-7 || l.max.z < -1e-7 { return Ok(vec![]); }
    let what = "the section failed";
    let cut = guard(what, || {
        let l = l.inflate(1.0 + 0.1 * l.size().norm());
        let s = std::sync::Arc::new(occt_geom::Surface::Plane(occt_geom::Plane::new(ax3(plane)?)));
        let f = occt_brepbuilder::MakeFace::surface_bounds(&s, l.min.x, l.max.x, l.min.y, l.max.y, 1e-7).because(what)?.face_result().because(what)?.clone();
        Ok(Body::made(f.into_shape(), cx.feature))
    })?;
    let mut v = run(cx, Operation::Common, &[&cut], &[body])?;
    // Where the plane only touches along an edge nothing is left.
    v.retain(|b| b.mass().is_ok_and(|m| m.area > 1e-12));
    Ok(v)
}
