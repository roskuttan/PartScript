//! A picture of bodies from four sides as a PNG file, small enough for a model to look at.
use super::mesh::Mesh;
use super::pack::{crc, zlib};
use kern_math::Vec3;
use rayon::prelude::*;

/// Size of one view. The picture has two rows of two.
const W: usize = 500;
const H: usize = 400;
/// Samples along each side of a pixel.
const FINE: usize = 3;

type Rgb = [f64; 3];
const PAPER: Rgb = [246.0, 247.0, 249.0];
const INK: Rgb = [38.0, 46.0, 58.0];
const FAINT: Rgb = [128.0, 138.0, 152.0];
const RULE: Rgb = [218.0, 222.0, 228.0];
const PAINT: [Rgb; 6] = [[108.0, 134.0, 166.0], [226.0, 122.0, 66.0], [92.0, 164.0, 136.0], [232.0, 188.0, 80.0], [156.0, 122.0, 176.0], [190.0, 198.0, 208.0]];
const AXES: [(char, Rgb); 3] = [('X', [206.0, 62.0, 58.0]), ('Y', [52.0, 148.0, 84.0]), ('Z', [54.0, 104.0, 206.0])];

/// Name, turn about z and height of the eye in degrees. From the front one looks along +y.
const VIEWS: [(&str, f64, f64); 4] = [("FROM ABOVE", 35.0, 32.0), ("FROM BELOW AND BEHIND", 215.0, -32.0), ("FRONT", 0.0, 0.0), ("TOP", 0.0, 90.0)];

/// Where the eye is: to the right, up, and away from it.
struct Eye { right: Vec3, up: Vec3, away: Vec3 }

impl Eye {
    fn new(turn: f64, height: f64) -> Self {
        let ((s, c), (t, k)) = (turn.to_radians().sin_cos(), height.to_radians().sin_cos());
        let (right, away) = (Vec3::new(c, s, 0.0), Vec3::new(-s * k, c * k, -t));
        Self { right, up: right.cross(away), away }
    }
    fn see(&self, p: Vec3) -> Vec3 { Vec3::new(p.dot(self.right), p.dot(self.up), p.dot(self.away)) }
}

/// A mesh with a direction of the surface at every corner, so that round walls look round.
struct Skin<'a> { mesh: &'a Mesh, flat: Vec<Vec3>, bent: Vec<[Vec3; 3]>, paint: u8 }

impl<'a> Skin<'a> {
    fn new(mesh: &'a Mesh, paint: u8) -> Self {
        let big: Vec<Vec3> = mesh.triangles.iter().map(|t| mesh.normal(*t)).collect();
        let flat: Vec<Vec3> = big.iter().map(|n| n.normalized().unwrap_or(Vec3::ZERO)).collect();
        let mut around: Vec<Vec<u32>> = vec![vec![]; mesh.points.len()];
        for (i, t) in mesh.triangles.iter().enumerate() { for p in t { around[*p as usize].push(i as u32); } }
        let bent = mesh.triangles.par_iter().enumerate().map(|(i, t)| t.map(|p| {
            let near = &around[p as usize];
            // The middle of a fan with very many triangles is flat or a tip.
            if near.len() > 400 { return flat[i]; }
            near.iter().map(|j| *j as usize).filter(|j| flat[*j].dot(flat[i]) > 0.88).fold(Vec3::ZERO, |s, j| s + big[j]).normalized().unwrap_or(flat[i])
        })).collect();
        Self { mesh, flat, bent, paint }
    }
}

/// One view while it is drawn.
struct View { w: usize, h: usize, deep: Vec<f32>, flat: Vec<[f32; 3]>, bent: Vec<[f32; 3]>, paint: Vec<u8> }

fn short(v: Vec3) -> [f32; 3] { [v.x as f32, v.y as f32, v.z as f32] }
fn long(v: [f32; 3]) -> Vec3 { Vec3::new(v[0].into(), v[1].into(), v[2].into()) }

