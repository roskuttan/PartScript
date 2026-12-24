use crate::{Point3, Vec3};

/// Right-handed orthonormal coordinate system.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    origin: Point3,
    x: Vec3,
    y: Vec3,
    z: Vec3,
}

impl Frame {
    pub const WORLD: Self = Self { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y, z: Vec3::Z };

    /// `z` is kept exactly in direction; `x_hint` is projected perpendicular to it.
    /// `None` if either is zero or they are parallel.
    pub fn new(origin: Point3, z: Vec3, x_hint: Vec3) -> Option<Self> {
        let z = z.normalized()?;
        let h = x_hint.normalized()?;
        let y = z.cross(h);
        if !origin.is_finite() || y.norm() < crate::tol::ANGULAR { return None; }
        let y = y.normalized()?;
        Some(Self { origin, x: y.cross(z).normalized()?, y, z })
    }

    pub fn from_z(origin: Point3, z: Vec3) -> Option<Self> { Self::new(origin, z, z.any_perp()?) }

    #[inline] pub fn origin(&self) -> Point3 { self.origin }
    #[inline] pub fn x(&self) -> Vec3 { self.x }
    #[inline] pub fn y(&self) -> Vec3 { self.y }
    #[inline] pub fn z(&self) -> Vec3 { self.z }

    pub fn with_origin(self, origin: Point3) -> Self { Self { origin, ..self } }

    #[inline]
    pub fn dir_to_world(&self, v: Vec3) -> Vec3 { self.x * v.x + self.y * v.y + self.z * v.z }
    #[inline]
    pub fn to_world(&self, p: Point3) -> Point3 { self.origin + self.dir_to_world(p) }
    #[inline]
    pub fn dir_to_local(&self, v: Vec3) -> Vec3 { Vec3::new(v.dot(self.x), v.dot(self.y), v.dot(self.z)) }
    #[inline]
    pub fn to_local(&self, p: Point3) -> Point3 { self.dir_to_local(p - self.origin) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_handedness() {
        let f = Frame::new(Vec3::new(10.0, -3.0, 7.0), Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.3, -1.0, 0.2)).unwrap();
        assert!(f.x().cross(f.y()).dist(f.z()) < 1e-15);
        let p = Vec3::new(123.0, 45.6, -78.9);
        assert!(f.to_world(f.to_local(p)).dist(p) < 1e-12);
    }

    #[test]
    fn rejects_degenerate_axes() {
        assert!(Frame::new(Vec3::ZERO, Vec3::Z, Vec3::Z * -2.0).is_none());
        assert!(Frame::new(Vec3::ZERO, Vec3::ZERO, Vec3::X).is_none());
    }
}
