//! Selection by meaning. All rules are here, as pure functions over what the kernel
//! reports about faces and edges, so every kernel selects the same way.
//!
//! The members of an `And` all have to match, and their order does not matter:
//! 1. features (`boss`, `"name"`, `new`) reduce the candidates;
//! 2. `top`, `left`, ... pick the extreme level entities among those;
//! 3. all other selectors filter the result;
//! 4. `near` picks the closest of what is left, and `n=` checks the count.
use crate::diag::{num, point};
use crate::hash::Hasher;
use crate::kernel::{Bend, EdgeInfo, EdgeKind, FaceInfo, FaceKind};
use kern_math::{Aabb3, Vec3};
use std::sync::Arc;

/// Positions closer than this count as the same level. Above the kernel's 1e-7, because
/// edges found by intersection carry their own larger tolerance.
const LEVEL: f64 = 1e-6;
const ANGLE: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word { All, Line, Circle, Curve, Flat, Round, Cone, Sphere, Torus, Convex, Concave, Smooth, Outer, Inner }

/// `F` is how a feature is named: a script value before a run, sorted feature ids in one.
#[derive(Clone, Debug, PartialEq)]
pub enum Sel<F> {
    And(Vec<Sel<F>>),
    Or(Vec<Sel<F>>),
    Not(Box<Sel<F>>),
    /// Axis 0..3 and whether the high end is meant: `top` is `Side(2, true)`.
    Side(usize, bool),
    Word(Word),
    Feature(F),
    Near(Vec3),
    Facing(Vec3),
    Along(Vec3),
    /// `r=`: radius in this range.
    R(f64, f64),
    /// `len=`
    Len(f64, f64),
    Area(f64, f64),
    /// Entirely between these coordinates on an axis.
    Within(usize, f64, f64),
    Count(usize),
}

/// Features of a body, by their ids and sorted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ids {
    pub of: Arc<[u32]>,
    /// Those that only changed faces of others, such as a draft. A face they changed is not shared.
    pub passing: Arc<[u32]>,
}

/// The corners of flat shapes are selected like the edges they become in a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What { Edges, Faces, Corners }

impl What {
    pub fn word(self, n: usize) -> &'static str {
        match (self, n) {
            (What::Edges, 1) => "edge",
            (What::Edges, _) => "edges",
            (What::Faces, 1) => "face",
            (What::Faces, _) => "faces",
            (What::Corners, 1) => "corner",
            (What::Corners, _) => "corners",
        }
    }
    fn owner(self) -> &'static str { if self == What::Corners { "the shape" } else { "the body" } }
}

/// Faces and edges of all solids of a body, numbered through.
#[derive(Clone, Debug, Default)]
pub struct Topo {
    pub faces: Vec<FaceInfo>,
    /// `faces` in an edge are already numbered through.
    pub edges: Vec<EdgeInfo>,
    /// Index of the first face and first edge of each solid.
    pub parts: Vec<(usize, usize)>,
}

impl<F> Sel<F> {
    pub fn map<G>(&self, f: &mut dyn FnMut(&F) -> G) -> Sel<G> {
        match self {
            Sel::And(v) => Sel::And(v.iter().map(|s| s.map(f)).collect()),
            Sel::Or(v) => Sel::Or(v.iter().map(|s| s.map(f)).collect()),
            Sel::Not(s) => Sel::Not(Box::new(s.map(f))),
            Sel::Feature(x) => Sel::Feature(f(x)),
            Sel::Side(a, b) => Sel::Side(*a, *b),
            Sel::Word(w) => Sel::Word(*w),
            Sel::Near(p) => Sel::Near(*p),
            Sel::Facing(p) => Sel::Facing(*p),
            Sel::Along(p) => Sel::Along(*p),
            Sel::R(a, b) => Sel::R(*a, *b),
            Sel::Len(a, b) => Sel::Len(*a, *b),
            Sel::Area(a, b) => Sel::Area(*a, *b),
            Sel::Within(i, a, b) => Sel::Within(*i, *a, *b),
            Sel::Count(n) => Sel::Count(*n),
        }
    }

