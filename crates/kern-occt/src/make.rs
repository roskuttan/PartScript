//! Basic bodies, extrusion and revolution.
use crate::body::Body;
use crate::fail::{Explain, Res};
use crate::geom::{ax1, ax2, ovec};
use crate::profile::Outline;
use kern_math::{Frame, Vec3};
use kern_script::kernel::{Ctx, KernelError, Profile};
use occt_prim::MakeRevol;
use occt_prim::api::{MakeBox, MakeOneAxis};
use occt_prim::prism::MakePrism;
use occt_topo::{Shape, ShapeEnum};
use std::f64::consts::{PI, TAU};

pub fn cuboid(cx: &Ctx, f: &Frame, s: Vec3) -> Res<Body> {
    let what = "the box cannot be built";
    solid(MakeBox::from_axes(ax2(f)?, s.x, s.y, s.z).solid().because(what)?.into_shape(), cx, what, s.x * s.y * s.z)
}

pub fn cylinder(cx: &Ctx, f: &Frame, r: f64, h: f64) -> Res<Body> {
    let what = "the cylinder cannot be built";
    solid(MakeOneAxis::cylinder_axes(ax2(f)?, r, h).solid().because(what)?.into_shape(), cx, what, PI * r * r * h)
}

pub fn cone(cx: &Ctx, f: &Frame, r1: f64, r2: f64, h: f64) -> Res<Body> {
    if (r1 - r2).abs() <= 1e-9 * r1.max(r2) { return cylinder(cx, f, r1, h); }
    let what = "the cone cannot be built";
    solid(MakeOneAxis::cone_axes(ax2(f)?, r1, r2, h).because(what)?.solid().because(what)?.into_shape(), cx, what, PI * h / 3.0 * (r1 * r1 + r1 * r2 + r2 * r2))
}

pub fn sphere(cx: &Ctx, f: &Frame, r: f64) -> Res<Body> {
    let what = "the sphere cannot be built";
    solid(MakeOneAxis::sphere_axes(ax2(f)?, r).solid().because(what)?.into_shape(), cx, what, 4.0 / 3.0 * PI * r * r * r)
}

pub fn torus(cx: &Ctx, f: &Frame, major: f64, minor: f64) -> Res<Body> {
    let what = "the torus cannot be built";
    if minor >= major { return Err(KernelError::failed("the tube of the torus reaches its axis").hint("make r2 smaller than r1")); }
    solid(MakeOneAxis::torus_axes(ax2(f)?, major, minor).solid().because(what)?.into_shape(), cx, what, 2.0 * PI * PI * major * minor * minor)
}

/// A body whose volume must be `volume`.
pub fn solid(s: Shape, cx: &Ctx, what: &str, volume: f64) -> Res<Body> {
    let s = if s.shape_type() == ShapeEnum::Solid { s } else { let v = crate::body::all(&s, ShapeEnum::Solid); let [one] = &v[..] else { return Err(KernelError::failed(what)) }; one.clone() };
    let b = Body::made(s, cx.feature);
    let v = b.mass()?.volume;
    if b.parts.open_edges() > 0 || (v - volume).abs() > 1e-6 * volume {
        crate::fail::note(what, &(v, volume, b.parts.open_edges()));
        return Err(KernelError::failed(what));
    }
    Ok(b)
}

/// Area and centroid of the flat face, measured like any other sheet.
fn sheet(o: &Outline, cx: &Ctx) -> Res<Body> { Ok(Body::made(o.face()?.into_shape(), cx.feature)) }

pub fn extrude(cx: &Ctx, p: &Profile, d: Vec3) -> Res<Body> {
    let o = Outline::new(p)?;
    let rise = d.dot(p.frame.z());
    if rise.abs() <= 1e-9 * d.norm() { return Err(KernelError::failed("the direction lies in the plane of the shape").hint("extrude out of the plane that the shape is drawn in")); }
    let what = "the extrusion failed";
    let f = sheet(&o, cx)?;
    let s = MakePrism::new(&f.shape, &ovec(d), false, true).because(what)?.shape.clone();
    solid(s, cx, what, f.mass()?.area * rise.abs())
}

pub fn revolve(cx: &Ctx, p: &Profile, origin: Vec3, axis: Vec3, angle: f64) -> Res<Body> {
    let o = Outline::new(p)?;
    let d = axis.normalized().because("the axis has no direction")?;
    let (lo, hi) = o.across(origin, d);
    if lo < -1e-7 && hi > 1e-7 { return Err(KernelError::failed("the outline crosses the axis it turns about").hint("keep it on one side; for .revolve() about z that means x >= 0")); }
    let what = "the revolution failed";
    let f = sheet(&o, cx)?;
    let m = f.mass()?;
    // Pappus: the area travels along the circle of its centroid.
    let r = (m.center - origin).cross(d).norm();
    let full = angle > TAU - 1e-9;
    let s = MakeRevol::new(&f.shape, &ax1(origin, d)?, if full { TAU } else { angle }, false).because(what)?.shape().clone();
    solid(s, cx, what, m.area * r * if full { TAU } else { angle })
}