impl View {
    /// `scale`: samples per mm; `mid`: what is in the middle.
    fn new(skins: &[Skin<'_>], eye: &Eye, scale: f64, mid: Vec3) -> Self {
        let (w, h) = (W * FINE, H * FINE);
        let mut v = Self { w, h, deep: vec![f32::INFINITY; w * h], flat: vec![[0.0; 3]; w * h], bent: vec![[0.0; 3]; w * h], paint: vec![0; w * h] };
        for s in skins {
            for (i, t) in s.mesh.triangles.iter().enumerate() {
                let p = s.mesh.corners(*t).map(|p| { let q = eye.see(p - mid) * scale; Vec3::new(w as f64 / 2.0 + q.x, h as f64 / 2.0 - q.y, q.z) });
                v.triangle(p, eye.see(s.flat[i]), s.bent[i].map(|n| eye.see(n)), s.paint);
            }
        }
        v
    }

    fn triangle(&mut self, p: [Vec3; 3], flat: Vec3, bent: [Vec3; 3], paint: u8) {
        let [a, b, c] = p;
        let (u, v) = (b - a, c - a);
        let whole = u.x * v.y - v.x * u.y;
        if whole.abs() < 1e-9 { return; }
        let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
        let range = |lo: f64, hi: f64, n: usize| (lo.floor().max(0.0) as usize)..((hi.ceil() + 1.0).clamp(0.0, n as f64) as usize);
        let columns = range(lo.x, hi.x, self.w);
        // Shares of the corners b and c grow evenly along a row.
        let (fx, gx) = (v.y / whole, -u.y / whole);
        for y in range(lo.y, hi.y, self.h) {
            let dy = y as f64 + 0.5 - a.y;
            let (f0, g0) = (-v.x * dy / whole, u.x * dy / whole);
            // Where in the row all three shares are positive: a long thin triangle has few such places.
            let (mut from, mut to) = (columns.start as f64, columns.end as f64 - 1.0);
            for (k, c) in [(fx, f0), (gx, g0), (-fx - gx, 1.0 - f0 - g0)] {
                let x = (-1e-9 - c) / k + a.x - 0.5;
                if k > 0.0 { from = from.max(x.ceil()); } else if k < 0.0 { to = to.min(x.floor()); } else if c < -1e-9 { to = -1.0; }
            }
            if from > to { continue; }
            for x in from as usize..=to as usize {
                let dx = x as f64 + 0.5 - a.x;
                let (f, g) = (fx * dx + f0, gx * dx + g0);
                let (z, i) = ((a.z + f * u.z + g * v.z) as f32, y * self.w + x);
                if z >= self.deep[i] { continue; }
                self.deep[i] = z;
                self.flat[i] = short(flat);
                self.bent[i] = short(bent[0] * (1.0 - f - g) + bent[1] * f + bent[2] * g);
                self.paint[i] = paint;
            }
        }
    }

    /// Whether an edge of the body, or its outline, is here.
    fn edge(&self, x: usize, y: usize) -> bool {
        const STEP: isize = 2;
        let i = y * self.w + x;
        let (z, flat, bent) = (f64::from(self.deep[i]), long(self.flat[i]), long(self.bent[i]).normalized().unwrap_or(Vec3::ZERO));
        // How much deeper the next sample may be on the same surface, which is steep near an outline.
        let steep = flat.x.hypot(flat.y) / flat.z.abs().max(0.04);
        [(STEP, 0), (0, STEP), (-STEP, 0), (0, -STEP)].iter().any(|(dx, dy)| {
            let (Some(x), Some(y)) = (x.checked_add_signed(*dx).filter(|x| *x < self.w), y.checked_add_signed(*dy).filter(|y| *y < self.h)) else { return false };
            let j = y * self.w + x;
            let far = f64::from(self.deep[j]) - z;
            far > STEP as f64 * (2.0 + 1.6 * steep) || far.is_finite() && long(self.bent[j]).normalized().is_some_and(|n| n.dot(bent) < 0.88)
        })
    }

    fn color(&self, x: usize, y: usize) -> Rgb {
        let i = y * self.w + x;
        if !self.deep[i].is_finite() { return PAPER; }
        if self.edge(x, y) { return INK; }
        let mut n = long(self.bent[i]).normalized().unwrap_or(Vec3::ZERO);
        // The inside of an open sheet is lit like its outside.
        if n.z > 0.0 { n = -n; }
        let lamp = Vec3::new(-0.42, 0.70, -0.58);
        let l = 0.42 + 0.58 * n.dot(lamp).max(0.0);
        PAINT[self.paint[i] as usize].map(|c| c * (0.35 + 0.75 * l) + 22.0 * l)
    }
}

/// The picture: rows of pixels.
struct Sheet { w: usize, h: usize, px: Vec<Rgb> }

impl Sheet {
    fn mix(&mut self, x: usize, y: usize, c: Rgb, part: f64) {
        if x >= self.w || y >= self.h { return; }
        let p = &mut self.px[y * self.w + x];
        for k in 0..3 { p[k] += (c[k] - p[k]) * part.clamp(0.0, 1.0); }
    }

