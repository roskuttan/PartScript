//! Sums, differences and common parts of flat shapes, exact for straight and round sides.
//!
//! Every side is split where it meets the other shape. A piece then lies inside, outside or on
//! the border of the other shape, and that decides whether it belongs to the result. What is
//! left closes up into loops. Free-form sides cannot be split, so nothing may cross them.
//!
//! Only sides whose boxes meet are compared, so the time grows with the number of sides and not
//! with its square.
use crate::kernel::{BoolOp, Profile, Seg2};
use crate::shape::{Bad, bad, reversed, seg_ends, signed_area, sweep_ccw};
use kern_math::{Point2, Vec2, Vec3, tol};
use std::collections::{HashMap, HashSet};
use std::f64::consts::{PI, TAU};

/// Closed, with the material on its left: outlines turn left and holes turn right.
pub type Loop = Vec<Seg2>;

/// Points this close are one point, and borders this close run along each other.
pub const NEAR: f64 = 10.0 * tol::LINEAR;

/// Centre, radius, start angle and the angle to the end, negative clockwise.
pub fn round(s: &Seg2) -> Option<(Point2, f64, f64, f64)> {
    match s {
        Seg2::Arc { a, b, center, ccw } => {
            let v = *a - *center;
            Some((*center, v.norm(), v.y.atan2(v.x), if *ccw { sweep_ccw(*a, *b, *center) } else { -sweep_ccw(*b, *a, *center) }))
        }
        Seg2::Circle { center, r, ccw } => Some((*center, *r, 0.0, if *ccw { TAU } else { -TAU })),
        _ => None,
    }
}

pub fn free(s: &Seg2) -> bool { matches!(s, Seg2::Spline(_) | Seg2::Ellipse { .. }) }

pub fn length(s: &Seg2) -> f64 {
    match (s, round(s)) {
        (_, Some((_, r, _, turn))) => r * turn.abs(),
        (Seg2::Line { a, b }, _) => a.dist(*b),
        _ => rough(s).windows(2).map(|w| w[0].dist(w[1])).sum(),
    }
}

/// The point at the share `t` of a side.
pub fn point(s: &Seg2, t: f64) -> Point2 {
    if let Some((c, r, start, turn)) = round(s) { let (y, x) = (start + turn * t).sin_cos(); return c + Vec2::new(x, y) * r; }
    match s {
        Seg2::Line { a, b } => a.lerp(*b, t),
        _ => { let p = rough(s); p[((p.len() - 1) as f64 * t).round() as usize] }
    }
}

/// The share of a side at which `p` lies. Before the start it is negative, after the end above 1.
pub fn share(s: &Seg2, p: Point2) -> f64 {
    if let Some((c, _, start, turn)) = round(s) {
        let v = p - c;
        let t = ((v.y.atan2(v.x) - start) * turn.signum()).rem_euclid(TAU);
        let rest = TAU - turn.abs();
        return if t > turn.abs() + rest / 2.0 { t - TAU } else { t } / turn.abs();
    }
    let Seg2::Line { a, b } = s else { return 0.0 };
    (p - *a).dot(*b - *a) / (*b - *a).norm2()
}

/// Whether `p` lies on a straight or round side.
fn on(s: &Seg2, p: Point2) -> bool { !free(s) && point(s, share(s, p).clamp(0.0, 1.0)).dist(p) < NEAR }

/// Points along a free-form side, close enough to it to tell where other things lie.
pub fn rough(s: &Seg2) -> Vec<Point2> {
    match s {
        Seg2::Ellipse { center, a, b } => (0..=128).map(|i| { let (y, x) = (TAU * (i % 128) as f64 / 128.0).sin_cos(); *center + *a * x + *b * y }).collect(),
        Seg2::Spline(p) => {
            let n = p.len();
            if n < 3 { return p.clone(); }
            let closed = p[0] == p[n - 1];
            // Slopes over the length, from the parabola through each point and its neighbours.
            let slope = |a: Point2, b: Point2, c: Point2| { let (h, k) = (a.dist(b), b.dist(c)); ((b - a) / h * k + (c - b) / k * h) / (h + k) };
            let mid = |i: usize| slope(p[i - 1], p[i], p[i + 1]);
            let end = |a: Point2, b: Point2, m: Vec2| (b - a) / a.dist(b) * 2.0 - m;
            let around = slope(p[n - 2], p[0], p[1]);
            let m: Vec<Vec2> = (0..n).map(|i| match i {
                0 => if closed { around } else { end(p[0], p[1], mid(1)) },
                i if i == n - 1 => if closed { around } else { end(p[n - 2], p[n - 1], mid(n - 2)) },
                i => mid(i),
            }).collect();
            let mut out = vec![p[0]];
            for i in 1..n {
                let h = p[i - 1].dist(p[i]);
                for k in 1..=8 {
                    let t = f64::from(k) / 8.0;
                    let (u, w) = (t * t, t * t * t);
                    out.push(p[i - 1] * (2.0 * w - 3.0 * u + 1.0) + m[i - 1] * (h * (w - 2.0 * u + t)) + p[i] * (3.0 * u - 2.0 * w) + m[i] * (h * (w - u)));
                }
            }
            out
        }
        _ => vec![point(s, 0.0), point(s, 1.0)],
    }
}

/// Smallest and largest coordinates.
pub type Box2 = (Point2, Point2);