    /// Whether `f` holds for this selector or for one inside it.
    pub fn any(&self, f: &dyn Fn(&Sel<F>) -> bool) -> bool {
        f(self) || match self { Sel::And(v) | Sel::Or(v) => v.iter().any(|s| s.any(f)), Sel::Not(s) => s.any(f), _ => false }
    }

    /// Selectors that can never match this kind of entity, with what to write instead.
    pub fn misuse(&self, what: What) -> Option<(String, &'static str)> {
        let bad = |w: &str, f| Some((format!("`{w}` does not apply to {}", what.word(2)), f));
        match (self, what) {
            (Sel::And(v) | Sel::Or(v), _) => v.iter().find_map(|s| s.misuse(what)),
            (Sel::Not(s), _) => s.misuse(what),
            (Sel::Along(d), What::Faces) => {
                let (axis, fix) = match dir_name(*d).map(|n| n.trim_start_matches('-')) {
                    Some("X") => ("X", "write facing(X), right or left"),
                    Some("Y") => ("Y", "write facing(Y), back or front"),
                    Some(_) => ("Z", "write facing(Z), top or bottom"),
                    None => ("a direction", "write facing([x,y,z])"),
                };
                Some((format!("{axis} selects edges, not faces"), fix))
            }
            (Sel::Len(..), What::Faces) => bad("len=", "use area="),
            (Sel::Area(..), What::Edges) => bad("area=", "use len="),
            (Sel::Facing(_), What::Edges) => bad("facing", "use along(Z), or top, bottom, ..."),
            (Sel::Word(Word::Line | Word::Circle | Word::Curve), What::Faces) => bad("line, circle, curve", "use flat, round, cone, sphere or torus"),
            (Sel::Word(Word::Flat | Word::Cone | Word::Sphere | Word::Torus), What::Edges) => bad("flat, cone, sphere, torus", "use line, circle or curve"),
            (Sel::Word(Word::Outer | Word::Inner | Word::Smooth), What::Faces) => bad("outer, inner, smooth", "these select edges"),
            (Sel::Facing(_), What::Corners) => bad("facing", CORNERS),
            (Sel::R(..) | Sel::Len(..) | Sel::Area(..), What::Corners) => bad("r=, d=, len=, area=", CORNERS),
            (Sel::Word(Word::Circle | Word::Curve | Word::Flat | Word::Round | Word::Cone | Word::Sphere | Word::Torus | Word::Smooth), What::Corners) => bad("circle, curve, flat, round, smooth, ...", CORNERS),
            (Sel::Feature(_), What::Corners) => Some(("names and bodies do not select the corners of a 2D shape".into(), CORNERS)),
            _ => None,
        }
    }
}

impl Sel<Ids> {
    pub fn feed(&self, h: &mut Hasher) {
        let mut v3 = |t, p: &Vec3| { h.u64(t).f64(p.x).f64(p.y).f64(p.z); };
        match self {
            Sel::Near(p) => v3(1, p),
            Sel::Facing(p) => v3(2, p),
            Sel::Along(p) => v3(3, p),
            Sel::And(v) => { h.u64(4).u64(v.len() as u64); v.iter().for_each(|s| s.feed(h)); }
            Sel::Or(v) => { h.u64(5).u64(v.len() as u64); v.iter().for_each(|s| s.feed(h)); }
            Sel::Not(s) => { h.u64(6); s.feed(h); }
            Sel::Side(a, b) => { h.u64(7).u64(*a as u64 * 2 + u64::from(*b)); }
            Sel::Word(w) => { h.u64(8).u64(*w as u64); }
            Sel::Feature(ids) => { h.u64(9); for v in [&ids.of, &ids.passing] { h.u64(v.len() as u64); v.iter().for_each(|i| { h.u64(u64::from(*i)); }); } }
            Sel::R(a, b) => { h.u64(10).f64(*a).f64(*b); }
            Sel::Len(a, b) => { h.u64(11).f64(*a).f64(*b); }
            Sel::Area(a, b) => { h.u64(12).f64(*a).f64(*b); }
            Sel::Within(i, a, b) => { h.u64(13).u64(*i as u64).f64(*a).f64(*b); }
            Sel::Count(n) => { h.u64(14).u64(*n as u64); }
        }
    }
}

