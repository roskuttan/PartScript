//! Smooth functions as splines. A piece is a polynomial of degree 8 through Chebyshev points and
//! is cut in half until it is close enough, so a few of them do what takes hundreds of cubic ones.
use kern_math::Vec3;
use std::sync::OnceLock;

pub const DEGREE: usize = 8;
const N: usize = DEGREE + 1;
/// Pieces are not cut smaller than this part of the first ones.
const DEEP: u32 = 10;

struct Rule {
    /// Where a piece is sampled, and the places between where it is furthest off.
    nodes: [f64; N],
    spots: [f64; DEGREE],
    /// Poles from the values at the nodes, and values at the spots from the poles.
    poles: [[f64; N]; N],
    values: [[f64; N]; DEGREE],
}

/// Weights of the poles at `x` in `0..1`.
fn weights(x: f64) -> [f64; N] {
    let mut b = [0.0; N];
    b[0] = 1.0;
    for k in 1..N { for i in (0..=k).rev() { b[i] = b[i] * (1.0 - x) + if i > 0 { b[i - 1] * x } else { 0.0 }; } }
    b
}

fn inverse(mut m: [[f64; N]; N]) -> [[f64; N]; N] {
    let mut r: [[f64; N]; N] = std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1.0 } else { 0.0 }));
    for c in 0..N {
        let p = (c..N).max_by(|a, b| m[*a][c].abs().total_cmp(&m[*b][c].abs())).unwrap_or(c);
        m.swap(c, p);
        r.swap(c, p);
        let d = m[c][c];
        for j in 0..N { m[c][j] /= d; r[c][j] /= d; }
        for i in (0..N).filter(|i| *i != c) { let k = m[i][c]; for j in 0..N { m[i][j] -= k * m[c][j]; r[i][j] -= k * r[c][j]; } }
    }
    r
}

fn rule() -> &'static Rule {
    static R: OnceLock<Rule> = OnceLock::new();
    R.get_or_init(|| {
        let x = |k: f64| 0.5 - 0.5 * (std::f64::consts::PI * k / DEGREE as f64).cos();
        let (nodes, spots): ([f64; N], [f64; DEGREE]) = (std::array::from_fn(|k| x(k as f64)), std::array::from_fn(|k| x(k as f64 + 0.5)));
        Rule { nodes, spots, poles: inverse(nodes.map(weights)), values: spots.map(weights) }
    })
}

fn blend(w: &[f64; N], v: impl IntoIterator<Item = Vec3>) -> Vec3 { w.iter().zip(v).fold(Vec3::ZERO, |s, (w, v)| s + v * *w) }

/// The function from `a` to `b` by its poles.
#[derive(Clone)]
struct Piece { a: f64, b: f64, p: [Vec3; N] }

impl Piece {
    fn through(a: f64, b: f64, v: &[Vec3; N]) -> Self {
        let mut p: [Vec3; N] = std::array::from_fn(|i| blend(&rule().poles[i], v.iter().copied()));
        (p[0], p[DEGREE]) = (v[0], v[DEGREE]);
        Self { a, b, p }
    }

    fn worst(&self, off: impl Fn(f64, Vec3) -> f64) -> f64 {
        let r = rule();
        r.spots.iter().zip(&r.values).map(|(x, w)| { let d = off(self.a + (self.b - self.a) * x, blend(w, self.p)); if d.is_nan() { f64::INFINITY } else { d } }).fold(0.0, f64::max)
    }

    /// What `p` steps in the poles next to an end add up to over the whole piece.
    fn reach(&self) -> f64 { (self.b - self.a) / DEGREE as f64 }
    fn slope(&self, end: bool) -> Vec3 { (if end { self.p[DEGREE] - self.p[DEGREE - 1] } else { self.p[1] - self.p[0] }) / self.reach() }
    fn bend(&mut self, end: bool, d: Vec3) { let s = d * self.reach(); if end { self.p[DEGREE - 1] = self.p[DEGREE] - s } else { self.p[1] = self.p[0] + s } }
}

/// Lets both pieces leave their common end in the same direction.
fn smoothed(l: &mut Piece, r: &mut Piece) {
    let d = (l.slope(true) + r.slope(false)) * 0.5;
    l.bend(true, d);
    r.bend(false, d);
}

/// Poles of pieces in a row; where they go over smoothly the common one is not needed.
fn joined(p: &[Piece], smooth: &[bool]) -> Vec<Vec3> {
    let mut out = vec![p[0].p[0]];
    for (i, x) in p.iter().enumerate() {
        out.extend(&x.p[1..DEGREE]);
        if !smooth.get(i).copied().unwrap_or(false) { out.push(x.p[DEGREE]); }
    }
    out
}

pub struct Knots { pub at: Vec<f64>, pub times: Vec<i32> }

impl Knots {
    fn of(at: Vec<f64>, smooth: &[bool]) -> Self {
        let mut times = vec![N as i32];
        times.extend(smooth.iter().map(|s| if *s { DEGREE as i32 - 1 } else { DEGREE as i32 }));
        times.push(N as i32);
        Self { at, times }
    }
}