pub fn bounds(s: &Seg2) -> Box2 {
    let p = match (s, round(s)) {
        (_, Some((c, r, ..))) => {
            let far = [Vec2::new(r, 0.0), Vec2::new(0.0, r), Vec2::new(-r, 0.0), Vec2::new(0.0, -r)].map(|v| c + v);
            far.into_iter().filter(|p| on(s, *p)).chain(seg_ends(s).into_iter().flat_map(|e| [e.0, e.1])).collect()
        }
        _ => rough(s),
    };
    let around = Vec2::new(NEAR, NEAR);
    (p.iter().fold(p[0], |a, b| a.min(*b)) - around, p.iter().fold(p[0], |a, b| a.max(*b)) + around)
}

fn apart(a: &Box2, b: &Box2) -> bool { a.1.x < b.0.x || b.1.x < a.0.x || a.1.y < b.0.y || b.1.y < a.0.y }

/// Where two straight or round sides meet: ends of one that lie on the other, and crossings.
pub fn meet(a: &Seg2, b: &Seg2) -> Vec<Point2> {
    let mut v: Vec<Point2> = vec![];
    for (s, o) in [(a, b), (b, a)] {
        if let Some((p, q)) = seg_ends(s) { for e in [p, q] { if on(o, e) && v.iter().all(|x| x.dist(e) >= NEAR) { v.push(e); } } }
    }
    let mut crossing = |p: Point2| {
        if !on(a, p) || !on(b, p) { return; }
        // Next to an end that touches, or where both run along each other, it is the same meeting.
        let same = |e: &Point2| {
            let (t, mut u) = (share(a, *e), share(a, p));
            if matches!(a, Seg2::Circle { .. }) { u -= (u - t).round(); }
            e.dist(p) < NEAR || on(b, point(a, (t + u) / 2.0))
        };
        if !v.iter().any(same) { v.push(p); }
    };
    match (round(a), round(b)) {
        (None, None) => {
            let (Seg2::Line { a: p, b: q }, Seg2::Line { a: r, b: s }) = (a, b) else { return v };
            let (u, w) = (*q - *p, *s - *r);
            let d = u.cross(w);
            if d.abs() > 1e-12 * u.norm() * w.norm() { crossing(*p + u * ((*r - *p).cross(w) / d)); }
        }
        (Some(c), None) | (None, Some(c)) => {
            let Seg2::Line { a: p, b: q } = (if round(a).is_some() { b } else { a }) else { return v };
            let (c, r) = (c.0, c.1);
            let u = (*q - *p) / p.dist(*q);
            let foot = *p + u * (c - *p).dot(u);
            let h = foot.dist(c);
            if (h - r).abs() < NEAR { crossing(foot); }
            else if h < r { let w = u * ((r - h) * (r + h)).sqrt(); crossing(foot - w); crossing(foot + w); }
        }
        (Some((c, r, ..)), Some((k, s, ..))) => {
            let d = c.dist(k);
            if d < NEAR {
                // Two whole circles that are the same have no ends to split them.
                if (r - s).abs() < NEAR && v.is_empty() && seg_ends(a).is_none() && seg_ends(b).is_none() { v.extend([c + Vec2::new(r, 0.0), c - Vec2::new(r, 0.0)]); }
                return v;
            }
            let u = (k - c) / d;
            let x = (d * d + (r - s) * (r + s)) / (2.0 * d);
            if (d - (r + s)).abs() < NEAR || (d - (r - s).abs()).abs() < NEAR { crossing(c + u * (r * x.signum())); }
            else if x.abs() < r { let h = u.perp() * ((r - x) * (r + x)).sqrt(); crossing(c + u * x - h); crossing(c + u * x + h); }
        }
    }
    v
}

/// Whether something comes close to a free-form side.
pub fn touches(a: &Seg2, b: &Seg2) -> bool {
    let sides = |s: &Seg2| if free(s) { rough(s).windows(2).filter(|w| w[0] != w[1]).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect() } else { vec![s.clone()] };
    let (p, q) = (sides(a), sides(b));
    let boxes: Vec<_> = q.iter().map(bounds).collect();
    p.iter().any(|s| { let own = bounds(s); q.iter().zip(&boxes).any(|(t, b)| !apart(&own, b) && !meet(s, t).is_empty()) })
}

/// The angle under which `p` sees the line from `a` to `b`.
fn chord(a: Point2, b: Point2, p: Point2) -> f64 { (a - p).cross(b - p).atan2((a - p).dot(b - p)) }

/// The angle under which `p` sees a side, from its start to its end.
fn seen(s: &Seg2, p: Point2) -> f64 {
    match s {
        Seg2::Line { a, b } => chord(*a, *b, p),
        // From inside its circle an arc is seen to turn one way only, from outside by less than half a turn.
        Seg2::Arc { a, b, center, ccw } => match (p.dist(*center) < a.dist(*center), *ccw) {
            (true, true) => sweep_ccw(*a, *b, p),
            (true, false) => -sweep_ccw(*b, *a, p),
            (false, _) => chord(*a, *b, p),
        },
        Seg2::Circle { center, r, ccw } => if p.dist(*center) < *r { if *ccw { TAU } else { -TAU } } else { 0.0 },
        Seg2::Ellipse { center, a, b } => {
            let v = p - *center;
            if (v.dot(*a) / a.norm2()).powi(2) + (v.dot(*b) / b.norm2()).powi(2) < 1.0 { TAU * a.cross(*b).signum() } else { 0.0 }
        }
        Seg2::Spline(_) => rough(s).windows(2).map(|w| chord(w[0], w[1], p)).sum(),
    }
}

