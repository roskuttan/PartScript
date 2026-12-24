//! Spline surfaces laid out for fast evaluation. The port works like OCCT and finds every point
//! from scratch; here the base functions of one parameter serve a whole row of points.
use kern_math::Vec3;
use occt_geom::{BSplineSurface, GeomSurface, Surface as OSurface};

/// More than the highest degree of the port.
const MOST: usize = 26;

/// The base functions that are not zero at a parameter, and their first and second derivatives.
pub struct Base { first: usize, f: [f64; MOST], d: [f64; MOST], dd: [f64; MOST] }

/// `over` holds 1 / (length from a knot to the one `j` further on), for `j` from 1 to the degree.
#[derive(Debug)]
struct Axis { p: usize, knots: Vec<f64>, over: Vec<f64>, period: Option<(f64, f64)> }

impl Axis {
    fn new(p: i32, at: &[f64], times: &[i32], period: Option<(f64, f64)>) -> Self {
        let (p, knots) = (p as usize, at.iter().zip(times).flat_map(|(k, n)| std::iter::repeat_n(*k, *n as usize)).collect::<Vec<f64>>());
        let over = (1..=p).flat_map(|j| (0..knots.len()).map(move |i| (i, j))).map(|(i, j)| knots.get(i + j).map_or(0.0, |k| 1.0 / (k - knots[i]))).collect();
        Self { p, knots, over, period }
    }

    /// `1 / length` for the `j` lengths that `j` knots before and after the piece `i` make.
    fn over(&self, i: usize, j: usize) -> &[f64] { &self.over[(j - 1) * self.knots.len() + i + 1 - j..][..j] }

    /// Beyond the ends the last piece goes on. Second derivatives only if there is `more` to do.
    fn at(&self, mut t: f64, more: bool) -> Base {
        if let Some((a, b)) = self.period && (t < a || t > b) { t = a + (t - a).rem_euclid(b - a); }
        let (p, k) = (self.p, &self.knots[..]);
        let n = k.len() - p - 1;
        let mut i = p + k[p + 1..n].partition_point(|x| *x <= t);
        while i > p && k[i] == k[i + 1] { i -= 1; }
        while i + 1 < n && k[i] == k[i + 1] { i += 1; }
        let mut b = Base { first: i - p, f: [0.0; MOST], d: [0.0; MOST], dd: [0.0; MOST] };
        let f = &mut b.f;
        f[0] = 1.0;
        for j in 1..=p {
            if j == p { b.d[..p].copy_from_slice(&f[..p]); }
            if more && j + 1 == p { b.dd[..j].copy_from_slice(&f[..j]); }
            let mut left = 0.0;
            for (((f, lo), hi), over) in f.iter_mut().zip(&k[i + 1 - j..=i]).zip(&k[i + 1..=i + j]).zip(self.over(i, j)) {
                let x = *f * over;
                *f = left + (hi - t) * x;
                left = (t - lo) * x;
            }
            f[j] = left;
        }
        // From functions of one degree less to the derivatives of these.
        let slope = |g: &mut [f64; MOST], j: usize| {
            let mut left = 0.0;
            for (g, over) in g.iter_mut().zip(self.over(i, j)) { let x = j as f64 * *g * over; *g = left - x; left = x; }
            g[j] = left;
        };
        slope(&mut b.d, p);
        if more && p > 1 { slope(&mut b.dd, p - 1); slope(&mut b.dd, p); }
        b
    }
}

/// Poles times weight, and the weight, row by row along `v`.
#[derive(Debug)]
pub struct Fast { u: Axis, v: Axis, across: usize, poles: Vec<[f64; 4]>, rational: bool }

/// The line along `v` at one `u`: its poles, and their derivatives by `u`.
pub struct Row<'a> { of: &'a Fast, poles: Vec<[f64; 8]> }

fn vec(a: &[f64]) -> Vec3 { Vec3::new(a[0], a[1], a[2]) }

