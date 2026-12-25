//! What the language needs from a modelling kernel. The runner is generic over this
//! trait; [`crate::Recorder`] is a stand-in for tests.
//!
//! Rules for an implementation:
//! - Lengths are mm, angles radians, vectors finite. Every operation is a pure function
//!   of its arguments (except `cx.cancel`): same input, same output, on any number of
//!   threads. The runner calls operations at the same time and caches what they return.
//! - Every face and edge that an operation creates carries `Origin::feature == cx.feature`.
//!   Faces and edges it only trims or splits keep their origin. A boolean gives the edges
//!   where different operands meet `cx.feature`.
//! - An operation that cannot do what it was asked returns an error, never a partial body.
//!   What it did, but only roughly, it tells with [`Ctx::remark`].
use kern_math::{Aabb3, Frame, Point2, Point3, Transform, Vec2, Vec3};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Same meaning as `kern_topo::Origin`: the operation that made an entity, and its role there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Origin {
    pub feature: u32,
    pub role: u32,
}

/// Stops a run from outside. Clones share one flag.
#[derive(Clone, Debug, Default)]
pub struct Cancel {
    flag: Arc<AtomicBool>,
    /// Set by the runner itself, when a limit is reached.
    abort: Arc<AtomicBool>,
    deadline: Option<Instant>,
}

impl Cancel {
    pub fn new() -> Self { Self::default() }
    pub fn cancel(&self) { self.flag.store(true, Ordering::Relaxed); }
    /// True once cancelled or past the run's time limit. Cheap enough for inner loops.
    pub fn is_cancelled(&self) -> bool { self.flag.load(Ordering::Relaxed) || self.aborted() || self.timed_out() }
    /// The same flag with this run's own limits.
    pub(crate) fn for_run(&self, deadline: Option<Instant>) -> Self { Self { flag: self.flag.clone(), abort: Arc::default(), deadline } }
    pub(crate) fn abort(&self) { self.abort.store(true, Ordering::Relaxed); }
    pub(crate) fn aborted(&self) -> bool { self.abort.load(Ordering::Relaxed) }
    pub(crate) fn timed_out(&self) -> bool { self.deadline.is_some_and(|d| Instant::now() >= d) }
}

/// Passed to every operation.
#[derive(Clone, Debug)]
pub struct Ctx {
    pub feature: u32,
    pub cancel: Cancel,
    remarks: Arc<Mutex<Vec<(String, String)>>>,
}

impl Ctx {
    pub fn new(feature: u32, cancel: Cancel) -> Self { Self { feature, cancel, remarks: Arc::default() } }
    /// Becomes a warning about the operation if it succeeds, with a hint how to avoid it.
    pub fn remark(&self, text: impl Into<String>, hint: impl Into<String>) { if let Ok(mut r) = self.remarks.lock() { r.push((text.into(), hint.into())); } }
    /// All of them, in an order that does not depend on threads.
    pub fn remarks(&self) -> Vec<(String, String)> {
        let mut r = self.remarks.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default();
        r.sort();
        r.dedup();
        r
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The operation gave up because `cx.cancel` was set. Never cached.
    Cancelled,
    /// Valid input that this kernel cannot handle.
    Unsupported,
    /// The input has no valid result.
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KernelError {
    pub kind: ErrorKind,
    /// One short line without a trailing period: what failed and where.
    pub message: String,
    /// What to change in the script, if known.
    pub hint: Option<String>,
}

impl KernelError {
    pub fn failed(message: impl Into<String>) -> Self { Self { kind: ErrorKind::Failed, message: message.into(), hint: None } }
    pub fn unsupported(message: impl Into<String>) -> Self { Self { kind: ErrorKind::Unsupported, ..Self::failed(message) } }
    pub fn cancelled() -> Self { Self { kind: ErrorKind::Cancelled, ..Self::failed("cancelled") } }
    pub fn hint(self, h: impl Into<String>) -> Self { Self { hint: Some(h.into()), ..self } }
}

impl std::fmt::Display for KernelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.message) }
}
impl std::error::Error for KernelError {}

pub type KResult<T> = Result<T, KernelError>;

