//! A stand-in kernel for tests of the language. It keeps a log of operations and rough but
//! consistent geometry: faces and edges of boxes, prisms, cylinders and lathe parts are
//! where they belong; cuts and joins only collect faces and clip them to the part's box.
//! Volumes are exact for boxes, cylinders and prisms, and for axis-parallel cuts that do
//! not overlap each other. Nothing here is fit for real modelling.
use crate::hash::Hasher;
use crate::kernel::*;
use kern_math::{Aabb3, Frame, Point3, Transform, Vec3};
use std::f64::consts::{PI, TAU};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Debug, PartialEq)]
pub struct Solid {
    pub volume: f64,
    pub bounds: Aabb3,
    pub faces: Vec<FaceInfo>,
    pub edges: Vec<EdgeInfo>,
    /// Hash of every operation, its feature and its arguments.
    pub log: u128,
}

/// Counts operations, and can slow them down to make scheduling visible.
#[derive(Default)]
pub struct Recorder {
    calls: AtomicUsize,
    running: AtomicUsize,
    most: AtomicUsize,
    delay: Option<std::time::Duration>,
}

impl Recorder {
    /// Every modelling operation takes at least this long.
    pub fn slow(delay: std::time::Duration) -> Self { Self { delay: Some(delay), ..Self::default() } }
    /// Modelling operations run so far, without queries.
    pub fn calls(&self) -> usize { self.calls.load(Ordering::SeqCst) }
    /// The largest number of operations that ran at the same time.
    pub fn most_parallel(&self) -> usize { self.most.load(Ordering::SeqCst) }

    fn op<T>(&self, cx: &Ctx, f: impl FnOnce() -> KResult<T>) -> KResult<T> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        if let Some(d) = self.delay {
            // In slices, so that a cancel is noticed.
            let end = std::time::Instant::now() + d;
            while std::time::Instant::now() < end && !cx.cancel.is_cancelled() { std::thread::sleep(std::time::Duration::from_millis(1)); }
        }
        let r = if cx.cancel.is_cancelled() { Err(KernelError::cancelled()) } else { f() };
        self.running.fetch_sub(1, Ordering::SeqCst);
        r
    }
}

fn log(cx: &Ctx, name: &str, text: impl std::fmt::Debug, from: &[&Solid]) -> u128 {
    let mut h = Hasher::new(name);
    // Debug prints f64 exactly.
    h.u64(u64::from(cx.feature)).str(&format!("{text:?}"));
    for s in from { h.u128(s.log); }
    h.finish()
}

fn origin(cx: &Ctx, role: usize) -> Origin { Origin { feature: cx.feature, role: role as u32 } }

fn flat(cx: &Ctx, role: usize, normal: Vec3, bounds: Aabb3, on: Point3, area: f64) -> FaceInfo {
    let c = bounds.center();
    FaceInfo { kind: FaceKind::Flat { normal }, bounds, mid: c - normal * (c - on).dot(normal), area, convex: None, origin: origin(cx, role), also: vec![] }
}
fn curved(cx: &Ctx, role: usize, kind: FaceKind, bounds: Aabb3, area: f64, convex: bool) -> FaceInfo {
    FaceInfo { kind, bounds, mid: bounds.center(), area, convex: Some(convex), origin: origin(cx, role), also: vec![] }
}
fn line(cx: &Ctx, role: usize, a: Point3, b: Point3, faces: [usize; 2]) -> EdgeInfo {
    let dir = (b - a).normalized().unwrap_or(Vec3::Z);
    EdgeInfo { kind: EdgeKind::Line { dir }, bounds: Aabb3::from_points([a, b]), len: a.dist(b), mid: a.lerp(b, 0.5), bend: Bend::Convex, inner: false, faces, origin: origin(cx, role), also: vec![] }
}
/// Tight box of a full circle.
fn circle_box(c: Point3, axis: Vec3, r: f64) -> Aabb3 {
    let e = |a: f64| r * (1.0 - a * a).max(0.0).sqrt();
    let d = Vec3::new(e(axis.x), e(axis.y), e(axis.z));
    Aabb3 { min: c - d, max: c + d }
}
fn circle(cx: &Ctx, role: usize, center: Point3, axis: Vec3, r: f64, faces: [usize; 2]) -> EdgeInfo {
    EdgeInfo { kind: EdgeKind::Circle { center, axis, r }, bounds: circle_box(center, axis, r), len: TAU * r, mid: center, bend: Bend::Convex, inner: false, faces, origin: origin(cx, role), also: vec![] }
}

fn solid(volume: f64, faces: Vec<FaceInfo>, edges: Vec<EdgeInfo>, log: u128) -> Solid {
    let bounds = faces.iter().fold(Aabb3::EMPTY, |b, f| b.union(f.bounds));
    Solid { volume, bounds, faces, edges, log }
}