impl Fast {
    /// `put` takes a pole to its place in space.
    pub fn of(s: &OSurface, put: impl Fn(&occt_gp::Pnt) -> Vec3) -> Option<Self> {
        let OSurface::BSpline(s) = s else { return None };
        let ends = |k: &[f64]| (k[0], k[k.len() - 1]);
        let period = (s.is_u_periodic().then(|| ends(s.u_knots())), s.is_v_periodic().then(|| ends(s.v_knots())));
        let open: BSplineSurface;
        let s = if period.0.is_some() || period.1.is_some() {
            let mut x = s.clone();
            if period.0.is_some() { x.set_u_not_periodic(); }
            if period.1.is_some() { x.set_v_not_periodic(); }
            open = x;
            &open
        } else { s };
        let (u, v) = (Axis::new(s.u_degree(), s.u_knots(), s.u_multiplicities(), period.0), Axis::new(s.v_degree(), s.v_knots(), s.v_multiplicities(), period.1));
        let across = s.nb_v_poles() as usize;
        if u.p >= MOST || v.p >= MOST || u.knots.len() != s.nb_u_poles() as usize + u.p + 1 || v.knots.len() != across + v.p + 1 { return None; }
        let w = s.weights_opt();
        let poles = s.poles().iter().enumerate().map(|(i, p)| { let (p, w) = (put(p), w.map_or(1.0, |w| w[i])); [p.x * w, p.y * w, p.z * w, w] }).collect();
        Some(Self { u, v, across, poles, rational: w.is_some() })
    }

    fn result(&self, s: &[f64], su: &[f64], sv: &[f64]) -> (Vec3, Vec3, Vec3) {
        if !self.rational { return (vec(s), vec(su), vec(sv)); }
        let w = 1.0 / s[3];
        let p = vec(s) * w;
        (p, (vec(su) - p * su[3]) * w, (vec(sv) - p * sv[3]) * w)
    }

    /// Point and both derivatives.
    pub fn d1(&self, u: f64, v: f64) -> (Vec3, Vec3, Vec3) {
        let (a, b) = (self.u.at(u, false), self.v.at(v, false));
        let (mut s, mut su, mut sv) = ([0.0; 4], [0.0; 4], [0.0; 4]);
        for i in 0..=self.u.p {
            let start = (a.first + i) * self.across + b.first;
            let (mut r, mut rv) = ([0.0; 4], [0.0; 4]);
            for ((p, f), d) in self.poles[start..=start + self.v.p].iter().zip(&b.f).zip(&b.d) { for x in 0..4 { r[x] += p[x] * f; rv[x] += p[x] * d; } }
            for x in 0..4 { s[x] += a.f[i] * r[x]; su[x] += a.d[i] * r[x]; sv[x] += a.f[i] * rv[x]; }
        }
        self.result(&s, &su, &sv)
    }

    /// Point, first derivatives by `u` and `v`, and second ones by `u`, both and `v`.
    pub fn d2(&self, u: f64, v: f64) -> [Vec3; 6] {
        let (a, b) = (self.u.at(u, true), self.v.at(v, true));
        let mut s = [[0.0; 4]; 6];
        for i in 0..=self.u.p {
            let start = (a.first + i) * self.across + b.first;
            let mut r = [[0.0; 4]; 3];
            for (((p, f), d), dd) in self.poles[start..=start + self.v.p].iter().zip(&b.f).zip(&b.d).zip(&b.dd) { for x in 0..4 { r[0][x] += p[x] * f; r[1][x] += p[x] * d; r[2][x] += p[x] * dd; } }
            let (f, d, dd) = (a.f[i], a.d[i], a.dd[i]);
            for x in 0..4 { s[0][x] += f * r[0][x]; s[1][x] += d * r[0][x]; s[2][x] += f * r[1][x]; s[3][x] += dd * r[0][x]; s[4][x] += d * r[1][x]; s[5][x] += f * r[2][x]; }
        }
        if !self.rational { return s.map(|s| vec(&s)); }
        let [w, wu, wv, wuu, wuv, wvv] = s.map(|s| s[3]);
        let [p, pu, pv, puu, puv, pvv] = s.map(|s| vec(&s));
        let w = 1.0 / w;
        let p = p * w;
        let (u, v) = ((pu - p * wu) * w, (pv - p * wv) * w);
        [p, u, v, (puu - u * (2.0 * wu) - p * wuu) * w, (puv - u * wv - v * wu - p * wuv) * w, (pvv - v * (2.0 * wv) - p * wvv) * w]
    }

    pub fn base(&self, v: f64) -> Base { self.v.at(v, false) }

    pub fn row(&self, u: f64) -> Row<'_> {
        let a = self.u.at(u, false);
        let mut poles = vec![[0.0; 8]; self.across];
        for i in 0..=self.u.p {
            let start = (a.first + i) * self.across;
            for (q, p) in poles.iter_mut().zip(&self.poles[start..start + self.across]) { for x in 0..4 { q[x] += a.f[i] * p[x]; q[x + 4] += a.d[i] * p[x]; } }
        }
        Row { of: self, poles }
    }
}

