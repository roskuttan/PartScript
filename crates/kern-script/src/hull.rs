//! The outline that a tight string around flat shapes takes, exact for straight and round sides.
//!
//! In every direction one corner or one round side reaches furthest. How far a circle reaches
//! towards the angle `t` is `c.x cos t + c.y sin t + r`, and a corner is a circle of radius 0. The
//! largest of these functions of `t`, over a full turn, names the sides of the outline one after
//! another. It is built by halves, so the time grows with `n log n`.
use crate::flat::{Loop, NEAR, free, length, round, tidy};
use crate::kernel::Seg2;
use crate::shape::{Bad, bad, seg_ends, signed_area};
use kern_math::{Point2, Vec2};
use std::f64::consts::{PI, TAU};

/// A corner, where `r` is 0, or a circle of which some or all belongs to a shape.
#[derive(Clone, Copy)]
struct Item {
    c: Point2,
    r: f64,
    /// Start and end of a piece of a circle.
    ends: Option<(Point2, Point2)>,
}

/// Which item reaches furthest from an angle on, from 0 to a full turn.
type Reach = Vec<(f64, usize)>;

fn towards(t: f64) -> Vec2 { let (y, x) = t.sin_cos(); Vec2::new(x, y) }

impl Item {
    fn corner(c: Point2) -> Self { Self { c, r: 0.0, ends: None } }
    fn reach(&self, t: f64) -> f64 { self.c.dot(towards(t)) + self.r }
    /// The end of a piece of a circle if it is the point `p`, which was calculated.
    fn exact(&self, p: Point2, near: f64) -> Point2 { self.ends.and_then(|(a, b)| [a, b].into_iter().find(|e| e.dist(p) < near)).unwrap_or(p) }
}

/// The outline around loops and points, to the left like every outer one.
pub fn hull(loops: &[Loop], points: &[Point2]) -> Result<Loop, Bad> {
    let mut items: Vec<Item> = vec![];
    let mut parts: Vec<Reach> = vec![];
    for p in points { parts.push(vec![(0.0, items.len())]); items.push(Item::corner(*p)); }
    for s in loops.iter().flatten() {
        if free(s) { return bad("hull works only on shapes with straight and round sides", "put a few points of the curve into the hull instead"); }
        let i = items.len();
        match (round(s), seg_ends(s)) {
            (Some((c, r, ..)), None) => { items.push(Item { c, r, ends: None }); parts.push(vec![(0.0, i)]); }
            // Of a side that bends inwards only the ends can reach furthest.
            (Some((c, r, start, turn)), Some((a, b))) if turn > 0.0 => {
                items.extend([Item { c, r, ends: Some((a, b)) }, Item::corner(b), Item::corner(a)]);
                // Behind the piece its two ends share the rest of the turn.
                let mut v: Reach = [(start, i), (start + turn, i + 1), (start + turn / 2.0 + PI, i + 2)].map(|(t, i)| (t.rem_euclid(TAU), i)).into();
                v.sort_by(|a, b| a.0.total_cmp(&b.0));
                if v[0].0 > 0.0 { v.insert(0, (0.0, v[2].1)); }
                parts.push(v);
            }
            (_, Some((a, _))) => { items.push(Item::corner(a)); parts.push(vec![(0.0, i)]); }
            (None, None) => {}
        }
    }
    // What rounding can add to or take from a reach.
    let noise = 2e-14 * items.iter().map(|i| i.c.norm() + i.r).fold(0.0, f64::max);
    while parts.len() > 1 { parts = parts.chunks(2).map(|p| match p { [a, b] => further(&items, a, b, noise), _ => p[0].clone() }).collect(); }
    let mut around = parts.pop().unwrap_or_default();
    // The turn starts anywhere on a side; what goes on over its start is one.
    if around.len() > 1 && around[0].1 == around[around.len() - 1].1 { around.remove(0); }
    let l = match around[..] {
        [] => vec![],
        [(_, i)] => vec![Seg2::Circle { center: items[i].c, r: items[i].r, ccw: true }],
        _ => outline(&items, &around),
    };
    if signed_area(&l) <= NEAR * l.iter().map(length).sum::<f64>() { return bad("the hull encloses no area", "give shapes, or at least 3 points that are not on one line"); }
    Ok(tidy(l))
}