/// A shape with its sides, one loop after the other, and a tree of runs over them.
pub struct Flat<'a> { loops: &'a [Loop], sides: Vec<Side<'a>>, runs: Vec<Run>, top: Option<usize> }

pub struct Side<'a> { pub seg: &'a Seg2, pub of: usize, pub bounds: Box2 }

/// Sides that follow each other, or several whole loops. From outside its box a run is seen
/// under the same angle as the line from its start to its end.
struct Run { ends: (Point2, Point2), bounds: Box2, parts: Parts }

enum Parts { Side(usize), Runs(usize, usize) }

/// Joins runs two by two until one is left.
fn join(runs: &mut Vec<Run>, mut row: Vec<usize>, whole_loops: bool) -> Option<usize> {
    while row.len() > 1 {
        row = row.chunks(2).map(|p| {
            let [i, j] = *p else { return p[0] };
            let (a, b) = (&runs[i], &runs[j]);
            let ends = (a.ends.0, if whole_loops { a.ends.0 } else { b.ends.1 });
            runs.push(Run { ends, bounds: (a.bounds.0.min(b.bounds.0), a.bounds.1.max(b.bounds.1)), parts: Parts::Runs(i, j) });
            runs.len() - 1
        }).collect();
    }
    row.pop()
}

impl<'a> Flat<'a> {
    pub fn new(loops: &'a [Loop]) -> Self {
        let sides: Vec<Side> = loops.iter().enumerate().flat_map(|(of, l)| l.iter().map(move |seg| Side { seg, of, bounds: bounds(seg) })).collect();
        let mut runs: Vec<Run> = sides.iter().enumerate().map(|(i, s)| Run { ends: seg_ends(s.seg).unwrap_or_default(), bounds: s.bounds, parts: Parts::Side(i) }).collect();
        let (mut tops, mut at) = (vec![], 0);
        for l in loops { tops.extend(join(&mut runs, (at..at + l.len()).collect(), false)); at += l.len(); }
        let top = join(&mut runs, tops, true);
        Self { loops, sides, runs, top }
    }

    /// Whether `p` lies in the material, away from its border.
    pub fn holds(&self, p: Point2) -> bool {
        let (mut angle, mut open) = (0.0, Vec::from_iter(self.top));
        while let Some(i) = open.pop() {
            let r = &self.runs[i];
            if apart(&r.bounds, &(p, p)) { angle += chord(r.ends.0, r.ends.1, p); continue; }
            match r.parts {
                Parts::Runs(a, b) => open.extend([a, b]),
                Parts::Side(i) => angle += seen(self.sides[i].seg, p),
            }
        }
        angle > PI
    }

    /// For each loop the same one of the other shape, and whether it runs the same way.
    fn twins(&self, other: &Flat) -> Vec<Option<(usize, bool)>> {
        // Both directions have the same corners, so also the same first one.
        let key = |l: &Loop| {
            let of = |s: &Seg2| match (s, seg_ends(s)) { (Seg2::Circle { center, .. } | Seg2::Ellipse { center, .. }, _) => *center, (_, Some(e)) => e.0, _ => Vec2::ZERO };
            let p = l.iter().map(of).min_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y))).unwrap_or_default();
            (l.len(), p.x.to_bits(), p.y.to_bits())
        };
        let mut known: HashMap<_, Vec<usize>> = HashMap::new();
        for (j, l) in other.loops.iter().enumerate() { known.entry(key(l)).or_default().push(j); }
        let same = |l: &Loop, j: usize| if *l == other.loops[j] { Some((j, true)) } else if *l == reversed(&other.loops[j]) { Some((j, false)) } else { None };
        self.loops.iter().map(|l| known.get(&key(l))?.iter().find_map(|j| same(l, *j))).collect()
    }
}

/// Pairs of sides whose boxes meet, found by going through all of them from left to right.
pub fn neighbours(a: &[Side], b: &[Side]) -> Result<Vec<(usize, usize)>, Bad> {
    let order = |v: &[Side]| { let mut o: Vec<usize> = (0..v.len()).collect(); o.sort_by(|i, j| v[*i].bounds.0.x.total_cmp(&v[*j].bounds.0.x)); o };
    let (left, right) = (order(a), order(b));
    let (mut i, mut j, mut work) = (0, 0, 0);
    let (mut open_a, mut open_b): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
    let mut out = vec![];
    while i < left.len() || j < right.len() {
        let from_a = j == right.len() || i < left.len() && a[left[i]].bounds.0.x <= b[right[j]].bounds.0.x;
        let before = out.len();
        if from_a {
            let k = left[i];
            i += 1;
            open_b.retain(|o| b[*o].bounds.1.x >= a[k].bounds.0.x);
            out.extend(open_b.iter().filter(|o| !apart(&a[k].bounds, &b[**o].bounds)).map(|o| (k, *o)));
            work += open_b.len();
            open_a.push(k);
        } else {
            let k = right[j];
            j += 1;
            open_a.retain(|o| a[*o].bounds.1.x >= b[k].bounds.0.x);
            out.extend(open_a.iter().filter(|o| !apart(&a[**o].bounds, &b[k].bounds)).map(|o| (*o, k)));
            work += open_a.len();
            open_b.push(k);
        }
        // Up to a million pairs, or as much time spent on looking at boxes.
        work += 1000 * (out.len() - before);
        if work > 1_000_000_000 { return bad("too many sides lie close to each other", "draw them with fewer points"); }
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place { In, Out, /// On the border, with the material on the same side.
    Along, /// On the border, with the material on the other side.
    Against }

/// A side, or a part of one, between two corners.
#[derive(Clone, Debug)]
struct Piece { from: usize, to: usize, seg: Seg2, /// Whether it is the first of its loop.
    first: bool }

/// Points that are farther from each other than `NEAR`, sorted into cells of that size.
#[derive(Default)]
struct Corners { all: Vec<Point2>, cells: HashMap<(i64, i64), Vec<usize>> }

impl Corners {
    fn id(&mut self, p: Point2) -> usize {
        let (x, y) = ((p.x / NEAR).floor() as i64, (p.y / NEAR).floor() as i64);
        let around = (x - 1..=x + 1).flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y)));
        if let Some(i) = around.filter_map(|c| self.cells.get(&c)).flatten().copied().filter(|i| self.all[*i].dist(p) < NEAR).min() { return i; }
        self.all.push(p);
        self.cells.entry((x, y)).or_default().push(self.all.len() - 1);
        self.all.len() - 1
    }

    fn from_left(&self) -> Vec<usize> { let mut v: Vec<usize> = (0..self.all.len()).collect(); v.sort_by(|a, b| self.all[*a].x.total_cmp(&self.all[*b].x)); v }
}