impl Row<'_> {
    pub fn at(&self, b: &Base) -> (Vec3, Vec3, Vec3) {
        let (mut s, mut sv) = ([0.0; 8], [0.0; 4]);
        for ((p, f), d) in self.poles[b.first..=b.first + self.of.v.p].iter().zip(&b.f).zip(&b.d) { for x in 0..8 { s[x] += p[x] * f; } for x in 0..4 { sv[x] += p[x] * d; } }
        self.of.result(&s[..4], &s[4..], &sv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{at, of_vec};
    use occt_gp::Pnt;

    /// The port's own values, for all kinds of degrees, ends, weights and periods.
    #[test]
    fn like_the_port() {
        let mut seed = 7u64;
        let mut any = move || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed % 1_000_003) as f64 / 1_000_003.0 };
        let mut tried = 0;
        for (p, q) in [(1, 1), (2, 3), (3, 2), (5, 1), (8, 8), (3, 11)] {
            for (round, open) in [((false, false), false), ((false, false), true), ((true, false), false), ((false, true), false), ((true, true), false)] {
                for rational in [false, true] {
                    // Knots with all sorts of steps and repetitions, and as many poles as they ask for.
                    let mut axis = |p: i32, round: bool| {
                        let mut k = vec![-1.0];
                        for _ in 0..5 { k.push(k[k.len() - 1] + 0.1 + any()); }
                        let end = if round { 1 + (any() * p as f64) as i32 } else if open { 1 } else { p + 1 };
                        let mut m: Vec<i32> = (0..6).map(|_| 1 + (any() * p as f64) as i32).collect();
                        (m[0], m[5]) = (end, end);
                        let sum: i32 = m.iter().sum();
                        (k, m, if round { sum - end } else { sum - p - 1 })
                    };
                    let ((ku, mu, nu), (kv, mv, nv)) = (axis(p, round.0), axis(q, round.1));
                    if nu < 2 || nv < 2 { continue; }
                    let poles: Vec<Pnt> = (0..nu * nv).map(|_| Pnt::new(10.0 * any(), 10.0 * any(), 10.0 * any())).collect();
                    let weights: Vec<f64> = (0..nu * nv).map(|_| 0.5 + any()).collect();
                    let made = if rational { BSplineSurface::new_rational(&poles, &weights, nv as usize, &ku, &kv, &mu, &mv, p, q, round.0, round.1) } else { BSplineSurface::new(&poles, nv as usize, &ku, &kv, &mu, &mv, p, q, round.0, round.1) };
                    let Ok(s) = made else { continue };
                    let s = OSurface::BSpline(s);
                    let f = Fast::of(&s, at).unwrap();
                    let (u0, u1, v0, v1) = s.bounds();
                    // With so few poles some have no inside at all.
                    if u1 - u0 < 1e-6 || v1 - v0 < 1e-6 { continue; }
                    for i in 0..40 {
                        let (mut u, mut v) = (u0 + (u1 - u0) * any(), v0 + (v1 - v0) * any());
                        // On knots, at the ends and beyond them too.
                        match i { 0 => u = u0, 1 => u = u1, 2 => v = v0, 3 => v = v1, 4 => u = ku[2].clamp(u0, u1), 5 => v = kv[3].clamp(v0, v1), 6 => u = u1 + 0.05, 7 => v = v0 - 0.05, _ => {} }
                        let (r, (x, xu, xv)) = (s.d2(u, v).unwrap(), f.d1(u, v));
                        for (x, r) in f.d2(u, v).into_iter().zip([Vec3::ZERO + at(&r.p), of_vec(&r.d1u), of_vec(&r.d1v), of_vec(&r.d2u), of_vec(&r.d2uv), of_vec(&r.d2v)]) {
                            assert!(x.dist(r) < 1e-9 * (1.0 + r.norm()), "degrees {p} {q}, periodic {round:?}, open {open}, rational {rational}, knots {ku:?} {mu:?} {kv:?} {mv:?}, at {u} {v}: {x:?} {r:?}");
                        }
                        let row = f.row(u);
                        for (x, xu, xv) in [(x, xu, xv), row.at(&f.base(v))] {
                            let off = x.dist(at(&r.p)).max(xu.dist(of_vec(&r.d1u)) / (1.0 + xu.norm())).max(xv.dist(of_vec(&r.d1v)) / (1.0 + xv.norm()));
                            assert!(off < 1e-9, "degrees {p} {q}, periodic {round:?}, open {open}, rational {rational}, at {u} {v}: off by {off}");
                        }
                    }
                    tried += 1;
                }
            }
        }
        assert!(tried > 40, "only {tried} surfaces");
    }
}
