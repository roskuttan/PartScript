//! Plane outlines and sweep paths: built here, exactly, before the kernel sees them.
use crate::diag::point;
use crate::kernel::{Path, Profile, Seg2, Seg3};
use crate::trim::{self, Cut};
use kern_math::{Frame, Point2, Point3, Transform, Vec2, Vec3, tol};
use std::f64::consts::TAU;

/// An error message and its fix.
pub type Bad = (String, String);
pub fn bad<T>(m: impl Into<String>, f: impl Into<String>) -> Result<T, Bad> { Err((m.into(), f.into())) }

/// One entry of `poly(...)` or `path(...)`.
#[derive(Clone, Debug, PartialEq)]
pub enum Elem {
    Point(Vec3),
    /// From the previous point through `mid` to `end`.
    Arc { mid: Vec3, end: Vec3 },
    /// From the previous point to `end` with this radius: counter-clockwise if positive,
    /// never more than half a circle. In a path only the radius that goes on smoothly will do.
    ArcRadius { end: Vec3, r: f64 },
    /// From the previous point to this one, in the direction in which the piece before ends.
    Smooth(Vec3),
    /// From the previous point through all of these.
    Spline(Vec<Vec3>),
}

const MIDDLE: &str = "give the arc a middle point too: arc([middle],[end])";

fn xy(p: Vec3) -> Point2 { Point2::new(p.x, p.y) }
pub fn show(p: Point2) -> String { format!("[{},{}]", crate::diag::num(p.x), crate::diag::num(p.y)) }

/// Centre of the circle through three points, from the perpendicular bisectors.
fn circumcentre(a: Point2, b: Point2, c: Point2) -> Option<Point2> {
    let (u, v) = (b - a, c - a);
    let d = 2.0 * u.cross(v);
    // Flatter than 1e-9 of its size: the radius would be unusable.
    if d.abs() <= 1e-9 * u.norm() * v.norm() { return None; }
    let (uu, vv) = (u.norm2(), v.norm2());
    Some(a + Vec2::new(v.y * uu - u.y * vv, u.x * vv - v.x * uu) / d)
}

/// `None` for a whole circle or ellipse.
pub fn seg_ends(s: &Seg2) -> Option<(Point2, Point2)> {
    match s {
        Seg2::Line { a, b } | Seg2::Arc { a, b, .. } => Some((*a, *b)),
        Seg2::Spline(p) => Some((p[0], p[p.len() - 1])),
        Seg2::Circle { .. } | Seg2::Ellipse { .. } => None,
    }
}

/// Counter-clockwise angle swept from `a` to `b` about `c`, in `(0, 2pi]`.
pub fn sweep_ccw(a: Point2, b: Point2, c: Point2) -> f64 {
    let (u, v) = (a - c, b - c);
    let t = u.cross(v).atan2(u.dot(v));
    if t <= 0.0 { t + TAU } else { t }
}

/// Signed area by Green's theorem; a spline counts as its polygon, which is enough for the
/// direction of any loop that does not cross itself.
pub fn signed_area(l: &[Seg2]) -> f64 {
    l.iter().map(|s| match s {
        Seg2::Line { a, b } => 0.5 * a.cross(*b),
        Seg2::Arc { a, b, center, ccw } => {
            let t = if *ccw { sweep_ccw(*a, *b, *center) } else { -sweep_ccw(*b, *a, *center) };
            0.5 * (a.dist(*center).powi(2) * t + center.cross(*b - *a))
        }
        Seg2::Spline(p) => p.windows(2).map(|w| 0.5 * w[0].cross(w[1])).sum(),
        Seg2::Circle { r, ccw, .. } => 0.5 * TAU * r * r * if *ccw { 1.0 } else { -1.0 },
        Seg2::Ellipse { a, b, .. } => 0.5 * TAU * a.cross(*b),
    }).sum()
}

pub fn reversed(l: &[Seg2]) -> Vec<Seg2> {
    l.iter().rev().map(|s| match s {
        Seg2::Line { a, b } => Seg2::Line { a: *b, b: *a },
        Seg2::Arc { a, b, center, ccw } => Seg2::Arc { a: *b, b: *a, center: *center, ccw: !ccw },
        Seg2::Spline(p) => Seg2::Spline(p.iter().rev().copied().collect()),
        Seg2::Circle { center, r, ccw } => Seg2::Circle { center: *center, r: *r, ccw: !ccw },
        Seg2::Ellipse { center, a, b } => Seg2::Ellipse { center: *center, a: *a, b: -*b },
    }).collect()
}

