//! Finds faces of different bodies that run side by side but miss each other by a hair, as they
//! do after somebody rounded a position. It tells why an operation failed or is only close. And
//! faces of one body with only a hair of material between them, which a cut left by mistake.
use crate::body::Body;
use crate::fail::{guard, short};
use crate::geom::{Curve, Surf, SurfKind};
use kern_math::{Aabb3, Vec3};
use kern_script::kernel::{FaceInfo, FaceKind};
use std::cell::OnceCell;
use std::collections::HashSet;

/// Faces further apart than this are meant to be apart. Rounding to one place moves them so far.
const HAIR: f64 = 0.05;
/// Sine of the angle that they may enclose.
const TILT: f64 = 0.025;

pub const HINT: &str = "calculate positions in the script instead of rounding them";

/// A face: its number, its surface, points on its edges, and a box around these with some room.
struct Side { face: usize, surf: Surf, rim: Vec<Vec3>, reach: Aabb3 }

fn sides(b: &Body) -> Vec<Side> {
    let mut rims: Vec<Vec<Vec3>> = vec![vec![]; b.parts.faces.len()];
    for e in &b.parts.edges {
        let Some(c) = Curve::of(&e.edge) else { continue };
        let p: Vec<Vec3> = (0..=8).map(|i| c.d0(c.a + (c.b - c.a) * i as f64 / 8.0)).collect();
        for s in &e.sides { rims[s.face].extend(&p); }
    }
    b.parts.faces.iter().zip(rims).enumerate().filter_map(|(face, (f, rim))| {
        let surf = Surf::of(f).ok().filter(|s| !matches!(s.kind, SurfKind::Other) && !rim.is_empty())?;
        let reach = Aabb3::from_points(rim.iter().copied()).inflate(HAIR);
        Some(Side { face, surf, rim, reach })
    }).collect()
}

/// How far a point lies from a surface, and the direction across the surface there.
fn off(s: &Surf, p: Vec3) -> Option<(f64, Vec3)> {
    let (z, d) = (s.at.z, p - s.at.o);
    let h = d.dot(z);
    let side = d - z * h;
    Some(match s.kind {
        SurfKind::Plane => (h, z),
        SurfKind::Cylinder { r } => (side.norm() - r, side.normalized()?),
        SurfKind::Cone { r, sin, cos } => ((side.norm() - r) * cos - h * sin, side.normalized()? * cos - z * sin),
        SurfKind::Sphere { r } => (d.norm() - r, d.normalized()?),
        SurfKind::Torus { major, minor } => { let d = d - side.normalized()? * major; (d.norm() - minor, d.normalized()?) }
        SurfKind::Other => return None,
    })
}

/// The largest distance between two faces where they lie side by side.
fn gap(f: &Side, g: &Side) -> Option<f64> {
    if !f.reach.intersects(&g.reach) || f.surf.same(&g.surf) { return None; }
    let (mut most, mut n) = (0.0f64, 0);
    for (s, o) in [(f, g), (g, f)] {
        for p in o.rim.iter().filter(|p| s.reach.contains(**p)) {
            let ((d, across), (_, own)) = (off(&s.surf, *p)?, off(&o.surf, *p)?);
            if d.abs() > HAIR || across.cross(own).norm() > TILT { return None; }
            (most, n) = (most.max(d.abs()), n + 1);
        }
    }
    (n > 2 && most > 1e-7).then_some(most)
}

/// Whether a distance looks wanted, like the play of 0.01 mm between a shaft and its bearing.
fn wanted(d: f64) -> bool { let n = d / 0.005; n > 0.5 && (n - n.round()).abs() < 2e-4 }

/// By how much faces of different bodies miss each other that nearly touch, as it is told.
pub fn miss(bodies: &[&Body]) -> Option<String> { told(bodies, |_| true) }

/// The same, but without distances that look wanted.
pub fn slip(bodies: &[&Body]) -> Option<String> { told(bodies, |d| !wanted(d)) }

fn told(bodies: &[&Body], counts: impl Fn(f64) -> bool) -> Option<String> { guard("the faces cannot be compared", || Ok(widest(bodies, counts))).ok()?.map(length) }

fn length(d: f64) -> String { if d < 1e-4 { "less than 0.0001 mm".into() } else { format!("{} mm", short(d)) } }

