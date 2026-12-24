//! The scripting language on OCCT-Rust: real solids, measured, checked and exported.
//!
//! [`Occt`] implements [`kern_script::Kernel`]. Every operation leaves its inputs alone,
//! checks what the port returns, and gives an error rather than a wrong body.
mod ask;
mod body;
mod boolean;
mod change;
mod fail;
mod geom;
mod fit;
mod grow;
mod make;
mod merge;
mod measure;
mod miss;
mod profile;
mod spline;
mod sweep;
mod tilt;

pub use body::Body;

use fail::Res;
use kern_math::{Aabb3, Frame, Transform, Vec3};
use kern_script::kernel::{BoolOp, Chamfer, Ctx, EdgeInfo, FaceInfo, Format, Mass, Part, Path, Profile};

/// How many threads the kernel itself may use, in the whole program; 0 means every core. Threads of the language are apart
/// from these: give [`kern_script::Options`] a pool of the same size.
pub fn set_threads(n: usize) { occt_parallel::set_threads(n); }

/// Modelling through OCCT-Rust.
#[derive(Clone, Copy, Debug, Default)]
pub struct Occt;

impl kern_script::Kernel for Occt {
    type Body = Body;

    fn cuboid(&self, cx: &Ctx, f: &Frame, size: Vec3) -> Res<Body> { fail::guard("the box cannot be built", || make::cuboid(cx, f, size)) }
    fn cylinder(&self, cx: &Ctx, f: &Frame, r: f64, h: f64) -> Res<Body> { fail::guard("the cylinder cannot be built", || make::cylinder(cx, f, r, h)) }
    fn cone(&self, cx: &Ctx, f: &Frame, r1: f64, r2: f64, h: f64) -> Res<Body> { fail::guard("the cone cannot be built", || make::cone(cx, f, r1, r2, h)) }
    fn sphere(&self, cx: &Ctx, f: &Frame, r: f64) -> Res<Body> { fail::guard("the sphere cannot be built", || make::sphere(cx, f, r)) }
    fn torus(&self, cx: &Ctx, f: &Frame, major: f64, minor: f64) -> Res<Body> { fail::guard("the torus cannot be built", || make::torus(cx, f, major, minor)) }
    fn extrude(&self, cx: &Ctx, p: &Profile, dir: Vec3) -> Res<Body> { fail::guard("the extrusion failed", || make::extrude(cx, p, dir)) }
    fn revolve(&self, cx: &Ctx, p: &Profile, origin: Vec3, axis: Vec3, angle: f64) -> Res<Body> { fail::guard("the revolution failed", || make::revolve(cx, p, origin, axis, angle)) }
    fn sweep(&self, cx: &Ctx, p: &Profile, path: &Path) -> Res<Body> { sweep::sweep(cx, p, path) }
    fn loft(&self, cx: &Ctx, p: &[Profile], ruled: bool) -> Res<Body> { sweep::loft(cx, p, ruled) }
    fn boolean(&self, cx: &Ctx, op: BoolOp, targets: &[&Body], tools: &[&Body]) -> Res<Vec<Body>> { boolean::boolean(cx, op, targets, tools) }
    fn skin(&self, out: &[Body], tools: &[&Body]) -> Option<(usize, String)> { miss::skin(out, tools) }
    fn section(&self, cx: &Ctx, b: &Body, plane: &Frame) -> Res<Vec<Body>> { boolean::section(cx, b, plane) }
    fn fillet(&self, cx: &Ctx, b: &Body, e: &[(usize, f64)]) -> Res<Body> { change::fillet(cx, b, e) }
    fn chamfer(&self, cx: &Ctx, b: &Body, e: &[(usize, Chamfer)]) -> Res<Body> { change::chamfer(cx, b, e) }
    fn shell(&self, cx: &Ctx, b: &Body, open: &[usize], t: f64) -> Res<Body> { change::shell(cx, b, open, t) }
    fn offset(&self, cx: &Ctx, b: &Body, d: f64) -> Res<Body> { change::offset(cx, b, d) }
    fn draft(&self, cx: &Ctx, b: &Body, f: &[usize], neutral: &Frame, angle: f64) -> Res<Body> { change::draft(cx, b, f, neutral, angle) }
    fn transform(&self, _: &Ctx, b: &Body, t: &Transform, relabel: &[(u32, u32)]) -> Res<Body> { fail::guard("the body cannot be moved", || change::transform(b, t, relabel)) }
    fn faces(&self, b: &Body) -> Res<Vec<FaceInfo>> { Ok(b.faces()?.to_vec()) }
    fn edges(&self, b: &Body) -> Res<Vec<EdgeInfo>> { Ok(b.edges()?.to_vec()) }
    fn mass(&self, b: &Body) -> Res<Mass> { b.mass() }
    fn bounds(&self, b: &Body) -> Res<Aabb3> { b.bounds() }
    fn distance(&self, _: &Ctx, a: &Body, b: &Body) -> Res<f64> { ask::distance(a, b) }
    fn contains(&self, b: &Body, p: Vec3) -> Res<bool> { ask::contains(b, p) }
    fn check(&self, b: &Body) -> Res<Vec<String>> { ask::check(b) }
    fn write(&self, cx: &Ctx, format: Format, parts: &[Part<'_, Body>]) -> Res<Vec<u8>> { ask::write(cx, format, parts) }
    fn read(&self, cx: &Ctx, bytes: &[u8]) -> Res<Vec<Body>> { ask::read(cx, bytes) }
    fn size(&self, b: &Body) -> usize { 4096 * (b.parts.faces.len() + 1) + 1024 * b.parts.edges.len() }
}