fn oriented(l: Vec<Seg2>, ccw: bool) -> Vec<Seg2> { if (signed_area(&l) > 0.0) == ccw { l } else { reversed(&l) } }

/// Applies `x -> m(x)`, a similarity of the plane that scales by `k` and mirrors if `flip`.
fn map_loop(l: &[Seg2], m: &dyn Fn(Point2) -> Point2, k: f64, flip: bool) -> Vec<Seg2> {
    let o = m(Point2::ZERO);
    l.iter().map(|s| match s {
        Seg2::Line { a, b } => Seg2::Line { a: m(*a), b: m(*b) },
        Seg2::Arc { a, b, center, ccw } => Seg2::Arc { a: m(*a), b: m(*b), center: m(*center), ccw: *ccw != flip },
        Seg2::Spline(p) => Seg2::Spline(p.iter().map(|p| m(*p)).collect()),
        Seg2::Circle { center, r, ccw } => Seg2::Circle { center: m(*center), r: r * k, ccw: *ccw != flip },
        Seg2::Ellipse { center, a, b } => Seg2::Ellipse { center: m(*center), a: m(*a) - o, b: m(*b) - o },
    }).collect()
}

fn flat(outer: Vec<Seg2>) -> Profile { Profile { frame: Frame::WORLD, outer: oriented(outer, true), holes: vec![] } }

pub fn positive(what: &str, x: f64) -> Result<f64, Bad> {
    if x > tol::LINEAR && x <= tol::MAX_COORD { return Ok(x); }
    if x > tol::MAX_COORD { return bad(format!("{what} is {}, over the limit of 1e6 mm", crate::diag::num(x)), "use mm"); }
    bad(format!("{what} is {}, but must be positive", crate::diag::num(x)), format!("give a positive {what}"))
}

pub fn circle(r: f64) -> Result<Profile, Bad> { Ok(flat(vec![Seg2::Circle { center: Point2::ZERO, r: positive("radius", r)?, ccw: true }])) }

pub fn ellipse(rx: f64, ry: f64) -> Result<Profile, Bad> {
    let (rx, ry) = (positive("rx", rx)?, positive("ry", ry)?);
    if (rx - ry).abs() < tol::LINEAR { return circle(rx); }
    Ok(flat(vec![Seg2::Ellipse { center: Point2::ZERO, a: Vec2::new(rx, 0.0), b: Vec2::new(0.0, ry) }]))
}

pub fn rect(w: f64, h: f64, r: f64) -> Result<Profile, Bad> {
    let (x, y) = (positive("width", w)? / 2.0, positive("height", h)? / 2.0);
    poly(&[[-x, -y], [x, -y], [x, y], [-x, y]].map(|p| Elem::Point(Vec3::new(p[0], p[1], 0.0))), r)
}

/// A rectangle whose short sides are half circles.
pub fn slot(w: f64, h: f64) -> Result<Profile, Bad> { rect(w, h, w.min(h) / 2.0) }

/// The first corner is on the x axis. `r` reaches the corners.
pub fn ngon(n: usize, r: f64) -> Result<Profile, Bad> {
    let r = positive("radius", r)?;
    let p: Vec<Elem> = (0..n).map(|i| { let (s, c) = (TAU * i as f64 / n as f64).sin_cos(); Elem::Point(Vec3::new(r * c, r * s, 0.0)) }).collect();
    poly(&p, 0.0)
}

