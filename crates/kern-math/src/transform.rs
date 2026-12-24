use crate::{Frame, Point3, Vec3};

/// Similarity transform: rotation or reflection, uniform positive scale, translation.
/// Non-uniform scale is left out on purpose: it would turn circles into ellipses
/// and cylinders into general surfaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    /// Orthonormal columns.
    cols: [Vec3; 3],
    scale: f64,
    t: Vec3,
}

impl Transform {
    pub const IDENTITY: Self = Self { cols: [Vec3::X, Vec3::Y, Vec3::Z], scale: 1.0, t: Vec3::ZERO };

    pub fn translation(t: Vec3) -> Self { Self { t, ..Self::IDENTITY } }

    /// Rotation about the line through `origin` along `axis`, right-hand rule.
    pub fn rotation(origin: Point3, axis: Vec3, angle: f64) -> Option<Self> {
        let k = axis.normalized()?;
        let (s, c) = angle.sin_cos();
        let col = |v: Vec3| v * c + k.cross(v) * s + k * (k.dot(v) * (1.0 - c));
        let r = Self { cols: [col(Vec3::X), col(Vec3::Y), col(Vec3::Z)], ..Self::IDENTITY };
        Some(Self { t: origin - r.vector(origin), ..r })
    }

    /// Uniform scale about `center`; `None` unless `s` is positive and finite.
    pub fn scaling(center: Point3, s: f64) -> Option<Self> {
        (s > 0.0 && s.is_finite()).then(|| Self { scale: s, t: center * (1.0 - s), ..Self::IDENTITY })
    }

    /// Mirror across the plane through `origin` with this normal.
    pub fn mirror(origin: Point3, normal: Vec3) -> Option<Self> {
        let n = normal.normalized()?;
        let col = |v: Vec3| v - n * (2.0 * n.dot(v));
        Some(Self { cols: [col(Vec3::X), col(Vec3::Y), col(Vec3::Z)], scale: 1.0, t: n * (2.0 * n.dot(origin)) })
    }

    /// Maps world coordinates onto `f`.
    pub fn from_frame(f: &Frame) -> Self { Self { cols: [f.x(), f.y(), f.z()], scale: 1.0, t: f.origin() } }

    pub fn scale(&self) -> f64 { self.scale }

    /// True if this reverses orientation (contains a reflection).
    pub fn is_mirrored(&self) -> bool { self.cols[0].cross(self.cols[1]).dot(self.cols[2]) < 0.0 }

    /// Rotates a direction; length is kept.
    #[inline]
    pub fn direction(&self, v: Vec3) -> Vec3 { self.cols[0] * v.x + self.cols[1] * v.y + self.cols[2] * v.z }
    #[inline]
    pub fn vector(&self, v: Vec3) -> Vec3 { self.direction(v) * self.scale }
    #[inline]
    pub fn point(&self, p: Point3) -> Point3 { self.vector(p) + self.t }

    /// The transform that applies `self` first, then `next`.
    pub fn then(&self, next: &Self) -> Self {
        Self { cols: self.cols.map(|c| next.direction(c)), scale: self.scale * next.scale, t: next.point(self.t) }
    }

    pub fn inverse(&self) -> Self {
        let [a, b, c] = self.cols;
        let r = Self {
            cols: [Vec3::new(a.x, b.x, c.x), Vec3::new(a.y, b.y, c.y), Vec3::new(a.z, b.z, c.z)],
            scale: 1.0 / self.scale,
            t: Vec3::ZERO,
        };
        Self { t: -r.vector(self.t), ..r }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_and_invert() {
        let a = Transform::rotation(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 1.0, 0.5), 0.7).unwrap();
        let b = Transform::scaling(Vec3::new(-4.0, 0.0, 2.0), 2.5).unwrap();
        let c = Transform::mirror(Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.2, 1.0, -0.4)).unwrap();
        let p = Vec3::new(11.0, -7.0, 3.0);
        let all = a.then(&b).then(&c);
        assert!(all.point(p).dist(c.point(b.point(a.point(p)))) < 1e-12);
        assert!(all.inverse().point(all.point(p)).dist(p) < 1e-12);
        assert!(all.is_mirrored() && !a.then(&b).is_mirrored());
        assert!((all.scale() - 2.5).abs() < 1e-15);
    }

    #[test]
    fn fixed_points_stay_fixed() {
        let o = Vec3::new(1.0, 2.0, 3.0);
        let axis = Vec3::new(0.0, 3.0, 4.0);
        assert!(Transform::rotation(o, axis, 1.3).unwrap().point(o + axis).dist(o + axis) < 1e-14);
        assert!(Transform::scaling(o, 9.0).unwrap().point(o).dist(o) < 1e-14);
        assert!(Transform::mirror(o, axis).unwrap().point(o).dist(o) < 1e-14);
        assert!(Transform::rotation(Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2).unwrap().point(Vec3::X).dist(Vec3::Y) < 1e-15);
    }
}