/// Loops that the other shape does not touch, and the pieces of all others. `met` tells which
/// sides meet it, and `order` holds the corners from left to right.
fn split(f: &Flat, met: &[bool], corners: &mut Corners, order: &[usize]) -> (Vec<usize>, Vec<Piece>) {
    let (mut whole, mut pieces): (Vec<usize>, Vec<Piece>) = (vec![], vec![]);
    let mut rest = f.sides.iter().zip(met);
    for (i, l) in f.loops.iter().enumerate() {
        let sides: Vec<(&Side, &bool)> = rest.by_ref().take(l.len()).collect();
        if !sides.iter().any(|s| *s.1) { whole.push(i); continue; }
        let start = pieces.len();
        for (Side { seg: s, bounds: (lo, hi), .. }, met) in sides {
            // Borders that run along each other must be split at the same corners, also at those
            // where only one of them meets something else.
            let (from, to) = if *met { (order.partition_point(|c| corners.all[*c].x < lo.x), order.partition_point(|c| corners.all[*c].x <= hi.x)) } else { (0, 0) };
            let mut cut: Vec<usize> = order[from..to].iter().copied().filter(|c| { let p = corners.all[*c]; lo.y <= p.y && p.y <= hi.y && on(s, p) }).collect();
            cut.sort_by(|a, b| share(s, corners.all[*a]).total_cmp(&share(s, corners.all[*b])));
            let run = if let Some((a, b)) = seg_ends(s) {
                let (a, b) = (corners.id(a), corners.id(b));
                cut.retain(|c| *c != a && *c != b);
                [vec![a], cut, vec![b]].concat()
            } else if let (Some((c, ..)), Some(first)) = (round(s), cut.first().copied()) {
                if cut.len() == 1 { cut.push(corners.id(c * 2.0 - corners.all[first])); }
                cut.push(first);
                cut
            } else { continue };
            for w in run.windows(2) {
                let (a, b) = (corners.all[w[0]], corners.all[w[1]]);
                let seg = match s {
                    Seg2::Line { .. } => Seg2::Line { a, b },
                    Seg2::Arc { center, ccw, .. } | Seg2::Circle { center, ccw, .. } => Seg2::Arc { a, b, center: *center, ccw: *ccw },
                    Seg2::Spline(p) => { let mut p = p.clone(); let n = p.len(); p[0] = a; p[n - 1] = b; Seg2::Spline(p) }
                    Seg2::Ellipse { .. } => continue,
                };
                if w[0] != w[1] { pieces.push(Piece { from: w[0], to: w[1], seg, first: pieces.len() == start }); }
            }
        }
    }
    (whole, pieces)
}

fn unclean<T>() -> Result<T, Bad> { bad("the two shapes touch in a way that leaves no clean outline", "move one of them a little, or extrude first and combine the bodies") }

/// Closes pieces up into loops.
fn close(pieces: &[Piece]) -> Result<Vec<Loop>, Bad> {
    let mut starts: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut ends: HashMap<usize, usize> = HashMap::new();
    for (i, p) in pieces.iter().enumerate() { starts.entry(p.from).or_default().push(i); *ends.entry(p.to).or_default() += 1; }
    if starts.len() != ends.len() || starts.iter().any(|(c, v)| ends.get(c) != Some(&v.len())) { return unclean(); }
    // Around a corner the material that a piece has on its left ends at the next piece clockwise.
    let next = |i: usize| -> usize {
        let v = &starts[&pieces[i].to];
        if v.len() == 1 { return v[0]; }
        let step = v.iter().chain([&i]).map(|k| length(&pieces[*k].seg)).fold(f64::INFINITY, f64::min) * 0.01;
        let ray = |s: &Seg2, end: bool| { let t = step / length(s); if end { point(s, 1.0 - t) - point(s, 1.0) } else { point(s, t) - point(s, 0.0) } };
        let back = ray(&pieces[i].seg, true);
        let angle = |k: usize| { let out = ray(&pieces[k].seg, false); let t = out.cross(back).atan2(out.dot(back)); if t <= 0.0 { t + TAU } else { t } };
        v.iter().copied().min_by(|a, b| angle(*a).total_cmp(&angle(*b))).unwrap_or(v[0])
    };
    let mut used = vec![false; pieces.len()];
    let mut out = vec![];
    for start in 0..pieces.len() {
        if used[start] { continue; }
        let (mut l, mut i) = (vec![], start);
        loop {
            if used[i] { return unclean(); }
            used[i] = true;
            l.push(pieces[i].seg.clone());
            i = next(i);
            if i == start { break; }
        }
        // Between borders that run along each other nothing is left but a sliver.
        if signed_area(&l).abs() > NEAR * l.iter().map(length).sum::<f64>() { out.push(tidy(l)); }
    }
    Ok(out)
}