/// The thinnest skin that a cut with these tools left: which of them did it, and how thick it is.
pub fn skin(out: &[Body], tools: &[&Body]) -> Option<(usize, String)> { guard("the faces cannot be compared", || Ok(thinnest(out, tools))).ok()?.map(|(tool, d)| (tool, length(d))) }

fn thinnest(out: &[Body], tools: &[&Body]) -> Option<(usize, f64)> {
    let cut: HashSet<u32> = tools.iter().flat_map(|t| t.face_tags.iter().flatten().copied()).collect();
    let mut least: Option<(usize, f64)> = None;
    for b in out.iter().filter(|b| !b.sheet) {
        let faces = b.faces().ok()?;
        let all: OnceCell<Vec<Side>> = OnceCell::new();
        for (i, f) in faces.iter().enumerate().filter(|(i, _)| b.face_tags[*i].iter().any(|t| cut.contains(t))) {
            for (j, g) in faces.iter().enumerate().filter(|(_, g)| back_to_back(f, g) && f.bounds.inflate(HAIR).intersects(&g.bounds)) {
                let side = |i: usize| all.get_or_init(|| sides(b)).iter().find(|s| s.face == i);
                let (Some(p), Some(q)) = (side(i), side(j)) else { continue };
                // A wall that is thin compared with its size, and not just a small part.
                let small = 0.05 * f.bounds.size().norm().min(g.bounds.size().norm());
                let (outer, inner) = if f.convex == Some(false) { (q, p) } else { (p, q) };
                let filled = matches!(f.kind, FaceKind::Flat { .. }) || inner.rim.iter().filter(|p| outer.reach.contains(**p)).all(|p| off(&outer.surf, *p).is_some_and(|o| o.0 < 0.0));
                let Some(d) = gap(p, q).filter(|d| filled && *d < small && least.is_none_or(|l| *d < l.1)) else { continue };
                let made = |t: &&Body| t.parts.faces.iter().zip(&t.face_tags).any(|(x, tags)| tags.iter().any(|t| b.face_tags[i].contains(t)) && Surf::of(x).is_ok_and(|s| s.same(&p.surf)));
                least = Some((tools.iter().position(|t| made(&t)).unwrap_or(0), d));
            }
        }
    }
    least
}

/// Whether two faces of a body look away from each other and can be only a hair apart. A quick test.
fn back_to_back(f: &FaceInfo, g: &FaceInfo) -> bool {
    let turned = matches!((f.convex, g.convex), (Some(a), Some(b)) if a != b);
    match (f.kind, g.kind) {
        (FaceKind::Flat { normal: a }, FaceKind::Flat { normal: b }) => a.dot(b) < -1.0 + TILT * TILT && { let d = (g.mid - f.mid).dot(a); d < 0.0 && d > -2.0 * HAIR },
        (FaceKind::Cylinder { r: a, .. }, FaceKind::Cylinder { r: b, .. }) | (FaceKind::Sphere { r: a }, FaceKind::Sphere { r: b }) | (FaceKind::Torus { minor: a, .. }, FaceKind::Torus { minor: b, .. }) => turned && (a - b).abs() < HAIR,
        (FaceKind::Cone { .. }, FaceKind::Cone { .. }) => turned,
        _ => false,
    }
}

fn widest(bodies: &[&Body], counts: impl Fn(f64) -> bool) -> Option<f64> {
    // Sorted along x, so that bodies far from each other are never compared.
    let mut all: Vec<(Aabb3, &Body, OnceCell<Vec<Side>>)> = bodies.iter().filter_map(|b| Some((b.bounds().ok()?.inflate(HAIR), *b, OnceCell::new()))).collect();
    all.sort_by(|a, b| a.0.min.x.total_cmp(&b.0.min.x));
    let mut most = 0.0f64;
    for (i, a) in all.iter().enumerate() {
        for b in all[i + 1..].iter().take_while(|b| b.0.min.x <= a.0.max.x).filter(|b| b.0.intersects(&a.0)) {
            let near = |x: &(Aabb3, &Body, OnceCell<Vec<Side>>), o: &Aabb3| -> Vec<usize> { x.2.get_or_init(|| sides(x.1)).iter().enumerate().filter(|s| s.1.reach.intersects(o)).map(|s| s.0).collect() };
            let (p, q) = (near(a, &b.0), near(b, &a.0));
            for f in &p { for g in &q { most = most.max(gap(&a.2.get()?[*f], &b.2.get()?[*g]).filter(|d| counts(*d)).unwrap_or(0.0)); } }
        }
    }
    (most > 0.0).then_some(most)
}