    fn line(&mut self, a: [f64; 2], b: [f64; 2], wide: f64, c: Rgb) {
        let (d, r) = ([b[0] - a[0], b[1] - a[1]], wide / 2.0 + 1.0);
        let all = (d[0] * d[0] + d[1] * d[1]).max(1e-9);
        let range = |k: usize| ((a[k].min(b[k]) - r).max(0.0) as usize)..=((a[k].max(b[k]) + r).max(0.0) as usize);
        for y in range(1) {
            for x in range(0) {
                let p = [x as f64 + 0.5 - a[0], y as f64 + 0.5 - a[1]];
                let t = ((p[0] * d[0] + p[1] * d[1]) / all).clamp(0.0, 1.0);
                self.mix(x, y, c, wide / 2.0 + 0.5 - (p[0] - t * d[0]).hypot(p[1] - t * d[1]));
            }
        }
    }

    /// `k`: size of one dot of the letters. Returns the width.
    fn text(&mut self, x: usize, y: usize, k: usize, s: &str, c: Rgb) -> usize {
        for (i, l) in s.chars().enumerate() {
            for (row, bits) in letter(l).iter().enumerate() {
                for col in (0..5).filter(|col| bits >> (4 - col) & 1 == 1) {
                    for (dy, dx) in (0..k).flat_map(|a| (0..k).map(move |b| (a, b))) { self.mix(x + k * (6 * i + col) + dx, y + k * row + dy, c, 1.0); }
                }
            }
        }
        6 * k * s.len()
    }
}

/// Seven rows of five dots.
fn letter(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17], 'B' => [30, 17, 17, 30, 17, 17, 30], 'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31], 'F' => [31, 16, 16, 30, 16, 16, 16], 'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14], 'L' => [16, 16, 16, 16, 16, 16, 31], 'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 21, 19, 17, 17], 'O' => [14, 17, 17, 17, 17, 17, 14], 'P' => [30, 17, 17, 30, 16, 16, 16],
        'R' => [30, 17, 17, 30, 20, 18, 17], 'T' => [31, 4, 4, 4, 4, 4, 4], 'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 27, 17], 'X' => [17, 17, 10, 4, 10, 17, 17], 'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31], _ => [0; 7],
    }
}