/// Joins sides that go on in the next one.
pub fn tidy(l: Loop) -> Loop {
    let goes_on = |a: &Seg2, b: &Seg2| match (a, b) {
        (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) => { let (u, v) = (*b - *a, *d - *c); u.dot(v) > 0.0 && u.cross(v).abs() < 1e-9 * u.norm() * v.norm() }
        (Seg2::Arc { a, center, ccw, .. }, Seg2::Arc { a: b, center: k, ccw: w, .. }) => ccw == w && center.dist(*k) < NEAR && (a.dist(*center) - b.dist(*k)).abs() < NEAR,
        _ => false,
    };
    let n = l.len();
    let Some(corner) = (0..n).find(|i| !goes_on(&l[(i + n - 1) % n], &l[*i])) else {
        let Seg2::Arc { a, center, ccw, .. } = l[0] else { return l };
        return vec![Seg2::Circle { center, r: a.dist(center), ccw }];
    };
    let mut out: Loop = vec![];
    for i in 0..n {
        let s = &l[(corner + i) % n];
        match (out.last_mut(), s) {
            // A circle that touches another side in one point stays two arcs.
            (Some(last), Seg2::Line { b: e, .. } | Seg2::Arc { b: e, .. }) if goes_on(last, s) && seg_ends(last).is_some_and(|x| x.0 != *e) => if let Seg2::Line { b, .. } | Seg2::Arc { b, .. } = last { *b = *e },
            _ => out.push(s.clone()),
        }
    }
    out
}

/// Where each piece lies to the other shape.
fn places(own: &[Piece], pieces: &[Piece], other: &Flat, meetings: &HashSet<usize>) -> Vec<Place> {
    let ends = |p: &Piece| (p.from.min(p.to), p.from.max(p.to));
    let mut known: HashMap<(usize, usize), Vec<&Piece>> = HashMap::new();
    for p in pieces { known.entry(ends(p)).or_default().push(p); }
    let mut last = Place::Out;
    own.iter().map(|p| {
        // It can only change where the borders meet.
        if p.first || meetings.contains(&p.from) {
            let m = point(&p.seg, 0.5);
            last = match known.get(&ends(p)).into_iter().flatten().find(|o| on(&o.seg, m)) {
                Some(o) => if o.from == p.from { Place::Along } else { Place::Against },
                None => if other.holds(m) { Place::In } else { Place::Out },
            };
        }
        last
    }).collect()
}

/// The result, and how many outlines of `b` cut nothing from `a`.
pub fn combine(a: &[Loop], b: &[Loop], op: BoolOp) -> Result<(Vec<Loop>, usize), Bad> {
    let (a, b) = (Flat::new(a), Flat::new(b));
    let (twins_a, twins_b) = (a.twins(&b), b.twins(&a));
    let mut corners = Corners::default();
    for (p, q) in a.sides.iter().chain(&b.sides).filter_map(|s| seg_ends(s.seg)) { corners.id(p); corners.id(q); }
    let (mut met_a, mut met_b, mut meetings) = (vec![false; a.sides.len()], vec![false; b.sides.len()], HashSet::new());
    for (x, y) in neighbours(&a.sides, &b.sides)? {
        let (s, t) = (&a.sides[x], &b.sides[y]);
        if twins_a[s.of].is_some_and(|m| m.0 == t.of) { continue; }
        if free(s.seg) || free(t.seg) {
            if touches(s.seg, t.seg) { return bad("free-form sides cannot be split where the shapes meet", "extrude first and combine the bodies"); }
            continue;
        }
        for p in meet(s.seg, t.seg) { meetings.insert(corners.id(p)); met_a[x] = true; met_b[y] = true; }
    }
    let order = corners.from_left();
    let (whole_a, pieces_a) = split(&a, &met_a, &mut corners, &order);
    let (whole_b, pieces_b) = split(&b, &met_b, &mut corners, &order);

    let of_loop = |l: &Loop, twin: Option<(usize, bool)>, other: &Flat| match twin {
        Some((_, along)) => if along { Place::Along } else { Place::Against },
        None => if other.holds(point(&l[0], 0.5)) { Place::In } else { Place::Out },
    };
    let first = |p: Place| match op {
        BoolOp::Union => matches!(p, Place::Out | Place::Along),
        BoolOp::Intersection => matches!(p, Place::In | Place::Along),
        BoolOp::Difference => matches!(p, Place::Out | Place::Against),
    };
    let second = |p: Place| p == if op == BoolOp::Union { Place::Out } else { Place::In };
    let turned = op == BoolOp::Difference;

    let keep_a = places(&pieces_a, &pieces_b, &b, &meetings);
    let keep_b = places(&pieces_b, &pieces_a, &a, &meetings);
    let mut keep: Vec<Piece> = pieces_a.iter().zip(keep_a).filter(|(_, at)| first(*at)).map(|(p, _)| p.clone()).collect();
    keep.extend(pieces_b.iter().zip(keep_b).filter(|(_, at)| second(*at)).map(|(p, _)| {
        if !turned { return p.clone(); }
        Piece { from: p.to, to: p.from, seg: reversed(std::slice::from_ref(&p.seg)).swap_remove(0), first: false }
    }));
    let mut out = close(&keep)?;
    out.extend(whole_a.iter().map(|i| (&a.loops[*i], twins_a[*i])).filter(|(l, twin)| first(of_loop(l, *twin, &b))).map(|(l, _)| l.clone()));
    let mut missed = 0;
    for (l, twin) in whole_b.iter().map(|i| (&b.loops[*i], twins_b[*i])) {
        let at = of_loop(l, twin, &a);
        if second(at) { out.push(if turned { reversed(l) } else { l.clone() }); }
        if turned && at == Place::Out && signed_area(l) > 0.0 {
            let own = Flat::new(std::slice::from_ref(l));
            if !a.loops.iter().any(|m| own.holds(point(&m[0], 0.5))) { missed += 1; }
        }
    }
    Ok((out, missed))
}