/// What selects corners.
pub const CORNERS: &str = "use near(x,y), convex, concave, outer, inner, left, right, front, back, x= or y=";

pub fn axis(v: Vec3, i: usize) -> f64 { [v.x, v.y, v.z][i] }
fn parallel(a: Vec3, b: Vec3) -> bool { a.cross(b).norm() <= ANGLE * a.norm() * b.norm() }

struct Picker<'a> {
    topo: &'a Topo,
    what: What,
}

impl Picker<'_> {
    fn len(&self) -> usize { match self.what { What::Edges | What::Corners => self.topo.edges.len(), What::Faces => self.topo.faces.len() } }
    fn bounds(&self, i: usize) -> &Aabb3 { match self.what { What::Edges | What::Corners => &self.topo.edges[i].bounds, What::Faces => &self.topo.faces[i].bounds } }
    fn face_normal(&self, i: usize) -> Option<Vec3> { if let FaceKind::Flat { normal } = self.topo.faces[i].kind { Some(normal) } else { None } }

    fn of_feature(&self, i: usize, ids: &Ids) -> bool {
        let has = |f: &u32| ids.of.binary_search(f).is_ok();
        match self.what {
            What::Faces => { let f = &self.topo.faces[i]; has(&f.origin.feature) || f.also.iter().any(has) }
            What::Edges | What::Corners => {
                let e = &self.topo.edges[i];
                // A face that several features share says nothing about whose its edges are.
                let whole = |f: &FaceInfo| has(&f.origin.feature) && f.also.iter().all(|x| has(x) || ids.passing.binary_search(x).is_ok());
                has(&e.origin.feature) || e.also.iter().any(has) || e.faces.iter().any(|f| self.topo.faces.get(*f).is_some_and(whole))
            }
        }
    }

    fn matches(&self, i: usize, s: &Sel<Ids>) -> bool {
        let within = |x: f64, a: f64, b: f64| { let e = LEVEL * (1.0 + x.abs() * 1e-3); x >= a - e && x <= b + e };
        let b = self.bounds(i);
        match (s, self.what) {
            (Sel::Word(Word::All), _) => true,
            (Sel::Within(k, lo, hi), _) => within(axis(b.min, *k), *lo, *hi) && within(axis(b.max, *k), *lo, *hi),
            (Sel::Word(w), What::Edges | What::Corners) => {
                let e = &self.topo.edges[i];
                match w {
                    Word::Line => matches!(e.kind, EdgeKind::Line { .. }),
                    Word::Circle | Word::Round => matches!(e.kind, EdgeKind::Circle { .. }),
                    Word::Curve => e.kind == EdgeKind::Other,
                    Word::Convex => e.bend == Bend::Convex,
                    Word::Concave => e.bend == Bend::Concave,
                    Word::Smooth => e.bend == Bend::Smooth,
                    Word::Inner => e.inner,
                    Word::Outer => !e.inner,
                    Word::All | Word::Flat | Word::Cone | Word::Sphere | Word::Torus => false,
                }
            }
            (Sel::Word(w), What::Faces) => {
                let f = &self.topo.faces[i];
                match w {
                    Word::Flat => matches!(f.kind, FaceKind::Flat { .. }),
                    Word::Round => matches!(f.kind, FaceKind::Cylinder { .. }),
                    Word::Cone => matches!(f.kind, FaceKind::Cone { .. }),
                    Word::Sphere => matches!(f.kind, FaceKind::Sphere { .. }),
                    Word::Torus => matches!(f.kind, FaceKind::Torus { .. }),
                    Word::Convex => f.convex == Some(true),
                    Word::Concave => f.convex == Some(false),
                    Word::All | Word::Line | Word::Circle | Word::Curve | Word::Smooth | Word::Inner | Word::Outer => false,
                }
            }
            (Sel::Facing(d), What::Faces) => self.face_normal(i).is_some_and(|n| parallel(n, *d) && n.dot(*d) > 0.0),
            (Sel::Along(d), What::Edges | What::Corners) => matches!(self.topo.edges[i].kind, EdgeKind::Line { dir } if parallel(dir, *d)),
            (Sel::R(lo, hi), What::Edges | What::Corners) => matches!(self.topo.edges[i].kind, EdgeKind::Circle { r, .. } if within(r, *lo, *hi)),
            (Sel::R(lo, hi), What::Faces) => match self.topo.faces[i].kind {
                FaceKind::Cylinder { r, .. } | FaceKind::Sphere { r } | FaceKind::Torus { minor: r, .. } => within(r, *lo, *hi),
                FaceKind::Flat { .. } | FaceKind::Cone { .. } | FaceKind::Other => false,
            },
            (Sel::Len(lo, hi), What::Edges | What::Corners) => within(self.topo.edges[i].len, *lo, *hi),
            (Sel::Area(lo, hi), What::Faces) => within(self.topo.faces[i].area, *lo, *hi),
            (Sel::Facing(_) | Sel::Area(..), What::Edges | What::Corners) | (Sel::Along(_) | Sel::Len(..), What::Faces) => false,
            // Handled by `eval`.
            (Sel::And(_) | Sel::Or(_) | Sel::Not(_) | Sel::Side(..) | Sel::Feature(_) | Sel::Near(_) | Sel::Count(_), _) => false,
        }
    }

    /// The level entities furthest along an axis. For faces of the whole body the outward
    /// normal must point that way; inside a feature it need not, so that the floor of a
    /// pocket is the pocket's bottom.
    fn side(&self, pool: &[usize], k: usize, high: bool, scoped: bool) -> Vec<usize> {
        let sign = if high { 1.0 } else { -1.0 };
        let level: Vec<(usize, f64)> = pool.iter().filter_map(|&i| {
            let b = self.bounds(i);
            let (lo, hi) = (axis(b.min, k), axis(b.max, k));
            if hi - lo > LEVEL { return None; }
            if self.what == What::Faces {
                let n = axis(self.face_normal(i)?, k) * sign;
                if n.abs() < 1.0 - ANGLE || !scoped && n < 0.0 { return None; }
            }
            Some((i, 0.5 * (lo + hi) * sign))
        }).collect();
        let far = level.iter().map(|l| l.1).fold(f64::NEG_INFINITY, f64::max);
        level.into_iter().filter(|l| l.1 >= far - LEVEL).map(|l| l.0).collect()
    }

    /// Distance from `p` to the middle of an entity.
    fn far(&self, i: usize, p: Vec3) -> f64 {
        match self.what { What::Edges | What::Corners => self.topo.edges[i].mid.dist(p), What::Faces => self.topo.faces[i].mid.dist(p) }
    }

    fn eval(&self, s: &Sel<Ids>, pool: Vec<usize>, scoped: bool) -> Result<Vec<usize>, Miss> {
        Ok(match s {
            Sel::And(v) => {
                let named = v.iter().any(|s| features(s).is_some());
                let base: Vec<usize> = pool.into_iter().filter(|i| v.iter().filter_map(features).all(|f| f.iter().any(|f| self.of_feature(*i, f)))).collect();
                let scoped = scoped || named;
                let mut out = base.clone();
                let keep = |out: &mut Vec<usize>, hit: Vec<usize>| out.retain(|i| hit.binary_search(i).is_ok());
                for s in v.iter().filter(|s| features(s).is_none() && !nearest(s)) {
                    match s {
                        Sel::Side(..) | Sel::And(_) | Sel::Or(_) | Sel::Not(_) => keep(&mut out, self.eval(s, base.clone(), scoped)?),
                        Sel::Count(_) => {}
                        s => out.retain(|i| self.matches(*i, s)),
                    }
                }
                for s in v.iter().filter(|s| nearest(s)) { out = self.eval(s, out, scoped)?; }
                for s in v {
                    if let Sel::Count(n) = s && out.len() != *n && !out.is_empty() { return Err(Miss::Count { want: *n, found: out }); }
                }
                out
            }
            Sel::Or(v) => {
                let mut out = vec![];
                for s in v { out.extend(self.eval(s, pool.clone(), scoped)?); }
                out.sort_unstable();
                out.dedup();
                out
            }
            Sel::Not(s) => { let hit = self.eval(s, pool.clone(), scoped)?; pool.into_iter().filter(|i| hit.binary_search(i).is_err()).collect() }
            Sel::Side(k, high) => self.side(&pool, *k, *high, scoped),
            Sel::Feature(f) => pool.into_iter().filter(|i| self.of_feature(*i, f)).collect(),
            Sel::Near(p) => {
                let best = pool.iter().map(|i| self.far(*i, *p)).fold(f64::INFINITY, f64::min);
                let hit: Vec<usize> = pool.into_iter().filter(|i| self.far(*i, *p) <= best + LEVEL).collect();
                if hit.len() > 1 { return Err(Miss::Tie(hit)); }
                hit
            }
            Sel::Count(n) => { if pool.len() != *n { return Err(Miss::Count { want: *n, found: pool }); } pool }
            s => pool.into_iter().filter(|i| self.matches(*i, s)).collect(),
        })
    }
}