/// Bodies with the same number get the same colour.
pub fn png(all: &[(Mesh, usize)]) -> Vec<u8> {
    let skins: Vec<Skin<'_>> = all.iter().map(|(m, k)| Skin::new(m, (k % PAINT.len()) as u8)).collect();
    let eyes = VIEWS.map(|(_, turn, height)| Eye::new(turn, height));
    let span = |e: &Eye| skins.iter().flat_map(|s| &s.mesh.points).map(|p| e.see(*p)).fold(None, |m: Option<(Vec3, Vec3)>, p| Some(m.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))).unwrap_or((Vec3::ZERO, Vec3::ZERO));
    let spans = eyes.each_ref().map(span);
    // One scale for all views, so that sizes can be compared. The label and the axes keep their room.
    let (wide, high) = ((W * FINE) as f64 * 0.86, (H * FINE) as f64 * 0.78);
    let scale = spans.iter().map(|(lo, hi)| { let d = *hi - *lo; (wide / d.x.max(1e-9)).min(high / d.y.max(1e-9)) }).fold(f64::INFINITY, f64::min);
    let views: Vec<Vec<Rgb>> = eyes.par_iter().zip(&spans).map(|(e, (lo, hi))| {
        let m = (*lo + *hi) * 0.5;
        let v = View::new(&skins, e, scale, e.right * m.x + e.up * m.y + e.away * m.z);
        (0..H).into_par_iter().flat_map_iter(|y| { let v = &v; (0..W).map(move |x| {
            let mut c = [0.0; 3];
            for (j, i) in (0..FINE).flat_map(|j| (0..FINE).map(move |i| (j, i))) { let s = v.color(x * FINE + i, y * FINE + j); for k in 0..3 { c[k] += s[k] / (FINE * FINE) as f64; } }
            c
        }) }).collect()
    }).collect();
    let mut s = Sheet { w: 2 * W, h: 2 * H, px: vec![PAPER; 4 * W * H] };
    for (k, v) in views.iter().enumerate() {
        let (x0, y0) = (k % 2 * W, k / 2 * H);
        for y in 0..H { let at = (y0 + y) * s.w + x0; s.px[at..at + W].copy_from_slice(&v[y * W..(y + 1) * W]); }
        s.text(x0 + 16, y0 + 14, 2, VIEWS[k].0, FAINT);
        let from = [x0 as f64 + 40.0, (y0 + H) as f64 - 40.0];
        for (i, (name, c)) in AXES.iter().enumerate() {
            let d = eyes[k].see([Vec3::X, Vec3::Y, Vec3::Z][i]);
            // One that points at the eye has no direction in the picture.
            if d.x.hypot(d.y) < 0.2 { continue; }
            let to = |r: f64| [from[0] + r * d.x, from[1] - r * d.y];
            s.line(from, to(22.0), 2.0, *c);
            let at = to(32.0);
            s.text((at[0] - 2.5) as usize, (at[1] - 3.5) as usize, 1, &name.to_string(), *c);
        }
    }
    for x in 0..2 * W { s.mix(x, H, RULE, 1.0); }
    for y in 0..2 * H { s.mix(W, y, RULE, 1.0); }
    pack(s.w, s.h, &s.px.iter().flat_map(|c| c.map(|x| x.round().clamp(0.0, 255.0) as u8)).collect::<Vec<u8>>())
}

/// Red, green and blue bytes as a PNG file.
fn pack(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let row = 3 * w;
    let mut raw = Vec::with_capacity(h * (row + 1));
    for y in 0..h {
        let line = &rgb[y * row..(y + 1) * row];
        let up = |i: usize| if y > 0 { rgb[(y - 1) * row + i] } else { 0 };
        let left = |i: usize| if i >= 3 { line[i - 3] } else { 0 };
        let ways: [Vec<u8>; 3] = [line.to_vec(), (0..row).map(|i| line[i].wrapping_sub(left(i))).collect(), (0..row).map(|i| line[i].wrapping_sub(up(i))).collect()];
        let cost = |v: &[u8]| v.iter().map(|b| u32::from((*b as i8).unsigned_abs())).sum::<u32>();
        let best = (0..3).min_by_key(|k| cost(&ways[*k])).unwrap_or(0);
        raw.push(best as u8);
        raw.extend(&ways[best]);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let from = out.len();
        out.extend(name);
        out.extend(data);
        out.extend(crc(&out[from..]).to_be_bytes());
    };
    let mut head = vec![];
    head.extend((w as u32).to_be_bytes());
    head.extend((h as u32).to_be_bytes());
    // Eight bits, colours, nothing special.
    head.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &zlib(&raw));
    chunk(b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_are_right_handed() {
        for (name, turn, height) in VIEWS {
            let e = Eye::new(turn, height);
            assert!((e.right.cross(e.away) - e.up).norm() < 1e-12 && (e.up.norm() - 1.0).abs() < 1e-12, "{name}");
        }
        // From the top, x goes to the right and y up; from the front, z goes up.
        assert!((Eye::new(0.0, 90.0).see(Vec3::Y) - Vec3::Y).norm() < 1e-12 && (Eye::new(0.0, 0.0).see(Vec3::Z) - Vec3::Y).norm() < 1e-12);
    }
}