/// A closed outline; `r` rounds every corner.
pub fn poly(items: &[Elem], r: f64) -> Result<Profile, Bad> {
    if r < 0.0 { return bad("the corner radius is negative", "give a positive r"); }
    let Some(Elem::Point(first)) = items.first() else { return bad("an outline must start with a point", "poly([x,y], arc(...), ...)") };
    let first = xy(*first);
    let mut segs: Vec<Seg2> = vec![];
    let mut at = first;
    for e in items[1..].iter().chain([&Elem::Point(Vec3::new(first.x, first.y, 0.0))]) {
        let end = match e {
            Elem::Point(p) => {
                // Repeating the first point at the end is harmless; the same goes for a closing arc.
                if xy(*p).dist(at) >= tol::LINEAR { segs.push(Seg2::Line { a: at, b: xy(*p) }); }
                else if !(segs.len() >= 2 && xy(*p) == first) { return bad(format!("point {} is given twice in a row", show(at)), "remove one"); }
                xy(*p)
            }
            Elem::Arc { mid, end } => {
                let (m, b) = (xy(*mid), xy(*end));
                let Some(c) = circumcentre(at, m, b) else { return bad(format!("the arc {} {} {} is straight", show(at), show(m), show(b)), "move the middle point off the line, or give only the end point") };
                segs.push(Seg2::Arc { a: at, b, center: c, ccw: (m - at).cross(b - m) > 0.0 });
                b
            }
            Elem::ArcRadius { end, r } => {
                let b = xy(*end);
                let half = at.dist(b) / 2.0;
                if half < tol::LINEAR { return bad("the arc ends where it starts", "move its end point"); }
                let h2 = r * r - half * half;
                // A half circle given with a rounded radius is still a half circle.
                if h2 < -tol::LINEAR * r.abs().max(1.0) { return bad(format!("an arc of radius {} cannot reach from {} to {}", crate::diag::num(r.abs()), show(at), show(b)), format!("use a radius of at least {}", crate::diag::num(half))); }
                let left = ((b - at) / (2.0 * half)).perp();
                segs.push(Seg2::Arc { a: at, b, center: at.lerp(b, 0.5) + left * (h2.max(0.0).sqrt() * r.signum()), ccw: *r > 0.0 });
                b
            }
            Elem::Smooth(end) => {
                let b = xy(*end);
                let Some((_, on)) = segs.last().filter(|s| !matches!(s, Seg2::Spline(_))).and_then(trim::headings) else { return no_heading(segs.is_empty()) };
                let (d, left) = (b - at, on.perp());
                bends(d.norm(), d.dot(on), d.dot(left).abs(), || (show(at), show(b)))?;
                let r = d.norm2() / (2.0 * d.dot(left));
                segs.push(Seg2::Arc { a: at, b, center: at + left * r, ccw: r > 0.0 });
                b
            }
            Elem::Spline(p) => {
                let mut v = vec![at];
                for q in p {
                    if xy(*q).dist(v[v.len() - 1]) < tol::LINEAR { return bad(format!("spline point {} is given twice in a row", show(xy(*q))), "remove one"); }
                    v.push(xy(*q));
                }
                let e = v[v.len() - 1];
                segs.push(Seg2::Spline(v));
                e
            }
        };
        at = end;
    }
    // Snap the closing point: it may differ from the first one by less than the tolerance.
    match segs.last_mut() {
        Some(Seg2::Line { b, .. } | Seg2::Arc { b, .. }) => *b = first,
        Some(Seg2::Spline(p)) => if let Some(e) = p.last_mut() { *e = first },
        _ => {}
    }
    let straight = segs.iter().all(|s| matches!(s, Seg2::Line { .. }));
    if segs.len() < if straight { 3 } else { 2 } && !matches!(segs.as_slice(), [Seg2::Spline(p)] if p.len() > 3) {
        return bad("the outline has too few points to enclose an area", "give at least 3 points");
    }
    let size = segs.iter().filter_map(seg_ends).map(|(a, _)| a.dist(first)).fold(0.0, f64::max);
    if signed_area(&segs).abs() <= tol::LINEAR * size.max(tol::LINEAR) { return bad("the outline encloses no area", "check the order of the points"); }
    let mut p = flat(segs);
    if r > tol::LINEAR {
        let l = vec![std::mem::take(&mut p.outer)];
        let c = trim::corners(&l);
        p.outer = trim::cut_all(&[l], &[c], Cut::Round(r))?.swap_remove(0).swap_remove(0);
    }
    Ok(p)
}

/// Why an arc has nothing to go on from smoothly.
fn no_heading<T>(first: bool) -> Result<T, Bad> { bad(if first { "arc([end]) goes on smoothly from the piece before, and there is none" } else { "after a spline the direction is not known exactly" }, MIDDLE) }