/// The features a selector names, if that is all it does.
fn features(s: &Sel<Ids>) -> Option<Vec<&Ids>> {
    match s {
        Sel::Feature(f) => Some(vec![f]),
        Sel::Or(v) => v.iter().map(|s| if let Sel::Feature(f) = s { Some(f) } else { None }).collect(),
        _ => None,
    }
}
fn nearest(s: &Sel<Ids>) -> bool {
    match s { Sel::Near(_) => true, Sel::Or(v) => v.iter().all(|s| matches!(s, Sel::Near(_))), _ => false }
}

enum Miss {
    Tie(Vec<usize>),
    Count { want: usize, found: Vec<usize> },
}

/// Why a selection failed. `message` has `{sel}` where the script's own words go: they are
/// filled in when the error is shown, so that renaming a variable keeps results cached.
#[derive(Clone, Debug, PartialEq)]
pub struct SelError {
    pub message: String,
    pub fix: String,
}

/// The matching faces or edges, ascending. No match is an error that lists what exists.
pub fn pick(sel: &Sel<Ids>, topo: &Topo, what: What) -> Result<Vec<usize>, SelError> {
    let p = Picker { topo, what };
    let all: Vec<usize> = (0..p.len()).collect();
    let many = what.word(2);
    match p.eval(sel, all.clone(), false) {
        Ok(v) if !v.is_empty() => Ok(v),
        Ok(_) => {
            let feats = scope(sel);
            let pool: Vec<usize> = all.iter().copied().filter(|i| feats.iter().all(|f| f.iter().any(|f| p.of_feature(*i, f)))).collect();
            if !feats.is_empty() && pool.is_empty() { return Err(SelError { message: format!("no {many} match {{sel}}: nothing of that feature is left on the body"), fix: format!("the body has {}", list(topo, what, &all)) }); }
            let where_ = if feats.is_empty() { what.owner() } else { "that feature" };
            Err(SelError { message: format!("no {many} match {{sel}}"), fix: format!("choose from: {where_} has {}", list(topo, what, &pool)) })
        }
        Err(Miss::Tie(v)) => Err(SelError { message: format!("{{sel}} is ambiguous: {} {many} are equally near", v.len()), fix: format!("move the point or add a selector; they are {}", list_each(topo, what, &v)) }),
        Err(Miss::Count { want, found }) => Err(SelError {
            message: format!("{{sel}} matches {} {}, not {want}", found.len(), what.word(found.len())),
            fix: format!("narrow it, or change n; matched {}", list_each(topo, what, &found)),
        }),
    }
}