/// One piece of a 2D loop. Consecutive pieces share their end points exactly.
#[derive(Clone, Debug, PartialEq)]
pub enum Seg2 {
    Line { a: Point2, b: Point2 },
    /// From `a` to `b` around `center`, counter-clockwise if `ccw`. `a != b`.
    Arc { a: Point2, b: Point2, center: Point2, ccw: bool },
    /// Interpolates the points (at least 2, consecutive ones distinct).
    Spline(Vec<Point2>),
    /// A whole loop by itself.
    Circle { center: Point2, r: f64, ccw: bool },
    /// A whole loop by itself: `center + cos(t) a + sin(t) b`, with `a` and `b` perpendicular.
    Ellipse { center: Point2, a: Vec2, b: Vec2 },
}

impl Seg2 {
    /// Points along a spline or ellipse, ends included, for a host that has only lines and arcs.
    /// `None` for the other pieces.
    pub fn points(&self) -> Option<Vec<Point2>> { crate::flat::free(self).then(|| crate::flat::rough(self)) }
}

/// A closed planar region: points are `frame.to_world([x, y, 0])`.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub frame: Frame,
    /// Counter-clockwise.
    pub outer: Vec<Seg2>,
    /// Clockwise. The kernel checks that they are inside `outer` and do not touch.
    pub holes: Vec<Vec<Seg2>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Seg3 {
    Line { a: Point3, b: Point3 },
    /// The arc from `a` through `mid` to `b`.
    Arc { a: Point3, mid: Point3, b: Point3 },
    Spline(Vec<Point3>),
    /// `frame.to_world([r cos t, r sin t, pitch t / 2pi])` for `t` in `0..=2pi * turns`.
    /// A negative `pitch` runs towards `-frame.z`, which makes a left-hand helix.
    Helix { frame: Frame, r: f64, pitch: f64, turns: f64 },
}

/// An open or closed run of pieces sharing end points.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub segs: Vec<Seg3>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolOp { Union, Difference, Intersection }

/// Distances from the edge along its two faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chamfer {
    pub d1: f64,
    pub d2: f64,
    /// Face on which `d1` is measured. `None` only when `d1 == d2`.
    pub face: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaceKind {
    /// `normal` points out of the material.
    Flat { normal: Vec3 },
    Cylinder { axis: Vec3, r: f64 },
    Cone { axis: Vec3, half_angle: f64 },
    Sphere { r: f64 },
    Torus { major: f64, minor: f64 },
    Other,
}

