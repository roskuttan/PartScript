//! Bodies as triangles, for print files and pictures, compared with the solid they stand for.
use crate::body::Body;
use crate::fail::{Explain, Res, note};
use kern_math::Vec3;
use kern_script::kernel::{FaceKind, KernelError};
use std::collections::HashMap;

/// Points are shared: triangles that touch name the same ones.
pub struct Mesh { pub points: Vec<Vec3>, pub triangles: Vec<[u32; 3]> }

/// Finds the point that is already there, up to the rounding of a file with short numbers.
struct Welder { eps: f64, exact: HashMap<[u32; 3], u32>, cells: HashMap<[i64; 3], Vec<u32>>, points: Vec<Vec3> }

impl Welder {
    fn cell(&self, x: f64) -> i64 { (x / (64.0 * self.eps)).floor() as i64 }

    fn index(&mut self, p: [f32; 3]) -> u32 {
        // -0 and 0 are one number.
        let key = p.map(|x| (x + 0.0).to_bits());
        if let Some(i) = self.exact.get(&key) { return *i; }
        let v = Vec3::new(p[0].into(), p[1].into(), p[2].into());
        let near = |x: f64| self.cell(x - self.eps)..=self.cell(x + self.eps);
        let old = near(v.x).flat_map(|x| near(v.y).flat_map(move |y| near(v.z).map(move |z| [x, y, z])))
            .filter_map(|c| self.cells.get(&c)).flatten().copied().find(|i| self.points[*i as usize].dist(v) <= self.eps);
        let i = old.unwrap_or_else(|| {
            let (i, c) = (self.points.len() as u32, [self.cell(v.x), self.cell(v.y), self.cell(v.z)]);
            self.points.push(v);
            self.cells.entry(c).or_default().push(i);
            i
        });
        self.exact.insert(key, i);
        i
    }
}

impl Mesh {
    /// `chord` is the longest distance of a triangle from the surface, `turn` the largest angle
    /// between neighbours on a round one. If the triangles do not close up or do not have the size
    /// of the solid, finer ones are tried, and then it is an error: a print file with a missing
    /// wall looks like any other.
    pub fn of(b: &Body, chord: f64, turn: f64) -> Res<Self> {
        let mut why = String::new();
        for k in [1.0, 0.4] {
            let m = Self::raw(b, k * chord, k * turn)?;
            match m.fault(b, k * chord)? { None => return Ok(m), Some(f) => { note("mesh", &f); why = f; } }
        }
        let mut e = KernelError::failed(format!("the triangles do not match the body: {why}"));
        e.hint = Some("export a .step file, which holds the exact shape".into());
        Err(e)
    }

    fn raw(b: &Body, chord: f64, turn: f64) -> Res<Self> {
        let what = "the body cannot be divided into triangles";
        let d = occt_io::write_stl_binary(&b.shape, chord, turn).because(what)?;
        let at = |o: usize| d.get(o..o + 4).and_then(|x| x.try_into().ok()).map(f32::from_le_bytes);
        let count = d.len().saturating_sub(84) / 50;
        let mut all = Vec::with_capacity(count);
        for t in 0..count {
            let mut p = [[0f32; 3]; 3];
            for (k, x) in p.iter_mut().flatten().enumerate() { *x = at(84 + 50 * t + 12 + 4 * k).because(what)?; }
            all.push(p);
        }
        let far = all.iter().flatten().flatten().fold(0f32, |m, x| m.max(x.abs()));
        let mut w = Welder { eps: 4e-7 * f64::from(far) + 1e-6, exact: HashMap::new(), cells: HashMap::new(), points: vec![] };
        let mut triangles: Vec<[u32; 3]> = all.iter().map(|t| t.map(|p| w.index(p))).collect();
        triangles.retain(|[a, b, c]| a != b && b != c && c != a);
        Ok(Self { points: w.points, triangles })
    }

    pub fn corners(&self, t: [u32; 3]) -> [Vec3; 3] { t.map(|i| self.points[i as usize]) }

    /// Twice the area, along the outer normal.
    pub fn normal(&self, t: [u32; 3]) -> Vec3 { let [a, b, c] = self.corners(t); (b - a).cross(c - a) }

    fn fault(&self, b: &Body, chord: f64) -> Res<Option<String>> {
        let mass = b.mass()?;
        if !b.sheet {
            let mut sides: HashMap<(u32, u32), i32> = HashMap::with_capacity(2 * self.triangles.len());
            for t in &self.triangles {
                for k in 0..3 { let (a, b) = (t[k], t[(k + 1) % 3]); *sides.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 }; }
            }
            let open = sides.values().filter(|n| **n != 0).count();
            if open > 0 { return Ok(Some(format!("{open} open edges"))); }
            // Measured from the middle, so that the place of the body does not cost digits.
            let volume = self.triangles.iter().map(|t| { let [a, b, c] = self.corners(*t).map(|p| p - mass.center); a.dot(b.cross(c)) }).sum::<f64>() / 6.0;
            if (volume - mass.volume).abs() > 1.5 * chord * mass.area + 1e-4 * mass.volume { return Ok(Some(format!("volume {volume:.6} instead of {:.6}", mass.volume))); }
        }
        // A small hole that is gone hardly changes the volume of a large body, but its wall is missing.
        let area = self.triangles.iter().map(|t| self.normal(*t).norm()).sum::<f64>() / 2.0;
        let round: f64 = b.faces()?.iter().filter(|f| !matches!(f.kind, FaceKind::Flat { .. })).map(|f| f.area).sum();
        if (area - mass.area).abs() > 0.02 * round + 1e-5 * mass.area + 1e-6 { return Ok(Some(format!("area {area:.6} instead of {:.6}", mass.area))); }
        Ok(None)
    }
}

/// A binary STL file.
pub fn stl(all: &[Mesh]) -> Vec<u8> {
    let count: usize = all.iter().map(|m| m.triangles.len()).sum();
    let mut out = Vec::with_capacity(84 + 50 * count);
    out.extend([b' '; 80]);
    out[..8].copy_from_slice(b"kern STL");
    out.extend((count as u32).to_le_bytes());
    for (m, t) in all.iter().flat_map(|m| m.triangles.iter().map(move |t| (m, *t))) {
        let n = m.normal(t).normalized().unwrap_or(Vec3::ZERO);
        for v in [n].into_iter().chain(m.corners(t)) { for x in [v.x, v.y, v.z] { out.extend((x as f32).to_le_bytes()); } }
        out.extend([0, 0]);
    }
    out
}