/// Points of a piece, and for arcs the centre and radius.
fn trace(s: &Seg2) -> (Vec<kern_math::Point2>, Option<(kern_math::Point2, f64, bool)>) {
    let arc = |a: f64, t: f64, c: kern_math::Point2, r: f64| (0..=16).map(|i| { let (s, k) = (a + t * i as f64 / 16.0).sin_cos(); kern_math::Point2::new(c.x + r * k, c.y + r * s) }).collect::<Vec<_>>();
    match s {
        Seg2::Line { a, b } => (vec![*a, *b], None),
        Seg2::Arc { a, b, center, ccw } => {
            let (u, v) = (*a - *center, *b - *center);
            let t = u.cross(v).atan2(u.dot(v)).rem_euclid(TAU);
            let mut p = arc(u.y.atan2(u.x), if *ccw { t } else { t - TAU }, *center, u.norm());
            p[0] = *a;
            p[16] = *b;
            (p, Some((*center, u.norm(), *ccw)))
        }
        Seg2::Spline(p) => (p.clone(), None),
        Seg2::Circle { center, r, ccw } => (arc(0.0, TAU, *center, *r), Some((*center, *r, *ccw))),
        Seg2::Ellipse { center, a, b } => ((0..=16).map(|i| { let (s, k) = (TAU * i as f64 / 16.0).sin_cos(); *center + *a * k + *b * s }).collect(), None),
    }
}

/// How the outline turns between two pieces, with the material on its left.
fn bend(a: &Seg2, b: &Seg2) -> Bend {
    let (p, q) = (trace(a).0, trace(b).0);
    let (u, v) = (p[p.len() - 1] - p[p.len() - 2], q[1] - q[0]);
    let turn = u.cross(v).atan2(u.dot(v));
    // Arcs are traced in 16 chords, so a tangent join turns by up to 1/16 of pi.
    if turn.abs() < 0.2 { Bend::Smooth } else if turn > 0.0 { Bend::Convex } else { Bend::Concave }
}

fn prism(cx: &Ctx, p: &Profile, dir: Vec3, log: u128) -> Solid {
    let w = |q: kern_math::Point2| p.frame.to_world(Vec3::new(q.x, q.y, 0.0));
    let area = crate::shape::signed_area(&p.outer) + p.holes.iter().map(|h| crate::shape::signed_area(h)).sum::<f64>();
    let height = dir.dot(p.frame.z());
    let up = if height > 0.0 { p.frame.z() } else { -p.frame.z() };
    let base: Vec<Point3> = p.outer.iter().flat_map(|s| trace(s).0).map(w).collect();
    let bottom = Aabb3::from_points(base.iter().copied());
    let top = Aabb3::from_points(base.iter().map(|q| *q + dir));
    let mut faces = vec![flat(cx, 0, -up, bottom, p.frame.origin(), area), flat(cx, 1, up, top, p.frame.origin() + dir, area)];
    let mut edges = vec![];
    for (k, l) in std::iter::once(&p.outer).chain(&p.holes).enumerate() {
        let first = faces.len();
        for (i, s) in l.iter().enumerate() {
            let (pts, arc) = trace(s);
            let (a, b) = (w(pts[0]), w(pts[pts.len() - 1]));
            let bounds = Aabb3::from_points(pts.iter().flat_map(|q| [w(*q), w(*q) + dir]));
            let f = faces.len();
            let len: f64 = pts.windows(2).map(|x| x[0].dist(x[1])).sum();
            let whole = matches!(s, Seg2::Circle { .. } | Seg2::Ellipse { .. });
            match (s, arc) {
                (Seg2::Line { .. }, _) => faces.push(flat(cx, 2 + f, (b - a).cross(dir).normalized().unwrap_or(up) * if height > 0.0 { 1.0 } else { -1.0 }, bounds, a, len * dir.norm())),
                (_, Some((c, r, ccw))) => {
                    let bounds = if whole { circle_box(w(c), up, r).union(circle_box(w(c) + dir, up, r)) } else { bounds };
                    faces.push(curved(cx, 2 + f, FaceKind::Cylinder { axis: up, r }, bounds, if whole { TAU * r } else { len } * height.abs(), ccw));
                }
                _ => faces.push(curved(cx, 2 + f, FaceKind::Other, bounds, len * height.abs(), k == 0)),
            }
            for (j, off) in [Vec3::ZERO, dir].into_iter().enumerate() {
                let role = edges.len();
                let mut e = match (s, arc) {
                    (Seg2::Line { .. }, _) => line(cx, role, a + off, b + off, [f, j]),
                    (_, Some((c, r, _))) if whole => circle(cx, role, w(c) + off, up, r, [f, j]),
                    (_, Some((c, r, _))) => EdgeInfo { bounds: Aabb3::from_points(pts.iter().map(|q| w(*q) + off)), len, mid: w(pts[8]) + off, ..circle(cx, role, w(c) + off, up, r, [f, j]) },
                    _ => EdgeInfo { kind: EdgeKind::Other, bounds: Aabb3::from_points(pts.iter().map(|q| w(*q) + off)), len, ..line(cx, role, a + off, w(pts[pts.len() / 2]) + off, [f, j]) },
                };
                e.inner = k > 0;
                edges.push(e);
            }
            if !whole {
                let before = if i == 0 { first + l.len() - 1 } else { f - 1 };
                let mut e = line(cx, edges.len(), a, a + dir, [before, f]);
                e.bend = bend(&l[(i + l.len() - 1) % l.len()], s);
                edges.push(e);
            }
        }
    }
    solid(area * height.abs(), faces, edges, log)
}