/// Features that every match must belong to: one of each group.
fn scope(s: &Sel<Ids>) -> Vec<Vec<&Ids>> {
    match s { Sel::And(v) => v.iter().filter_map(features).collect(), s => features(s).into_iter().collect() }
}

fn dir_name(v: Vec3) -> Option<&'static str> {
    [(Vec3::X, "X"), (Vec3::Y, "Y"), (Vec3::Z, "Z"), (-Vec3::X, "-X"), (-Vec3::Y, "-Y"), (-Vec3::Z, "-Z")].into_iter().find(|(d, _)| parallel(*d, v) && d.dot(v) > 0.0).map(|(_, n)| n)
}

/// Kind and size, in the words that select it.
fn describe(topo: &Topo, what: What, i: usize) -> String {
    match what {
        What::Corners => {
            let e = &topo.edges[i];
            format!("{}{} corner", if e.inner { "inner " } else { "" }, if e.bend == Bend::Convex { "convex" } else { "concave" })
        }
        What::Edges => {
            let e = &topo.edges[i];
            match e.kind {
                EdgeKind::Line { dir } => format!("line {} len {}", dir_name(dir).map_or("tilted", |n| n.trim_start_matches('-')), num(e.len)),
                EdgeKind::Circle { r, .. } => format!("circle r {}", num(r)),
                EdgeKind::Other => format!("curve len {}", num(e.len)),
            }
        }
        What::Faces => {
            let f = &topo.faces[i];
            let kind = match f.kind {
                FaceKind::Flat { normal } => format!("flat {}", dir_name(normal).unwrap_or("tilted")),
                FaceKind::Cylinder { r, .. } => format!("round r {}", num(r)),
                FaceKind::Cone { half_angle, .. } => format!("cone {} deg", num(half_angle.to_degrees())),
                FaceKind::Sphere { r } => format!("sphere r {}", num(r)),
                FaceKind::Torus { minor, .. } => format!("torus r {}", num(minor)),
                FaceKind::Other => "curved face".into(),
            };
            if f.convex == Some(false) { kind + " concave" } else { kind }
        }
    }
}

