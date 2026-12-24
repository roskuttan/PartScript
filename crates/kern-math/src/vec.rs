use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

macro_rules! vector {
    ($V:ident { $($f:ident),+ }) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct $V { $(pub $f: f64),+ }
        impl $V {
            pub const ZERO: Self = Self { $($f: 0.0),+ };
            #[inline] pub const fn new($($f: f64),+) -> Self { Self { $($f),+ } }
            #[inline] pub fn dot(self, o: Self) -> f64 { 0.0 $(+ self.$f * o.$f)+ }
            #[inline] pub fn norm2(self) -> f64 { self.dot(self) }
            #[inline] pub fn norm(self) -> f64 { self.norm2().sqrt() }
            #[inline] pub fn dist(self, o: Self) -> f64 { (self - o).norm() }
            #[inline] pub fn lerp(self, o: Self, t: f64) -> Self { self * (1.0 - t) + o * t }
            #[inline] pub fn min(self, o: Self) -> Self { Self { $($f: self.$f.min(o.$f)),+ } }
            #[inline] pub fn max(self, o: Self) -> Self { Self { $($f: self.$f.max(o.$f)),+ } }
            #[inline] pub fn is_finite(self) -> bool { true $(&& self.$f.is_finite())+ }
            /// Unit vector, or `None` for a zero or non-finite input.
            /// Scales first, so tiny and huge vectors do not under/overflow.
            pub fn normalized(self) -> Option<Self> {
                let m = 0.0_f64 $(.max(self.$f.abs()))+;
                if !(m > 0.0) || !self.is_finite() { return None; }
                let s = Self { $($f: self.$f / m),+ };
                Some(s / s.norm())
            }
        }
        impl Add for $V { type Output = Self; #[inline] fn add(self, o: Self) -> Self { Self { $($f: self.$f + o.$f),+ } } }
        impl Sub for $V { type Output = Self; #[inline] fn sub(self, o: Self) -> Self { Self { $($f: self.$f - o.$f),+ } } }
        impl Mul<f64> for $V { type Output = Self; #[inline] fn mul(self, s: f64) -> Self { Self { $($f: self.$f * s),+ } } }
        impl Mul<$V> for f64 { type Output = $V; #[inline] fn mul(self, v: $V) -> $V { v * self } }
        impl Div<f64> for $V { type Output = Self; #[inline] fn div(self, s: f64) -> Self { Self { $($f: self.$f / s),+ } } }
        impl Neg for $V { type Output = Self; #[inline] fn neg(self) -> Self { Self { $($f: -self.$f),+ } } }
        impl AddAssign for $V { #[inline] fn add_assign(&mut self, o: Self) { *self = *self + o; } }
        impl SubAssign for $V { #[inline] fn sub_assign(&mut self, o: Self) { *self = *self - o; } }
    };
}

vector!(Vec2 { x, y });
vector!(Vec3 { x, y, z });

pub type Point2 = Vec2;
pub type Point3 = Vec3;

impl Vec2 {
    /// z component of the 3D cross product.
    #[inline]
    pub fn cross(self, o: Self) -> f64 { self.x * o.y - self.y * o.x }
    /// Rotated a quarter turn counter-clockwise.
    #[inline]
    pub fn perp(self) -> Self { Self::new(-self.y, self.x) }
}

impl Vec3 {
    pub const X: Self = Self::new(1.0, 0.0, 0.0);
    pub const Y: Self = Self::new(0.0, 1.0, 0.0);
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);

    #[inline]
    pub fn cross(self, o: Self) -> Self {
        Self::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }

    /// Angle to `o` in `[0, pi]`, accurate near 0 and pi (unlike `acos`).
    pub fn angle(self, o: Self) -> f64 { self.cross(o).norm().atan2(self.dot(o)) }

    /// Some unit vector perpendicular to this one.
    pub fn any_perp(self) -> Option<Self> {
        let n = self.normalized()?;
        let (x, y, z) = (n.x.abs(), n.y.abs(), n.z.abs());
        let axis = if x <= y && x <= z { Self::X } else if y <= z { Self::Y } else { Self::Z };
        n.cross(axis).normalized()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_extreme_magnitudes() {
        for s in [1e-300, 1e-8, 1.0, 1e200] {
            let v = (Vec3::new(3.0, -4.0, 12.0) * s).normalized().unwrap();
            assert!((v.norm() - 1.0).abs() < 1e-15);
            assert!(v.dist(Vec3::new(3.0, -4.0, 12.0) / 13.0) < 1e-15);
        }
        assert!(Vec3::ZERO.normalized().is_none());
        assert!(Vec3::new(f64::NAN, 1.0, 0.0).normalized().is_none());
        assert!(Vec3::new(f64::INFINITY, 1.0, 0.0).normalized().is_none());
    }

    #[test]
    fn small_angles_keep_precision() {
        let a = 1e-9_f64;
        assert!((Vec3::X.angle(Vec3::new(a.cos(), a.sin(), 0.0)) - a).abs() < 1e-24);
    }

    #[test]
    fn perpendicular_is_unit_and_orthogonal() {
        for v in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(1.0, 1.0, 1.0), Vec3::new(1e-9, 5.0, -2.0)] {
            let p = v.any_perp().unwrap();
            assert!((p.norm() - 1.0).abs() < 1e-15 && p.dot(v).abs() < 1e-14);
        }
    }
}
