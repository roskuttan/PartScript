use crate::Point3;

/// Closed parameter range, `lo <= hi`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    pub lo: f64,
    pub hi: f64,
}

impl Interval {
    pub const ALL: Self = Self { lo: f64::NEG_INFINITY, hi: f64::INFINITY };

    pub fn new(a: f64, b: f64) -> Self { Self { lo: a.min(b), hi: a.max(b) } }
    pub fn len(&self) -> f64 { self.hi - self.lo }
    pub fn is_empty(&self) -> bool { !(self.hi > self.lo) }
    pub fn mid(&self) -> f64 { self.lo + 0.5 * (self.hi - self.lo) }
    pub fn at(&self, t: f64) -> f64 { self.lo * (1.0 - t) + self.hi * t }
    pub fn clamp(&self, t: f64) -> f64 { t.max(self.lo).min(self.hi) }
    pub fn contains(&self, t: f64, eps: f64) -> bool { t >= self.lo - eps && t <= self.hi + eps }
    pub fn is_finite(&self) -> bool { self.lo.is_finite() && self.hi.is_finite() }
}

/// Axis-aligned box. The empty box has `min > max` and is the identity for [`Aabb3::union`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb3 {
    pub min: Point3,
    pub max: Point3,
}

impl Aabb3 {
    pub const EMPTY: Self = Self {
        min: Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        max: Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };

    pub fn from_points(pts: impl IntoIterator<Item = Point3>) -> Self {
        pts.into_iter().fold(Self::EMPTY, |b, p| b.include(p))
    }
    pub fn is_empty(&self) -> bool { self.min.x > self.max.x || self.min.y > self.max.y || self.min.z > self.max.z }
    pub fn include(self, p: Point3) -> Self { Self { min: self.min.min(p), max: self.max.max(p) } }
    pub fn union(self, o: Self) -> Self { Self { min: self.min.min(o.min), max: self.max.max(o.max) } }
    pub fn inflate(self, d: f64) -> Self {
        let v = Point3::new(d, d, d);
        Self { min: self.min - v, max: self.max + v }
    }
    pub fn center(&self) -> Point3 { (self.min + self.max) * 0.5 }
    pub fn size(&self) -> Point3 { self.max - self.min }
    pub fn intersects(&self, o: &Self) -> bool {
        self.min.x <= o.max.x && o.min.x <= self.max.x
            && self.min.y <= o.max.y && o.min.y <= self.max.y
            && self.min.z <= o.max.z && o.min.z <= self.max.z
    }
    pub fn contains(&self, p: Point3) -> bool {
        p.x >= self.min.x && p.x <= self.max.x
            && p.y >= self.min.y && p.y <= self.max.y
            && p.z >= self.min.z && p.z <= self.max.z
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_box_is_union_identity_and_hits_nothing() {
        let b = Aabb3::from_points([Point3::new(1.0, 2.0, 3.0), Point3::new(-1.0, 0.0, 9.0)]);
        assert_eq!(b.union(Aabb3::EMPTY), b);
        assert!(Aabb3::EMPTY.is_empty() && !b.is_empty());
        assert!(!b.intersects(&Aabb3::EMPTY));
        assert!(b.contains(b.center()));
    }
}