fn middle(topo: &Topo, what: What, i: usize) -> Vec3 { match what { What::Edges | What::Corners => topo.edges[i].mid, What::Faces => topo.faces[i].mid } }

/// Groups of equal entities, most frequent first: `4 line Z len 5, 2 circle r 3`.
pub fn list(topo: &Topo, what: What, ids: &[usize]) -> String {
    let mut groups: Vec<(usize, String)> = vec![];
    // Large bodies: a sample says enough, and the grouping stays quick.
    for i in ids.iter().take(2000) {
        let d = describe(topo, what, *i);
        match groups.iter().position(|g| g.1 == d) {
            Some(g) => groups[g].0 += 1,
            None if groups.len() < 200 => groups.push((1, d)),
            None => {}
        }
    }
    groups.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let more = groups.len().saturating_sub(6);
    let mut s = groups.iter().take(6).map(|(n, d)| format!("{n} {d}")).collect::<Vec<_>>().join(", ");
    if s.is_empty() { s = format!("no {}", what.word(2)); }
    if more > 0 || ids.len() > 2000 { s += ", ..."; }
    s
}

fn list_each(topo: &Topo, what: What, ids: &[usize]) -> String {
    let mut s = ids.iter().take(4).map(|i| format!("{} at {}", describe(topo, what, *i), point(middle(topo, what, *i)))).collect::<Vec<_>>().join(", ");
    if ids.len() > 4 { s += ", ..."; }
    s
}