fn clip(b: &Aabb3, to: &Aabb3) -> Option<Aabb3> {
    let c = Aabb3 { min: b.min.max(to.min), max: b.max.min(to.max) };
    (c.min.x <= c.max.x && c.min.y <= c.max.y && c.min.z <= c.max.z).then_some(c)
}
fn box_volume(b: &Aabb3) -> f64 { let s = b.size(); s.x * s.y * s.z }

/// Appends the parts of `b` for which `keep` gives a new box.
fn append(out: &mut Solid, b: &Solid, invert: bool, keep: &dyn Fn(&Aabb3, bool) -> Option<Aabb3>) {
    let mut place = vec![usize::MAX; b.faces.len()];
    for (i, f) in b.faces.iter().enumerate() {
        let Some(bounds) = keep(&f.bounds, matches!(f.kind, FaceKind::Flat { .. })) else { continue };
        place[i] = out.faces.len();
        let mut g = FaceInfo { bounds, mid: f.mid + (bounds.center() - f.bounds.center()), ..f.clone() };
        if invert {
            if let FaceKind::Flat { normal } = &mut g.kind { *normal = -*normal; }
            g.convex = g.convex.map(|c| !c);
        }
        out.faces.push(g);
    }
    for e in &b.edges {
        // An edge of a removed cap now borders the other body, here simply its first face.
        let faces = e.faces.map(|f| place[f]);
        if faces == [usize::MAX; 2] { continue; }
        let Some(bounds) = keep(&e.bounds, false) else { continue };
        let shift = bounds.center() - e.bounds.center();
        let mut g = EdgeInfo { bounds, mid: e.mid + shift, faces: faces.map(|f| if f == usize::MAX { 0 } else { f }), ..e.clone() };
        if let EdgeKind::Circle { center, .. } = &mut g.kind { *center += shift; }
        if let EdgeKind::Line { .. } = g.kind { g.len = bounds.size().norm(); }
        if invert && faces.contains(&usize::MAX) { g.inner = true; }
        out.edges.push(g);
    }
}

impl Kernel for Recorder {
    type Body = Solid;

    fn cuboid(&self, cx: &Ctx, frame: &Frame, size: Vec3) -> KResult<Solid> {
        self.op(cx, || {
            let c = |x: f64, y: f64| kern_math::Point2::new(x, y);
            let p = [c(0.0, 0.0), c(size.x, 0.0), c(size.x, size.y), c(0.0, size.y)];
            let outer = (0..4).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
            Ok(prism(cx, &Profile { frame: *frame, outer, holes: vec![] }, frame.z() * size.z, log(cx, "box", (frame, size), &[])))
        })
    }
    fn cylinder(&self, cx: &Ctx, frame: &Frame, r: f64, h: f64) -> KResult<Solid> {
        self.op(cx, || {
            let outer = vec![Seg2::Circle { center: kern_math::Point2::ZERO, r, ccw: true }];
            Ok(prism(cx, &Profile { frame: *frame, outer, holes: vec![] }, frame.z() * h, log(cx, "cylinder", (frame, r, h), &[])))
        })
    }
    fn cone(&self, cx: &Ctx, frame: &Frame, r1: f64, r2: f64, h: f64) -> KResult<Solid> {
        self.op(cx, || {
            let (o, z) = (frame.origin(), frame.z());
            let (a, b) = (circle_box(o, z, r1), circle_box(o + z * h, z, r2));
            let mut faces = vec![curved(cx, 0, FaceKind::Cone { axis: z, half_angle: ((r1 - r2).abs() / h).atan() }, a.union(b), PI * (r1 + r2) * h.hypot(r1 - r2), true)];
            let mut edges = vec![];
            for (r, c, n, bounds) in [(r1, o, -z, a), (r2, o + z * h, z, b)] {
                if r == 0.0 { continue; }
                faces.push(flat(cx, faces.len(), n, bounds, c, PI * r * r));
                edges.push(circle(cx, edges.len(), c, z, r, [0, faces.len() - 1]));
            }
            Ok(solid(PI * h * (r1 * r1 + r1 * r2 + r2 * r2) / 3.0, faces, edges, log(cx, "cone", (frame, r1, r2, h), &[])))
        })
    }
    fn sphere(&self, cx: &Ctx, frame: &Frame, r: f64) -> KResult<Solid> {
        self.op(cx, || {
            let d = Vec3::new(r, r, r);
            let b = Aabb3 { min: frame.origin() - d, max: frame.origin() + d };
            Ok(solid(4.0 / 3.0 * PI * r.powi(3), vec![curved(cx, 0, FaceKind::Sphere { r }, b, 4.0 * PI * r * r, true)], vec![], log(cx, "sphere", (frame, r), &[])))
        })
    }
    fn torus(&self, cx: &Ctx, frame: &Frame, major: f64, minor: f64) -> KResult<Solid> {
        self.op(cx, || {
            let b = circle_box(frame.origin(), frame.z(), major).inflate(minor);
            Ok(solid(2.0 * PI * PI * major * minor * minor, vec![curved(cx, 0, FaceKind::Torus { major, minor }, b, 4.0 * PI * PI * major * minor, true)], vec![], log(cx, "torus", (frame, major, minor), &[])))
        })
    }