/// Whether an arc can lead to a point `len` away, `ahead` in the direction in which the piece
/// before ends and `aside` across it.
fn bends(len: f64, ahead: f64, aside: f64, ends: impl Fn() -> (String, String)) -> Result<(), Bad> {
    if len < tol::LINEAR { return bad("the arc ends where it starts", "move its end point"); }
    if aside > 1e-9 * len { return Ok(()); }
    let (a, b) = ends();
    if ahead > 0.0 { bad(format!("the arc from {a} to {b} is straight: its end lies straight ahead"), "write only the point") } else { bad(format!("no arc leads smoothly back from {a} to {b}"), MIDDLE) }
}

/// The outline and the holes of a shape in another frame of the same plane.
pub fn in_frame(p: &Profile, f: &Frame) -> Result<Vec<Vec<Seg2>>, Bad> {
    let g = p.frame;
    if g == *f { return Ok(std::iter::once(&p.outer).chain(&p.holes).cloned().collect()); }
    let off = f.to_local(g.origin());
    if f.z().cross(g.z()).norm() > 1e-9 || off.z.abs() > tol::LINEAR { return bad("the two shapes are in different planes", "place both the same way, or extrude first and combine the bodies"); }
    let m = |p: Point2| xy(f.to_local(g.to_world(Vec3::new(p.x, p.y, 0.0))));
    let map = |l: &Vec<Seg2>, ccw| oriented(map_loop(l, &m, 1.0, f.z().dot(g.z()) < 0.0), ccw);
    Ok(std::iter::once(map(&p.outer, true)).chain(p.holes.iter().map(|h| map(h, false))).collect())
}

pub fn transform_profile(p: &Profile, t: &Transform) -> Option<Profile> {
    let f = &p.frame;
    let k = t.scale();
    if t.is_mirrored() {
        // The image of the frame is left-handed; swap the sign of y in the plane instead.
        let frame = Frame::new(t.point(f.origin()), -t.direction(f.z()), t.direction(f.x()))?;
        let y = if frame.y().dot(t.direction(f.y())) < 0.0 { -1.0 } else { 1.0 };
        let m = |q: Point2| Point2::new(q.x * k, q.y * k * y);
        return Some(Profile { frame, outer: oriented(map_loop(&p.outer, &m, k, y < 0.0), true), holes: p.holes.iter().map(|h| oriented(map_loop(h, &m, k, y < 0.0), false)).collect() });
    }
    let frame = Frame::new(t.point(f.origin()), t.direction(f.z()), t.direction(f.x()))?;
    if k == 1.0 { return Some(Profile { frame, ..p.clone() }); }
    let m = |q: Point2| q * k;
    Some(Profile { frame, outer: map_loop(&p.outer, &m, k, false), holes: p.holes.iter().map(|h| map_loop(h, &m, k, false)).collect() })
}