/// The loops of many shapes together, joined two by two.
pub fn gather(mut shapes: Vec<Vec<Loop>>) -> Result<Vec<Loop>, Bad> {
    while shapes.len() > 1 {
        let pairs = shapes.chunks(2).map(|p| match p { [a, b] => Ok(combine(a, b, BoolOp::Union)?.0), _ => Ok(p[0].clone()) });
        shapes = pairs.collect::<Result<_, Bad>>()?;
    }
    Ok(shapes.pop().unwrap_or_default())
}

/// Each outline with the holes in it.
pub fn regions(loops: Vec<Loop>) -> Vec<(Loop, Vec<Loop>)> {
    let (outer, holes): (Vec<Loop>, Vec<Loop>) = loops.into_iter().partition(|l| signed_area(l) > 0.0);
    let around: Vec<(Flat, f64)> = outer.iter().map(|l| (Flat::new(std::slice::from_ref(l)), signed_area(l))).collect();
    let owner = |h: &Loop| { let p = point(&h[0], 0.5); (0..around.len()).filter(|i| around[*i].0.holds(p)).min_by(|i, j| around[*i].1.total_cmp(&around[*j].1)) };
    let owners: Vec<Option<usize>> = holes.iter().map(owner).collect();
    let mut out: Vec<(Loop, Vec<Loop>)> = outer.into_iter().map(|l| (l, vec![])).collect();
    for (h, i) in holes.into_iter().zip(owners) { if let Some(i) = i { out[i].1.push(h); } }
    out
}

pub struct Extent { pub area: f64, pub min: Vec3, pub max: Vec3, /// Whether no spline makes it an estimate.
    pub exact: bool }