/// The larger of two.
fn further(items: &[Item], a: &Reach, b: &Reach, noise: f64) -> Reach {
    let (mut i, mut j, mut at) = (0, 0, 0.0);
    let mut out: Reach = vec![];
    while at < TAU {
        let next = |v: &Reach, i: usize| v.get(i + 1).map_or(TAU, |n| n.0);
        let to = next(a, i).min(next(b, j));
        let (p, q) = (a[i].1, b[j].1);
        let (d, less) = (items[q].c - items[p].c, items[p].r - items[q].r);
        let mut stops = vec![at];
        if d.norm() > less.abs() {
            let (mid, half) = (d.y.atan2(d.x), (less / d.norm()).acos());
            stops.extend([mid - half, mid + half].map(|t| t.rem_euclid(TAU)).into_iter().filter(|t| *t > at && *t < to));
            stops.sort_by(f64::total_cmp);
        }
        stops.push(to);
        for w in stops.windows(2) {
            let t = (w[0] + w[1]) / 2.0;
            let more = items[q].reach(t) - items[p].reach(t);
            // Where a round side ends in a corner both reach equally far, and the side goes on.
            let q_wins = if more.abs() <= noise { items[p].r == 0.0 && items[q].r > 0.0 } else { more > 0.0 };
            let best = if q_wins { q } else { p };
            if out.last().is_none_or(|l| l.1 != best) { out.push((w[0], best)); }
        }
        at = to;
        if next(a, i) == to { i += 1; }
        if next(b, j) == to { j += 1; }
    }
    out
}