/// An open run of pieces; `r` rounds corners between straight pieces.
pub fn path(items: &[Elem], r: f64) -> Result<Path, Bad> {
    if r < 0.0 { return bad("the corner radius is negative", "give a positive r"); }
    let Some(Elem::Point(first)) = items.first() else { return bad("a path must start with a point", "path([x,y,z], ...)") };
    if items.len() < 2 { return bad("a path needs at least 2 points", "path([0,0,0],[0,0,50])"); }
    let mut segs: Vec<Seg3> = vec![];
    let mut at = *first;
    for e in &items[1..] {
        let end = match e {
            Elem::Point(p) => { if p.dist(at) < tol::LINEAR { return bad(format!("point {} is given twice in a row", point(*p)), "remove one"); } segs.push(Seg3::Line { a: at, b: *p }); *p }
            Elem::Arc { mid, end } => {
                if (*mid - at).cross(*end - at).norm() <= 1e-9 * (*mid - at).norm() * (*end - at).norm() { return bad("the arc in the path is straight", "move its middle point off the line"); }
                segs.push(Seg3::Arc { a: at, mid: *mid, b: *end });
                *end
            }
            Elem::Smooth(end) | Elem::ArcRadius { end, .. } => {
                let given = if let Elem::ArcRadius { r, .. } = e { Some(r.abs()) } else { None };
                let Some(on) = segs.last().and_then(heading) else {
                    return if given.is_some() { bad("arc([end],r=) has more than one meaning here", format!("{MIDDLE}, or draw the corner instead and round it with path(...,r=)")) } else { no_heading(segs.is_empty()) };
                };
                let d = *end - at;
                // In the plane of the arc, square to the direction before and towards the end.
                let aside = d - on * d.dot(on);
                bends(d.norm(), d.dot(on), aside.norm(), || (point(at), point(*end)))?;
                let left = aside / aside.norm();
                let r = d.norm2() / (2.0 * aside.norm());
                if let Some(g) = given && (g - r).abs() > 1e-3 * r { return bad(format!("an arc of radius {} does not go on smoothly from {} to {}; that takes r={}", crate::diag::num(g), point(at), point(*end), crate::diag::num(r)), format!("leave out r=, or {MIDDLE}")); }
                // Half of the arc turns by as much as its chord lies aside.
                let half = aside.norm().atan2(d.dot(on));
                segs.push(Seg3::Arc { a: at, mid: at + left * r + (on * half.sin() - left * half.cos()) * r, b: *end });
                *end
            }
            Elem::Spline(p) => {
                let mut v = vec![at];
                v.extend(p);
                if v.windows(2).any(|w| w[0].dist(w[1]) < tol::LINEAR) { return bad("the spline has the same point twice in a row", "remove one"); }
                segs.push(Seg3::Spline(v));
                p[p.len() - 1]
            }
        };
        at = end;
    }
    if r <= tol::LINEAR { return Ok(Path { segs }); }
    let n = segs.len();
    let mut cut = vec![0.0; n + 1];
    for i in 1..n {
        if let (Seg3::Line { a, b }, Seg3::Line { b: c, .. }) = (&segs[i - 1], &segs[i]) {
            let turn = (*b - *a).angle(*c - *b);
            if turn > std::f64::consts::PI - 1e-9 { return bad(format!("the path turns back on itself at {}", point(*b)), "move the point"); }
            if turn > 1e-9 { cut[i] = r * (turn / 2.0).tan(); }
        }
    }
    let mut out = vec![];
    for i in 0..n {
        let Seg3::Line { a, b } = &segs[i] else { out.push(segs[i].clone()); continue };
        let len = a.dist(*b);
        let left = len - cut[i] - cut[i + 1];
        if left < -tol::LINEAR {
            let most = r * len / (cut[i] + cut[i + 1]);
            return bad(format!("r={} is too large for the {} long piece of the path", crate::diag::num(r), crate::diag::num(len)), format!("use r of at most {}", crate::diag::num(crate::diag::below(most))));
        }
        let dir = (*b - *a) / len;
        let (from, mut to) = (*a + dir * cut[i], *b - dir * cut[i + 1]);
        if left < tol::LINEAR { to = from; } else { out.push(Seg3::Line { a: from, b: to }); }
        if cut[i + 1] > 0.0 && let Seg3::Line { b: c, .. } = &segs[i + 1] {
            let d2 = (*c - *b).normalized().unwrap_or(dir);
            // The middle of the arc is on the bisector, r (1/cos(turn/2) - 1) from the corner.
            let half = dir.angle(d2) / 2.0;
            let mid = *b + (d2 - dir).normalized().unwrap_or(dir) * (r * (1.0 / half.cos() - 1.0));
            out.push(Seg3::Arc { a: to, mid, b: *b + d2 * cut[i + 1] });
        }
    }
    for i in 1..out.len() {
        let end = path_ends(&out[i - 1]).1;
        match &mut out[i] { Seg3::Line { a, .. } | Seg3::Arc { a, .. } => *a = end, Seg3::Spline(p) => p[0] = end, Seg3::Helix { .. } => {} }
    }
    Ok(Path { segs: out })
}

pub fn helix(r: f64, pitch: f64, turns: f64) -> Result<Path, Bad> {
    positive("radius", r)?;
    positive("pitch", pitch)?;
    if !(turns > 0.0 && turns <= 10_000.0) { return bad("turns must be between 0 and 10000", "give the number of turns"); }
    Ok(Path { segs: vec![Seg3::Helix { frame: Frame::WORLD, r, pitch, turns }] })
}

fn path_ends(s: &Seg3) -> (Point3, Point3) {
    match s {
        Seg3::Line { a, b } | Seg3::Arc { a, b, .. } => (*a, *b),
        Seg3::Spline(p) => (p[0], p[p.len() - 1]),
        Seg3::Helix { frame, r, pitch, turns } => {
            let (s, c) = (TAU * turns).sin_cos();
            (frame.to_world(Vec3::new(*r, 0.0, 0.0)), frame.to_world(Vec3::new(r * c, r * s, pitch * turns)))
        }
    }
}