/// `index` in calls means the position in the list that `faces` returned.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceInfo {
    pub kind: FaceKind,
    /// Tight: a flat level face has `min.z == max.z` to within 1e-7.
    pub bounds: Aabb3,
    /// Middle of `bounds`; for a flat face, that point projected onto its plane.
    pub mid: Point3,
    pub area: f64,
    /// For a curved face: true if material is on the inside of the curve (a pin), false
    /// for a hole. `None` for flat and mixed faces.
    pub convex: Option<bool>,
    pub origin: Origin,
    /// Further features that own part of it, where touching faces in one plane or cylinder
    /// became one face, and those that tilted it.
    pub also: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgeKind {
    Line { dir: Vec3 },
    /// A full circle or an arc.
    Circle { center: Point3, axis: Vec3, r: f64 },
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bend { Convex, Concave, Smooth }

/// Real edges only: seams and degenerate edges are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeInfo {
    pub kind: EdgeKind,
    /// Tight, as for faces.
    pub bounds: Aabb3,
    pub len: f64,
    /// Halfway along; the centre for a full circle.
    pub mid: Point3,
    pub bend: Bend,
    /// The edge is on a hole loop of a flat face.
    pub inner: bool,
    /// Faces on both sides, as indices.
    pub faces: [usize; 2],
    pub origin: Origin,
    /// As for faces.
    pub also: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mass {
    /// 0 for a sheet, such as a section.
    pub volume: f64,
    pub area: f64,
    /// Centroid of the volume, or of the area for a sheet.
    pub center: Point3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format { Step, Stl, /// Named parts for a slicer, the file type 3MF.
    ThreeMf, /// A picture.
    Png }

/// One named solid or group of solids in an export.
pub struct Part<'a, B> {
    pub name: &'a str,
    pub bodies: &'a [B],
}

/// Every operation in `docs/DESIGN.md`. `Body` is one connected solid (or sheet).
pub trait Kernel: Send + Sync {
    type Body: Clone + Send + Sync;

    /// A corner at the frame origin, sides along its axes.
    fn cuboid(&self, cx: &Ctx, frame: &Frame, size: Vec3) -> KResult<Self::Body>;
    /// The base circle is centred on the frame origin; the axis is `frame.z`.
    fn cylinder(&self, cx: &Ctx, frame: &Frame, r: f64, h: f64) -> KResult<Self::Body>;
    /// Radius `r1` at the frame origin and `r2` at height `h`; one of them may be 0.
    fn cone(&self, cx: &Ctx, frame: &Frame, r1: f64, r2: f64, h: f64) -> KResult<Self::Body>;
    fn sphere(&self, cx: &Ctx, frame: &Frame, r: f64) -> KResult<Self::Body>;
    /// Around `frame.z`.
    fn torus(&self, cx: &Ctx, frame: &Frame, major: f64, minor: f64) -> KResult<Self::Body>;

    fn extrude(&self, cx: &Ctx, profile: &Profile, dir: Vec3) -> KResult<Self::Body>;
    /// `angle` in `(0, 2pi]`, right-handed about `axis`, which lies in the profile's plane.
    fn revolve(&self, cx: &Ctx, profile: &Profile, origin: Point3, axis: Vec3, angle: f64) -> KResult<Self::Body>;
    /// The profile is already placed at the start of the path, square to it.
    fn sweep(&self, cx: &Ctx, profile: &Profile, path: &Path) -> KResult<Self::Body>;
    fn loft(&self, cx: &Ctx, profiles: &[Profile], ruled: bool) -> KResult<Self::Body>;

    /// All tools at once. An empty result is `Ok(vec![])`.
    fn boolean(&self, cx: &Ctx, op: BoolOp, targets: &[&Self::Body], tools: &[&Self::Body]) -> KResult<Vec<Self::Body>>;
    /// After a cut: a tool that stopped only a hair before it came out of the body, and how thick the
    /// skin is that it left, such as `0.01 mm`.
    fn skin(&self, _out: &[Self::Body], _tools: &[&Self::Body]) -> Option<(usize, String)> { None }
    /// Flat sheets where the body meets the frame's xy plane.
    fn section(&self, cx: &Ctx, body: &Self::Body, plane: &Frame) -> KResult<Vec<Self::Body>>;

    fn fillet(&self, cx: &Ctx, body: &Self::Body, edges: &[(usize, f64)]) -> KResult<Self::Body>;
    fn chamfer(&self, cx: &Ctx, body: &Self::Body, edges: &[(usize, Chamfer)]) -> KResult<Self::Body>;
    /// Walls grow inward from the present faces. Without open faces the result has a closed void.
    fn shell(&self, cx: &Ctx, body: &Self::Body, open: &[usize], thickness: f64) -> KResult<Self::Body>;
    /// Moves every face outward by `d`, or inward if negative.
    fn offset(&self, cx: &Ctx, body: &Self::Body, d: f64) -> KResult<Self::Body>;
    /// Tilts faces so the body gets narrower along `neutral.z` for a positive `angle`; the
    /// section in the frame's xy plane stays.
    fn draft(&self, cx: &Ctx, body: &Self::Body, faces: &[usize], neutral: &Frame, angle: f64) -> KResult<Self::Body>;

    /// Moves the body and replaces `Origin::feature` by the second of the matching pair.
    /// `relabel` is sorted by its first member and covers every feature on the body.
    fn transform(&self, cx: &Ctx, body: &Self::Body, t: &Transform, relabel: &[(u32, u32)]) -> KResult<Self::Body>;

    fn faces(&self, body: &Self::Body) -> KResult<Vec<FaceInfo>>;
    fn edges(&self, body: &Self::Body) -> KResult<Vec<EdgeInfo>>;
    fn mass(&self, body: &Self::Body) -> KResult<Mass>;
    fn bounds(&self, body: &Self::Body) -> KResult<Aabb3>;
    /// 0 if they touch or overlap.
    fn distance(&self, cx: &Ctx, a: &Self::Body, b: &Self::Body) -> KResult<f64>;
    /// True inside or on the surface.
    fn contains(&self, body: &Self::Body, p: Point3) -> KResult<bool>;
    /// One short line per defect; empty means valid.
    fn check(&self, body: &Self::Body) -> KResult<Vec<String>>;

    fn write(&self, cx: &Ctx, format: Format, parts: &[Part<'_, Self::Body>]) -> KResult<Vec<u8>>;
    /// Reads STEP. New faces and edges get `cx.feature`.
    fn read(&self, cx: &Ctx, bytes: &[u8]) -> KResult<Vec<Self::Body>>;

    /// Approximate memory use in bytes, for the cache and the memory limit.
    fn size(&self, body: &Self::Body) -> usize;
}