/// The sides, from the items in the order in which they reach furthest.
fn outline(items: &[Item], around: &Reach) -> Loop {
    let n = around.len();
    // Where the outline leaves each item, and where it reaches the next one.
    let steps: Vec<(Point2, Point2)> = (0..n).map(|k| {
        let (t, j) = around[(k + 1) % n];
        let (p, q) = (&items[around[k].1], &items[j]);
        let (from, to) = (p.c + towards(t) * p.r, q.c + towards(t) * q.r);
        if from.dist(to) < NEAR {
            let one = if p.r == 0.0 { p.c } else if q.r == 0.0 { q.c } else { q.exact(p.exact(from, NEAR), NEAR) };
            return (one, one);
        }
        // Without the angle, a side that is level comes out level to the last digit.
        let (d, less) = (q.c - p.c, p.r - q.r);
        let square = (d * less - d.perp() * (d.norm2() - less * less).max(0.0).sqrt()) / d.norm2();
        (p.exact(p.c + square * p.r, 1e-9), q.exact(q.c + square * q.r, 1e-9))
    }).collect();
    let mut l: Loop = vec![];
    let mut at = steps[n - 1].1;
    for (k, (from, to)) in steps.iter().enumerate() {
        let i = &items[around[k].1];
        let turn = (around[(k + 1) % n].0 - around[k].0).rem_euclid(TAU);
        if i.r * turn >= NEAR { l.push(Seg2::Arc { a: at, b: *from, center: i.c, ccw: true }); at = *from; }
        if at.dist(*to) >= NEAR { l.push(Seg2::Line { a: at, b: *to }); at = *to; }
    }
    // What was too short to be a side moved the start by less than nothing that counts.
    let first = l.first().and_then(seg_ends).map(|e| e.0);
    if let (Some(first), Some(Seg2::Line { b, .. } | Seg2::Arc { b, .. })) = (first, l.last_mut()) { *b = first; }
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::share;
    use crate::shape::{self, Elem};
    use kern_math::Vec3;

    fn disc(x: f64, y: f64, r: f64) -> Loop { vec![Seg2::Circle { center: Vec2::new(x, y), r, ccw: true }] }
    fn rect(w: f64, h: f64, r: f64) -> Loop { shape::rect(w, h, r).unwrap().outer }
    fn near(a: f64, b: f64) { assert!((a - b).abs() < 1e-9 * b.abs().max(1.0), "{a} is not {b}"); }
    fn closed(l: &Loop) -> bool { seg_ends(&l[0]).is_none() || (0..l.len()).all(|i| seg_ends(&l[i]).unwrap().1 == seg_ends(&l[(i + 1) % l.len()]).unwrap().0) }

    /// How far a side reaches, straight from its definition.
    fn reach(s: &Seg2, u: Vec2) -> f64 {
        let ends = seg_ends(s).map_or(f64::NEG_INFINITY, |(a, b)| a.dot(u).max(b.dot(u)));
        match round(s) { Some((c, r, ..)) if (0.0..=1.0).contains(&share(s, c + u * r)) => ends.max(c.dot(u) + r), _ => ends }
    }

    #[test]
    fn known_results() {
        // Two discs and the tangents of both.
        for (big, small, d) in [(12.0, 6.0, 50.0), (5.0, 5.0, 30.0), (20.0, 1.0, 19.5)] {
            let l = hull(&[disc(0.0, 0.0, big), disc(d, 0.0, small)], &[]).unwrap();
            let half = ((big - small) / d as f64).acos();
            near(signed_area(&l), big * big * (PI - half) + small * small * half + (big + small) * (d * d - (big - small) * (big - small)).sqrt());
            assert!(closed(&l) && l.len() == 4, "{l:?}");
        }
        // One inside the other, twice the same, and alone.
        for l in [hull(&[disc(0.0, 0.0, 5.0), disc(1.0, 0.0, 3.0)], &[]), hull(&[disc(0.0, 0.0, 5.0), disc(0.0, 0.0, 5.0)], &[]), hull(&[disc(0.0, 0.0, 5.0)], &[]), hull(&[rect(10.0, 10.0, 5.0)], &[])] {
            assert!(matches!(l.unwrap()[..], [Seg2::Circle { r: 5.0, .. }]));
        }
        // What is convex stays as it is, to the last digit.
        for l in [rect(20.0, 10.0, 3.0), rect(20.0, 10.0, 0.0), shape::slot(30.0, 7.0).unwrap().outer, shape::ngon(7, 4.0).unwrap().outer] {
            let mut h = hull(std::slice::from_ref(&l), &[]).unwrap();
            assert_eq!(h.len(), l.len());
            let first = h.iter().position(|s| *s == l[0]).unwrap_or_else(|| panic!("{h:?}\n{l:?}"));
            h.rotate_left(first);
            assert_eq!(h, l);
        }
        // Sides in one line are one side, and a round one between them leaves nothing.
        let row = hull(&[disc(-10.0, 0.0, 5.0), disc(0.0, 0.0, 5.0), disc(10.0, 0.0, 5.0), rect(20.0, 10.0, 0.0), rect(4.0, 10.0, 0.0)], &[]).unwrap();
        assert!(row.len() == 4 && row.iter().all(|s| !matches!(s, Seg2::Line { a, b } if a.y != b.y)), "{row:?}");
        // Corners that stick out of a disc are tied to it by tangents.
        near(signed_area(&hull(&[disc(0.0, 0.0, 5.0), rect(4.0, 10.0, 0.0)], &[]).unwrap()), 40.0 + 25.0 * (PI - 4.0 * 0.4f64.atan()));
        // A disc that touches the lines of a rectangle: its tangents are the sides, exactly level.
        let l = hull(&[rect(20.0, 10.0, 0.0), disc(10.0, 0.0, 5.0)], &[]).unwrap();
        near(signed_area(&l), 200.0 + PI * 12.5);
        assert!(l.len() == 4 && l.iter().all(|s| !matches!(s, Seg2::Line { a, b } if a.y != b.y && a.x != b.x)), "{l:?}");
        // Points, some of them inside or on a side.
        let p = [[0., 0.], [4., 0.], [2., 0.], [4., 3.], [0., 3.], [1., 1.], [0., 1.]].map(|p| Vec2::new(p[0], p[1]));
        let l = hull(&[], &p).unwrap();
        assert_eq!((signed_area(&l), l.len()), (12.0, 4));
        near(signed_area(&hull(&[disc(0.0, 0.0, 3.0)], &[Vec2::new(5.0, 0.0)]).unwrap()), 9.0 * (PI - 0.6f64.acos()) + 12.0);
        // Dents are filled, whether straight or round.
        let dent = |e: Elem| shape::poly(&[Elem::Point(Vec3::new(0., 0., 0.)), Elem::Point(Vec3::new(9., 0., 0.)), Elem::Point(Vec3::new(9., 6., 0.)), e], 0.0).unwrap().outer;
        near(signed_area(&hull(&[dent(Elem::Arc { mid: Vec3::new(4.5, 3.0, 0.0), end: Vec3::new(0.0, 6.0, 0.0) })], &[]).unwrap()), 54.0);
        for (l, p) in [(vec![], vec![]), (vec![], vec![Vec2::ZERO]), (vec![], vec![Vec2::ZERO, Vec2::new(1.0, 1.0), Vec2::new(3.0, 3.0)])] { assert!(hull(&l, &p).unwrap_err().0.contains("no area")); }
        assert!(hull(&[shape::ellipse(3.0, 2.0).unwrap().outer], &[]).unwrap_err().0.contains("straight and round"));
    }

    struct Dice(u64);
    impl Dice {
        fn next(&mut self) -> f64 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((self.0 >> 33) as f64) / (1u64 << 31) as f64 }
        fn from(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.next() }
    }

    #[test]
    fn random_hulls_reach_as_far_as_their_shapes() {
        let mut d = Dice(7);
        for round_no in 0..4000 {
            // Whole numbers and a grid make sides that touch and run along each other.
            let grid = round_no % 2 == 0;
            let mut num = |a: f64, b: f64| { let x = d.from(a, b); if grid { x.round() } else { x } };
            let (mut loops, mut points) = (vec![], vec![]);
            for _ in 0..1 + round_no % 6 {
                let at = Vec2::new(num(-20.0, 20.0), num(-20.0, 20.0));
                let l = match num(0.0, 4.99) as usize {
                    0 => disc(0.0, 0.0, num(1.0, 9.0)),
                    1 => rect(num(2.0, 9.0) * 2.0, num(2.0, 9.0) * 2.0, 0.0),
                    2 => rect(num(2.0, 9.0) * 2.0, num(2.0, 9.0) * 2.0, num(1.0, 2.0)),
                    3 => shape::slot(num(4.0, 9.0) * 2.0, num(1.0, 3.0) * 2.0).unwrap().outer,
                    _ => { points.push(at); continue }
                };
                loops.push(l.into_iter().map(|s| match s {
                    Seg2::Line { a, b } => Seg2::Line { a: a + at, b: b + at },
                    Seg2::Arc { a, b, center, ccw } => Seg2::Arc { a: a + at, b: b + at, center: center + at, ccw },
                    Seg2::Circle { center, r, ccw } => Seg2::Circle { center: center + at, r, ccw },
                    s => s,
                }).collect());
            }
            let Ok(h) = hull(&loops, &points) else { assert!(loops.is_empty()); continue };
            assert!(closed(&h), "{round_no}: {h:?}");
            for k in 0..64 {
                let u = towards(TAU * k as f64 / 64.0 + if grid { 0.0 } else { 0.01 });
                let want = loops.iter().flatten().map(|s| reach(s, u)).chain(points.iter().map(|p| p.dot(u))).fold(f64::NEG_INFINITY, f64::max);
                let got = h.iter().map(|s| reach(s, u)).fold(f64::NEG_INFINITY, f64::max);
                assert!((want - got).abs() < 1e-9, "{round_no}: {got} is not {want}\n{h:?}\n{loops:?}\n{points:?}");
            }
            // It only turns left, and nowhere by nothing.
            for c in crate::trim::corners(std::slice::from_ref(&h)) { assert!(c.turn > 1e-6, "{round_no}: {}\n{h:?}", c.turn); }
            for s in &h { assert!(length(s) > 1e-6 && round(s).is_none_or(|r| r.3 > 0.0), "{round_no}: {h:?}"); }
        }
    }

    #[test]
    fn time_grows_with_the_number_of_shapes_not_its_square() {
        // As many shapes one way as the other, in turns, because the computer may be busy.
        let time = |n: usize| {
            let ring: Vec<Loop> = (0..n).map(|i| { let p = towards(TAU * i as f64 / n as f64) * 5000.0; disc(p.x, p.y, 1.0) }).collect();
            let t = std::time::Instant::now();
            for _ in 0..16_000 / n { assert_eq!(hull(&ring, &[]).unwrap().len(), 2 * n); }
            t.elapsed()
        };
        let times: Vec<_> = (0..4).map(|_| (time(1_000), time(16_000))).collect();
        // Quadratic behaviour would show as 16.
        assert!(times.iter().map(|t| t.1).min() < times.iter().map(|t| t.0 * 4).min(), "{times:?}");
    }
}