pub struct Spline { pub knots: Knots, pub poles: Vec<Vec3> }

/// `f` from the first to the last of `breaks`; at the others it may be less smooth. `off` says how
/// far a value is from the right one.
pub fn curve(breaks: &[f64], tol: f64, f: impl Fn(f64) -> Option<Vec3>, off: impl Fn(f64, Vec3) -> f64) -> Option<Spline> {
    let mut todo: Vec<(f64, f64, u32)> = breaks.windows(2).rev().map(|w| (w[0], w[1], 0)).collect();
    let mut done: Vec<Piece> = vec![];
    while let Some((a, b, deep)) = todo.pop() {
        let mut v = [Vec3::ZERO; N];
        for (v, x) in v.iter_mut().zip(rule().nodes) { *v = f(if x == 1.0 { b } else { a + (b - a) * x })?; }
        let p = Piece::through(a, b, &v);
        if deep < DEEP && done.len() + todo.len() < 512 && p.worst(&off) > tol { let m = 0.5 * (a + b); todo.extend([(m, b, deep + 1), (a, m, deep + 1)]); } else { done.push(p); }
    }
    let mut smooth = vec![];
    for i in 1..done.len() {
        let (mut l, mut r) = (done[i - 1].clone(), done[i].clone());
        smoothed(&mut l, &mut r);
        // Not where the function itself has a kink.
        let ok = l.worst(&off).max(r.worst(&off)) <= 4.0 * tol.max(done[i - 1].worst(&off)).max(done[i].worst(&off));
        if ok { (done[i - 1], done[i]) = (l, r); }
        smooth.push(ok);
    }
    Some(Spline { poles: joined(&done, &smooth), knots: Knots::of(done.iter().map(|p| p.a).chain(done.last().map(|p| p.b)).collect(), &smooth) })
}

/// Poles row by row, `across` of them in the second direction.
pub struct Sheet { pub u: Knots, pub v: Knots, pub poles: Vec<Vec3>, pub across: usize }

/// The same for a function of two variables, which gives its values for all pairs, `u` by `u`.
pub fn surface(bu: &[f64], bv: &[f64], tol: f64, f: impl Fn(&[f64], &[f64]) -> Option<Vec<Vec3>>) -> Option<Sheet> {
    let r = rule();
    let (mut us, mut vs) = (clean(bu), clean(bv));
    let nodes = |k: &[f64]| -> Vec<f64> { k.windows(2).flat_map(|w| r.nodes.map(|x| if x == 1.0 { w[1] } else { w[0] + (w[1] - w[0]) * x })).collect() };
    let spots = |k: &[f64]| -> Vec<f64> { k.windows(2).flat_map(|w| r.spots.map(|x| w[0] + (w[1] - w[0]) * x)).collect() };
    let mut deep = 0;
    // Values at the nodes, `u` by `u`.
    let (grid, cols) = loop {
        let (nu, nv) = (nodes(&us), nodes(&vs));
        let w = nv.len();
        let grid = f(&nu, &nv)?;
        let value = |i: usize, j: usize| grid[i * w + j];
        // Pieces that are too far off between the nodes, in both directions.
        let (su, sv) = (spots(&us), spots(&vs));
        let (mut bad_u, mut bad_v) = (vec![false; us.len() - 1], vec![false; vs.len() - 1]);
        for (at, p) in f(&su, &nv)?.iter().enumerate() {
            let (k, j) = (at / w, at % w);
            let i = k / DEGREE;
            if !bad_u[i] { bad_u[i] = p.dist(blend(&r.from_nodes()[k % DEGREE], (0..N).map(|n| value(i * N + n, j)))) > tol; }
        }
        for (at, p) in f(&nu, &sv)?.iter().enumerate() {
            let (i, k) = (at / sv.len(), at % sv.len());
            let j = k / DEGREE;
            if !bad_v[j] { bad_v[j] = p.dist(blend(&r.from_nodes()[k % DEGREE], (0..N).map(|n| value(i, j * N + n)))) > tol; }
        }
        let halved = |k: &[f64], bad: &[bool]| -> Vec<f64> { k.windows(2).zip(bad).flat_map(|(w, b)| if *b { vec![w[0], 0.5 * (w[0] + w[1])] } else { vec![w[0]] }).chain(k.last().copied()).collect() };
        let (a, b) = (halved(&us, &bad_u), halved(&vs, &bad_v));
        if a.len() == us.len() && b.len() == vs.len() || deep >= DEEP || a.len() * b.len() > 1200 { break (grid, w); }
        (us, vs) = (a, b);
        deep += 1;
    };
    // First along v at every node of u, then along u for every pole in v.
    let mut rows: Vec<Vec<Piece>> = grid.chunks(cols).map(|row| pieces(&vs, row)).collect();
    let sv = joints(&mut rows, tol);
    let rows: Vec<Vec<Vec3>> = rows.iter().map(|p| joined(p, &sv)).collect();
    let across = rows[0].len();
    let mut lines: Vec<Vec<Piece>> = (0..across).map(|m| pieces(&us, &rows.iter().map(|r| r[m]).collect::<Vec<_>>())).collect();
    let su = joints(&mut lines, tol);
    let lines: Vec<Vec<Vec3>> = lines.iter().map(|p| joined(p, &su)).collect();
    let poles = (0..lines[0].len()).flat_map(|i| lines.iter().map(move |l| l[i])).collect();
    Some(Sheet { u: Knots::of(us, &su), v: Knots::of(vs, &sv), poles, across })
}