/// The area of a shape and its box in model coordinates.
pub fn extent(p: &Profile) -> Extent {
    let (f, exact) = (&p.frame, !p.outer.iter().chain(p.holes.iter().flatten()).any(|s| matches!(s, Seg2::Spline(_))));
    let area = std::iter::once(&p.outer).chain(&p.holes).map(|l| signed_area(&l.iter().map(|s| if matches!(s, Seg2::Spline(_)) { Seg2::Spline(rough(s)) } else { s.clone() }).collect::<Vec<_>>())).sum();
    // How far the outline reaches along a model axis, whose view in the plane is `d`.
    let along = |x: f64, y: f64, o: f64| {
        let d = Vec2::new(x, y);
        let ends = |s: &Seg2| -> Vec<f64> {
            match (s, round(s)) {
                (Seg2::Ellipse { center, a, b }, _) => { let r = a.dot(d).hypot(b.dot(d)); vec![center.dot(d) - r, center.dot(d) + r] }
                (_, Some((c, r, ..))) => {
                    // Seen from its side every point of a circle is equally far.
                    let far = if d.norm() < 1e-12 { Vec2::new(r, 0.0) } else { d / d.norm() * r };
                    [c - far, c + far].into_iter().filter(|p| on(s, *p)).chain(seg_ends(s).into_iter().flat_map(|e| [e.0, e.1])).map(|p| p.dot(d)).collect()
                }
                _ => rough(s).into_iter().map(|p| p.dot(d)).collect(),
            }
        };
        let (lo, hi) = p.outer.iter().flat_map(ends).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
        let clean = |v: f64| if v.abs() < 1e-12 { 0.0 } else { v };
        (clean(o + lo), clean(o + hi))
    };
    let (x, y, o) = (f.x(), f.y(), f.origin());
    let r = [along(x.x, y.x, o.x), along(x.y, y.y, o.y), along(x.z, y.z, o.z)];
    Extent { area, min: Vec3::new(r[0].0, r[1].0, r[2].0), max: Vec3::new(r[0].1, r[1].1, r[2].1), exact }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::{self, Elem};
    use kern_math::Vec3;

    fn map(l: Vec<Loop>, f: impl Fn(Point2) -> Point2) -> Vec<Loop> {
        let o = f(Point2::ZERO);
        l.into_iter().map(|l| l.into_iter().map(|s| match s {
            Seg2::Line { a, b } => Seg2::Line { a: f(a), b: f(b) },
            Seg2::Arc { a, b, center, ccw } => Seg2::Arc { a: f(a), b: f(b), center: f(center), ccw },
            Seg2::Spline(p) => Seg2::Spline(p.into_iter().map(&f).collect()),
            Seg2::Circle { center, r, ccw } => Seg2::Circle { center: f(center), r, ccw },
            Seg2::Ellipse { center, a, b } => Seg2::Ellipse { center: f(center), a: f(a) - o, b: f(b) - o },
        }).collect()).collect()
    }
    fn at(l: Vec<Loop>, x: f64, y: f64) -> Vec<Loop> { map(l, |p| p + Vec2::new(x, y)) }
    fn turned(l: Vec<Loop>, deg: f64) -> Vec<Loop> { let (s, c) = deg.to_radians().sin_cos(); map(l, |p| Vec2::new(c * p.x - s * p.y, s * p.x + c * p.y)) }
    fn rect(w: f64, h: f64, r: f64) -> Vec<Loop> { vec![shape::rect(w, h, r).unwrap().outer] }
    fn circle(r: f64) -> Vec<Loop> { vec![shape::circle(r).unwrap().outer] }
    fn poly(p: &[[f64; 2]]) -> Vec<Loop> { vec![shape::poly(&p.iter().map(|p| Elem::Point(Vec3::new(p[0], p[1], 0.0))).collect::<Vec<_>>(), 0.0).unwrap().outer] }
    fn area(l: &[Loop]) -> f64 { l.iter().map(|l| signed_area(l)).sum() }
    fn op(a: &[Loop], b: &[Loop], o: BoolOp) -> Vec<Loop> { combine(a, b, o).unwrap().0 }
    fn inside(l: &[Loop], p: Point2) -> bool { Flat::new(l).holds(p) }
    fn closed(l: &[Loop]) -> bool { l.iter().filter(|l| seg_ends(&l[0]).is_some()).all(|l| (0..l.len()).all(|i| seg_ends(&l[i]).unwrap().1 == seg_ends(&l[(i + 1) % l.len()]).unwrap().0)) }
    fn sides(l: &[Loop]) -> Vec<usize> { let mut v: Vec<usize> = l.iter().map(Vec::len).collect(); v.sort(); v }

    #[test]
    fn known_results() {
        use BoolOp::*;
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9 * b.abs().max(1.0), "{a} instead of {b}");
        // A D-shaped shaft: the circle of radius 3 below y = 2.
        let d = op(&circle(3.0), &at(rect(20.0, 10.0, 0.0), 0.0, -3.0), Intersection);
        near(area(&d), PI * 9.0 - (9.0 * (2f64 / 3.0).acos() - 2.0 * 5f64.sqrt()));
        assert_eq!(sides(&d), [2]);
        // A cross, a frame with a round hole over its corner, a washer from two circles.
        let cross = op(&rect(10.0, 40.0, 0.0), &rect(40.0, 10.0, 0.0), Union);
        near(area(&cross), 700.0);
        assert_eq!(sides(&cross), [12]);
        let notch = op(&rect(20.0, 20.0, 0.0), &at(circle(4.0), 10.0, 10.0), Difference);
        near(area(&notch), 400.0 - PI * 4.0);
        assert_eq!(sides(&notch), [5]);
        assert_eq!(sides(&op(&circle(5.0), &circle(3.0), Difference)), [1, 1]);
        // A slot from a rectangle and two circles: the sides touch the circles.
        let slot = op(&op(&rect(20.0, 10.0, 0.0), &at(circle(5.0), 10.0, 0.0), Union), &at(circle(5.0), -10.0, 0.0), Union);
        near(area(&slot), 200.0 + PI * 25.0);
        assert_eq!(sides(&slot), [4]);
        // Neighbours lose the side between them; what lies on the border stays or goes whole.
        assert_eq!(sides(&op(&rect(10.0, 10.0, 0.0), &at(rect(10.0, 10.0, 0.0), 10.0, 0.0), Union)), [4]);
        assert_eq!(op(&rect(10.0, 10.0, 0.0), &rect(10.0, 10.0, 0.0), Union), rect(10.0, 10.0, 0.0));
        assert!(op(&rect(10.0, 10.0, 0.0), &rect(10.0, 10.0, 0.0), Difference).is_empty());
        assert!(op(&rect(10.0, 10.0, 0.0), &at(rect(10.0, 10.0, 0.0), 10.0, 0.0), Intersection).is_empty());
        assert_eq!(sides(&op(&circle(5.0), &circle(5.0), Union)), [1]);
        // A cut through the middle leaves two parts, one with a hole.
        let plate = op(&rect(30.0, 10.0, 0.0), &at(circle(2.0), 10.0, 0.0), Difference);
        let parts = regions(op(&plate, &rect(4.0, 20.0, 0.0), Difference));
        let mut holes: Vec<usize> = parts.iter().map(|p| p.1.len()).collect();
        holes.sort();
        assert_eq!(holes, [0, 1]);
        // Two bites that leave the full circle where they do not reach.
        assert_eq!(sides(&op(&op(&circle(5.0), &rect(2.0, 2.0, 0.0), Union), &circle(1.0), Difference)), [1, 1]);
        assert_eq!(combine(&circle(5.0), &at(circle(1.0), 9.0, 0.0), Difference).unwrap().1, 1);
    }

    #[test]
    fn free_forms_stay_whole() {
        let e = vec![shape::ellipse(8.0, 5.0).unwrap().outer];
        let r = op(&rect(30.0, 20.0, 0.0), &e, BoolOp::Difference);
        assert!((area(&r) - (600.0 - PI * 40.0)).abs() < 1e-9 && r.len() == 2);
        assert!((area(&op(&r, &e, BoolOp::Union)) - 600.0).abs() < 1e-9);
        assert_eq!(op(&r, &e, BoolOp::Union).len(), 1);
        assert_eq!(combine(&rect(10.0, 10.0, 0.0), &e, BoolOp::Difference).unwrap_err().0, "free-form sides cannot be split where the shapes meet");
        // A drop with a curved top: its straight side may be cut.
        let drop = vec![shape::poly(&[Elem::Point(Vec3::ZERO), Elem::Point(Vec3::new(20.0, 0.0, 0.0)), Elem::Spline(vec![Vec3::new(10.0, 12.0, 0.0), Vec3::ZERO])], 0.0).unwrap().outer];
        let r = op(&drop, &at(circle(2.0), 10.0, 0.0), BoolOp::Difference);
        assert!((area(&r) - (area(&drop) - TAU)).abs() < 1e-9, "{}", area(&r));
        assert!(closed(&r));
        // A hole beyond the chords of the curve but inside it.
        assert_eq!(op(&drop, &at(circle(0.3), 4.6, 6.4), BoolOp::Difference).len(), 2);
    }

    /// Would take minutes if every side were compared with every other: outlines like fine saws
    /// that cross 20,000 times, and a plate with 10,000 holes.
    #[test]
    fn large_outlines_and_many_holes() {
        let star = |n: u32| poly(&(0..n).map(|i| { let (r, t) = (50.0 + 3.0 * f64::from(i % 2), TAU * f64::from(i) / f64::from(n)); [r * t.cos(), r * t.sin()] }).collect::<Vec<_>>());
        let (a, b) = (star(20_000), at(star(12_000), 60.0, 0.5));
        let [u, c, d] = [BoolOp::Union, BoolOp::Intersection, BoolOp::Difference].map(|o| area(&op(&a, &b, o)));
        assert!((u + c - area(&a) - area(&b)).abs() < 1e-6 && (d + c - area(&a)).abs() < 1e-6, "{u} {c} {d}");
        let holes: Vec<Vec<Loop>> = (0..10_000).map(|i| at(circle(1.0), f64::from(i % 100) * 3.0, f64::from(i / 100) * 3.0)).collect();
        let r = op(&at(rect(400.0, 400.0, 0.0), 150.0, 150.0), &gather(holes).unwrap(), BoolOp::Difference);
        assert!((area(&r) - (160_000.0 - PI * 10_000.0)).abs() < 1e-6);
        assert_eq!(regions(r)[0].1.len(), 10_000);
    }

    /// Shapes on a coarse grid, so that corners, sides and circles meet in every special way.
    #[test]
    fn random_shapes_agree_with_their_points() {
        let mut seed = 1u64;
        let mut rnd = |n: u64| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed % n };
        let mut touching = 0;
        for round in 0..6000 {
            let mut one = || {
                let (x, y) = (rnd(9) as f64 - 4.0, rnd(9) as f64 - 4.0);
                let (w, h) = (2.0 * (1 + rnd(4)) as f64, 2.0 * (1 + rnd(4)) as f64);
                let s = match rnd(6) {
                    0 => circle((1 + rnd(4)) as f64),
                    1 => rect(w, h, 1.0 * f64::from(u8::from(w.min(h) > 2.0))),
                    2 => poly(&[[0.0, 0.0], [w, 0.0], [0.0, h]]),
                    3 => poly(&[[0.0, 0.0], [w, 0.0], [w, 1.0], [1.0, 1.0], [1.0, h], [0.0, h]]),
                    4 if w > h => vec![shape::slot(w, h).unwrap().outer],
                    _ => rect(w, h, 0.0),
                };
                // Every other pair is turned, so that sides also cross at odd places.
                if round % 2 == 0 { at(s, x, y) } else { let deg = 15.0 * rnd(24) as f64; at(turned(s, deg), x, y) }
            };
            let mut a = one();
            if round % 3 == 0 { a = op(&a, &one(), if round % 2 == 0 { BoolOp::Union } else { BoolOp::Difference }); }
            let b = one();
            let mut areas = vec![];
            for o in [BoolOp::Union, BoolOp::Intersection, BoolOp::Difference] {
                let r = combine(&a, &b, o).unwrap_or_else(|e| panic!("{round} {o:?} {e:?}\n{a:?}\n{b:?}")).0;
                assert!(closed(&r), "{round} {o:?}\n{a:?}\n{b:?}\n{r:?}");
                for i in 0..40 {
                    // Off the grid by odd fractions, so never on a border.
                    let p = Point2::new(rnd(17) as f64 - 8.0 + 0.137 + 0.0071 * f64::from(i), rnd(17) as f64 - 8.0 + 0.291 + 0.0113 * f64::from(i));
                    let border = a.iter().chain(&b).flatten().any(|s| point(s, share(s, p).clamp(0.0, 1.0)).dist(p) < 1e-5);
                    let (x, y) = (inside(&a, p), inside(&b, p));
                    let want = match o { BoolOp::Union => x || y, BoolOp::Intersection => x && y, BoolOp::Difference => x && !y };
                    assert!(border || inside(&r, p) == want, "{round} {o:?} {p:?} should be {want}\n{a:?}\n{b:?}\n{r:?}");
                }
                let parts = regions(r.clone());
                assert_eq!(parts.iter().map(|p| 1 + p.1.len()).sum::<usize>(), r.len(), "{round} {o:?}: a hole outside every outline\n{a:?}\n{b:?}\n{r:?}");
                areas.push(area(&r));
            }
            touching += usize::from(a.iter().flatten().any(|s| b.iter().flatten().any(|t| !meet(s, t).is_empty())));
            let (x, y) = (area(&a), area(&b));
            assert!((areas[0] + areas[1] - x - y).abs() < 1e-8 && (areas[2] + areas[1] - x).abs() < 1e-8, "{round}: {x} {y} {areas:?}\n{a:?}\n{b:?}");
        }
        assert!(touching > 3000, "{touching}");
    }
}