    fn extrude(&self, cx: &Ctx, profile: &Profile, dir: Vec3) -> KResult<Solid> { self.op(cx, || Ok(prism(cx, profile, dir, log(cx, "extrude", (profile, dir), &[])))) }

    fn revolve(&self, cx: &Ctx, profile: &Profile, o: Point3, axis: Vec3, angle: f64) -> KResult<Solid> {
        self.op(cx, || {
            let w = |q: kern_math::Point2| profile.frame.to_world(Vec3::new(q.x, q.y, 0.0));
            // Height along the axis and signed distance from it.
            let side = axis.cross(profile.frame.z());
            let hr = |p: Point3| ((p - o).dot(axis), (p - o).dot(side));
            let all: Vec<(f64, f64)> = profile.outer.iter().flat_map(|s| trace(s).0).map(|q| hr(w(q))).collect();
            let (lo, hi) = all.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| (m.0.min(p.1), m.1.max(p.1)));
            if lo < -1e-7 && hi > 1e-7 { return Err(KernelError::failed("the shape crosses the axis").hint("keep all of it at x >= 0")); }
            let (mut faces, mut edges) = (vec![], vec![]);
            // Pappus: area times the way of the centroid, summed over a fan of triangles.
            let moment: f64 = all.windows(2).map(|p| (p[0].0 * p[1].1 - p[1].0 * p[0].1) * (p[0].1 + p[1].1) / 6.0).sum();
            for (i, s) in profile.outer.iter().enumerate() {
                let (pts, arc) = trace(s);
                let ((h1, r1), (h2, r2)) = (hr(w(pts[0])), hr(w(pts[pts.len() - 1])));
                let (r1, r2) = (r1.abs(), r2.abs());
                if r1.max(r2) < 1e-7 { continue; }
                let bounds = pts.iter().map(|q| { let (h, r) = hr(w(*q)); circle_box(o + axis * h, axis, r.abs()) }).fold(Aabb3::EMPTY, Aabb3::union);
                let f = faces.len();
                let area = angle * pts.windows(2).map(|p| p[0].dist(p[1]) * (hr(w(p[0])).1 + hr(w(p[1])).1).abs() / 2.0).sum::<f64>();
                faces.push(match (s, arc) {
                    (Seg2::Line { .. }, _) if (h1 - h2).abs() < 1e-9 => {
                        let mid = all.iter().map(|p| p.0).sum::<f64>() / all.len() as f64;
                        flat(cx, i, if h1 > mid { axis } else { -axis }, bounds, o + axis * h1, area)
                    }
                    (Seg2::Line { .. }, _) if (r1 - r2).abs() < 1e-9 => curved(cx, i, FaceKind::Cylinder { axis, r: r1 }, bounds, area, r1 >= hi.abs().max(lo.abs()) - 1e-9),
                    (Seg2::Line { .. }, _) => curved(cx, i, FaceKind::Cone { axis, half_angle: ((r1 - r2) / (h1 - h2)).abs().atan() }, bounds, area, true),
                    (_, Some((c, r, _))) if hr(w(c)).1.abs() > 1e-7 => curved(cx, i, FaceKind::Torus { major: hr(w(c)).1.abs(), minor: r }, bounds, area, true),
                    (_, Some((_, r, _))) => curved(cx, i, FaceKind::Sphere { r }, bounds, area, true),
                    _ => curved(cx, i, FaceKind::Other, bounds, area, true),
                });
                if r1 > 1e-7 && profile.outer.len() > 1 {
                    let mut e = circle(cx, edges.len(), o + axis * h1, axis, r1, [f, f.saturating_sub(1)]);
                    if angle < TAU { e.len = angle * r1; }
                    e.bend = bend(&profile.outer[(i + profile.outer.len() - 1) % profile.outer.len()], s);
                    edges.push(e);
                }
            }
            if angle < TAU {
                let b = Aabb3::from_points(profile.outer.iter().flat_map(|s| trace(s).0).map(w));
                let area = crate::shape::signed_area(&profile.outer);
                faces.push(flat(cx, faces.len(), profile.frame.z(), b, profile.frame.origin(), area));
            }
            Ok(solid((moment * angle).abs(), faces, edges, log(cx, "revolve", (profile, o, axis, angle), &[])))
        })
    }

    fn sweep(&self, cx: &Ctx, profile: &Profile, path: &Path) -> KResult<Solid> {
        self.op(cx, || {
            let area = crate::shape::signed_area(&profile.outer) + profile.holes.iter().map(|h| crate::shape::signed_area(h)).sum::<f64>();
            let mut pts = vec![];
            for s in &path.segs {
                match s {
                    Seg3::Line { a, b } => pts.extend([*a, *b]),
                    Seg3::Arc { a, mid, b } => pts.extend([*a, *mid, *b]),
                    Seg3::Spline(p) => pts.extend(p),
                    Seg3::Helix { frame, r, pitch, turns } => pts.extend((0..=64).map(|i| { let t = TAU * turns * i as f64 / 64.0; frame.to_world(Vec3::new(r * t.cos(), r * t.sin(), pitch * t / TAU)) })),
                }
            }
            let len: f64 = pts.windows(2).map(|p| p[0].dist(p[1])).sum();
            let reach = profile.outer.iter().flat_map(|s| trace(s).0).map(|q| q.x.hypot(q.y)).fold(0.0, f64::max);
            let b = Aabb3::from_points(pts.iter().copied()).inflate(reach);
            let faces = vec![curved(cx, 0, FaceKind::Other, b, len, true), flat(cx, 1, -profile.frame.z(), Aabb3::from_points([pts[0]]), pts[0], area), flat(cx, 2, profile.frame.z(), Aabb3::from_points([pts[pts.len() - 1]]), pts[pts.len() - 1], area)];
            Ok(solid(area * len, faces, vec![], log(cx, "sweep", (profile, path), &[])))
        })
    }

    fn loft(&self, cx: &Ctx, profiles: &[Profile], ruled: bool) -> KResult<Solid> {
        self.op(cx, || {
            let area = |p: &Profile| crate::shape::signed_area(&p.outer);
            let bounds = |p: &Profile| Aabb3::from_points(p.outer.iter().flat_map(|s| trace(s).0).map(|q| p.frame.to_world(Vec3::new(q.x, q.y, 0.0))));
            let volume = profiles.windows(2).map(|w| { let h = (w[1].frame.origin() - w[0].frame.origin()).norm(); let (a, b) = (area(&w[0]), area(&w[1])); h * (a + b + (a * b).sqrt()) / 3.0 }).sum();
            let (a, z) = (&profiles[0], &profiles[profiles.len() - 1]);
            let all = profiles.iter().map(bounds).fold(Aabb3::EMPTY, Aabb3::union);
            let faces = vec![curved(cx, 0, FaceKind::Other, all, 0.0, true), flat(cx, 1, -a.frame.z(), bounds(a), a.frame.origin(), area(a)), flat(cx, 2, z.frame.z(), bounds(z), z.frame.origin(), area(z))];
            Ok(solid(volume, faces, vec![], log(cx, "loft", (profiles, ruled), &[])))
        })
    }

    fn boolean(&self, cx: &Ctx, op: BoolOp, targets: &[&Solid], tools: &[&Solid]) -> KResult<Vec<Solid>> {
        self.op(cx, || {
            let all: Vec<&Solid> = targets.iter().chain(tools).copied().collect();
            let tag = log(cx, "boolean", (op, targets.len()), &all);
            let part = |i: usize, mut s: Solid| { let mut h = Hasher::new("part"); h.u128(tag).u64(i as u64); s.log = h.finish(); s };
            match op {
                BoolOp::Union => {
                    // Bodies whose boxes touch, directly or through others, become one.
                    let mut groups: Vec<(Aabb3, Vec<usize>)> = vec![];
                    for (i, s) in all.iter().enumerate() {
                        let mut g = (s.bounds, vec![i]);
                        groups.retain(|o| { let hit = o.0.intersects(&g.0); if hit { g.0 = g.0.union(o.0); g.1.extend(&o.1); } !hit });
                        groups.push(g);
                    }
                    for g in &mut groups { g.1.sort_unstable(); }
                    groups.sort_by_key(|g| g.1[0]);
                    Ok(groups.into_iter().enumerate().map(|(i, (bounds, v))| {
                        let mut out = all[v[0]].clone();
                        for k in &v[1..] {
                            let base: Vec<Aabb3> = out.faces.iter().filter(|f| matches!(f.kind, FaceKind::Flat { .. })).map(|f| f.bounds).collect();
                            let on = |b: &Aabb3| base.iter().any(|f| f.contains(b.min) && f.contains(b.max));
                            let n = out.edges.len();
                            append(&mut out, all[*k], false, &|b, cap| (!cap || !on(b)).then_some(*b));
                            for e in &mut out.edges[n..] { if on(&e.bounds) { e.bend = Bend::Concave; e.origin = origin(cx, 0); } }
                            out.volume += all[*k].volume;
                        }
                        out.bounds = bounds;
                        part(i, out)
                    }).collect())
                }
                BoolOp::Difference => Ok(targets.iter().enumerate().filter_map(|(i, t)| {
                    let mut out = (*t).clone();
                    for tool in tools {
                        let Some(common) = clip(&tool.bounds, &t.bounds) else { continue };
                        out.volume -= tool.volume * (box_volume(&common) / box_volume(&tool.bounds)).min(1.0);
                        let limit = t.bounds;
                        let skin: Vec<Aabb3> = t.faces.iter().filter(|f| matches!(f.kind, FaceKind::Flat { .. })).map(|f| f.bounds).collect();
                        append(&mut out, tool, true, &|b, cap| {
                            let c = clip(b, &limit)?;
                            // A cap of the tool on the skin of the part cuts nothing.
                            let level = |lo: f64, hi: f64, a: f64, z: f64| (hi - lo).abs() < 1e-9 && ((lo - a).abs() < 1e-9 || (lo - z).abs() < 1e-9);
                            if cap && (skin.iter().any(|f| f.contains(b.min) && f.contains(b.max)) || level(b.min.x, b.max.x, limit.min.x, limit.max.x) || level(b.min.y, b.max.y, limit.min.y, limit.max.y) || level(b.min.z, b.max.z, limit.min.z, limit.max.z)) { return None; }
                            Some(c)
                        });
                        // Rims beyond the part move onto its skin.
                        let n = out.edges.len();
                        for e in &tool.edges {
                            if clip(&e.bounds, &limit).is_some() { continue; }
                            let (a, b) = (e.bounds.min, e.bounds.max);
                            let q = Vec3::new(a.x.clamp(limit.min.x, limit.max.x), a.y.clamp(limit.min.y, limit.max.y), a.z.clamp(limit.min.z, limit.max.z));
                            if let EdgeKind::Circle { center, .. } = e.kind && (b - a).z.abs() < 1e-9 && q.x == a.x && q.y == a.y {
                                let shift = Vec3::new(0.0, 0.0, q.z - a.z);
                                let face = out.faces.iter().rposition(|f| f.origin == tool.faces[e.faces[0]].origin).unwrap_or(0);
                                let mut g = EdgeInfo { bounds: Aabb3 { min: a + shift, max: b + shift }, mid: e.mid + shift, inner: true, faces: [face, 0], ..e.clone() };
                                if let EdgeKind::Circle { center: c, .. } = &mut g.kind { *c = center + shift; }
                                out.edges.push(g);
                            }
                        }
                        for e in &mut out.edges[n..] { e.origin = origin(cx, 0); }
                    }
                    (out.volume > 1e-9).then(|| part(i, out))
                }).collect()),
                BoolOp::Intersection => {
                    let mut out = vec![];
                    for t in targets {
                        for u in tools {
                            let Some(c) = clip(&t.bounds, &u.bounds).filter(|c| box_volume(c) > 0.0) else { continue };
                            let mut s = (*t).clone();
                            s.volume = (t.volume * box_volume(&c) / box_volume(&t.bounds)).min(u.volume * box_volume(&c) / box_volume(&u.bounds));
                            s.bounds = c;
                            s.faces.clear();
                            s.edges.clear();
                            append(&mut s, t, false, &|b, _| clip(b, &c));
                            let level: Vec<Aabb3> = s.faces.iter().filter(|f| matches!(f.kind, FaceKind::Flat { .. })).map(|f| f.bounds).collect();
                            append(&mut s, u, false, &|b, cap| clip(b, &c).filter(|b| !cap || !level.iter().any(|f| f.min.z == f.max.z && f.min.z == b.min.z && b.min.z == b.max.z)));
                            out.push(part(out.len(), s));
                        }
                    }
                    Ok(out)
                }
            }
        })
    }

    fn section(&self, cx: &Ctx, body: &Solid, plane: &Frame) -> KResult<Vec<Solid>> {
        self.op(cx, || {
            let c = body.bounds.center();
            let h = (0..8).map(|i| Vec3::new(if i & 1 == 0 { body.bounds.min.x } else { body.bounds.max.x }, if i & 2 == 0 { body.bounds.min.y } else { body.bounds.max.y }, if i & 4 == 0 { body.bounds.min.z } else { body.bounds.max.z })).map(|p| (p - plane.origin()).dot(plane.z())).fold((f64::INFINITY, f64::NEG_INFINITY), |m, d| (m.0.min(d), m.1.max(d)));
            if h.0 > 0.0 || h.1 < 0.0 { return Ok(vec![]); }
            let area = body.volume / (h.1 - h.0).max(1e-9);
            let at = c - plane.z() * (c - plane.origin()).dot(plane.z());
            let n = plane.z();
            let d = body.bounds.size() * 0.5;
            let half = Vec3::new(d.x * (1.0 - n.x.abs()), d.y * (1.0 - n.y.abs()), d.z * (1.0 - n.z.abs()));
            Ok(vec![solid(0.0, vec![flat(cx, 0, n, Aabb3 { min: at - half, max: at + half }, at, area)], vec![], log(cx, "section", plane, &[body]))])
        })
    }

    fn fillet(&self, cx: &Ctx, body: &Solid, edges: &[(usize, f64)]) -> KResult<Solid> {
        self.op(cx, || {
            let mut out = body.clone();
            for (i, r) in edges {
                let e = body.edges[*i].clone();
                if *r > e.len / 2.0 { return Err(KernelError::failed(format!("radius {} is too large for an edge {} long", crate::diag::num(*r), crate::diag::num(e.len))).hint(format!("use r of at most {}", crate::diag::num(crate::diag::below(e.len / 2.0))))); }
                let axis = if let EdgeKind::Line { dir } = e.kind { dir } else { Vec3::Z };
                let kind = match e.kind { EdgeKind::Circle { r: major, .. } => FaceKind::Torus { major, minor: *r }, _ => FaceKind::Cylinder { axis, r: *r } };
                let f = out.faces.len();
                out.faces.push(curved(cx, f, kind, e.bounds, e.len * r * PI / 2.0, e.bend != Bend::Concave));
                if e.bend != Bend::Smooth { out.volume -= (1.0 - PI / 4.0) * r * r * e.len * if e.bend == Bend::Concave { -1.0 } else { 1.0 }; }
                out.edges[*i] = EdgeInfo { bend: Bend::Smooth, faces: [e.faces[0], f], origin: origin(cx, *i), ..e };
            }
            out.log = log(cx, "fillet", edges, &[body]);
            Ok(out)
        })
    }
    fn chamfer(&self, cx: &Ctx, body: &Solid, edges: &[(usize, Chamfer)]) -> KResult<Solid> {
        self.op(cx, || {
            let mut out = body.clone();
            for (i, c) in edges {
                let e = body.edges[*i].clone();
                if c.d1.max(c.d2) >= e.len { return Err(KernelError::failed(format!("size {} is too large for an edge {} long", crate::diag::num(c.d1.max(c.d2)), crate::diag::num(e.len)))); }
                let f = out.faces.len();
                out.faces.push(match e.kind {
                    EdgeKind::Circle { axis, .. } => curved(cx, f, FaceKind::Cone { axis, half_angle: c.d1.atan2(c.d2) }, e.bounds, e.len * c.d1.hypot(c.d2), true),
                    _ => flat(cx, f, Vec3::new(1.0, 1.0, 1.0) / 3f64.sqrt(), e.bounds, e.mid, e.len * c.d1.hypot(c.d2)),
                });
                out.volume -= c.d1 * c.d2 / 2.0 * e.len;
                out.edges[*i] = EdgeInfo { faces: [e.faces[0], f], origin: origin(cx, *i), ..e };
            }
            out.log = log(cx, "chamfer", edges, &[body]);
            Ok(out)
        })
    }
    fn shell(&self, cx: &Ctx, body: &Solid, open: &[usize], thickness: f64) -> KResult<Solid> {
        self.op(cx, || {
            let s = body.bounds.size();
            if 2.0 * thickness >= s.x.min(s.y).min(s.z) { return Err(KernelError::failed(format!("walls of {} fill the body", crate::diag::num(thickness))).hint("use a thinner wall")); }
            let mut out = body.clone();
            let area: f64 = body.faces.iter().enumerate().filter(|(i, _)| !open.contains(i)).map(|(_, f)| f.area).sum();
            out.volume = (area * thickness).min(body.volume);
            for (i, f) in body.faces.iter().enumerate() {
                if open.contains(&i) { continue; }
                let kind = if let FaceKind::Flat { normal } = f.kind { FaceKind::Flat { normal: -normal } } else { f.kind };
                let shift = if let FaceKind::Flat { normal } = f.kind { normal * -thickness } else { Vec3::ZERO };
                out.faces.push(FaceInfo { kind, bounds: Aabb3 { min: f.bounds.min + shift, max: f.bounds.max + shift }, mid: f.mid + shift, convex: f.convex.map(|c| !c), origin: origin(cx, i), ..f.clone() });
            }
            out.log = log(cx, "shell", (open, thickness), &[body]);
            Ok(out)
        })
    }
    fn offset(&self, cx: &Ctx, body: &Solid, d: f64) -> KResult<Solid> {
        self.op(cx, || {
            let s = body.bounds.size();
            if s.x.min(s.y).min(s.z) + 2.0 * d <= 0.0 { return Err(KernelError::failed("nothing is left after the offset").hint("shrink by less")); }
            let mut out = body.clone();
            out.volume += out.faces.iter().map(|f| f.area).sum::<f64>() * d;
            out.bounds = out.bounds.inflate(d);
            for f in &mut out.faces { if let FaceKind::Flat { normal } = f.kind { let m = normal * d; f.mid += m; f.bounds = Aabb3 { min: f.bounds.min + m, max: f.bounds.max + m }; } }
            out.log = log(cx, "offset", d, &[body]);
            Ok(out)
        })
    }
    fn draft(&self, cx: &Ctx, body: &Solid, faces: &[usize], neutral: &Frame, angle: f64) -> KResult<Solid> {
        self.op(cx, || {
            let mut out = body.clone();
            for i in faces {
                if !matches!(out.faces[*i].kind, FaceKind::Flat { .. } | FaceKind::Cylinder { .. }) { return Err(KernelError::unsupported("draft of this kind of face").hint("select flat or round faces")); }
                out.faces[*i].also.push(cx.feature);
            }
            for e in &mut out.edges { if e.faces.iter().any(|f| faces.contains(f)) { e.also.push(cx.feature); } }
            out.log = log(cx, "draft", (faces, neutral, angle), &[body]);
            Ok(out)
        })
    }

    fn transform(&self, cx: &Ctx, body: &Solid, t: &Transform, relabel: &[(u32, u32)]) -> KResult<Solid> {
        self.op(cx, || {
            let k = t.scale();
            let new = |o: Origin| match relabel.binary_search_by_key(&o.feature, |p| p.0) { Ok(i) => Ok(Origin { feature: relabel[i].1, ..o }), Err(_) => Err(KernelError::failed(format!("feature {} is not in the relabel table", o.feature))) };
            let beside = |a: &[u32]| a.iter().map(|f| new(Origin { feature: *f, role: 0 }).map(|o| o.feature)).collect::<KResult<Vec<u32>>>();
            let turn = |b: &Aabb3| {
                let c = |i: usize| t.point(Vec3::new(if i & 1 == 0 { b.min.x } else { b.max.x }, if i & 2 == 0 { b.min.y } else { b.max.y }, if i & 4 == 0 { b.min.z } else { b.max.z }));
                Aabb3::from_points((0..8).map(c))
            };
            let mut out = body.clone();
            for f in &mut out.faces {
                f.kind = match f.kind {
                    FaceKind::Flat { normal } => FaceKind::Flat { normal: t.direction(normal) },
                    FaceKind::Cylinder { axis, r } => FaceKind::Cylinder { axis: t.direction(axis), r: r * k },
                    FaceKind::Cone { axis, half_angle } => FaceKind::Cone { axis: t.direction(axis), half_angle },
                    FaceKind::Sphere { r } => FaceKind::Sphere { r: r * k },
                    FaceKind::Torus { major, minor } => FaceKind::Torus { major: major * k, minor: minor * k },
                    FaceKind::Other => FaceKind::Other,
                };
                f.bounds = turn(&f.bounds);
                f.mid = t.point(f.mid);
                f.area *= k * k;
                f.origin = new(f.origin)?;
                f.also = beside(&f.also)?;
            }
            for e in &mut out.edges {
                e.kind = match e.kind {
                    EdgeKind::Line { dir } => EdgeKind::Line { dir: t.direction(dir) },
                    EdgeKind::Circle { center, axis, r } => EdgeKind::Circle { center: t.point(center), axis: t.direction(axis), r: r * k },
                    EdgeKind::Other => EdgeKind::Other,
                };
                e.bounds = match e.kind { EdgeKind::Circle { center, axis, r } if (e.len - TAU * r / k).abs() < 1e-9 => circle_box(center, axis, r), _ => turn(&e.bounds) };
                e.mid = t.point(e.mid);
                e.len *= k;
                e.origin = new(e.origin)?;
                e.also = beside(&e.also)?;
            }
            out.volume *= k * k * k;
            out.bounds = turn(&body.bounds);
            out.log = log(cx, "transform", (t, relabel), &[body]);
            Ok(out)
        })
    }

    fn faces(&self, body: &Solid) -> KResult<Vec<FaceInfo>> { Ok(body.faces.clone()) }
    fn edges(&self, body: &Solid) -> KResult<Vec<EdgeInfo>> { Ok(body.edges.clone()) }
    fn mass(&self, body: &Solid) -> KResult<Mass> { Ok(Mass { volume: body.volume, area: body.faces.iter().map(|f| f.area).sum(), center: body.bounds.center() }) }
    fn bounds(&self, body: &Solid) -> KResult<Aabb3> { Ok(body.bounds) }
    fn distance(&self, cx: &Ctx, a: &Solid, b: &Solid) -> KResult<f64> {
        self.op(cx, || {
            let gap = |amin: f64, amax: f64, bmin: f64, bmax: f64| (bmin - amax).max(amin - bmax).max(0.0);
            let (p, q) = (a.bounds, b.bounds);
            Ok(Vec3::new(gap(p.min.x, p.max.x, q.min.x, q.max.x), gap(p.min.y, p.max.y, q.min.y, q.max.y), gap(p.min.z, p.max.z, q.min.z, q.max.z)).norm())
        })
    }
    fn contains(&self, body: &Solid, p: Point3) -> KResult<bool> { Ok(body.bounds.contains(p)) }
    fn check(&self, body: &Solid) -> KResult<Vec<String>> { Ok(if body.volume >= 0.0 { vec![] } else { vec!["negative volume".into()] }) }

    fn write(&self, cx: &Ctx, format: Format, parts: &[Part<'_, Solid>]) -> KResult<Vec<u8>> {
        self.op(cx, || {
            let mut s = format!("{format:?}\n");
            for p in parts { for b in p.bodies { s += &format!("{} {:032x}\n", p.name, b.log); } }
            Ok(s.into_bytes())
        })
    }
    /// The bytes are the size of a box, as text: `10 20 30`.
    fn read(&self, cx: &Ctx, bytes: &[u8]) -> KResult<Vec<Solid>> {
        let n: Vec<f64> = String::from_utf8_lossy(bytes).split_whitespace().filter_map(|w| w.parse().ok()).collect();
        let [x, y, z] = n[..] else { return Err(KernelError::failed("not a file of this test kernel")) };
        self.cuboid(cx, &Frame::WORLD, Vec3::new(x, y, z)).map(|b| vec![b])
    }
    fn size(&self, body: &Solid) -> usize { 100 + body.faces.len() * 160 + body.edges.len() * 200 }
}