/// The direction of an arc at one of its ends: square to the radius, with the centre from the
/// bisectors.
fn arc_heading(a: Point3, mid: Point3, b: Point3, at: Point3) -> Vec3 {
    let (u, v) = (mid - a, b - a);
    let n = u.cross(v);
    let c = a + (n.cross(u) * v.norm2() + v.cross(n) * u.norm2()) / (2.0 * n.norm2());
    n.cross(at - c)
}

/// The direction in which a piece of a path ends, where it is known exactly.
fn heading(s: &Seg3) -> Option<Vec3> {
    match s {
        Seg3::Line { a, b } => (*b - *a).normalized(),
        Seg3::Arc { a, mid, b } => arc_heading(*a, *mid, *b, *b).normalized(),
        Seg3::Spline(_) | Seg3::Helix { .. } => None,
    }
}

/// Start point and direction. For a spline the direction is that of its first chord: the
/// kernel's interpolation decides the exact tangent.
pub fn path_start(p: &Path) -> (Point3, Vec3) {
    let s = &p.segs[0];
    let dir = match s {
        Seg3::Line { a, b } => *b - *a,
        Seg3::Arc { a, mid, b } => arc_heading(*a, *mid, *b, *a),
        Seg3::Spline(p) => p[1] - p[0],
        Seg3::Helix { frame, r, pitch, .. } => frame.y() * (TAU * r) + frame.z() * *pitch,
    };
    (path_ends(s).0, dir.normalized().unwrap_or(Vec3::Z))
}

pub fn transform_path(p: &Path, t: &Transform) -> Option<Path> {
    let segs = p.segs.iter().map(|s| Some(match s {
        Seg3::Line { a, b } => Seg3::Line { a: t.point(*a), b: t.point(*b) },
        Seg3::Arc { a, mid, b } => Seg3::Arc { a: t.point(*a), mid: t.point(*mid), b: t.point(*b) },
        Seg3::Spline(p) => Seg3::Spline(p.iter().map(|p| t.point(*p)).collect()),
        Seg3::Helix { frame, r, pitch, turns } => {
            let k = t.scale();
            // A mirrored helix turns the other way: same x axis, z reversed, pitch reversed.
            let (z, pitch) = if t.is_mirrored() { (-t.direction(frame.z()), -pitch * k) } else { (t.direction(frame.z()), pitch * k) };
            Seg3::Helix { frame: Frame::new(t.point(frame.origin()), z, t.direction(frame.x()))?, r: r * k, pitch, turns: *turns }
        }
    })).collect::<Option<Vec<_>>>()?;
    Some(Path { segs })
}