impl Rule {
    /// Values at the spots straight from those at the nodes.
    fn from_nodes(&self) -> &'static [[f64; N]; DEGREE] {
        static T: OnceLock<[[f64; N]; DEGREE]> = OnceLock::new();
        T.get_or_init(|| self.values.map(|w| std::array::from_fn(|n| (0..N).map(|i| w[i] * self.poles[i][n]).sum())))
    }
}

/// Without breaks so close to an end that only rounding can have put them there.
fn clean(k: &[f64]) -> Vec<f64> {
    let (a, b) = (k[0], k[k.len() - 1]);
    let e = 1e-6 * (b - a);
    k.iter().copied().filter(|x| *x == a || *x == b || *x > a + e && *x < b - e).collect()
}

fn pieces(k: &[f64], v: &[Vec3]) -> Vec<Piece> { k.windows(2).zip(v.chunks_exact(N)).map(|(w, v)| Piece::through(w[0], w[1], &std::array::from_fn(|i| v[i]))).collect() }

/// Makes all rows smooth at the joints where they nearly are.
fn joints(rows: &mut [Vec<Piece>], tol: f64) -> Vec<bool> {
    (1..rows[0].len()).map(|i| {
        // The weight of the pole next to an end is 0.4 at most.
        let ok = rows.iter().all(|r| (r[i - 1].slope(true) - r[i].slope(false)).norm() * 0.2 * r[i - 1].reach().max(r[i].reach()) <= 4.0 * tol);
        if ok { for r in rows.iter_mut() { let (l, r) = r.split_at_mut(i); smoothed(&mut l[i - 1], &mut r[0]); } }
        ok
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Value of a spline by de Boor's rule.
    fn value(k: &Knots, p: &[Vec3], t: f64) -> Vec3 {
        let u: Vec<f64> = k.at.iter().zip(&k.times).flat_map(|(k, n)| std::iter::repeat_n(*k, *n as usize)).collect();
        assert_eq!(u.len(), p.len() + N);
        let s = (DEGREE..p.len()).rev().find(|i| u[*i] <= t).unwrap();
        let mut d: Vec<Vec3> = p[s - DEGREE..=s].to_vec();
        for r in 1..N { for j in (r..N).rev() { let a = (t - u[s - DEGREE + j]) / (u[s + 1 + j - r] - u[s - DEGREE + j]); d[j] = d[j - 1] * (1.0 - a) + d[j] * a; } }
        d[DEGREE]
    }

    #[test]
    fn a_circle_takes_few_pieces() {
        let f = |t: f64| Some(Vec3::new(10.0 * t.cos(), 10.0 * t.sin(), t));
        let s = curve(&[0.0, 6.0], 1e-8, f, |t, v| f(t).unwrap().dist(v)).unwrap();
        assert!(s.knots.at.len() <= 9, "{:?}", s.knots.at);
        assert!(s.knots.times[1..s.knots.at.len() - 1].iter().all(|m| *m == 7), "smooth everywhere");
        for i in 0..=1000 { let t = 6.0 * i as f64 / 1000.0; assert!(value(&s.knots, &s.poles, t).dist(f(t).unwrap()) < 4e-8, "{t}"); }
    }

    #[test]
    fn a_kink_stays() {
        let f = |t: f64| Some(Vec3::new(t, (t - 1.0).abs(), 0.0));
        let s = curve(&[0.0, 1.0, 2.0], 1e-9, f, |t, v| f(t).unwrap().dist(v)).unwrap();
        assert_eq!((s.knots.at.len(), s.knots.times[1]), (3, 8));
        for i in 0..=100 { let t = i as f64 / 50.0; assert!(value(&s.knots, &s.poles, t).dist(f(t).unwrap()) < 1e-9, "{t}"); }
    }

    #[test]
    fn a_wavy_sheet() {
        let f = |u: f64, v: f64| Some(Vec3::new(u, v, (2.0 * u).sin() * v.cos() + 0.1 * u * v));
        let s = surface(&[0.0, 1.0, 3.0], &[-1.0, 2.0], 1e-8, |us, vs| us.iter().flat_map(|u| vs.iter().map(move |v| f(*u, *v))).collect()).unwrap();
        assert!(s.u.at.len() <= 9 && s.v.at.len() <= 5, "{:?} {:?}", s.u.at, s.v.at);
        for i in 0..=30 { for j in 0..=30 {
            let (u, v) = (3.0 * i as f64 / 30.0, -1.0 + 3.0 * j as f64 / 30.0);
            let line: Vec<Vec3> = s.poles.chunks(s.across).map(|r| value(&s.v, r, v)).collect();
            assert!(value(&s.u, &line, u).dist(f(u, v).unwrap()) < 1e-7, "{u} {v}");
        } }
    }
}