/// The frame of a side of a part as you look at it: x to the right and y up, or for the
/// top and bottom, x as in the model.
pub fn face_frame(origin: Point3, normal: Vec3) -> Option<Frame> {
    let n = normal.normalized()?;
    let x = if n.z.abs() > 1.0 - 1e-9 { Vec3::X } else { Vec3::Z.cross(n) };
    Frame::new(origin, n, x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn area(p: &Profile) -> f64 { signed_area(&p.outer) + p.holes.iter().map(|h| signed_area(h)).sum::<f64>() }
    fn pt(x: f64, y: f64) -> Elem { Elem::Point(Vec3::new(x, y, 0.0)) }
    fn closed(l: &[Seg2]) -> bool { (0..l.len()).all(|i| seg_ends(&l[i]).unwrap().1 == seg_ends(&l[(i + 1) % l.len()]).unwrap().0) }

    #[test]
    fn areas_match_formulas() {
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9 * b.abs().max(1.0), "{a} {b}");
        near(area(&rect(20.0, 10.0, 0.0).unwrap()), 200.0);
        near(area(&rect(20.0, 10.0, 3.0).unwrap()), 200.0 - (4.0 - PI) * 9.0);
        near(area(&slot(20.0, 10.0).unwrap()), 100.0 + PI * 25.0);
        near(area(&rect(10.0, 10.0, 5.0).unwrap()), PI * 25.0);
        near(area(&circle(2.0).unwrap()), PI * 4.0);
        near(area(&ellipse(3.0, 2.0).unwrap()), PI * 6.0);
        near(area(&ngon(6, 2.0).unwrap()), 1.5 * 3f64.sqrt() * 4.0);
        // Clockwise input, and a half disc by three different descriptions.
        near(area(&poly(&[pt(0., 0.), pt(0., 5.), pt(5., 5.), pt(5., 0.)], 0.0).unwrap()), 25.0);
        let half = PI * 2.0;
        near(area(&poly(&[pt(-2., 0.), Elem::Arc { mid: Vec3::new(0., 2., 0.), end: Vec3::new(2., 0., 0.) }], 0.0).unwrap()), half);
        near(area(&poly(&[pt(-2., 0.), Elem::ArcRadius { end: Vec3::new(2., 0., 0.), r: -2.0 }], 0.0).unwrap()), half);
        near(area(&poly(&[pt(-2., 0.), Elem::ArcRadius { end: Vec3::new(2., 0., 0.), r: 2.0 }], 0.0).unwrap()), half);
    }

    #[test]
    fn rounded_outlines_close_exactly() {
        for r in [0.5, 1.0, 1.5] {
            let p = poly(&[pt(0., 0.), pt(10., 1.), pt(9., 7.), pt(5., 4.), pt(1., 8.)], r).unwrap();
            assert!(closed(&p.outer));
            assert_eq!(p.outer.len(), 10);
        }
        assert!(closed(&slot(30.0, 7.0).unwrap().outer));
        let e = poly(&[pt(0., 0.), pt(10., 0.), pt(10., 3.), pt(0., 3.)], 2.0).unwrap_err();
        assert_eq!((e.0.as_str(), e.1.as_str()), ("r=2 is too large for the 3 long side", "use r of at most 1.5"));
    }

    #[test]
    fn mirrored_and_scaled_shapes_keep_their_area_and_direction() {
        let hole = transform_profile(&circle(2.0).unwrap(), &Transform::translation(Vec3::new(5.0, 1.0, 0.0))).unwrap();
        let p = Profile { holes: vec![reversed(&in_frame(&hole, &Frame::WORLD).unwrap()[0])], ..rect(20.0, 10.0, 2.0).unwrap() };
        for t in [Transform::mirror(Vec3::ZERO, Vec3::X).unwrap(), Transform::mirror(Vec3::ZERO, Vec3::Z).unwrap(), Transform::scaling(Vec3::ZERO, 3.0).unwrap()] {
            let q = transform_profile(&p, &t).unwrap();
            assert!((area(&q) - area(&p) * t.scale().powi(2)).abs() < 1e-9);
            assert!(signed_area(&q.outer) > 0.0 && signed_area(&q.holes[0]) < 0.0);
            let Seg2::Circle { center, .. } = q.holes[0][0] else { panic!() };
            let c = t.point(Vec3::new(5.0, 1.0, 0.0));
            assert!(q.frame.to_world(Vec3::new(center.x, center.y, 0.0)).dist(c) < 1e-12);
        }
    }

    #[test]
    fn paths_round_corners_and_know_their_start() {
        let p = path(&[Elem::Point(Vec3::ZERO), Elem::Point(Vec3::new(0., 0., 50.)), Elem::Point(Vec3::new(40., 0., 50.))], 10.0).unwrap();
        assert_eq!(p.segs.len(), 3);
        let Seg3::Arc { a, mid, b } = p.segs[1] else { panic!() };
        let c = Vec3::new(10., 0., 40.);
        for q in [a, mid, b] { assert!((q.dist(c) - 10.0).abs() < 1e-12); }
        assert_eq!(path_start(&p), (Vec3::ZERO, Vec3::Z));
        let arc = Path { segs: vec![Seg3::Arc { a: Vec3::X, mid: Vec3::Y, b: -Vec3::X }] };
        assert!(path_start(&arc).1.dist(Vec3::Y) < 1e-15);
    }

    #[test]
    fn arcs_go_on_smoothly() {
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        // In a plane: a slot, its ends drawn without a middle point.
        let s = poly(&[pt(-10., -4.), pt(10., -4.), Elem::Smooth(p(10., 4., 0.)), pt(-10., 4.), Elem::Smooth(p(-10., -4., 0.))], 0.0).unwrap();
        assert!((area(&s) - (160.0 + PI * 16.0)).abs() < 1e-12 && closed(&s.outer), "{s:?}");
        // To the right, a quarter; then on to the left, half a turn.
        let s = poly(&[pt(0., 0.), pt(0., 5.), Elem::Smooth(p(3., 8., 0.)), Elem::Smooth(p(3., 11., 0.)), pt(-9., 11.), pt(-9., 0.)], 0.0).unwrap();
        let arcs: Vec<(Point2, bool)> = s.outer.iter().filter_map(|s| if let Seg2::Arc { center, ccw, .. } = s { Some((*center, *ccw)) } else { None }).collect();
        assert_eq!(arcs, [(Point2::new(3.0, 5.0), false), (Point2::new(3.0, 9.5), true)]);
        for (e, text) in [
            (vec![pt(0., 0.), Elem::Smooth(p(5., 5., 0.)), pt(0., 5.)], "there is none"),
            (vec![pt(0., 0.), Elem::Spline(vec![p(5., 1., 0.), p(9., 0., 0.)]), Elem::Smooth(p(5., 5., 0.))], "after a spline"),
            (vec![pt(0., 0.), pt(5., 0.), Elem::Smooth(p(9., 0., 0.)), pt(0., 5.)], "lies straight ahead"),
            (vec![pt(0., 0.), pt(5., 0.), Elem::Smooth(p(-9., 0., 0.)), pt(0., 5.)], "smoothly back"),
            (vec![pt(0., 0.), pt(5., 0.), Elem::Smooth(p(5., 0., 0.)), pt(0., 5.)], "ends where it starts"),
        ] { let e = poly(&e, 0.0).unwrap_err(); assert!(e.0.contains(text), "{e:?}"); }
        // In space: round a corner, on to the side, and more than half a circle.
        let e = |v: Vec3| Elem::Point(v);
        let bend = path(&[e(Vec3::ZERO), e(p(0., 0., 30.)), Elem::Smooth(p(30., 0., 60.)), Elem::Smooth(p(60., 30., 60.)), Elem::ArcRadius { end: p(30., 60., 60.), r: 30.0 }], 0.0).unwrap();
        for (s, c, r, from, to) in [(1, p(30., 0., 30.), 30.0, Vec3::Z, Vec3::X), (2, p(30., 30., 60.), 30.0, Vec3::X, Vec3::Y), (3, p(30., 30., 60.), 30.0, Vec3::Y, -Vec3::X)] {
            let Seg3::Arc { a, mid, b } = bend.segs[s] else { panic!() };
            for q in [a, mid, b] { assert!((q.dist(c) - r).abs() < 1e-12, "{q:?}"); }
            assert!(arc_heading(a, mid, b, a).normalized().unwrap().dist(from) < 1e-12 && heading(&bend.segs[s]).unwrap().dist(to) < 1e-12);
        }
        let wide = path(&[e(Vec3::ZERO), e(p(10., 0., 0.)), Elem::Smooth(p(0., 10., 0.))], 0.0).unwrap();
        let Seg3::Arc { mid, .. } = wide.segs[1] else { panic!() };
        assert!((mid.dist(p(10., 10., 0.)) - 10.0).abs() < 1e-12 && mid.x > 17.0 && mid.y > 17.0, "{mid:?}");
        for (v, text) in [
            (vec![e(Vec3::ZERO), Elem::Smooth(p(5., 5., 0.))], "there is none"),
            (vec![e(Vec3::ZERO), Elem::ArcRadius { end: p(5., 5., 0.), r: 5.0 }], "more than one meaning"),
            (vec![e(Vec3::ZERO), e(p(0., 0., 30.)), Elem::ArcRadius { end: p(30., 0., 60.), r: 40.0 }], "that takes r=30"),
            (vec![e(Vec3::ZERO), e(p(0., 0., 30.)), Elem::Smooth(p(0., 0., 60.))], "lies straight ahead"),
        ] { let e = path(&v, 0.0).unwrap_err(); assert!(e.0.contains(text), "{e:?}"); }
    }

    #[test]
    fn side_frames_look_at_the_face() {
        for (n, x, y) in [(Vec3::Z, Vec3::X, Vec3::Y), (-Vec3::Z, Vec3::X, -Vec3::Y), (Vec3::X, Vec3::Y, Vec3::Z), (-Vec3::X, -Vec3::Y, Vec3::Z), (-Vec3::Y, Vec3::X, Vec3::Z), (Vec3::Y, -Vec3::X, Vec3::Z)] {
            let f = face_frame(Vec3::ZERO, n).unwrap();
            assert!(f.x().dist(x) < 1e-15 && f.y().dist(y) < 1e-15, "{n:?}");
        }
    }
}
